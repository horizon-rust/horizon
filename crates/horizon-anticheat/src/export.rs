//! Versioned hash-chained JSONL event export and an in-process hook trait (`AnticheatHook`) for
//! external wrappers (Discord, web panel, SIEM).
//!
//! The chain is unkeyed SHA-256: it is not a signature. [`verify_chain`] finds a record that was
//! changed, reordered or removed from the middle without the hashes behind it being worked out
//! again. Anyone who can write the file can work them all out again, and records cut from the end
//! leave a valid chain, so it doesn't prove who wrote the file or that it is complete.
//!
//! Routing to external services is intentionally out of scope for the anti-cheat itself.
use crate::{BreakerTrip, FlagContext};
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const EXPORT_SCHEMA_VERSION: u32 = 1;

/// Configuration for versioned JSONL export (`[anticheat.export]`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ExportConfig {
    pub enabled: bool,
    pub path: String,
    pub max_mb: u64,
    pub retention_days: u32,
}

impl Default for ExportConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            path: "logs/anticheat-events.jsonl".into(),
            max_mb: 50,
            retention_days: 14,
        }
    }
}

impl ExportConfig {
    pub fn check(&self) -> Result<(), String> {
        if self.enabled && self.path.is_empty() {
            return Err("anticheat.export: path must not be empty when enabled".into());
        }
        Ok(())
    }
}

/// Structured event payload emitted to JSONL and `AnticheatHook` subscribers.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum ExportEvent {
    Flag {
        player_id: String,
        player_name: String,
        case_id: u64,
        check: String,
        timestamp_ms: f64,
        vl: f32,
        confidence: f32,
        severity: String,
        ping_ms: u16,
        jitter_ms: u16,
        server_tick_ms: f32,
        observed: f64,
        expected: f64,
        temp_restriction_applied: bool,
        why: String,
    },
    CircuitBreaker {
        check: String,
        distinct_players: u8,
        total_flags: u16,
        cooldown_ms: f64,
    },
    ModeratorLabel {
        case_id: u64,
        decision: String,
        moderator: String,
        note: String,
        at_ms: f64,
    },
}

impl ExportEvent {
    pub fn from_flag(ctx: &FlagContext, player_name: &str, case_id: u64, why: &str) -> Self {
        Self::Flag {
            player_id: format!("{:032x}", ctx.player_id),
            player_name: player_name.to_owned(),
            case_id,
            check: ctx.check.name().to_owned(),
            timestamp_ms: ctx.timestamp_ms,
            vl: ctx.vl,
            confidence: ctx.confidence,
            severity: ctx.severity.as_str().to_owned(),
            ping_ms: ctx.ping_ms,
            jitter_ms: ctx.jitter_ms,
            server_tick_ms: ctx.server_tick_ms,
            observed: ctx.observed,
            expected: ctx.expected,
            temp_restriction_applied: ctx.temp_restriction_applied,
            why: why.to_owned(),
        }
    }

    pub fn from_breaker(trip: &BreakerTrip) -> Self {
        Self::CircuitBreaker {
            check: trip.check.name().to_owned(),
            distinct_players: trip.distinct_players,
            total_flags: trip.total_flags,
            cooldown_ms: trip.cooldown_ms,
        }
    }
}

/// Versioned envelope with an unkeyed chained hash (`SHA-256(seq ":" prev_hash ":" payload_json)`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExportEnvelope {
    pub schema_version: u32,
    pub seq: u64,
    pub prev_hash: String,
    pub integrity_hash: String,
    pub payload: ExportEvent,
}

/// Extension hook for external wrappers (Discord, web dashboard, etc.).
pub trait AnticheatHook: Send + Sync {
    fn on_event(&self, envelope: &ExportEnvelope);
}

/// Maintains a chained SHA-256 JSONL export stream and notifies registered hooks.
pub struct Exporter {
    config: ExportConfig,
    seq: u64,
    prev_hash: String,
    writer: Option<File>,
    written_bytes: u64,
    /// The file there can't be continued: move it to a backup before the next record.
    must_rotate: bool,
    /// Why the last record was not written, until one is again.
    failure: Option<String>,
    hooks: Vec<Arc<dyn AnticheatHook>>,
}

