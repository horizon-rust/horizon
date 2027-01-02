//! The light of new columns on the GPU, many a batch (`gpu_batches`; docs/gpu-chunk-loading.md). A column's
//! light is the one assignment `light_chunk` finds, whatever the order. The CPU lights what the shaders
//! don't know: a mod's or pack's state that dampens light partly or shines by its place, and columns of
//! more than 24 sections.
use super::{
    Done as Finished, Job, Queued, Shared,
    gpu_batches::{Batches, Done, FRAMES, Made, Retry, Work},
};
use crate::{
    chunk::{Chunk, FullLight, Light, NibbleRows},
    light::{LightScratch, LightTables, light_chunk_with_scratch},
    mesher::{Region, borrow},
};
use horizon_core::fast_hash::FxHashMap;
use horizon_gpu_compute::{Error, Frame, Groups, Kit, Memory, Program, Step, spirv::Module};
use std::{
    path::PathBuf,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU32, Ordering::Relaxed},
    },
};

/// Raise it when the CPU lights a chunk differently than before: shaders proven against that have to prove
/// themselves again.
const CPU_LIGHT: u32 = 1;
/// The most sections a column; the Nether's and the End's have 16.
const SECTIONS: usize = 24;
const NONE: u32 = u32::MAX;
/// Columns to keep in flight while the GPU lights.
pub(super) const ROOM: usize = 1024;
/// What a batch has room for: columns with those around them, sections with bits of their own, sections of
/// light, words of packed light and of blocks.
const COLUMNS: usize = 256;
const SLOTS: usize = 3072;
const ACTIVE: u32 = 3584;
const PACKED: u32 = 2048 * 512;
const DATA: u64 = 256 * 24 * 1400;
// `shaders/gpu_light/common.glsl`'s flags.
const GLOBAL: u32 = 64;
const PASS: u32 = 256;
const CLEAR: u32 = 512;
const EMITS: u32 = 1024;
const EDGES: u32 = 2048;
/// This file's: a state of its palette has a shape.
const SHAPED: u32 = 1 << 16;
/// `LightTables`' mark of a state whose light depends on its place.
const DYNAMIC: u32 = 1 << 20;

/// The shaders over the tables, or why they can't light with those.
fn program(tables: &LightTables) -> Result<Program, Error> {
    let (info, masks, types) = tables.gpu_tables();
    if !(info.iter()).all(|i| matches!(i & 15, 0 | 1 | 15) && i & DYNAMIC == 0) {
        return Err("a state dampens light by 2 to 14, or its light depends on its place".into());
    }
    let mut shaders = Vec::new();
    for (name, spirv) in super::gpu_batches::shaders!(
        "gpu_light",
        "unpack",
        "sky",
        "active",
        "args",
        "spread",
        "pack"
    ) {
        shaders.push((name, Module::new(spirv)?.finish()));
    }
    // A bit set of a section's cells, in bytes.
    const SET: u64 = 512;
    let (sections, slots) = ((COLUMNS * SECTIONS) as u64, SLOTS as u64);
    let run = |shader, round: u32, first: u32, groups| Step::Run {
        shader,
        push: vec![round, ACTIVE, PACKED, first],
        groups,
    };
    let from = |word| Groups::Indirect("args", word);
    let mut steps = vec![Step::Fill("lit", 0)];
    steps.extend((0..3).map(|i| run("unpack", 0, 4096 * i, from(9 + 3 * i))));
    steps.extend([
        run("sky", 0, 0, from(18)),
        run("active", 0, 0, from(21)),
        run("args", 0, 0, Groups::Direct([1; 3])),
    ]);
    steps.extend((0..15).map(|round| run("spread", round, 0, from(0))));
    let counted = |from, to, word, unit| Step::CopyCounted {
        from,
        to,
        counts: "host_args",
        word,
        unit,
    };
    steps.extend([
        run("pack", 0, 0, from(3)),
        Step::Copy("args", "host_args"),
        counted("head", "host_head", 24, 8 * SECTIONS as u64),
        counted("packed", "host_packed", 6, 4),
    ]);
    Ok(Program {
        shaders,
        buffers: vec![
            ("info", Memory::Table(bytemuck::cast_slice(info).to_vec())),
            ("masks", {
                Memory::Table([&(types as u32).to_le_bytes()[..], masks].concat())
            }),
            ("sections", Memory::Input(sections * 16)),
            ("data", Memory::Input(DATA)),
            ("args", Memory::Input(108)),
            ("slots", Memory::Input(slots * 4)),
            ("near", Memory::Input(COLUMNS as u64 * 40)),
            ("bits", Memory::Gpu(slots * 9 * SET)),
            ("source", Memory::Gpu(sections * SET)),
            ("lit", Memory::Gpu(sections * 4)),
            ("place", Memory::Gpu(sections * 8)),
            ("active", Memory::Gpu(sections * 8)),
            ("levels", Memory::Gpu(u64::from(ACTIVE) * 15 * SET)),
            ("mixed", Memory::Gpu(sections * 8)),
            ("head", Memory::Gpu(sections * 8)),
            ("packed", Memory::Gpu(u64::from(PACKED) * 4)),
            ("host_args", Memory::Output(108)),
            ("host_head", Memory::Output(sections * 8)),
            ("host_packed", Memory::Output(u64::from(PACKED) * 4)),
        ],
        bind: vec![
            "sections", "data", "info", "masks", "bits", "source", "lit", "place", "active",
            "levels", "mixed", "head", "packed", "args", "slots", "near",
        ],
        steps,
        seeded: Vec::new(),
        data: CPU_LIGHT.to_le_bytes().to_vec(),
        frames: FRAMES,
    })
}

