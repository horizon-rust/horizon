//! The content identity of the installed code mods, for caches that outlive a process.
//!
//! A native code mod's library is hashed (SHA-256) and compared with its package's record before
//! it is loaded, so a library that passed the check is exactly the bytes the record names. The
//! host records each passed hash here. A disk cache whose entries depend on what a mod's code
//! answers (the network copy of the recipes asks mods' `ingredient` hooks) can then be keyed by
//! these hashes: the same hashes are the same code. A code mod with no recorded hash (a wasm
//! mod, a mod loaded another way) has no identity here and keeps such a cache off.
use std::{collections::BTreeMap, sync::Mutex};

static VERIFIED: Mutex<BTreeMap<String, Vec<String>>> = Mutex::new(BTreeMap::new());

/// Note that `mod_id`'s library with the SHA-256 `sha256` (lowercase hex) passed its check.
pub fn record(mod_id: &str, sha256: &str) {
    let mut all = VERIFIED.lock().unwrap_or_else(|e| e.into_inner());
    let hashes = all.entry(mod_id.to_owned()).or_default();
    if !hashes.iter().any(|known| known == sha256) {
        hashes.push(sha256.to_owned());
        hashes.sort();
    }
}

/// One digest over the recorded libraries of `ids`, or `None` when any of them has none.
/// Independent of the order of `ids`.
pub fn digest_of<'a>(ids: impl IntoIterator<Item = &'a str>) -> Option<[u8; 32]> {
    use sha2::{Digest, Sha256};
    let all = VERIFIED.lock().unwrap_or_else(|e| e.into_inner());
    let mut ids: Vec<&str> = ids.into_iter().collect();
    ids.sort_unstable();
    ids.dedup();
    let mut h = Sha256::new();
    for id in ids {
        let hashes = all.get(id)?;
        h.update((id.len() as u64).to_le_bytes());
        h.update(id.as_bytes());
        h.update((hashes.len() as u64).to_le_bytes());
        for hash in hashes {
            h.update((hash.len() as u64).to_le_bytes());
            h.update(hash.as_bytes());
        }
    }
    Some(h.finalize().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_digest_follows_the_recorded_libraries_and_not_the_order() {
        record("ci_a", "aa");
        record("ci_b", "bb");
        let ab = digest_of(["ci_a", "ci_b"]).unwrap();
        assert_eq!(Some(ab), digest_of(["ci_b", "ci_a", "ci_a"]));
        assert_ne!(Some(ab), digest_of(["ci_a"]));
        assert!(digest_of(["ci_a", "ci_unknown"]).is_none());
        record("ci_b", "cc");
        assert_ne!(Some(ab), digest_of(["ci_a", "ci_b"]));
        record("ci_b", "cc");
        assert_eq!(digest_of(["ci_b"]), digest_of(["ci_b"]));
    }
}
