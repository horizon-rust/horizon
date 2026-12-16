//! Memory probe of the mod-content tables' loaders: one phase after the other on a
//! resource root (a `.horizon-cache/mod-content/<hash>` folder), printing the resident
//! set after each and the process's peak so far. What each phase loaded stays alive
//! (as the game's core tables do), so the rows add up the way the game's load does.
//! Usage: load_probe ROOT [phase,phase,...]  (default: all phases)
extern crate horizon_client_lib as horizon_client;
use serde_json::Value;
use std::{any::Any, path::Path, time::Instant};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn mb(field: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with(field))
                .and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
        })
        .unwrap_or(0)
        / 1024
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let root = args.next().ok_or("usage: load_probe ROOT [phases]")?;
    let only: Option<Vec<String>> = args.next().map(|p| p.split(',').map(str::to_owned).collect());
    let root = Path::new(&root);
    let mut keep: Vec<Box<dyn Any>> = Vec::new();
    let run = |name: &str| only.as_ref().is_none_or(|o| o.iter().any(|p| p == name));
    macro_rules! phase {
        ($name:expr, $body:expr) => {
            if run($name) {
                let before = mb("VmRSS");
                let t = Instant::now();
                let out: Box<dyn Any> = Box::new($body);
                println!(
                    "{:<16} {:>6.1}s  rss {:>5} MB (+{:>5})  peak {:>5} MB",
                    $name,
                    t.elapsed().as_secs_f32(),
                    mb("VmRSS"),
                    mb("VmRSS") as i64 - before as i64,
                    mb("VmHWM")
                );
                keep.push(out);
            }
        };
    }
    println!("{:<16} {:>7}  rss {:>5} MB", "start", "", mb("VmRSS"));
    let (registry, flags) = horizon_world::level::data::load_registry_with_flags(root)?;
    println!("{:<16}          rss {:>5} MB  peak {:>5} MB", "registry", mb("VmRSS"), mb("VmHWM"));
    let registry: &'static _ = Box::leak(Box::new(registry));
    keep.push(Box::new(flags));
    phase!("behaviours_value", {
        horizon_world::json_file::read_behaviours(&root.join("block-behaviours.json"))?
    });
    phase!("block_facts", {
        let behaviours = horizon_world::json_file::read_behaviours(&root.join("block-behaviours.json"))?;
        let r = horizon_items::blocks::BlockFacts::load_with_projection(root, registry, &behaviours, true)?;
        (behaviours, r)
    });
    phase!("model_states", {
        use horizon_client_render::models::catalog::{ModelBlock, ModelBlockFacts};
        let path = root.join("model-states.json");
        let bytes = horizon_world::json_file::read_bytes(&path)?;
        let facts: std::collections::BTreeMap<String, ModelBlock<'_>> =
            horizon_world::json_file::parse(&path, &bytes)?;
        let mut total = 0;
        for block in facts.values() {
            total += block.states().map_err(|e| e.to_string())?.len();
        }
        println!("  ({total} model states decoded block by block)");
        bytes.len()
    });
    phase!("render_defs", {
        let raw: std::collections::BTreeMap<String, Value> =
            horizon_world::json_file::read(&root.join("render-definitions.json"))?;
        raw
    });
    phase!("collision_tables", {
        use horizon_world::{collision::CachedCollisionRegistry, registry::BlockTableFile};
        let mut out = Vec::new();
        for (file, table) in [("cached-collision.nbt", "collision"), ("occlusion.nbt", "occlusion")] {
            let f = BlockTableFile::open(&root.join(file), registry)?;
            out.push(CachedCollisionRegistry::from_table(f.table(table)?)?);
        }
        out
    });
    println!("final: rss {} MB, peak {} MB", mb("VmRSS"), mb("VmHWM"));
    Ok(())
}