const MAX_ROTATED_BACKUPS: u32 = 5;

fn rotated_backup_path(base: &Path, idx: u32) -> PathBuf {
    let mut name = base.as_os_str().to_os_string();
    name.push(format!(".{idx}"));
    PathBuf::from(name)
}

fn rotate_export_files(base: &Path) -> io::Result<()> {
    for idx in (1..MAX_ROTATED_BACKUPS).rev() {
        let src = rotated_backup_path(base, idx);
        if src.exists() {
            std::fs::rename(&src, rotated_backup_path(base, idx + 1))?;
        }
    }
    if base.exists() {
        std::fs::rename(base, rotated_backup_path(base, 1))?;
    }
    Ok(())
}

/// Deletes the backups last written more than `retention_days` ago; 0 keeps them.
fn delete_old_backups(base: &Path, retention_days: u32) {
    if retention_days == 0 {
        return;
    }
    let max_age = std::time::Duration::from_secs(u64::from(retention_days) * 86_400);
    let now = std::time::SystemTime::now();
    for idx in 1..=MAX_ROTATED_BACKUPS {
        let p = rotated_backup_path(base, idx);
        if let Ok(modified) = std::fs::metadata(&p).and_then(|meta| meta.modified())
            && now.duration_since(modified).is_ok_and(|age| age > max_age)
        {
            let _ = std::fs::remove_file(&p);
        }
    }
}

/// The hash fields of a written record.
#[derive(Deserialize)]
struct ChainLink {
    seq: u64,
    prev_hash: String,
    integrity_hash: String,
}

/// The record in `line`, when its hash is the one of its content. The payload is hashed as it
/// stands in the line: parsed and written again, a number may come out different.
fn read_link(line: &str) -> Option<ChainLink> {
    let link: ChainLink = serde_json::from_str(line).ok()?;
    // The payload is the envelope's last field, and none before it can hold this text.
    let (_, payload) = line.split_once("\"payload\":")?;
    let payload = payload.trim_end().strip_suffix('}')?;
    let chained = format!("{}:{}:{payload}", link.seq, link.prev_hash);
    (sha256_hex(chained.as_bytes()) == link.integrity_hash).then_some(link)
}

/// The last record of the export at `path`, or `None` when it can't be continued: cut off in the
/// middle of a record (the server was killed), or no export.
fn last_link(path: &Path) -> io::Result<Option<ChainLink>> {
    /// Far more than one record takes.
    const TAIL: u64 = 1 << 20;
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(TAIL)))?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail)?;
    let Some(lines) = tail.strip_suffix(b"\n") else {
        return Ok(None);
    };
    let last = lines.rsplit(|b| *b == b'\n').next().unwrap_or_default();
    Ok(std::str::from_utf8(last).ok().and_then(read_link))
}

impl Exporter {
    /// Continues the chain of the export already at the config's path, so that a restart does not
    /// use up a backup.
    pub fn new(config: ExportConfig) -> Self {
        let mut exporter = Self {
            config,
            seq: 0,
            prev_hash: "0".repeat(64),
            writer: None,
            written_bytes: 0,
            must_rotate: false,
            failure: None,
            hooks: Vec::new(),
        };
        if exporter.config.enabled {
            let base = PathBuf::from(&exporter.config.path);
            delete_old_backups(&base, exporter.config.retention_days);
            if let Ok(len) = base.metadata().map(|m| m.len())
                && len > 0
            {
                match last_link(&base) {
                    Ok(Some(link)) => {
                        exporter.seq = link.seq.saturating_add(1);
                        exporter.prev_hash = link.integrity_hash;
                        exporter.written_bytes = len;
                    }
                    Ok(None) | Err(_) => exporter.must_rotate = true,
                }
            }
        }
        exporter
    }

    /// Why the export is not writing: the file and the error of the last record. The next record
    /// tries again.
    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    pub fn add_hook(&mut self, hook: Arc<dyn AnticheatHook>) {
        self.hooks.push(hook);
    }

