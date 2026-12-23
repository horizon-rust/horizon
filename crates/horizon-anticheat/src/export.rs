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
use std::io::{BufWriter, Write};
use std::path::PathBuf;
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
    writer: Option<BufWriter<File>>,
    written_bytes: u64,
    hooks: Vec<Arc<dyn AnticheatHook>>,
}

const MAX_ROTATED_BACKUPS: u32 = 5;

fn rotated_backup_path(base: &std::path::Path, idx: u32) -> PathBuf {
    let mut name = base.as_os_str().to_os_string();
    name.push(format!(".{idx}"));
    PathBuf::from(name)
}

fn rotate_export_files(base: &std::path::Path, retention_days: u32) -> std::io::Result<()> {
    for idx in (1..MAX_ROTATED_BACKUPS).rev() {
        let src = rotated_backup_path(base, idx);
        let dst = rotated_backup_path(base, idx + 1);
        if src.exists() {
            std::fs::rename(&src, &dst)?;
        }
    }
    if base.exists() {
        std::fs::rename(base, rotated_backup_path(base, 1))?;
    }
    if retention_days > 0 {
        let max_age = std::time::Duration::from_secs(u64::from(retention_days) * 86_400);
        let now = std::time::SystemTime::now();
        for idx in 1..=MAX_ROTATED_BACKUPS {
            let p = rotated_backup_path(base, idx);
            if let Ok(meta) = std::fs::metadata(&p)
                && let Ok(modified) = meta.modified()
                && now.duration_since(modified).is_ok_and(|age| age > max_age)
            {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
    Ok(())
}

impl Exporter {
    pub fn new(config: ExportConfig) -> Self {
        let rotation_failed = if config.enabled && !config.path.is_empty() {
            let base = PathBuf::from(&config.path);
            if base.metadata().is_ok_and(|m| m.len() > 0) {
                rotate_export_files(&base, config.retention_days).is_err()
            } else {
                false
            }
        } else {
            false
        };
        let mut cfg = config;
        if rotation_failed {
            cfg.enabled = false;
        }
        Self {
            config: cfg,
            seq: 0,
            prev_hash: "0".repeat(64),
            writer: None,
            written_bytes: 0,
            hooks: Vec::new(),
        }
    }

    pub fn add_hook(&mut self, hook: Arc<dyn AnticheatHook>) {
        self.hooks.push(hook);
    }

    pub fn emit(&mut self, payload: ExportEvent) -> Option<ExportEnvelope> {
        if !self.config.enabled && self.hooks.is_empty() {
            return None;
        }
        let max_bytes = self.config.max_mb.saturating_mul(1024 * 1024);
        if self.config.enabled && max_bytes > 0 && self.written_bytes >= max_bytes {
            self.writer = None;
            if rotate_export_files(
                &PathBuf::from(&self.config.path),
                self.config.retention_days,
            )
            .is_err()
            {
                return None;
            }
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
            if !self.write_line(&line) {
                return None;
            }
        }
        self.seq = self.seq.saturating_add(1);
        self.prev_hash = integrity_hash;
        for hook in &self.hooks {
            hook.on_event(&env);
        }
        Some(env)
    }

    fn write_line(&mut self, line: &str) -> bool {
        if self.writer.is_none() {
            let path = PathBuf::from(&self.config.path);
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            match OpenOptions::new().create(true).append(true).open(&path) {
                Ok(file) => {
                    self.written_bytes = file.metadata().map_or(0, |m| m.len());
                    self.writer = Some(BufWriter::new(file));
                }
                Err(_) => return false,
            }
        }
        let Some(w) = self.writer.as_mut() else {
            return false;
        };
        let bytes = line.as_bytes();
        if w.write_all(bytes).is_ok() && w.write_all(b"\n").is_ok() && w.flush().is_ok() {
            self.written_bytes = self.written_bytes.saturating_add(bytes.len() as u64 + 1);
            true
        } else {
            self.writer = None;
            false
        }
    }
}

/// Whether a file's records, from its first, are consistent with their hash chain. It does not
/// authenticate the writer, and can't tell a file cut short (see the module's docs).
pub fn verify_chain(envelopes: &[ExportEnvelope]) -> bool {
    let mut expected_prev = "0".repeat(64);
    for (idx, env) in envelopes.iter().enumerate() {
        if env.seq != idx as u64 || env.prev_hash != expected_prev {
            return false;
        }
        let Ok(payload_json) = serde_json::to_string(&env.payload) else {
            return false;
        };
        let chained = format!("{}:{}:{payload_json}", env.seq, env.prev_hash);
        if sha256_hex(chained.as_bytes()) != env.integrity_hash {
            return false;
        }
        expected_prev = env.integrity_hash.clone();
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

        assert!(verify_chain(&[e1.clone(), e2.clone()]));
        let mut tampered = e2;
        if let ExportEvent::ModeratorLabel { ref mut note, .. } = tampered.payload {
            *note = "forged".into();
        }
        assert!(!verify_chain(&[e1.clone(), tampered]));
        // What the chain can't show: records cut from the end.
        assert!(verify_chain(&[e1]));
    }
}