/// A section's flags, where its words start, and where its palette does or its one state's light.
type Staged = [[u32; 3]; SECTIONS];
struct Column {
    chunk: Arc<Chunk>,
    index: u32,
    staged: Arc<OnceLock<Box<Staged>>>,
}
#[derive(Default)]
pub(super) struct Filling {
    columns: FxHashMap<(i32, i32), Column>,
    wanted: Vec<(i32, i32)>,
    /// Words of `data` handed out.
    words: Arc<AtomicU32>,
    /// Sections a column, and whether the sky lights them: the same for all of a batch.
    level: (usize, bool),
}
/// What a finished batch's results are read with.
pub(super) struct Lights {
    /// Each job's column in the batch.
    columns: Vec<u32>,
    /// Sections a column.
    high: usize,
    /// Words copied of `host_head` and `host_packed`: what is past them is an earlier batch's.
    copied: [usize; 2],
}
pub(super) struct Lighting {
    tables: Arc<LightTables>,
}
impl Work for Lighting {
    type Filling = Filling;
    type Results = Lights;
    const NAME: &'static str = "light";
    const PROOF: u64 = 512;
    fn run(&self, kit: &mut Kit, batch: &Filling, memory: &Frame) -> Result<Option<Lights>, Error> {
        let n = batch.columns.len();
        let (high, sky) = batch.level;
        let words = batch.words.load(Relaxed) as usize;
        if words > memory.words("data").len() {
            return Ok(None);
        }
        let mut staged: Vec<Option<&Staged>> = vec![None; n];
        let near = memory.words("near");
        for (&(x, z), column) in &batch.columns {
            staged[column.index as usize] = column.staged.get().map(|s| &**s);
            let at = &near[column.index as usize * 10..][..10];
            for (i, to) in at[..9].iter().enumerate() {
                let beside = (x + i as i32 % 3 - 1, z + i as i32 / 3 - 1);
                let index = batch.columns.get(&beside).map_or(NONE, |c| c.index);
                to.store(index, Relaxed);
            }
            at[9].store(0, Relaxed);
        }
        for at in &batch.wanted {
            near[batch.columns[at].index as usize * 10 + 9].store(1, Relaxed);
        }
        let staged: Vec<&Staged> =
            (staged.into_iter().collect::<Option<_>>()).ok_or("a column without its blocks")?;
        let (sections, slots) = (memory.words("sections"), memory.words("slots"));
        let mut slot = 0;
        for (c, column) in staged.iter().enumerate() {
            let beside = |i: usize| match near[c * 10 + i].load(Relaxed) {
                NONE => None,
                at => Some(staged[at as usize]),
            };
            let (east, south) = (beside(5), beside(7));
            for (sy, &[flags, at, palette]) in column.iter().take(high).enumerate() {
                // A face between two sections is kept by the lower one along its axis.
                let shaped = flags
                    | column.get(sy + 1).map_or(0, |s| s[0])
                    | east.map_or(0, |s| s[sy][0])
                    | south.map_or(0, |s| s[sy][0]);
                let edges = if shaped & SHAPED != 0 { EDGES } else { 0 };
                let flags = (flags & !SHAPED) | edges;
                let id = c * high + sy;
                let mut own = NONE;
                if flags & (63 | EDGES | EMITS) != 0 {
                    if slot == SLOTS {
                        return Ok(None);
                    }
                    own = slot as u32;
                    slots[slot].store(id as u32, Relaxed);
                    slot += 1;
                }
                for (to, value) in sections[id * 4..].iter().zip([flags, at, palette, own]) {
                    to.store(value, Relaxed);
                }
            }
        }
        let part = |i: u32| (slot as u32).saturating_sub(4096 * i).min(4096);
        let count = n as u32;
        let args = [
            [0, 1, 1],
            [0, 1, 1],
            [0, 0, 0],
            [part(0), 1, 1],
            [part(1), 1, 1],
            [part(2), 1, 1],
            [count.div_ceil(8), 1, 1],
            [(count * high as u32).div_ceil(64), 1, 1],
        ];
        let to = memory.words("args");
        let rest = [count, high as u32, u32::from(sky)];
        for (to, value) in to.iter().zip(args.into_iter().flatten().chain(rest)) {
            to.store(value, Relaxed);
        }
        let used = [
            ("sections", (n * high * 16) as u64),
            ("data", words as u64 * 4),
            ("args", to.len() as u64 * 4),
            ("slots", slot as u64 * 4),
            ("near", n as u64 * 40),
        ];
        // The bytes of `head` and of `packed`, in the steps' order.
        let &[head, packed] = kit.run(memory, &used)?.as_slice() else {
            return Err("not the light's two copies".into());
        };
        let overflow = memory.words("host_args")[7].load(Relaxed);
        if overflow != 0 {
            log::debug!("Horizon: a batch of {n} columns overflowed the GPU light's lists");
        }
        let columns = batch.wanted.iter().map(|at| batch.columns[at].index);
        Ok((overflow == 0).then(|| Lights {
            columns: columns.collect(),
            high,
            copied: [head, packed].map(|bytes| bytes as usize / 4),
        }))
    }
}