    pub fn emit(&mut self, payload: ExportEvent) -> Option<ExportEnvelope> {
        if !self.config.enabled && self.hooks.is_empty() {
            return None;
        }
        let max_bytes = self.config.max_mb.saturating_mul(1024 * 1024);
        if self.config.enabled
            && (self.must_rotate || (max_bytes > 0 && self.written_bytes >= max_bytes))
        {
            self.writer = None;
            let base = PathBuf::from(&self.config.path);
            if let Err(e) = rotate_export_files(&base) {
                self.failure = Some(format!("{}: moving it to a backup: {e}", base.display()));
                return None;
            }
            delete_old_backups(&base, self.config.retention_days);
            self.must_rotate = false;
            self.written_bytes = 0;
            self.seq = 0;
            self.prev_hash = "0".repeat(64);
        }
        let payload_json = serde_json::to_string(&payload).ok()?;
        let seq = self.seq;
        let chained = format!("{seq}:{}:{payload_json}", self.prev_hash);
        let integrity_hash = sha256_hex(chained.as_bytes());
        let env = ExportEnvelope {
            schema_version: EXPORT_SCHEMA_VERSION,
            seq,
            prev_hash: self.prev_hash.clone(),
            integrity_hash: integrity_hash.clone(),
            payload,
        };
        if self.config.enabled {
            let line = serde_json::to_string(&env).ok()?;
            if let Err(e) = self.write_line(&line) {
                self.failure = Some(format!("{}: {e}", self.config.path));
                return None;
            }
            self.failure = None;
        }
        self.seq = self.seq.saturating_add(1);
        self.prev_hash = integrity_hash;
        for hook in &self.hooks {
            hook.on_event(&env);
        }
        Some(env)
    }

    fn write_line(&mut self, line: &str) -> io::Result<()> {
        let file = match &mut self.writer {
            Some(file) => file,
            closed => {
                let path = Path::new(&self.config.path);
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                let mut options = OpenOptions::new();
                let mut file = options
                    .create(true)
                    .truncate(false)
                    .write(true)
                    .open(path)?;
                self.written_bytes = file.seek(SeekFrom::End(0))?;
                closed.insert(file)
            }
        };
        let written = file.write_all(format!("{line}\n").as_bytes());
        if written.is_err() {
            // A full disk can leave part of the record: take it back, so that the file can go on.
            let taken_back = (file.set_len(self.written_bytes))
                .and_then(|()| file.seek(SeekFrom::Start(self.written_bytes)));
            if taken_back.is_err() {
                self.writer = None;
                self.must_rotate = true;
            }
            return written;
        }
        self.written_bytes = self.written_bytes.saturating_add(line.len() as u64 + 1);
        Ok(())
    }
}

/// Whether the lines of an export, from its first, are consistent with their hash chain. It does
/// not authenticate the writer, and can't tell a file cut short (see the module's docs).
pub fn verify_chain(jsonl: &str) -> bool {
    let mut expected = (0, "0".repeat(64));
    for line in jsonl.lines() {
        let Some(link) = read_link(line) else {
            return false;
        };
        if (link.seq, link.prev_hash) != expected {
            return false;
        }
        expected = (link.seq + 1, link.integrity_hash);
    }
    true
}

