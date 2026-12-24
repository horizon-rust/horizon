//! Section meshing on the GPU, many sections a batch (`gpu_batches`; docs/gpu-chunk-loading.md). The quads
//! are the CPU's; within a side of a section they keep the mesher's order, not `sides`'. The CPU meshes what
//! the shaders don't know: other settings than the defaults, far terrain, packs and mods that change how
//! blocks look, and chunks of another height.
use super::{
    Done as Finished, Job, MeshSettings, Queued, Shared, WorkerContext,
    gpu_batches::{Batches, Counts, Done, FRAMES, Made, Work},
};
use crate::{
    chunk::{MIN_Y, Section},
    graphics::LeafCullingMode,
    mesher::{self, ModelData, Region, SectionMesh, gpu_tables},
};
use horizon_core::fast_hash::FxHashMap;
use horizon_gpu_compute::{Error, Frame, Groups, Kit, Memory, Program, Step};
use horizon_optifine::better_grass::Mode as BetterGrass;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

const SECTIONS: i32 = 24;
/// Words of a section's job (`shaders/gpu_mesh/common.glsl`).
const JOB: usize = 64;
/// Sections to keep in flight while the GPU meshes.
pub(super) const ROOM: usize = 4096;
/// With fewer sections than this in a second the CPU has them sooner: blocks that change, a step over a
/// border.
const FEW: usize = 256;
/// Columns a side of the grid a batch's sections are in: `consts.glsl` has it too.
const GRID: i32 = 128;
/// Sections a batch: to mesh, and to read (equal ones once), and how many of those may have several biomes.
const JOBS: usize = 512;
const SLOTS: usize = 2048;
const MIXED: usize = 512;
/// The lists whose length the shaders find out, in their order in the push constants, with their room and
/// the bytes of an entry. A batch that needs more is meshed by the CPU.
const LISTS: [(&str, u32, u64); 10] = [
    ("jobs", JOBS as u32, 256),
    ("slices", 12 << 10, 4),
    ("cubes", 3 << 17, 12),
    ("others", 3 << 16, 12),
    ("clears", 3 << 15, 12),
    ("tintwork", 4 << 10, 4),
    ("tints", 4 << 18, 4),
    ("specials", 1 << 15, 12),
    ("centres", 3 << 15, 12),
    ("arena", 3 << 18, 24),
];
/// Of blend radius 2, the default.
const BLEND: i32 = 2;

/// Whether so many sections are being meshed that they are worth batches.
#[derive(Default)]
pub(super) struct Wave {
    since: Option<Instant>,
    /// Sections since then, and in the half second before.
    now: usize,
    before: usize,
}
impl Wave {
    /// Counts `sections` more, submitted at `now`.
    pub fn goes_on(&mut self, now: Instant, sections: usize) -> bool {
        const HALF: Duration = Duration::from_millis(500);
        let passed = (self.since).map_or(Duration::MAX, |since| now.duration_since(since));
        if passed >= HALF {
            self.before = if passed < 2 * HALF { self.now } else { 0 };
            (self.since, self.now) = (Some(now), 0);
        }
        self.now += sections;
        self.now + self.before >= FEW
    }
}

