//! How long a new world takes until every column in the render distance has its blocks and light in the CPU
//! world and its mesh in GPU memory, and whether two ways to get there end with the same world.
//!
//!     cargo build --release -p horizon-client-lib --features game-allocator --example world_load_bench
//!     world_load_bench <resources> [--seed 1234] [--center CX CZ] [--radius 32] [--threads 11] [--period-ms 5]
//!         [--defer] [--gpu <cache folder> [--compare]]
//!
//! `--gpu` loads on the graphics card (docs/gpu-chunk-loading.md), from when it is ready; with `--compare` the CPU
//! does everything too, and what differs is counted. `--fly CHUNKS_PER_SECOND` (with `--fly-chunks 96`) loads the
//! world, then moves the centre along +x at that speed and prints how far around the player every column stayed
//! ready (lit, meshed, uploaded).
//!
//! The game's code: `VanillaTerrain`, `Streaming` (queueing, decoration order, light, mesh jobs on the shared worker
//! pool), `Mesher`, `Renderer::upload` (arenas, staging belt, vertex format, section records). This file's: the loop
//! that calls `Streaming::update` and uploads what it returns (the game's `update_world` and `present_chunks` without
//! budgets, frames or drawing). There is no integrated server: one streamer generates, lights and meshes, so the
//! chunk packets between the server thread and the window are not part of the time.
extern crate horizon_client_lib as horizon_client;
#[path = "../src/test_resources.rs"]
mod test_resources;
use horizon_client::{
    assets::Assets,
    biome::Biomes,
    blocks::BlockFacts,
    gfx::{FrameRequest, Renderer, panorama},
    light::LightTables,
    mesher::MeshTables,
    models,
    spans::thread_cpu,
    streaming::{Streaming, WorkerContext, in_view_distance, job_stats},
    vanillagen::VanillaTerrain,
    world::World,
};
use horizon_world::native_load_context::DataLoadOrigin;
use horizon_world::registry::BlockStateId;
use std::{
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
    thread,
    time::{Duration, Instant},
};
use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, EventLoop},
    window::{Window, WindowId},
};

type Error = Box<dyn std::error::Error>;
type Key = (i32, i32);
type SectionKey = (i32, i32, i32);

fn flag<T: std::str::FromStr>(args: &[String], name: &str, default: T) -> T {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1)?.parse().ok())
        .unwrap_or(default)
}

fn has(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn process_cpu() -> Duration {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::ProcessCPUTime);
    Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
}

fn cpu_now() -> Duration {
    thread_cpu().unwrap_or_default()
}

struct Shared {
    context: Arc<WorkerContext>,
    renderer: Renderer,
}

struct Options {
    center: Key,
    radius: i32,
    threads: usize,
    period: Duration,
    defer: bool,
    /// The cache folder, and whether to compare.
    gpu: Option<(PathBuf, bool)>,
    /// Chunks per second along +x after the load, 0 for none, and how many chunks.
    fly: (f64, i32),
}

