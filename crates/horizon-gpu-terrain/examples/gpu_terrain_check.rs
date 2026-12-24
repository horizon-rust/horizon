//! Makes a square of chunks on the GPU and on the CPU, compares them, and says how long each took.
//!
//!     gpu_terrain_check <prepared game files> <cache folder> <seed> <first tile x,z> <tiles a side>
//!
//! A tile is 16x16 chunks. With `--dump <folder>` it only writes the level's shaders there, which needs no GPU.
use horizon_core::{nbt::Tag, position::ChunkPos};
use horizon_gpu_terrain::GpuTerrain;
use horizon_world::{
    DATA_VERSION,
    registry::BlockRegistry,
    worldgen::generator::{GeneratorData, OverworldGenerator},
};
use serde_json::Value;
use std::{
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering::Relaxed},
        mpsc,
    },
    time::Instant,
};

fn tag(value: &Value) -> Tag {
    match value {
        Value::String(value) => Tag::String(value.as_str().into()),
        Value::Number(value) => Tag::Int(value.as_i64().expect("an int") as i32),
        Value::Bool(value) => Tag::Byte(i8::from(*value)),
        Value::Object(values) => Tag::compound(values.iter().map(|(k, v)| (k.as_str(), tag(v)))),
        _ => panic!("invalid registry metadata"),
    }
}
fn registry(resources: &Path) -> &'static BlockRegistry {
    let facts = std::fs::read_to_string(resources.join("facts.json")).expect("facts.json");
    let facts: Value = serde_json::from_str(&facts).expect("facts.json");
    let states = facts["states"].as_array().expect("its states");
    let registry = BlockRegistry::from_nbt(&Tag::compound([
        ("DataVersion", Tag::Int(DATA_VERSION)),
        (
            "states",
            Tag::List(states.iter().map(|v| tag(&v[4])).collect()),
        ),
        ("defaults", tag(&facts["defaults"])),
    ]));
    Box::leak(Box::new(registry.expect("a block registry")))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [resources, folder, seed, corner, tiles, more @ ..] = &args[..] else {
        panic!("see the first lines of this example");
    };
    let resources = Path::new(resources);
    let data = GeneratorData::load(&resources.join("worldgen"), registry(resources));
    let seed = seed.parse().expect("a seed");
    let generator = OverworldGenerator::new(data.expect("worldgen"), seed).expect("a level");
    if let [_, dump] = more {
        let start = Instant::now();
        let shaders = horizon_gpu_terrain::shaders(&generator).expect("a level for the GPU");
        println!("{} shaders in {:?}", shaders.len(), start.elapsed());
        for (name, words) in shaders {
            let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            std::fs::write(Path::new(dump).join(format!("{name}.spv")), bytes).expect("written");
        }
        return;
    }
    let (x, z) = corner.split_once(',').expect("x,z");
    let [x, z]: [i32; 2] = [x, z].map(|v| v.parse().expect("a tile"));
    let side = tiles.parse::<i32>().expect("tiles") * 16;
    let start = Instant::now();
    let gpu = GpuTerrain::open(&generator, folder.into(), false).expect("a level for the GPU");
    let ready = gpu.wait();
    println!("ready after {:?}", start.elapsed());
    assert!(ready, "no GPU");
    let chunks: Vec<ChunkPos> = (0..side * side)
        .map(|i| ChunkPos::new(x * 16 + i / side, z * 16 + i % side))
        .collect();
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let run = |name: &str, compare: bool, gpu: Option<&GpuTerrain>| {
        let (next, wrong, left) = (
            AtomicUsize::new(0),
            AtomicUsize::new(0),
            AtomicUsize::new(0),
        );
        let start = Instant::now();
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| {
                    let mut worker = generator.worker();
                    while let Some(&pos) = chunks.get(next.fetch_add(1, Relaxed)) {
                        let made = gpu.and_then(|gpu| {
                            let (send, receive) = mpsc::channel();
                            let ready = || -> horizon_gpu_terrain::Ready {
                                Box::new(move || send.send(()).expect("still waiting"))
                            };
                            if gpu.defer(&mut worker, pos, ready) {
                                receive.recv().expect("an answer");
                            }
                            gpu.proto(&mut worker, pos)
                        });
                        if gpu.is_some() && made.is_none() {
                            left.fetch_add(1, Relaxed);
                        }
                        if compare || made.is_none() {
                            let cpu = worker.generate_proto(pos).expect("a chunk");
                            if let Some(what) = made.and_then(|made| cpu.first_difference(&made)) {
                                println!("chunk {} {}: wrong {what}", pos.x, pos.z);
                                wrong.fetch_add(1, Relaxed);
                            }
                        }
                    }
                });
            }
        });
        let (wrong, left) = (wrong.into_inner(), left.into_inner());
        println!(
            "{name}: {} chunks in {:?}, {wrong} wrong, {left} left to the CPU",
            chunks.len(),
            start.elapsed()
        );
        wrong
    };
    run("CPU", false, None);
    let wrong = run("GPU, compared", true, Some(&gpu));
    run("GPU", false, Some(&gpu));
    let counts = gpu.counts();
    println!(
        "{} tiles, {:.1} ms each; {} wrong before it had proven itself",
        counts.tiles.load(Relaxed),
        counts.gpu_micros.load(Relaxed) as f64 / 1000.0 / counts.tiles.load(Relaxed).max(1) as f64,
        counts.wrong_chunks.load(Relaxed),
    );
    assert_eq!(wrong as u64 + counts.wrong_chunks.load(Relaxed), 0);
}
