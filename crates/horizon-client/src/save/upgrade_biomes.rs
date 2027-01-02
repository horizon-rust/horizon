//! A record rewound to noise biomes stays that way on disk until the next save.
//! Adjacent loads share most of their eight neighbours, and far reads revisit
//! the same columns. Reuse palettes only for identical saved bytes or sampled cells.
use super::*;
use crate::fast_hash::FxHashMap;
use std::collections::VecDeque;

type Key = (i32, i32);

#[derive(Default)]
pub(super) struct Cache {
    neighbours: Mutex<Columns<Neighbour>>,
    baked: Mutex<Columns<Baked>>,
}

impl Cache {
    pub(super) fn clear(&self) {
        *self.neighbours.lock().unwrap() = Columns::default();
        *self.baked.lock().unwrap() = Columns::default();
    }
}

// Two independent FIFO queues per dimension. Charge the palettes, cells and
// names by size, and also bound the number of entries for small columns.
const BYTE_BUDGET: usize = 16 << 20;
const MAX_COLUMN: usize = 64 << 10;
struct Columns<T> {
    entries: FxHashMap<Key, (Arc<T>, usize)>,
    order: VecDeque<Key>,
    bytes: usize,
}

impl<T> Default for Columns<T> {
    fn default() -> Self {
        Self {
            entries: Default::default(),
            order: Default::default(),
            bytes: 0,
        }
    }
}

impl<T> Columns<T> {
    fn get(&self, key: Key) -> Option<Arc<T>> {
        self.entries.get(&key).map(|(entry, _)| entry.clone())
    }

    fn keep(&mut self, key: Key, value: Arc<T>, bytes: usize) {
        if let Some((_, old)) = self.entries.insert(key, (value, bytes)) {
            self.bytes -= old;
        } else {
            self.order.push_back(key);
        }
        self.bytes += bytes;
        while self.order.len() > 1024 || self.bytes > BYTE_BUDGET {
            let oldest = self.order.pop_front().unwrap();
            self.bytes -= self.entries.remove(&oldest).unwrap().1;
        }
    }
}

struct Neighbour {
    source: Option<ChunkRecord>,
    names: Vec<(String, u16)>,
    sections: FxHashMap<i32, PalettedContainer>,
}

struct Baked {
    layout: ColumnLayout,
    cells: Vec<u16>,
    sections: Vec<PalettedContainer>,
}

/// Only the fields used by fix 5116 and sampled_biomes. Before 26.3 the
/// upgrade can need other fields (even a different chunk layout).
fn biome_record(bytes: &[u8]) -> std::result::Result<NamedTag, nbt::Error> {
    let limits = Limits::default();
    let full = || nbt::read_named(bytes, limits).map(|(root, _)| root);
    let Some(mut file) = nbt::Cursor::file(bytes, limits)? else {
        return full();
    };
    let mut root = Compound::new();
    while let Some((key, id)) = file.next_key()? {
        if key.is("sections") && id == 9 {
            let (kind, len) = file.list(1)?;
            if kind != 10 {
                return full();
            }
            let mut sections = Vec::with_capacity(len.min(64));
            for _ in 0..len {
                file.compound(2)?;
                let mut section = Compound::new();
                while let Some((key, id)) = file.next_key()? {
                    if let Some(name) = ["Y", "biomes", "noise_biomes"]
                        .into_iter()
                        .find(|name| key.is(name))
                    {
                        section.insert(name.into(), file.tag(id, 3)?);
                    } else if key.is_empty() {
                        // A mixed list can wrap a whole section under the empty key.
                        return full();
                    } else {
                        file.skip(id, 3)?;
                    }
                }
                sections.push(Tag::Compound(section));
            }
            root.insert("sections".into(), Tag::List(sections));
        } else if let Some(name) = [
            "DataVersion",
            "status",
            "Status",
            "retrogen",
            "below_zero_retrogen",
            "sections",
        ]
        .into_iter()
        .find(|name| key.is(name))
        {
            root.insert(name.into(), file.tag(id, 1)?);
        } else {
            file.skip(id, 1)?;
        }
    }
    let tag = Tag::Compound(root);
    if !matches!(tag.get("DataVersion"), Some(Tag::Int(5023..))) {
        return full();
    }
    Ok(NamedTag {
        name: Default::default(),
        tag,
    })
}