/// The shaders over the game's tables.
fn program(tables: &mut gpu_tables::Export) -> Result<Program, Error> {
    let mut shaders = Vec::new();
    for (name, spirv) in super::gpu_batches::shaders!(
        "gpu_mesh", "scan", "start", "args", "jobs", "cells", "tint", "shade", "layout", "cubes",
        "others", "clears"
    ) {
        shaders.push((name, tables.finish(spirv)?));
    }
    let room = |name| (LISTS.iter().find(|l| l.0 == name)).map_or(0, |l| u64::from(l.1) * l.2);
    let run = |shader, indirect: u32, phase: u32| Step::Run {
        shader,
        push: LISTS.iter().map(|l| l.1).chain([phase]).collect(),
        groups: Groups::Indirect("counts", 16 + 3 * indirect),
    };
    let counted = |from, to, word, unit| Step::CopyCounted {
        from,
        to,
        counts: "host_counts",
        word,
        unit,
    };
    let (jobs, slots) = (JOBS as u64, SLOTS as u64);
    let tables = std::mem::take(&mut tables.buffers).into_iter();
    let mut buffers: Vec<_> = tables
        .map(|(name, words)| (name, Memory::Table(bytemuck::cast_slice(&words).to_vec())))
        .collect();
    buffers.extend(LISTS.iter().map(|l| (l.0, Memory::Gpu(room(l.0)))));
    buffers.extend([
        ("counts", Memory::Input(256)),
        (
            "slots",
            Memory::Input(8 + (GRID * GRID * SECTIONS) as u64 * 4),
        ),
        ("keys", Memory::Input(jobs * 4)),
        ("blocks", Memory::Input(slots * 8192)),
        ("light", Memory::Input(slots * 4096)),
        ("biomes", Memory::Input(slots * 4 + MIXED as u64 * 8192)),
        ("rows", Memory::Gpu(slots * 2048)),
        ("active", Memory::Gpu(jobs * 1024)),
        ("sliced", Memory::Gpu(room("slices") / 4 * 128)),
        ("layers", Memory::Gpu(jobs * 128)),
        ("shaded", Memory::Gpu(room("others") / 12 * 52)),
        ("host_counts", Memory::Output(256)),
        ("host_jobs", Memory::Output(room("jobs"))),
        ("host_specials", Memory::Output(room("specials"))),
        ("host_arena", Memory::Output(room("arena"))),
    ]);
    Ok(Program {
        shaders,
        buffers,
        bind: vec![
            "blocks", "light", "biomes", "hot", "cold", "choices", "models", "faces", "joins",
            "colors", "math", "rows", "counts", "jobs", "active", "slices", "sliced", "cubes",
            "others", "clears", "tintwork", "tints", "specials", "centres", "arena", "shaded",
            "layers", "slots", "keys",
        ],
        // `run` fills the arguments 0 (a group a job), 6 (a group a slot) and 7 (one group).
        steps: vec![
            run("scan", 6, 0),
            run("start", 0, 0),
            run("args", 7, 0),
            run("jobs", 0, 0),
            run("args", 7, 1),
            run("cells", 1, 0),
            run("args", 7, 2),
            run("tint", 2, 0),
            run("shade", 4, 0),
            run("layout", 0, 0),
            run("cubes", 3, 0),
            run("others", 4, 0),
            run("clears", 5, 0),
            Step::Copy("counts", "host_counts"),
            counted("jobs", "host_jobs", 0, 256),
            counted("specials", "host_specials", 1, 12),
            counted("arena", "host_arena", 8, 24),
        ],
        frames: FRAMES,
    })
}

/// A batch: which section of the world is where, and which of them are the same.
#[derive(Default)]
pub(super) struct Filling {
    /// The grid's first chunk.
    corner: (i32, i32),
    /// The section at each place of the grid that has a slot. The jobs' regions keep them alive.
    placed: FxHashMap<u32, usize>,
    slots: FxHashMap<usize, u32>,
    mixed: usize,
    keys: Vec<u32>,
}
pub(super) struct Meshing {
    /// Animated sprite layers by their bit in a job.
    animated: Vec<u16>,
}
impl Work for Meshing {
    type Filling = Filling;
    /// Block entities and lights by section: cell | kinds << 12, and state.
    type Results = HashMap<u32, Vec<[u32; 2]>>;
    const NAME: &'static str = "meshing";
    const PROOF: u64 = 4096;
    fn run(
        &self,
        kit: &mut Kit,
        batch: &Filling,
        memory: &Frame,
    ) -> Result<Option<Self::Results>, Error> {
        let counts = memory.words("counts");
        let (jobs, slots) = (batch.keys.len() as u32, batch.slots.len() as u32);
        counts.iter().for_each(|w| w.store(0, Relaxed));
        let groups = |n: u32| [n.min(256), n.div_ceil(256), 1];
        for (at, value) in [(0, jobs), (11, slots)]
            .into_iter()
            .chain((16..).zip(groups(jobs)))
            .chain((34..).zip(groups(slots)))
            .chain((37..).zip([1; 3]))
        {
            counts[at].store(value, Relaxed);
        }
        let all = |name: &str| memory.words(name).len() as u64 * 4;
        let used = [
            ("counts", all("counts")),
            ("slots", all("slots")),
            ("keys", u64::from(jobs) * 4),
            ("blocks", u64::from(slots) * 8192),
            ("light", u64::from(slots) * 4096),
            ("biomes", SLOTS as u64 * 4 + batch.mixed as u64 * 8192),
        ];
        kit.run(memory, &used)?;
        let counts = memory.words("host_counts");
        let errors = counts[10].load(Relaxed);
        if errors & 2 != 0 {
            return Err("this GPU splits its groups".into());
        }
        if errors != 0 {
            log::debug!("Horizon: a batch of {jobs} sections overflowed the GPU mesher's lists");
            return Ok(None);
        }
        let mut specials: Self::Results = HashMap::new();
        let n = counts[1].load(Relaxed) as usize;
        for s in memory.words("host_specials")[..n * 3].as_chunks::<3>().0 {
            let [key, cell, state] = [0, 1, 2].map(|i: usize| s[i].load(Relaxed));
            specials.entry(key).or_default().push([cell, state]);
        }
        Ok(Some(specials))
    }
}