/// Whether two versions of a column hold the same blocks: its light changes while its neighbours wait.
fn same_blocks(a: &Arc<Chunk>, b: &Arc<Chunk>) -> bool {
    Arc::ptr_eq(a, b)
        || (a.sections.iter().zip(&b.sections))
            .all(|(a, b)| Arc::ptr_eq(a, b) || a.blocks == b.blocks)
}

/// A column's blocks as they are stored, into `data` from where `next` says.
fn stage(tables: &LightTables, chunk: &Chunk, data: &[AtomicU32], next: &AtomicU32) -> Staged {
    let (info, ..) = tables.gpu_tables();
    std::array::from_fn(|sy| {
        let Some(section) = chunk.sections.get(sy) else {
            return [0; 3];
        };
        let blocks = &section.blocks;
        let bits = u32::from(blocks.bits());
        let of = |v: u32| {
            (if v & 15 < 15 { PASS } else { 0 })
                | (if v & 15 == 0 { CLEAR } else { 0 })
                | (if v >> 16 & 15 != 0 { EMITS } else { 0 })
                | (if v & 0xfff0 != 0 { SHAPED } else { 0 })
        };
        if bits == 0 {
            let v = info[blocks.get(0) as usize];
            return [of(v), 0, v];
        }
        let stored = blocks.words_cow();
        let stored: &[u32] = bytemuck::cast_slice(&stored);
        // A global palette has none: the words are the states.
        let palette = blocks.palette().unwrap_or_default();
        let flags = match blocks.palette() {
            Some(list) => list.iter().fold(bits, |f, &s| f | of(info[s as usize])),
            None => bits | GLOBAL | PASS | CLEAR | EMITS | SHAPED,
        };
        let size = stored.len() + palette.len().next_multiple_of(2);
        let at = next.fetch_add(size as u32, Relaxed);
        // Past the end the batch fails (`run`).
        if let Some(to) = data.get(at as usize..at as usize + size) {
            let (words, rest) = to.split_at(stored.len());
            horizon_gpu_compute::store(words, stored);
            horizon_gpu_compute::store(&rest[..palette.len()], palette);
        }
        [flags, at, at + stored.len() as u32]
    })
}
fn light(made: &Made<Lighting>) -> Option<Vec<Light>> {
    let (memory, lights) = (made.frame(), made.more());
    read(
        memory.words("host_head"),
        memory.words("host_packed"),
        lights.copied,
        *lights.columns.get(made.index)? as usize,
        lights.high,
    )
}
/// The light of a column of the batch, or None if what the GPU says of it isn't in the words it copied.
fn read(
    head: &[AtomicU32],
    packed: &[AtomicU32],
    copied: [usize; 2],
    column: usize,
    high: usize,
) -> Option<Vec<Light>> {
    let (head, packed) = (head.get(..copied[0])?, packed.get(..copied[1])?);
    let first = column.checked_mul(high.checked_mul(2)?)?;
    let head = head.get(first..first.checked_add(high * 2)?)?;
    // A value for all of a section, or the place of its 512 words.
    let part = |v: &AtomicU32| {
        let v = v.load(Relaxed);
        if v >> 31 == 0 {
            return (v < 16).then_some(Err(v as u8));
        }
        let at = (v & !(1 << 31)) as usize;
        let from = packed.get(at..at.checked_add(512)?)?;
        let mut layer = [0u32; 512];
        for (to, from) in layer.iter_mut().zip(from) {
            *to = from.load(Relaxed);
        }
        Some(Ok(NibbleRows::from_layer(bytemuck::cast_ref(&layer))))
    };
    (head.as_chunks::<2>().0.iter())
        .map(|[sky, block]| {
            Some(match (part(sky)?, part(block)?) {
                (Err(sky), Err(block)) => Light::Uniform(sky << 4 | block),
                (Ok(sky), Err(block)) => Light::Sky(sky, block),
                (Err(sky), Ok(block)) => Light::Block(block, sky),
                (Ok(sky), Ok(block)) => Light::Full(Box::new(FullLight { sky, block })),
            })
        })
        .collect()
}