impl SaveDir {
    fn neighbour_biomes(
        &self,
        key: Key,
        biomes: &Biomes,
        headers: &far_regions::FarRegions,
    ) -> Option<Arc<Neighbour>> {
        let (x, z) = key;
        // A region or external .mcc can change without a local write. Compare
        // the actual record before reusing a palette that gameplay may save.
        let (root, source) = if self.backend.is_none()
            && !self.has_pending_region_write(key)
            && let Some(record) = self.stored_with_headers(x, z, headers)
        {
            let record = record?;
            let kept = self.upgrade_biomes.neighbours.lock().unwrap().get(key);
            if let Some(kept) = kept
                && let Some(old) = &kept.source
                && old.compression == record.compression
                && old.compressed == record.compressed
                // A different pack or placeholder table can assign other ids.
                && kept.names.iter().all(|(name, id)| biomes.saved_id(name) == *id)
            {
                return Some(kept);
            }
            let mut root = record.decoded(Limits::default(), biome_record).ok()?;
            self.upgrade_record(Folder::Region, &mut root).ok()?;
            let source = (record.compressed.capacity() <= MAX_COLUMN).then_some(record);
            (root, source)
        } else {
            // Queued snapshots (including deletes), active writers and backends.
            (self.far_record(x, z)?, None)
        };
        let Tag::List(sections) = root.tag.get("sections")? else {
            return None;
        };
        let mut names: Vec<(String, u16)> = Vec::new();
        let mut bytes = 0;
        let palettes = sampled_biomes(&root.tag, sections, |name| {
            let id = biomes.saved_id(name);
            if bytes < MAX_COLUMN && names.len() < 64 && !names.iter().any(|(n, _)| n == name) {
                bytes += name.len() + size_of::<(String, u16)>();
                names.push((name.to_owned(), id));
            }
            id
        });
        let sections: FxHashMap<_, _> = palettes.into_iter().collect();
        let column = Arc::new(Neighbour {
            source,
            names,
            sections,
        });
        if let Some(source) = &column.source
            && column.names.len() < 64
        {
            bytes += source.compressed.capacity();
            bytes += (column.names.capacity() - column.names.len()) * size_of::<(String, u16)>();
            bytes += column.sections.capacity() * size_of::<(i32, PalettedContainer)>();
            bytes += column
                .sections
                .values()
                .map(PalettedContainer::heap_bytes)
                .sum::<usize>();
            if bytes > MAX_COLUMN {
                return Some(column);
            }
            self.upgrade_biomes
                .neighbours
                .lock()
                .unwrap()
                .keep(key, column.clone(), bytes);
        }
        Some(column)
    }

    /// Complete datafix 5116 without regenerating player-edited terrain. Read only
    /// the neighbours' palettes, never recursively load or generate a chunk.
    pub(super) fn bake_upgraded_biomes(&self, tag: &Tag, chunk: &mut Chunk, biomes: &Biomes) {
        if only_biomes_to_bake(tag) {
            self.bake_noise_biomes(chunk, biomes, true);
        }
    }