pub struct GpuMesher {
    batches: Batches<Meshing>,
    context: Arc<WorkerContext>,
}
impl GpuMesher {
    pub(super) fn open(
        context: &Arc<WorkerContext>,
        folder: PathBuf,
        compare: bool,
    ) -> Result<Self, Error> {
        let render = &context.render;
        if !render.connected.is_empty() {
            return Err("a pack's connected textures".into());
        }
        if !context.hidden_states.is_empty() || !context.part_tables.is_empty() {
            return Err("a mod's hidden or split blocks".into());
        }
        let catalog = &render.model_catalog;
        let mut tables = gpu_tables::export(&context.tables, catalog, &context.biomes)?;
        let program = program(&mut tables)?;
        let work = Meshing {
            animated: tables.animated,
        };
        Ok(Self {
            batches: Batches::open(work, program, folder, compare)?,
            context: context.clone(),
        })
    }
    pub fn counts(&self) -> Arc<Counts> {
        self.batches.counts()
    }
    pub fn is_open(&self) -> bool {
        self.batches.is_open()
    }
    /// Waits until the GPU is open; false if it can't be used.
    pub fn wait(&self) -> bool {
        self.batches.wait()
    }
    /// Whether the shaders make this section's mesh as the CPU would.
    fn knows(
        &self,
        context: &Arc<WorkerContext>,
        s: &MeshSettings,
        region: &Region,
        model_data: &ModelData,
    ) -> bool {
        let better_grass = (context.render.better_grass.as_ref())
            .is_some_and(|rules| rules.resolve(s.better_grass_mode) != BetterGrass::Off);
        Arc::ptr_eq(context, &self.context)
            && s.smooth_lighting
            && s.blend_radius == BLEND
            && s.cutout_leaves
            && s.leaf_culling == LeafCullingMode::Off
            && !s.opaque_ice
            && !(s.nether || s.shader_pack_lighting || s.separate_ao || s.shader_pack || s.looks)
            && !s.distant
            && !better_grass
            && s.translucent_layers.is_empty()
            && model_data.is_empty()
            && !mesher::greedy_meshing()
            && mesher::packed::packing()
            && !mesher::grouping()
            && region.iter().flatten().all(|chunk| {
                chunk.as_ref().is_some_and(|c| {
                    c.min_y() == MIN_Y && c.sections.len() == SECTIONS as usize && c.block_biomes()
                })
            })
    }
    /// Adds section `sy` of `region`'s centre, the column at `x`, `z`, to a batch: `done`'s function is then
    /// called once. False if the CPU must mesh it.
    fn add(
        &self,
        (x, sy, z): (i32, i32, i32),
        region: &Region,
        done: impl FnOnce() -> Done<Meshing>,
    ) -> bool {
        // The sections around it, by their place next to it.
        let mut around: [Option<&Arc<Section>>; 27] = [None; 27];
        for (i, slot) in around.iter_mut().enumerate() {
            let (dy, dz, dx) = (i as i32 / 9, i / 3 % 3, i % 3);
            let y = sy + dy - 1;
            if (0..SECTIONS).contains(&y) {
                *slot = region[dz][dx].as_ref().map(|c| &c.sections[y as usize]);
            }
        }
        let place = |batch: &mut Filling, memory: &Arc<Frame>| {
            if batch.keys.is_empty() {
                batch.corner = (x - GRID / 2, z - GRID / 2);
                let corner = [batch.corner.0, batch.corner.1];
                for (word, value) in memory.words("slots").iter().zip(corner) {
                    word.store(value as u32, Relaxed);
                }
            }
            let (gx, gz) = (x - batch.corner.0, z - batch.corner.1);
            if batch.keys.len() == JOBS
                || batch.slots.len() + 27 > SLOTS
                || batch.mixed + 27 > MIXED
                || !(1..GRID - 1).contains(&gx)
                || !(1..GRID - 1).contains(&gz)
            {
                return None;
            }
            let id = |s: &Arc<Section>| Arc::as_ptr(s) as usize;
            let place = |i: usize| {
                let (dy, dz, dx) = (i as i32 / 9 - 1, i as i32 / 3 % 3 - 1, i as i32 % 3 - 1);
                (((gz + dz) * GRID + gx + dx) * SECTIONS + sy + dy) as u32
            };
            // Another version of a neighbour is in this batch already: a change came in between.
            let other = |(i, s): (usize, &Option<&Arc<Section>>)| {
                s.is_some_and(|s| batch.placed.get(&place(i)).is_some_and(|&was| was != id(s)))
            };
            if around.iter().enumerate().any(other) {
                return None;
            }
            let mut new: Vec<(&Section, usize, Option<usize>)> = Vec::new();
            for (i, section) in around.iter().enumerate() {
                let Some(section) = section else { continue };
                if batch.placed.insert(place(i), id(section)).is_some() {
                    continue;
                }
                let next = batch.slots.len() as u32;
                let slot = *batch.slots.entry(id(section)).or_insert(next);
                if slot == next {
                    let pool = (section.biomes.uniform().is_none()).then(|| {
                        batch.mixed += 1;
                        batch.mixed - 1
                    });
                    new.push((section, slot as usize, pool));
                }
                memory.words("slots")[2 + place(i) as usize].store(slot, Relaxed);
            }
            let key = (gx | gz << 8 | sy << 16) as u32;
            memory.words("keys")[batch.keys.len()].store(key, Relaxed);
            batch.keys.push(key);
            let memory = memory.clone();
            Some(move || {
                for (section, slot, pool) in new {
                    fill(&memory, section, slot, pool);
                }
            })
        };
        self.batches.add(place, done)
    }
}