pub struct GpuLight(Batches<Lighting>);
impl GpuLight {
    pub(super) fn open(
        tables: &Arc<LightTables>,
        folder: PathBuf,
        compare: bool,
    ) -> Result<Self, Error> {
        let work = Lighting {
            tables: tables.clone(),
        };
        Ok(Self(Batches::open(
            work,
            program(tables)?,
            folder,
            compare,
        )?))
    }
    pub fn is_open(&self) -> bool {
        self.0.is_open()
    }
    fn add(
        &self,
        (x, z): (i32, i32),
        region: &Region,
        sky: bool,
        done: impl FnOnce() -> Done<Lighting>,
        retry: impl FnOnce() -> Retry,
    ) -> bool {
        let Some(centre) = &region[1][1] else {
            return false;
        };
        let (high, min_y) = (centre.sections.len(), centre.min_y());
        let known = |c: &Option<Arc<Chunk>>| {
            c.as_ref()
                .is_some_and(|c| c.sections.len() == high && c.min_y() == min_y)
        };
        if high > SECTIONS || !region.iter().flatten().all(known) {
            self.0.turned_away();
            return false;
        }
        let around = || {
            (0..9).map(|i| {
                let chunk = region[i / 3][i % 3].as_ref().expect("checked");
                ((x + i as i32 % 3 - 1, z + i as i32 / 3 - 1), chunk)
            })
        };
        let tables = &self.0.work().tables;
        let place = |batch: &mut Filling, memory: &Arc<Frame>| {
            let other = |(at, chunk): ((i32, i32), &Arc<Chunk>)| {
                (batch.columns.get(&at)).is_some_and(|c| !same_blocks(&c.chunk, chunk))
            };
            if batch.columns.len() + 9 > COLUMNS
                || (!batch.columns.is_empty() && batch.level != (high, sky))
                || around().any(other)
            {
                return None;
            }
            batch.level = (high, sky);
            let mut new = Vec::new();
            for (at, chunk) in around() {
                let index = batch.columns.len() as u32;
                batch.columns.entry(at).or_insert_with(|| {
                    let staged = Arc::<OnceLock<_>>::default();
                    new.push((chunk, staged.clone()));
                    Column {
                        chunk: chunk.clone(),
                        index,
                        staged,
                    }
                });
            }
            batch.wanted.push((x, z));
            let (memory, words) = (memory.clone(), batch.words.clone());
            Some(move || {
                for (chunk, staged) in new {
                    let _ =
                        staged.set(Box::new(stage(tables, chunk, memory.words("data"), &words)));
                }
            })
        };
        self.0.add(place, done, retry)
    }
}