    /// Datafix 5116 rewrites every section. Otherwise a full chunk only needs
    /// its leftover quart sections expanded, keeping per-block edits intact.
    pub(super) fn bake_noise_biomes(&self, chunk: &mut Chunk, biomes: &Biomes, rewrite_all: bool) {
        // Unsaved Nether and End padding has default quart palettes. It must
        // never trigger neighbour reads for an otherwise finished column.
        if !rewrite_all
            && (self.shape.min_y..self.shape.max_y())
                .step_by(16)
                .all(|y| chunk.block_biomes_at_y(y))
        {
            return;
        }
        let seed = self
            .datafix_context
            .get_or_init(|| DatafixContext::of(&self.root))
            .as_ref()
            .map_or_else(|| horizon_core::biome::obfuscate_seed(0), |c| c.biome_seed);
        let pos = ChunkPos::new(chunk.x, chunk.z);
        let layout = chunk.layout();
        // The level's lowest and highest block; the column may have more.
        let (floor, top) = (self.shape.min_y, self.shape.min_y + self.shape.height - 1);
        // Share offsets only within this bake. A replaced file can move the
        // same chunk to a new slot on disk before the next load.
        let headers = far_regions::FarRegions::default();
        let mut neighbours = FxHashMap::default();
        for dx in -1..=1 {
            for dz in -1..=1 {
                if dx == 0 && dz == 0 {
                    continue;
                }
                let (Some(nx), Some(nz)) = (pos.x.checked_add(dx), pos.z.checked_add(dz)) else {
                    continue;
                };
                if let Some(column) = self.neighbour_biomes((nx, nz), biomes, &headers) {
                    neighbours.insert((nx, nz), column);
                }
            }
        }
        let sample = |column: Option<&Neighbour>, x: i32, y: i32, z: i32| {
            // `ChunkAccess.getBiome`: a cell above the level reads its highest block.
            let y = (y * 4).clamp(floor, top);
            if let Some(palette) = column.and_then(|c| c.sections.get(&(y >> 4))) {
                let found = biome_at(palette, [x.wrapping_mul(4), y, z.wrapping_mul(4)]);
                // A chunk that a Horizon build of December 2026 upgraded can have the table's
                // first biome in its outermost cells, where the column goes on past the level.
                // It never got to the last height here, so a biome 0 there is the chunk's own.
                let further_in = if y < floor + 4 && layout.min_y() < floor {
                    [floor + 2; 2]
                } else if y > top - 4 && layout.max_y() > top + 1 {
                    [top - 3, top - 6]
                } else {
                    return found;
                };
                if found != 0 || palette.strategy().entries() == 64 {
                    return found;
                }
                let ids = further_in
                    .map(|y| biome_at(palette, [x.wrapping_mul(4), y, z.wrapping_mul(4)]));
                return ids.into_iter().find(|&id| id != 0).unwrap_or(0);
            }
            // At the edge of saved terrain extend the last available cell.
            let x = x.wrapping_sub(pos.x.wrapping_mul(4)).clamp(0, 3);
            let z = z.wrapping_sub(pos.z.wrapping_mul(4)).clamp(0, 3);
            u32::from(chunk.biome(x * 4, y, z * 4))
        };
        // Compare every cell that can win, including the margin. A queued
        // change, a missing neighbour, or a new biome table needs no separate
        // invalidation rule for the baked result. The seed belongs to SaveDir.
        let key = (pos.x, pos.z);
        let x0 = pos.x.wrapping_mul(4).wrapping_sub(1);
        let z0 = pos.z.wrapping_mul(4).wrapping_sub(1);
        let y0 = (layout.min_y() >> 2) - 1;
        let height = (layout.height() / 4 + 2) as usize;
        let mut cells = Vec::with_capacity(36 * height);
        for dx in 0..6 {
            for dz in 0..6 {
                let (x, z) = (x0.wrapping_add(dx), z0.wrapping_add(dz));
                let column = neighbours.get(&(x >> 2, z >> 2)).map(Arc::as_ref);
                cells.extend((0..height).map(|dy| sample(column, x, y0 + dy as i32, z) as u16));
            }
        }
        // The cache key covers sampled cells only. A mixed column can also
        // contain unsampled per-block edits, so never cache it as a full bake.
        if rewrite_all {
            let kept = self.upgrade_biomes.baked.lock().unwrap().get(key);
            if let Some(kept) = kept
                && kept.layout == layout
                && kept.cells == cells
            {
                for (section, palette) in chunk.sections.iter_mut().zip(&kept.sections) {
                    Arc::make_mut(section).biomes = palette.clone();
                }
                return;
            }
        }
        let Ok(baked) = horizon_world::worldgen::biome_chunk::bake_block_biomes(
            pos,
            layout.min_y(),
            layout.height(),
            seed,
            |[x, y, z]| {
                let column = x.wrapping_sub(x0) * 6 + z.wrapping_sub(z0);
                u32::from(cells[column as usize * height + (y - y0) as usize])
            },
        ) else {
            return;
        };
        for (index, section) in chunk.sections.iter_mut().enumerate() {
            if !rewrite_all
                && section.biomes.strategy().kind == horizon_core::paletted::Kind::BlockBiomes
            {
                continue;
            }
            if let Some(id) = baked.uniform_section(index) {
                Arc::make_mut(section).biomes = PalettedContainer::new(BLOCK_BIOME_STRATEGY, *id);
            } else if let Some((palette, indices)) = baked.packed_section(index) {
                Arc::make_mut(section).biomes =
                    PalettedContainer::from_packed_indices(BLOCK_BIOME_STRATEGY, indices, palette);
            } else if let Some(baked_section) = baked.section(index) {
                let values: Vec<_> = baked_section.copied().collect();
                Arc::make_mut(section).biomes =
                    PalettedContainer::from_values(BLOCK_BIOME_STRATEGY, &values);
            }
        }
        if !rewrite_all {
            return;
        }
        let bytes = cells.capacity() * 2
            + chunk
                .sections
                .iter()
                .map(|s| size_of::<PalettedContainer>() + s.biomes.heap_bytes())
                .sum::<usize>();
        if bytes <= MAX_COLUMN {
            let sections = chunk.sections.iter().map(|s| s.biomes.clone()).collect();
            let entry = Arc::new(Baked {
                layout,
                cells,
                sections,
            });
            self.upgrade_biomes
                .baked
                .lock()
                .unwrap()
                .keep(key, entry, bytes);
        }
    }
}
