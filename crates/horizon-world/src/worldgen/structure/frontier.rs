//! Immutable frontier bitmap for zero-seam structure seed salting on existing worlds.
//!
//! When `horizon-structure-seed-salt` is enabled on an existing world, any chunk
//! within [`FRONTIER_MARGIN_CHUNKS`] of a pre-existing saved chunk stays on the
//! unsalted vanilla structure seed forever, while chunks outside the frozen
//! frontier use `world_seed ^ salt`. Because vanilla's structure reference scan
//! radius is 8 chunks, a 10-chunk margin guarantees:
//! - Every pre-existing structure (including one whose start chunk was not yet
//!   saved when its outer pieces decorated a saved neighbor) finishes 100% intact.
//! - Every newly salted structure lies at least 11 chunks away from every
//!   pre-existing saved chunk and can never clip against saved terrain.

use horizon_core::{fast_hash::FxHashMap, position::ChunkPos};
use std::sync::Arc;

/// Chebyshev chunk margin around pre-existing saved chunks.
/// Strictly larger than vanilla's ±8-chunk structure reference radius.
pub const FRONTIER_MARGIN_CHUNKS: i32 = 10;

const MAGIC: &[u8; 4] = b"HZSF";
const VERSION: u32 = 1;
const RECORD_BYTES: usize = 8 + 16 * 8; // (rx: i32, rz: i32, words: [u64; 16])

/// Frozen set of chunks that stay on the unsalted vanilla structure seed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StructureSaltFrontier {
    margin: u32,
    regions: FxHashMap<(i32, i32), [u64; 16]>,
}

impl StructureSaltFrontier {
    /// Empty frontier (brand-new world: every chunk is eligible for salting).
    pub fn empty() -> Self {
        Self {
            margin: FRONTIER_MARGIN_CHUNKS as u32,
            regions: FxHashMap::default(),
        }
    }

    /// Build a frontier containing every chunk within Chebyshev distance `margin`
    /// (`|dx| <= margin && |dz| <= margin`) of any chunk in `saved_chunks`.
    pub fn from_saved_chunks(
        saved_chunks: impl IntoIterator<Item = ChunkPos>,
        margin: i32,
    ) -> Self {
        let margin = margin.clamp(0, 31);
        let mut raw: FxHashMap<(i32, i32), [u32; 32]> = FxHashMap::default();
        for chunk in saved_chunks {
            let rx = chunk.x.div_euclid(32);
            let rz = chunk.z.div_euclid(32);
            let lx = chunk.x.rem_euclid(32) as u32;
            let lz = chunk.z.rem_euclid(32) as usize;
            raw.entry((rx, rz)).or_insert([0u32; 32])[lz] |= 1u32 << lx;
        }
        if raw.is_empty() {
            return Self {
                margin: margin as u32,
                regions: FxHashMap::default(),
            };
        }

        // Pass 1: horizontal dilation by ±margin across 32-bit chunk rows.
        let m = margin as u32;
        let low_mask: u64 = if m == 0 { 0 } else { (1u64 << m) - 1 };
        let mut x_dilated: FxHashMap<(i32, i32), [u32; 32]> =
            FxHashMap::with_capacity_and_hasher(raw.len() * 2, Default::default());
        for (&(rx, rz), rows) in &raw {
            for (lz, &row) in rows.iter().enumerate() {
                if row == 0 {
                    continue;
                }
                let shifted = u64::from(row) << m;
                let mut d = shifted;
                for k in 1..=m {
                    d |= (shifted << k) | (shifted >> k);
                }
                let mid = ((d >> m) & 0xFFFF_FFFF) as u32;
                x_dilated.entry((rx, rz)).or_insert([0u32; 32])[lz] |= mid;
                if m > 0 {
                    let left = ((d & low_mask) << (32 - m)) as u32;
                    if left != 0 {
                        x_dilated
                            .entry((rx.wrapping_sub(1), rz))
                            .or_insert([0u32; 32])[lz] |= left;
                    }
                    let right = (d >> (m + 32)) as u32;
                    if right != 0 {
                        x_dilated
                            .entry((rx.wrapping_add(1), rz))
                            .or_insert([0u32; 32])[lz] |= right;
                    }
                }
            }
        }

        // Pass 2: vertical dilation by ±margin across rows (and ±1 neighbor region in Z).
        let mut xy_dilated: FxHashMap<(i32, i32), [u32; 32]> =
            FxHashMap::with_capacity_and_hasher(x_dilated.len() * 2, Default::default());
        for (&(rx, rz), rows) in &x_dilated {
            for (lz, &row) in rows.iter().enumerate() {
                if row == 0 {
                    continue;
                }
                for dz in -margin..=margin {
                    let z_off = lz as i32 + dz;
                    let nrz = rz.wrapping_add(z_off.div_euclid(32));
                    let nlz = z_off.rem_euclid(32) as usize;
                    xy_dilated.entry((rx, nrz)).or_insert([0u32; 32])[nlz] |= row;
                }
            }
        }

        let mut regions = FxHashMap::with_capacity_and_hasher(xy_dilated.len(), Default::default());
        for (key, rows) in xy_dilated {
            let mut words = [0u64; 16];
            for (lz, row) in rows.into_iter().enumerate() {
                words[lz / 2] |= u64::from(row) << ((lz & 1) * 32);
            }
            regions.insert(key, words);
        }
        Self {
            margin: margin as u32,
            regions,
        }
    }