/// A section's blocks, light and biomes, to slot `slot`.
fn fill(memory: &Frame, section: &Section, slot: usize, pool: Option<usize>) {
    let store = |to: &[AtomicU32], from: &mut dyn Iterator<Item = u32>| {
        for (to, from) in to.iter().zip(from) {
            to.store(from, Relaxed);
        }
    };
    let blocks = &memory.words("blocks")[slot * 2048..][..2048];
    match section.blocks.uniform() {
        Some(id) => store(blocks, &mut std::iter::repeat_n(id | id << 16, 2048)),
        None => {
            let mut ids = [0u32; 4096];
            section.unpack(&mut ids);
            store(
                blocks,
                &mut ids.as_chunks::<2>().0.iter().map(|[a, b]| a | b << 16),
            );
        }
    }
    let mut light = [0u8; 4096];
    section.light.copy_run(0, &mut light);
    store(
        &memory.words("light")[slot * 1024..][..1024],
        &mut light
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b)),
    );
    let biomes = memory.words("biomes");
    let word = match pool {
        None => 1 << 31 | section.biome_at_block(0),
        Some(pool) => {
            let at = SLOTS + pool * 2048;
            // `knows` takes only sections with a biome a block.
            let mut ids = [0u32; 4096];
            section.biomes.unpack(&mut ids);
            store(
                &biomes[at..][..2048],
                &mut ids.as_chunks::<2>().0.iter().map(|[a, b]| a | b << 16),
            );
            at as u32
        }
    };
    biomes[slot].store(word, Relaxed);
}