/// Compact pure-Rust SHA-256 (FIPS 180-4) returning lowercase hex.
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let (chunks, _) = padded.as_chunks::<64>();
    for chunk in chunks {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        for (slot, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(delta);
        }
    }

    let mut hex = String::with_capacity(64);
    for word in h {
        use std::fmt::Write as _;
        let _ = write!(hex, "{word:08x}");
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Check, Severity};

    #[test]
    fn sha256_matches_standard_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn export_chain_verifies_and_detects_an_edit_that_leaves_the_hashes() {
        let mut exp = Exporter::new(ExportConfig {
            enabled: false,
            ..ExportConfig::default()
        });
        struct NullHook;
        impl AnticheatHook for NullHook {
            fn on_event(&self, _: &ExportEnvelope) {}
        }
        exp.add_hook(Arc::new(NullHook));

        let ctx = FlagContext {
            player_id: 1,
            check: Check::Reach,
            timestamp_ms: 1000.0,
            vl: 4.0,
            confidence: 0.75,
            severity: Severity::High,
            ping_ms: 30,
            jitter_ms: 4,
            server_tick_ms: 10.0,
            observed: 4.2,
            expected: 3.4,
            temp_restriction_applied: false,
        };
        let e1 = exp
            .emit(ExportEvent::from_flag(&ctx, "Steve", 1, "reach"))
            .unwrap();
        let e2 = exp
            .emit(ExportEvent::ModeratorLabel {
                case_id: 1,
                decision: "cheat".into(),
                moderator: "Mod".into(),
                note: "confirmed".into(),
                at_ms: 2000.0,
            })
            .unwrap();

        let line = |envelope: &ExportEnvelope| serde_json::to_string(envelope).unwrap() + "\n";
        let written = line(&e1) + &line(&e2);
        assert!(verify_chain(&written));
        assert!(!verify_chain(&written.replace("confirmed", "forged")));
        // Its middle or start gone, or its records in another order.
        assert!(!verify_chain(&line(&e2)));
        assert!(!verify_chain(&(line(&e2) + &line(&e1))));
        // What the chain can't show: records cut from the end.
        assert!(verify_chain(&line(&e1)));
    }

    /// An export in a folder of its own, deleted at the end.
    struct Folder(PathBuf);
    impl Folder {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "horizon-anticheat-export-{name}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn path(&self) -> PathBuf {
            self.0.join("events.jsonl")
        }
        fn start(&self) -> Exporter {
            Exporter::new(ExportConfig {
                enabled: true,
                path: self.path().to_str().unwrap().into(),
                ..ExportConfig::default()
            })
        }
        fn text(&self) -> String {
            std::fs::read_to_string(self.path()).unwrap()
        }
        fn backups(&self) -> usize {
            std::fs::read_dir(&self.0).unwrap().count() - 1
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn label(at_ms: f64) -> ExportEvent {
        ExportEvent::ModeratorLabel {
            case_id: 1,
            decision: "cheat".into(),
            moderator: "Mod".into(),
            note: "said \"payload\":{} — twice".into(),
            at_ms,
        }
    }

    #[test]
    fn a_restart_continues_the_file_and_its_chain() {
        let folder = Folder::new("restart");
        for start in 0..8 {
            let mut exporter = folder.start();
            for n in 0..3 {
                exporter.emit(label(f64::from(start * 3 + n))).unwrap();
            }
        }
        assert_eq!(folder.text().lines().count(), 24);
        assert!(verify_chain(&folder.text()));
        assert_eq!(folder.backups(), 0);
    }

    #[test]
    fn a_file_cut_off_in_a_record_becomes_a_backup() {
        let folder = Folder::new("cut");
        folder.start().emit(label(1.0)).unwrap();
        let whole = folder.text();
        for broken in [
            &whole[..whole.len() - 1],
            &whole[..whole.len() / 2],
            "no export\n",
        ] {
            std::fs::write(folder.path(), broken).unwrap();
            assert_eq!(folder.start().emit(label(2.0)).unwrap().seq, 0);
            assert!(verify_chain(&folder.text()));
        }
        assert_eq!(folder.backups(), 3);
    }

    /// Times as the server's clock has them: `serde_json` reads some back one bit off.
    #[test]
    fn an_untouched_file_verifies_whatever_its_numbers() {
        let folder = Folder::new("numbers");
        let mut exporter = folder.start();
        let mut at = 1.0;
        for _ in 0..500 {
            at = (at * 1.37 + 0.1) % 9.0e7;
            exporter.emit(label(at)).unwrap();
        }
        assert!(verify_chain(&folder.text()));
    }

    #[test]
    fn a_failed_write_is_told_and_the_next_record_tries_again() {
        let folder = Folder::new("failure");
        // A folder where the file goes: it can't be opened.
        std::fs::create_dir(folder.path()).unwrap();
        let mut exporter = folder.start();
        exporter.must_rotate = false;
        assert!(exporter.emit(label(1.0)).is_none());
        assert!(exporter.failure().unwrap().contains("events.jsonl"));
        std::fs::remove_dir(folder.path()).unwrap();
        assert_eq!(exporter.emit(label(2.0)).unwrap().seq, 0);
        assert_eq!(exporter.failure(), None);
        assert!(verify_chain(&folder.text()));
    }
}