#[derive(Default)]
struct Run {
    total: f64,
    lit_at: f64,
    last_upload: f64,
    near: f64,
    coordinator: f64,
    upload: f64,
    process_cpu: f64,
    updates: usize,
    jobs: Vec<(&'static str, u64, u64)>,
    columns_viewed: usize,
    columns_in_radius: usize,
    columns_meshed: usize,
    sections_uploaded: usize,
    sections_with_quads: usize,
    deferred: usize,
    quads: u64,
    mesh_bytes: u64,
    refused: usize,
    blocks_light: u64,
}

fn view(center: Key, radius: i32) -> Vec<Key> {
    let r = radius + 1;
    (center.0 - r..=center.0 + r)
        .flat_map(|x| (center.1 - r..=center.1 + r).map(move |z| (x, z)))
        .filter(|&(x, z)| {
            let (dx, dz) = (i64::from(x - center.0), i64::from(z - center.1));
            dx * dx + dz * dz <= i64::from(r).pow(2)
        })
        .collect()
}

/// Moves the centre along +x after a finished load.
fn fly(
    streaming: &mut Streaming,
    world: &mut World,
    uploaded: &mut HashSet<Key>,
    shared: &mut Shared,
    options: &Options,
) -> Result<(), Error> {
    let (speed, distance) = options.fly;
    let from = options.center;
    let (mut ready, mut lit_new) = (Vec::new(), HashSet::new());
    let (mut coordinator, mut sampled) = (Duration::ZERO, Duration::ZERO);
    job_stats::enable(true);
    job_stats::take();
    let started = Instant::now();
    loop {
        let moved = (started.elapsed().as_secs_f64() * speed) as i32;
        if moved >= distance {
            break;
        }
        let center = (from.0 + moved, from.1);
        if center != streaming.center {
            streaming.center = center;
            let gone: HashSet<Key> = uploaded
                .iter()
                .copied()
                .filter(|k| !in_view_distance(center, options.radius + 2, k.0, k.1))
                .collect();
            uploaded.retain(|k| !gone.contains(k));
            shared.renderer.remove_columns(gone);
        }
        if options.defer {
            streaming.defer_hidden(true);
        }
        let t = cpu_now();
        let (uploads, _unloaded) = streaming.update(world);
        coordinator += cpu_now().saturating_sub(t);
        let had_uploads = !uploads.is_empty();
        for (key, mesh) in &uploads {
            shared.renderer.upload(*key, mesh);
            uploaded.insert((key.0, key.2));
        }
        if had_uploads {
            shared.renderer.flush_section_copies();
        }
        streaming.free(uploads);
        let _ = shared.renderer.device.poll(wgpu::PollType::Poll);
        if started.elapsed() > sampled {
            sampled += Duration::from_millis(50);
            let mut nearest = f64::from(options.radius);
            for key in view(center, options.radius) {
                if !in_view_distance(center, options.radius, key.0, key.1) {
                    continue;
                }
                let lit = world.chunks.get(&key).is_some_and(|c| c.lit);
                if lit && key.0 > from.0 {
                    lit_new.insert(key);
                }
                if !lit || !uploaded.contains(&key) {
                    let (dx, dz) = (f64::from(key.0 - center.0), f64::from(key.1 - center.1));
                    nearest = nearest.min(dx.hypot(dz));
                }
            }
            ready.push(nearest);
        }
        streaming.wait(options.period);
    }
    let jobs = job_stats::take();
    job_stats::enable(false);
    let seconds = started.elapsed().as_secs_f64();
    let last = ready.len() / 2;
    let mut late = ready[last..].to_vec();
    late.sort_by(f64::total_cmp);
    let busy: f64 = jobs.iter().map(|j| j.1 as f64 / 1e9).sum();
    println!(
        "FLY {}",
        serde_json::json!({
            "chunks_per_s": speed, "blocks_per_s": speed * 16.0, "seconds": seconds,
            "ready_radius_second_half_median": late[late.len() / 2], "ready_radius_second_half_min": late[0],
            "ready_radius_end": ready[ready.len() - 1],
            "busy_share": busy / (seconds * options.threads as f64),
            "coordinator_share": coordinator.as_secs_f64() / seconds,
            "generated_per_s": jobs.iter().find(|j| j.0 == "generate").map_or(0.0, |j| j.2 as f64) / seconds,
            "new_columns_lit": lit_new.len(),
        })
    );
    Ok(())
}

fn run(
    mut terrain: VanillaTerrain,
    seed: i64,
    shared: &mut Shared,
    options: &Options,
    upload: bool,
) -> Result<Run, Error> {
    let settings = horizon_client::settings::Settings::default();
    if let Some((folder, compare)) = &options.gpu {
        terrain.use_gpu(folder, *compare);
    }
    let terrain = Arc::new(terrain);
    // As the game does when it opens a world.
    terrain.load_structure_mobs_behind();
    let mut streaming = Streaming::new(terrain.clone(), shared.context.clone(), options.threads);
    streaming.center = options.center;
    streaming.radius = options.radius;
    streaming.biome_blend = settings.biome_blend;
    streaming.smooth_lighting = settings.smooth_lighting;
    streaming.cutout_leaves = settings.cutout_leaves;
    streaming.better_grass_mode = settings.better_grass_mode();
    streaming.opaque_ice = settings.horizon.opaque_ice;
    streaming.distant_detail.from = settings.horizon.simple_distant_chunks;
    horizon_client::mesher::set_greedy_meshing(
        settings
            .horizon
            .greedy_meshing_effective(settings.smooth_lighting, settings.biome_blend),
    );
    streaming.leaf_culling = settings.horizon.leaf_culling_effective(false);
    streaming.biome_zoom =
        horizon_core::biome::BiomeZoom::new(horizon_core::biome::obfuscate_seed(seed));
    if let Some((folder, compare)) = &options.gpu {
        streaming.use_gpu(folder, *compare);
        let t = Instant::now();
        let terrain = terrain.gpu().is_some_and(|gpu| gpu.wait());
        let [light, meshing] = streaming.wait_for_gpu();
        println!(
            "on the GPU after {:.2} s: terrain {terrain}, light {light}, meshing {meshing}",
            t.elapsed().as_secs_f64()
        );
    }
    let mut world = World::new(BlockStateId(0), seed);
    let view = view(options.center, options.radius);
    let in_radius: Vec<Key> = view
        .iter()
        .copied()
        .filter(|&(x, z)| in_view_distance(options.center, options.radius, x, z))
        .collect();
    let near: Vec<Key> = (-1..=1)
        .flat_map(|x| (-1..=1).map(move |z| (x, z)))
        .map(|(x, z)| (options.center.0 + x, options.center.1 + z))
        .collect();
    let mut unlit = view.clone();
    let mut uploaded: HashSet<Key> = HashSet::new();
    let mut sections: HashMap<SectionKey, (usize, bool)> = HashMap::new();
    let mut r = Run {
        columns_viewed: view.len(),
        columns_in_radius: in_radius.len(),
        ..Default::default()
    };
    let done_at = Arc::new(AtomicU64::new(0));
    job_stats::enable(true);
    job_stats::take();
    let (cpu0, started) = (process_cpu(), Instant::now());
    let (mut coordinator, mut uploading) = (Duration::ZERO, Duration::ZERO);
    let mut idle = 0;
    loop {
        let t = cpu_now();
        if options.defer {
            streaming.defer_hidden(true);
        }
        let (uploads, _unloaded) = streaming.update(&mut world);
        coordinator += cpu_now().saturating_sub(t);
        r.updates += 1;
        let had_uploads = !uploads.is_empty();
        if had_uploads {
            let t = cpu_now();
            if upload {
                for (key, mesh) in &uploads {
                    if !shared.renderer.upload(*key, mesh) {
                        r.refused += 1;
                    }
                }
                shared.renderer.flush_section_copies();
                let done_at = done_at.clone();
                shared.renderer.queue.on_submitted_work_done(move || {
                    done_at.fetch_max(started.elapsed().as_nanos() as u64, Relaxed);
                });
            }
            uploading += cpu_now().saturating_sub(t);
            r.last_upload = started.elapsed().as_secs_f64();
            for (key, mesh) in &uploads {
                uploaded.insert((key.0, key.2));
                let quads = mesh.solid_quads() + mesh.translucent.len() / 4;
                r.quads += quads as u64;
                r.mesh_bytes += horizon_client::streaming::upload_mesh_bytes(mesh);
                sections.insert(*key, (quads, mesh.deferred));
            }
            streaming.free(uploads);
        }
        if upload {
            let _ = shared.renderer.device.poll(wgpu::PollType::Poll);
        }
        unlit.retain(|k| !world.chunks.get(k).is_some_and(|c| c.lit));
        if unlit.is_empty() && r.lit_at == 0.0 {
            r.lit_at = started.elapsed().as_secs_f64();
        }
        if r.near == 0.0 && near.iter().all(|k| uploaded.contains(k)) {
            let meshing: HashSet<Key> = streaming.meshing_columns().collect();
            let dirty: HashSet<Key> = world.dirty_sections.columns().map(|c| c.0).collect();
            if near.iter().all(|k| {
                !meshing.contains(k)
                    && !dirty.contains(k)
                    && world.chunks.get(k).is_some_and(|c| c.lit)
            }) {
                r.near = started.elapsed().as_secs_f64();
            }
        }
        if unlit.is_empty() && !had_uploads && !streaming.busy() && !streaming.has_results() {
            idle += 1;
            if idle >= 20 {
                break;
            }
        } else {
            idle = 0;
        }
        if started.elapsed() > Duration::from_secs(900) {
            return Err(format!(
                "timed out: {} unlit, stages {:?}",
                unlit.len(),
                streaming.stages()
            )
            .into());
        }
        streaming.wait(options.period);
    }
    if upload {
        shared
            .renderer
            .device
            .poll(wgpu::PollType::wait_indefinitely())?;
    }
    r.process_cpu = (process_cpu() - cpu0).as_secs_f64();
    r.jobs = job_stats::take();
    job_stats::enable(false);
    r.coordinator = coordinator.as_secs_f64();
    r.upload = uploading.as_secs_f64();
    let gpu_done = done_at.load(Relaxed) as f64 / 1e9;
    r.total = r.lit_at.max(r.last_upload).max(gpu_done);
    r.columns_meshed = in_radius.iter().filter(|k| uploaded.contains(k)).count();
    r.sections_uploaded = sections.len();
    r.sections_with_quads = sections.values().filter(|s| s.0 > 0).count();
    r.deferred = sections.values().filter(|s| s.1).count();
    if options.fly.0 > 0.0 && upload {
        fly(&mut streaming, &mut world, &mut uploaded, shared, options)?;
        return Ok(r);
    }
    let [light, meshing] = streaming.gpu_counts();
    for (what, c) in [("light", light), ("meshing", meshing)] {
        let Some(c) = c else { continue };
        println!(
            "{what} on the GPU: {} ({} compared, {} wrong) in {} batches, {:.1} ms on their thread; {} refused",
            c.made.load(Relaxed),
            c.compared.load(Relaxed),
            c.wrong.load(Relaxed),
            c.batches.load(Relaxed),
            c.micros.load(Relaxed) as f64 / 1e3,
            c.refused.load(Relaxed)
        );
    }
    if let Some(gpu) = terrain.gpu() {
        let c = gpu.counts();
        println!(
            "terrain on the GPU: {} chunks ({} compared, {} wrong), {} on the CPU; {} tiles, {:.1} ms on their thread",
            c.gpu_chunks.load(Relaxed),
            c.compared_chunks.load(Relaxed),
            c.wrong_chunks.load(Relaxed),
            c.cpu_chunks.load(Relaxed),
            c.tiles.load(Relaxed),
            c.gpu_micros.load(Relaxed) as f64 / 1e3
        );
    }
    let mut hash = DefaultHasher::new();
    let mut ids = Box::new([0u32; 4096]);
    for key in &view {
        let chunk = &world.chunks[key];
        key.hash(&mut hash);
        for section in &chunk.sections {
            section.blocks.unpack(&mut ids[..]);
            ids.hash(&mut hash);
            for i in 0..4096 {
                section.light.get(i).hash(&mut hash);
                section.biome_at_block(i).hash(&mut hash);
            }
        }
    }
    r.blocks_light = hash.finish();
    Ok(r)
}

/// Peak video memory of the whole GPU, from `nvidia-smi`, above what was in use at start.
struct Vram {
    child: Option<std::process::Child>,
    start: Arc<AtomicU64>,
    peak: Arc<AtomicU64>,
}

impl Vram {
    fn watch() -> Self {
        let (start, peak) = (
            Arc::new(AtomicU64::new(u64::MAX)),
            Arc::new(AtomicU64::new(0)),
        );
        let mut child = Command::new("nvidia-smi")
            .args([
                "--query-gpu=memory.used",
                "--format=csv,noheader,nounits",
                "-lms",
                "100",
            ])
            .stdout(Stdio::piped())
            .spawn()
            .ok();
        if let Some(out) = child.as_mut().and_then(|c| c.stdout.take()) {
            let (start, peak) = (start.clone(), peak.clone());
            let seen = Arc::new(AtomicBool::new(false));
            thread::spawn(move || {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    let Ok(mib) = line.trim().parse::<u64>() else {
                        continue;
                    };
                    if !seen.swap(true, Relaxed) {
                        start.store(mib, Relaxed);
                    }
                    peak.fetch_max(mib, Relaxed);
                }
            });
        }
        thread::sleep(Duration::from_millis(350));
        Vram { child, start, peak }
    }
    fn finish(mut self) -> (u64, u64) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let start = self.start.load(Relaxed);
        (start, self.peak.load(Relaxed).saturating_sub(start))
    }
}