/// Section `sy` of the column at `x`, `z`, in `mesh`'s buffers.
fn mesh(made: &Made<Meshing>, (x, sy, z): (i32, i32, i32), mut mesh: SectionMesh) -> SectionMesh {
    mesh.clear();
    let memory = made.frame();
    let job: [u32; JOB] = {
        let words = &memory.words("host_jobs")[made.index * JOB..][..JOB];
        std::array::from_fn(|i| words[i].load(Relaxed))
    };
    let slots = |at: u32, n: u32| {
        let words = &memory.words("host_arena")[at as usize * 6..][..n as usize * 6];
        (words.as_chunks::<6>().0.iter())
            .map(|w| std::array::from_fn::<u32, 6, _>(|i| w[i].load(Relaxed)))
    };
    let (solid, clear, base, clear_at) = (job[18], job[19], job[20], job[21]);
    if solid > 0 {
        mesh.packed.extend(slots(base, clear_at));
    }
    (mesh.translucent)
        .extend(slots(base + clear_at, 4 * clear).map(bytemuck::cast::<_, mesher::TerrainVertex>));
    mesh.visibility = u64::from(job[2]) | u64::from(job[3]) << 32;
    let ends = std::array::from_fn(|i| job[4 + i]);
    let planes = std::array::from_fn(|i| f32::from_bits(job[24 + i]));
    mesh.take_packed(solid, ends, planes);
    if solid + clear > 0 {
        let at =
            |i: usize| glam::Vec3::from_array(std::array::from_fn(|k| f32::from_bits(job[i + k])));
        let pad = glam::Vec3::splat(SectionMesh::BOUNDS_PAD);
        mesh.bounds = Some([at(31) - pad, at(34) + pad]);
    }
    for (i, &layer) in made.work().animated.iter().enumerate() {
        let bit = i + 1;
        if job[37 + bit / 32] >> (bit % 32) & 1 != 0 {
            mesh.sprite_layers.push(layer);
        }
    }
    mesh.finish_sprite_layers();
    let mut specials = made.more().get(&job[0]).cloned().unwrap_or_default();
    specials.sort_unstable();
    // A section can be in a batch twice, with the same blocks (`GpuMesher::add`).
    specials.dedup();
    for [cell, state] in specials {
        let [cx, cy, cz] = [cell & 15, cell >> 8 & 15, cell >> 4 & 15].map(|v| v as i32);
        let at = ([x * 16 + cx, MIN_Y + sy * 16 + cy, z * 16 + cz], state);
        if cell >> 12 & 1 != 0 {
            mesh.block_entities.push(at);
        }
        if cell >> 13 & 1 != 0 {
            mesh.lights.push(at);
        }
    }
    mesh
}