    /// Whether `chunk` lies inside the frozen pre-salting frontier.
    #[inline]
    pub fn contains(&self, chunk: ChunkPos) -> bool {
        let rx = chunk.x >> 5;
        let rz = chunk.z >> 5;
        let Some(words) = self.regions.get(&(rx, rz)) else {
            return false;
        };
        let lx = (chunk.x & 31) as usize;
        let lz = (chunk.z & 31) as usize;
        let bit = lz * 32 + lx;
        (words[bit / 64] & (1u64 << (bit % 64))) != 0
    }

    pub fn region_count(&self) -> usize {
        self.regions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.regions.is_empty()
    }

    pub fn margin(&self) -> u32 {
        self.margin
    }

    /// Deterministic binary encoding: `HZSF` + version + margin + count + sorted region bitmaps.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut entries: Vec<((i32, i32), [u64; 16])> =
            self.regions.iter().map(|(&k, &v)| (k, v)).collect();
        entries.sort_unstable_by_key(|&(k, _)| k);
        let mut out = Vec::with_capacity(16 + entries.len() * RECORD_BYTES);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&self.margin.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        for ((rx, rz), words) in entries {
            out.extend_from_slice(&rx.to_le_bytes());
            out.extend_from_slice(&rz.to_le_bytes());
            for w in words {
                out.extend_from_slice(&w.to_le_bytes());
            }
        }
        out
    }

    pub fn from_bytes(data: &[u8]) -> Result<Self, String> {
        if data.len() < 16 || &data[0..4] != MAGIC {
            return Err("invalid structure salt frontier header".into());
        }
        let version = u32::from_le_bytes(data[4..8].try_into().unwrap());
        if version != VERSION {
            return Err(format!(
                "unsupported structure salt frontier version {version}"
            ));
        }
        let margin = u32::from_le_bytes(data[8..12].try_into().unwrap());
        let count = u32::from_le_bytes(data[12..16].try_into().unwrap()) as usize;
        let expected = 16usize
            .checked_add(
                count
                    .checked_mul(RECORD_BYTES)
                    .ok_or("frontier size overflow")?,
            )
            .ok_or("frontier size overflow")?;
        if data.len() != expected {
            return Err(format!(
                "truncated or oversized structure salt frontier: got {} bytes, expected {expected}",
                data.len()
            ));
        }
        let mut regions = FxHashMap::with_capacity_and_hasher(count, Default::default());
        let mut offset = 16;
        for _ in 0..count {
            let rx = i32::from_le_bytes(data[offset..offset + 4].try_into().unwrap());
            let rz = i32::from_le_bytes(data[offset + 4..offset + 8].try_into().unwrap());
            offset += 8;
            let mut words = [0u64; 16];
            for w in &mut words {
                *w = u64::from_le_bytes(data[offset..offset + 8].try_into().unwrap());
                offset += 8;
            }
            regions.insert((rx, rz), words);
        }
        Ok(Self { margin, regions })
    }
}

/// Immutable per-dimension structure seed salting configuration.
#[derive(Clone, Debug)]
pub struct StructureSalting {
    pub salt: i64,
    pub frontier: Arc<StructureSaltFrontier>,
}

impl StructureSalting {
    pub fn new(salt: i64, frontier: Arc<StructureSaltFrontier>) -> Self {
        Self { salt, frontier }
    }

    #[inline]
    pub fn is_salted_chunk(&self, chunk: ChunkPos) -> bool {
        self.salt != 0 && !self.frontier.contains(chunk)
    }

    #[inline]
    pub fn seed_for(&self, world_seed: i64, chunk: ChunkPos) -> i64 {
        if self.is_salted_chunk(chunk) {
            world_seed ^ self.salt
        } else {
            world_seed
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dilation_matches_exact_chebyshev_margin_across_region_borders() {
        let saved = [
            ChunkPos::new(0, 0),
            ChunkPos::new(-1, -1),
            ChunkPos::new(31, -32),
            ChunkPos::new(-33, 64),
        ];
        let margin = FRONTIER_MARGIN_CHUNKS;
        let frontier = StructureSaltFrontier::from_saved_chunks(saved, margin);

        for origin in saved {
            for dx in -(margin + 2)..=(margin + 2) {
                for dz in -(margin + 2)..=(margin + 2) {
                    let probe = ChunkPos::new(origin.x + dx, origin.z + dz);
                    let expected = saved.iter().any(|s| {
                        (probe.x - s.x).abs() <= margin && (probe.z - s.z).abs() <= margin
                    });
                    assert_eq!(
                        frontier.contains(probe),
                        expected,
                        "mismatch at probe {probe:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn frontier_binary_roundtrip_and_salting_predicate() {
        let frontier = StructureSaltFrontier::from_saved_chunks(
            [ChunkPos::new(-5, 31), ChunkPos::new(100, -100)],
            FRONTIER_MARGIN_CHUNKS,
        );
        let bytes = frontier.to_bytes();
        let decoded = StructureSaltFrontier::from_bytes(&bytes).expect("roundtrip");
        assert_eq!(decoded, frontier);
        assert!(StructureSaltFrontier::from_bytes(&bytes[..bytes.len() - 1]).is_err());
        assert!(StructureSaltFrontier::from_bytes(b"NOPE000000000000").is_err());

        let salting = StructureSalting::new(0x5A17_0000_1234_5678, Arc::new(decoded));
        // Within margin of (-5, 31): stays unsalted
        assert_eq!(salting.seed_for(42, ChunkPos::new(5, 41)), 42);
        // Outside margin: salted
        assert_eq!(
            salting.seed_for(42, ChunkPos::new(6, 41)),
            42 ^ 0x5A17_0000_1234_5678
        );
        // Salt 0 always stays vanilla
        let off = StructureSalting::new(0, Arc::new(StructureSaltFrontier::empty()));
        assert_eq!(off.seed_for(42, ChunkPos::new(999, 999)), 42);
    }
}