fn bench(window: Arc<Window>, args: &[String]) -> Result<(), Error> {
    let root = PathBuf::from(args.get(1).ok_or("usage: world_load_bench <resources>")?);
    let seed: i64 = flag(args, "--seed", 1234);
    let threads: usize = flag(args, "--threads", 11);
    horizon_threads::jobs::configure(threads);
    let center = args
        .iter()
        .position(|a| a == "--center")
        .map(|i| -> Result<Key, Error> {
            Ok((
                args.get(i + 1).ok_or("--center CX CZ")?.parse()?,
                args.get(i + 2).ok_or("--center CX CZ")?.parse()?,
            ))
        })
        .transpose()?
        .unwrap_or((0, 0));
    let options = Options {
        center,
        radius: flag(args, "--radius", 32),
        threads,
        period: Duration::from_millis(flag(args, "--period-ms", 5)),
        defer: has(args, "--defer"),
        gpu: (args.iter().position(|a| a == "--gpu"))
            .and_then(|i| args.get(i + 1))
            .map(|folder| (folder.into(), has(args, "--compare"))),
        fly: (flag(args, "--fly", 0.0), flag(args, "--fly-chunks", 96)),
    };
    let vram = Vram::watch();

    // The "first world" costs: resources, tables, the renderer and its shaders.
    let t = Instant::now();
    let assets = Arc::new(Assets::load(&root)?);
    let render = Arc::new(assets.reload(
        &horizon_assets::resource_source::ResourceRoot::directory(root.to_path_buf()),
    )?);
    let facts = BlockFacts::load(&root, assets.registry)?;
    let visibility = models::load_visibility(&root, assets.registry)?;
    let biomes = Arc::new(Biomes::load(
        &horizon_assets::resource_source::ResourceRoot::directory(root.to_path_buf()),
    )?);
    let context = Arc::new(WorkerContext {
        tables: Arc::new(MeshTables::new(&assets, &render, &facts, visibility, None)?),
        light: Arc::new(LightTables::load(&root, assets.registry, &facts)?),
        biomes: biomes.clone(),
        assets: assets.clone(),
        render: render.clone(),
        hidden_states: Arc::from([]),
        part_tables: Default::default(),
    });
    let item_data = test_resources::item_data(&root, DataLoadOrigin::ServerDataLoad)?;
    let terrain_resources = horizon_client::vanillagen::TerrainResources {
        data: None,
        dir: &root.join("worldgen"),
        registry: assets.registry,
        biomes: &biomes,
        item_data: &item_data,
    };
    let resources_s = t.elapsed().as_secs_f64();
    let t = Instant::now();
    let settings = horizon_client::settings::Settings::default();
    let renderer = pollster::block_on(Renderer::new(
        window,
        true,
        &render.pixels.get(),
        render.sprite_size,
        render.sprite_minimum_size,
        render.texture_layers,
        &render.sprite_mips,
        &render.animations,
        (&[0, 0, 0, 255], 1, 1),
        (&[0; 4], 1, 1),
        (&[0; 4], 1, 1),
        (&[0; 4], 1),
        Arc::new(panorama::Faces::colour([0; 4])),
        None,
        None,
        settings.horizon.effective_api(),
        settings.horizon.translucent_batching,
        (false, false),
        &settings.horizon,
        FrameRequest::new(),
        Default::default(),
    ))?;
    let renderer_s = t.elapsed().as_secs_f64();
    let t = Instant::now();
    let terrain = VanillaTerrain::new(terrain_resources, seed)?;
    let generator_s = t.elapsed().as_secs_f64();
    let mut shared = Shared { context, renderer };

    // Warm the code and the generator's shared data away from the measured area.
    let t = Instant::now();
    let warm = Options {
        center: (options.center.0 + 4000, options.center.1),
        radius: 2,
        gpu: None,
        fly: (0.0, 0),
        ..options
    };
    let warm_terrain = VanillaTerrain::new(terrain_resources, seed)?;
    run(warm_terrain, seed, &mut shared, &warm, false)?;
    println!(
        "first world: resources and tables {resources_s:.2} s, renderer {renderer_s:.2} s, \
         generator {generator_s:.2} s, warm-up (25 columns, not part of the others) {:.2} s",
        t.elapsed().as_secs_f64()
    );
    let pool = horizon_threads::jobs::pool().threads();
    if pool != threads {
        return Err(format!("the worker pool has {pool} threads, not {threads}").into());
    }

    let load = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let r = run(terrain, seed, &mut shared, &options, true)?;
    let report = shared.renderer.device.generate_allocator_report();
    let (vram_start, vram_peak) = vram.finish();
    let busy: f64 = r.jobs.iter().map(|j| j.1 as f64 / 1e9).sum();
    let idle = r.total * threads as f64 - busy;
    println!(
        "total {:.3} s (all lit {:.3} s, last upload {:.3} s), near 3x3 {:.3} s, {} updates",
        r.total, r.lit_at, r.last_upload, r.near, r.updates
    );
    println!(
        "columns: {} lit of {} viewed, {} meshed of {} in view; sections {} uploaded, {} with quads, {} deferred; \
         {} quads, {:.0} MB of mesh, {} refused",
        r.columns_viewed,
        r.columns_viewed,
        r.columns_meshed,
        r.columns_in_radius,
        r.sections_uploaded,
        r.sections_with_quads,
        r.deferred,
        r.quads,
        r.mesh_bytes as f64 / 1e6,
        r.refused
    );
    let jobs: Vec<String> = r
        .jobs
        .iter()
        .filter(|j| j.2 > 0)
        .map(|(kind, ns, count)| format!("{kind} {:.2} s / {count}", *ns as f64 / 1e9))
        .collect();
    println!("worker CPU: {}", jobs.join(", "));
    println!(
        "workers {threads}: busy {busy:.2} s, idle {idle:.2} s ({:.0}% busy); main thread: coordinator {:.2} s, upload {:.2} s; process CPU {:.2} s",
        busy * 100.0 / (r.total * threads as f64),
        r.coordinator,
        r.upload,
        r.process_cpu
    );
    println!(
        "video memory: peak +{vram_peak} MiB over {vram_start} MiB at start (nvidia-smi, whole GPU){}",
        report.map_or(String::new(), |a| format!(
            "; wgpu at the end: {} MiB allocated, {} MiB reserved",
            a.total_allocated_bytes >> 20,
            a.total_reserved_bytes >> 20
        ))
    );
    println!(
        "checksum blocks+light {:016x}, loadavg before {}",
        r.blocks_light,
        load.trim()
    );
    let kinds: HashMap<&str, f64> = r.jobs.iter().map(|j| (j.0, j.1 as f64 / 1e9)).collect();
    println!(
        "BENCH {}",
        serde_json::json!({
            "gpu": options.gpu.is_some(), "threads": threads,
            "period_ms": options.period.as_millis() as u64,
            "defer": options.defer, "radius": options.radius, "seed": seed,
            "total_s": r.total, "lit_s": r.lit_at, "near_s": r.near, "busy_s": busy, "idle_s": idle,
            "coordinator_s": r.coordinator, "upload_s": r.upload, "cpu_s": r.process_cpu,
            "jobs": kinds, "vram_mib": vram_peak, "quads": r.quads,
            "blocks_light": format!("{:016x}", r.blocks_light),
            "refused": r.refused,
        })
    );
    Ok(())
}

struct App {
    args: Vec<String>,
    result: Option<Result<(), String>>,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.result.is_some() {
            return;
        }
        let attributes = Window::default_attributes().with_visible(false);
        self.result = Some(
            event_loop
                .create_window(attributes)
                .map_err(|e| e.to_string())
                .and_then(|w| bench(Arc::new(w), &self.args).map_err(|e| e.to_string())),
        );
        event_loop.exit();
    }
    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
}

struct Log;
impl log::Log for Log {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::Level::Info
            && ["gpu", "vanillagen", "streaming"]
                .iter()
                .any(|t| m.target().contains(t))
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            println!("{}: {}", r.level(), r.args());
        }
    }
    fn flush(&self) {}
}

fn main() -> Result<(), Error> {
    let _ = log::set_logger(&Log).map(|()| log::set_max_level(log::LevelFilter::Info));
    horizon_threads::configure_allocator();
    let mut app = App {
        args: std::env::args().collect(),
        result: None,
    };
    EventLoop::new()?.run_app(&mut app)?;
    Ok(app.result.ok_or("the event loop never started")??)
}