/// The first difference between the GPU's mesh and the CPU's of the same section.
pub(super) fn difference(gpu: &SectionMesh, cpu: &SectionMesh) -> Option<String> {
    let layers = |m: &SectionMesh| m.sprite_layers.clone();
    let sorted = |list: &[([i32; 3], u32)]| {
        let mut list = list.to_vec();
        list.sort_unstable();
        list
    };
    let sides = |m: &SectionMesh| {
        let planes: [f32; 7] = std::array::from_fn(|b| m.sides.bucket_plane(b));
        let ends: [u32; 14] = std::array::from_fn(|n| m.sides.part_end(n));
        (ends, planes)
    };
    let what = [
        ("solid quads", gpu.solid_quads() != cpu.solid_quads()),
        ("visibility", gpu.visibility != cpu.visibility),
        ("sides", sides(gpu) != sides(cpu)),
        ("bounds", gpu.bounds != cpu.bounds),
        ("sprites", layers(gpu) != layers(cpu)),
        (
            "block entities",
            sorted(&gpu.block_entities) != sorted(&cpu.block_entities),
        ),
        ("lights", sorted(&gpu.lights) != sorted(&cpu.lights)),
        (
            "translucent quads",
            bytemuck::cast_slice::<_, u32>(&gpu.translucent)
                != bytemuck::cast_slice::<_, u32>(&cpu.translucent),
        ),
        (
            "quads",
            gpu_tables::packed_quads(gpu) != gpu_tables::packed_quads(cpu),
        ),
    ];
    let what = what.into_iter().find(|w| w.1)?.0;
    let (gpu, cpu) = (gpu_tables::packed_quads(gpu), gpu_tables::packed_quads(cpu));
    type Quads = [(usize, [u32; 24])];
    let only = |a: &Quads, b: &Quads| {
        a.iter()
            .filter(|q| !b.contains(q))
            .cloned()
            .collect::<Vec<_>>()
    };
    let (more, less) = (only(&gpu, &cpu), only(&cpu, &gpu));
    Some(format!(
        "{what}: {} of {} quads not the CPU's, first {:x?} for {:x?}",
        more.len(),
        gpu.len(),
        more.first(),
        less.first()
    ))
}

/// Leaves a mesh job to the GPU, if it can do it: the section's mesh is then made of what comes back by a
/// job in the place of this one (`again`).
#[expect(clippy::too_many_arguments)]
pub(super) fn mesh_later(
    shared: &Arc<Shared>,
    context: &Arc<WorkerContext>,
    at: (i32, i32, i32),
    region: &Arc<Region>,
    model_data: &Arc<ModelData>,
    seq: u64,
    settings: &MeshSettings,
    again: &(impl Fn(Job) -> Queued + Copy + Send + 'static),
) -> bool {
    let Some(gpu) = shared.gpu_mesher().filter(|gpu| gpu.is_open()) else {
        return false;
    };
    if settings.on_cpu || !gpu.knows(context, settings, region, model_data) {
        return false;
    }
    let (x, sy, z) = at;
    if settings.defer {
        let section = region[1][1].as_deref().map(|c| &c.sections[sy as usize]);
        if section.is_some_and(|s| context.tables.may_defer(s)) {
            return false;
        }
    }
    let done = || -> Done<Meshing> {
        let (again, back) = (*again, Arc::downgrade(shared));
        let (region, model_data, settings) = (region.clone(), model_data.clone(), settings.clone());
        let context = context.clone();
        Box::new(move |made| {
            let Some(shared) = back.upgrade() else { return };
            let job = match made {
                None => {
                    let settings = MeshSettings {
                        on_cpu: true,
                        ..settings
                    };
                    Job::Mesh(x, sy, z, region, model_data, seq, settings)
                }
                Some(made) => Job::Meshed(Box::new(move |shared| {
                    let recycled = shared.meshes.lock().unwrap().take();
                    if !made.comparing(x, z) {
                        return Finished::Meshed(x, sy, z, mesh(&made, at, recycled), seq);
                    }
                    let cpu = super::mesh_section(
                        &context,
                        &settings,
                        &mut None,
                        &mut Default::default(),
                        &region,
                        &model_data,
                        sy,
                        recycled,
                    );
                    let wrong = difference(&mesh(&made, at, SectionMesh::default()), &cpu);
                    made.compared(wrong.map(|what| format!("section {x} {sy} {z}: wrong {what}")));
                    Finished::Meshed(x, sy, z, cpu, seq)
                })),
            };
            // Its batch's memory is free for the next one when all of them are done.
            shared.queue.lock().unwrap().push(again(job).first());
            horizon_threads::jobs::pool().notify();
        })
    };
    gpu.add(at, region, done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_wave_of_sections_goes_to_the_gpu() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let mut wave = Wave::default();
        assert!(!wave.goes_on(at(0), 27));
        assert!(!wave.goes_on(at(600), 200));
        assert!(wave.goes_on(at(700), 40));
        // It goes on while sections come, and is over a second later.
        assert!(wave.goes_on(at(1150), 16));
        assert!(!wave.goes_on(at(3000), 27));
    }
}
