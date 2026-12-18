use super::*;
use crate::game::api_values::install_parts;
use horizon_world::registry::{BlockRegistry, BlockStateId};
use mod_api::{Hooks, ModEntry, Registrar, RegistrationContext};

/// Air and stone, resolved for the mods as the game resolves a world's blocks.
fn registry() -> &'static BlockRegistry {
    let facts = serde_json::json!({
        "states": [
            ["air", true, false, "", {"id":"minecraft:air","properties":{}}],
            ["stone", false, false, "", {"id":"minecraft:stone","properties":{}}]
        ],
        "defaults":{"minecraft:air":0,"minecraft:stone":1}
    });
    let registry: &'static BlockRegistry = Box::leak(Box::new(
        BlockRegistry::from_facts_json(facts.to_string().as_bytes()).unwrap(),
    ));
    crate::game::api_values::resolve_block_definitions(registry).unwrap();
    registry
}

/// The mod's hook: on the column of the dunes, the pillar's height is the first noise's value
/// at the column (scaled to whole blocks above the surface) and it is built of the level's
/// default block over air and water only, as a surface mixin builds it.
struct Pillar;
impl SurfaceColumnHook for Pillar {
    fn column(&self, context: &mut dyn SurfaceColumnContext) {
        let top = context.surface_y();
        let height = context.noise(0, f64::from(context.x()), 0.0, f64::from(context.z())) as i32;
        let default = context.default_block();
        // the first block of the default kind at or below the top ends the search, as the original's walk down
        let mut y = top + height;
        while y >= context.min_y() {
            match context.block(y) {
                Some(state) if state.block() == default.block() => break,
                Some(_) => y -= 1,
                None => return,
            }
        }
        for y in top..top + height {
            if context.block(y).is_some_and(|state| context.is_air(state)) {
                context.set_block(y, default);
            }
        }
    }
}

/// One column of 16 blocks from y -4: stone to y 3, air above.
struct Col {
    blocks: Vec<BlockStateId>,
    registry: &'static BlockRegistry,
    noise: f64,
}
impl ModSurfaceColumn for Col {
    fn registry(&self) -> &'static BlockRegistry {
        self.registry
    }
    fn x(&self) -> i32 {
        3
    }
    fn z(&self) -> i32 {
        -9
    }
    fn surface_y(&self) -> i32 {
        4
    }
    fn min_y(&self) -> i32 {
        -4
    }
    fn biome(&self) -> &str {
        "test:dunes"
    }
    fn default_block(&self) -> BlockStateId {
        self.registry.default_state("minecraft:stone").unwrap()
    }
    fn noise(&self, index: usize, x: f64, _: f64, z: f64) -> f64 {
        // the noise is the point's x + z (-6 here) shifted so the test sees which noise and point came through
        if index == 0 { self.noise + x + z + 6.0 } else { 0.0 }
    }
    fn block(&mut self, y: i32) -> Option<BlockStateId> {
        Some(self.blocks.get((y + 4) as usize).copied().unwrap_or(self.blocks[15]))
    }
    fn set_block(&mut self, y: i32, state: BlockStateId) -> bool {
        match self.blocks.get_mut((y + 4) as usize) {
            Some(slot) => {
                *slot = state;
                true
            }
            None => false,
        }
    }
}

/// The engine finds the mod's hook with the biomes and noise ids it registered with; running it
/// builds the mod's blocks in the engine's state ids through the stage's column, reading the
/// column's facts and noise by the index the mod registered.
#[test]
fn a_registered_hook_runs_through_the_engines_column() {
    struct Registers;
    #[mod_api::__subscriptions]
    impl Hooks for Registers {
        fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
            r.register_surface_column_hook(
                &["test:dunes", "test:sugi"],
                &["test:dune_pillar"],
                Pillar,
            );
        }
    }
    install_parts(&[ModEntry::new("test", Box::new(Registers))]).unwrap();
    let hooks = installed_surface_column_hooks();
    assert_eq!(hooks.len(), 1);
    assert_eq!(
        hooks[0].biomes().iter().map(|b| &**b).collect::<Vec<_>>(),
        ["test:dunes", "test:sugi"]
    );
    assert_eq!(
        hooks[0].noises().iter().map(|b| &**b).collect::<Vec<_>>(),
        ["test:dune_pillar"]
    );
    let registry = registry();
    let (air, stone) = (
        registry.default_state("minecraft:air").unwrap(),
        registry.default_state("minecraft:stone").unwrap(),
    );
    let mut col = Col {
        blocks: (-4..12).map(|y| if y <= 3 { stone } else { air }).collect(),
        registry,
        noise: 3.0,
    };
    hooks[0].run(&mut col);
    // three blocks of the default kind over the surface (the noise read at x 3, z -9 gave 3.0)
    assert_eq!(col.blocks[8..12], [stone, stone, stone, air]);
}

/// Each hook a mod may not register is refused at startup, naming the mod.
#[test]
fn invalid_hooks_refuse_registration() {
    struct Invalid;
    #[mod_api::__subscriptions]
    impl Hooks for Invalid {
        fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
            r.register_surface_column_hook(&[], &[], Pillar);
            r.register_surface_column_hook(&["sugi"], &[], Pillar);
            r.register_surface_column_hook(&["test:sugi"], &["Not A Noise"], Pillar);
            r.register_surface_column_hook(&["test:sugi"], &["test:fine"], Pillar);
        }
    }
    let errors = install_parts(&[ModEntry::new("test", Box::new(Invalid))]).unwrap_err();
    let expected = [
        "test registered a surface column hook for no biome",
        "test registered a surface column hook naming \"sugi\"",
        "test registered a surface column hook naming \"Not A Noise\"",
    ];
    assert_eq!(errors.len(), expected.len(), "{errors:?}");
    for (error, expected) in errors.iter().zip(expected) {
        assert!(error.contains(expected), "{error}");
    }
}