/// Leaves a light job to the GPU, if it can do it: a job in the place of this one (`again`) then has the
/// column's light, or lights it on a worker after all.
pub(super) fn light_later(
    shared: &Arc<Shared>,
    tables: &Arc<LightTables>,
    (x, z): (i32, i32),
    region: &Region,
    seq: u64,
    sky: bool,
    again: &(impl Fn(Job) -> Queued + Copy + Send + 'static),
) -> bool {
    let Some(gpu) = shared.gpu_light.get() else {
        return false;
    };
    if !gpu.is_open() || !Arc::ptr_eq(tables, &gpu.0.work().tables) {
        return false;
    }
    let done = || -> Done<Lighting> {
        let (again, back) = (*again, Arc::downgrade(shared));
        let (region, tables) = (region.clone(), tables.clone());
        Box::new(move |made| {
            let Some(shared) = back.upgrade() else { return };
            let job = Job::Lit(Box::new(move || {
                let cpu = || {
                    light_chunk_with_scratch(
                        &borrow(&region),
                        &tables,
                        sky,
                        &mut LightScratch::new(),
                        horizon_simd::Isa::detect(),
                    )
                };
                let lit = match made {
                    None => cpu(),
                    Some(made) => match light(&made) {
                        // As wrong as a light that isn't the CPU's.
                        None => {
                            made.compared(Some(format!("column {x} {z} is not in its batch")));
                            cpu()
                        }
                        Some(light) if made.comparing(x, z) => {
                            let right = cpu();
                            let blocks = |l: &Light| l.to_array();
                            let same = light.iter().map(blocks).eq(right.iter().map(blocks));
                            made.compared((!same).then(|| format!("column {x} {z} is wrong")));
                            right
                        }
                        Some(light) => light,
                    },
                };
                Finished::Lit(x, z, lit, seq)
            }));
            // Its batch's memory is free for the next one when all of them are done. Whoever hands out a
            // batch's results wakes a worker once for all of them.
            shared
                .queue
                .lock()
                .unwrap()
                .pending
                .push(again(job).first());
        })
    };
    // Every frame in use: the job goes back in the queue once one is free.
    let retry = || -> Retry {
        let (again, back) = (*again, Arc::downgrade(shared));
        let region = region.clone();
        Box::new(move || {
            let Some(shared) = back.upgrade() else { return };
            let job = Job::Light(x, z, Box::new(region), seq, sky);
            shared
                .queue
                .lock()
                .unwrap()
                .pending
                .push(again(job).first());
            horizon_threads::jobs::pool().notify();
        })
    };
    gpu.add((x, z), region, sky, done, retry)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(values: impl IntoIterator<Item = u32>) -> Vec<AtomicU32> {
        values.into_iter().map(AtomicU32::new).collect()
    }

    #[test]
    fn a_header_that_points_outside_what_was_copied_gives_no_light() {
        // Room for two parts, of which one was copied: the other is an earlier batch's.
        let packed = words((0..1024).map(|_| 0x1111_1111));
        let at = |sky: u32, copied| read(&words([sky, 3]), &packed, copied, 0, 1);
        let lit = at(1 << 31, [2, 512]).expect("a sound header");
        assert_eq!(lit.len(), 1);
        assert_eq!(*lit[0].to_array(), [0x13; 4096]);
        // A layer cut short, a place past what was copied, one past the buffer, and no such value.
        for sky in [1 << 31 | 1, 1 << 31 | 512, u32::MAX, 16] {
            assert!(at(sky, [2, 512]).is_none(), "{sky:#x}");
        }
        // Less of the header was copied than the column has.
        assert!(at(1 << 31, [1, 512]).is_none());
        assert!(read(&words([0; 2]), &packed, [2, 0], 1, 1).is_none());
    }
}
