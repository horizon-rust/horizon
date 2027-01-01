//! World effects compared by tools/test_enchantment_world_parity.py.
use super::block_transform_fixture::{Column, describe, parse};
use horizon_client::{assets::Assets, block_transform, enchantment_particles, items::Items, sculk};
use horizon_client_core::identifier::parse_identifier;
use horizon_core::random::{LegacyRandom, RandomSource};
use horizon_world::loot::PackOverlay;
use serde_json::Value;
use std::{fs, io::Write, path::Path};

pub fn main() -> horizon_client::Result<()> {
    let args: Vec<String> = crate::args().collect();
    let root = Path::new(&args[1]);
    let defaults = horizon_world::item_defaults::read(root)?;
    let items = Items::catalog(root, &PackOverlay::NONE, &defaults)?;
    let assets = Assets::load(root)?;
    let mut out = std::io::BufWriter::new(fs::File::create(&args[3])?);
    let at = [-0.125, 70.875, 8.75];
    for line in fs::read_to_string(&args[2])?.lines() {
        let case: Value = serde_json::from_str(line)?;
        let effect = &case["effect"];
        let mut random = LegacyRandom::new(case["seed"].as_i64().unwrap());
        if effect["type"] == "spawn_particles" {
            let spawn = enchantment_particles::sample(
                effect,
                at,
                [0.125, -0.25, 0.875],
                [0.6, 1.8],
                &mut random,
            )
            .ok_or("invalid particle")?;
            for value in spawn
                .pos
                .into_iter()
                .chain(spawn.delta)
                .chain([f64::from(spawn.speed)])
            {
                write!(out, "{:016x} ", value.to_bits())?;
            }
        } else {
            let old = parse(case["old"].as_str().unwrap());
            let around = Column {
                clicked: old.clone(),
                above: old.clone(),
            };
            let next = block_transform::enchantment_state(
                effect,
                &items,
                &assets.registry,
                |_| None,
                &around,
                &mut random,
            );
            if let Some(new) = next.filter(|new| *new != old) {
                let [x, y, z] = block_transform::effect_position(effect, at).unwrap();
                let event = effect["trigger_game_event"]
                    .as_str()
                    .and_then(parse_identifier)
                    .as_deref()
                    .and_then(sculk::intern)
                    .unwrap_or("-");
                write!(out, "{x},{y},{z} {} {event} ", describe(&new))?;
            } else {
                write!(out, "skip ")?;
            }
        }
        writeln!(out, "{}", random.next_long())?;
    }
    Ok(())
}
