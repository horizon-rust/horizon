// game-module-visibility: pub(crate)
//! The engine side of `mirror`: the callback every template placement mirrors its states
//! through before `rotate` turns them, asking the parts of each state's block as `rotate` does.
use super::native_rotate;
use horizon_world::registry::BlockStateId as EngineState;
use horizon_world::worldgen::structure::Mirror;
use mod_api::{HookId, StructureMirror};

/// The engine's `mirror` callback: the state the parts of `state`'s block answer at `pos` for
/// `state` mirrored by `mirror`, starting from the game's `table`.
pub(crate) fn mirror(
    state: EngineState,
    pos: [i32; 3],
    mirror: Mirror,
    table: EngineState,
) -> EngineState {
    let mirror = match mirror {
        Mirror::None => StructureMirror::None,
        Mirror::LeftRight => StructureMirror::LeftRight,
        Mirror::FrontBack => StructureMirror::FrontBack,
    };
    native_rotate::ask(HookId::Mirror, "mirror", state, table, |host, asked, out| {
        mod_api::world::rotation::native_mirror(host, asked, pos, mirror, out);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::native_entity_refs::tests::with_game;
    use crate::game::native_worldgen_parts;
    use horizon_world::native_load_context::{DataLoadOrigin, LoadContext, LoadInputs};
    use horizon_world::registry::BlockRegistry;
    use mod_api::{BlockPart, BlockState, Hooks, MirrorEvent, ModEntry, Mods, WorldgenHost};
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex, PoisonError};

    /// What the furnace's part was asked with.
    static ASKED: Mutex<Vec<(BlockState, [i32; 3], StructureMirror)>> = Mutex::new(Vec::new());

    /// A furnace that faces east once mirrored.
    struct East;
    #[mod_api::horizon_part]
    impl BlockPart for East {
        fn mirror(&self, context: &dyn WorldgenHost, event: &mut MirrorEvent<'_>) {
            ASKED
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((event.state, event.pos, event.mirror));
            *event.mirrored = context
                .state_with_property(event.state, "facing", "east")
                .unwrap();
        }
    }
    /// The state of another block the smoker's part answers.
    static OTHER: Mutex<Option<BlockState>> = Mutex::new(None);
    /// A smoker's part answering a state of another block.
    struct Stone;
    #[mod_api::horizon_part]
    impl BlockPart for Stone {
        fn mirror(&self, _: &dyn WorldgenHost, event: &mut MirrorEvent<'_>) {
            *event.mirrored = OTHER
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .unwrap();
        }
    }
    /// A lectern's part that panics.
    struct Panics;
    #[mod_api::horizon_part]
    impl BlockPart for Panics {
        fn mirror(&self, _: &dyn WorldgenHost, _: &mut MirrorEvent<'_>) {
            panic!("a part that panics");
        }
    }
    struct Mirrors;
    #[mod_api::__subscriptions]
    impl Hooks for Mirrors {
        fn register(&self, r: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
            let furnace = r.block_key("minecraft:furnace");
            r.block_part(furnace, East);
            let smoker = r.block_key("minecraft:smoker");
            r.block_part(smoker, Stone);
            let lectern = r.block_key("minecraft:lectern");
            r.block_part(lectern, Panics);
        }
    }

    /// `name` facing `facing`.
    fn facing(registry: &BlockRegistry, name: &str, facing: &str) -> EngineState {
        let default = registry.default_state(name).unwrap();
        crate::game::native_hooks::with_property(registry, default, "facing", facing).unwrap()
    }

    #[test]
    #[ignore = "daily"]
    fn a_part_mirrors_its_block_as_a_template_places_it() {
        let _publishing = native_worldgen_parts::PUBLISHING
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mods: Mods = vec![ModEntry::new("mirrors", Box::new(Mirrors))].into();
        crate::game::api_values::install_parts(&mods).unwrap();
        mod_platform::testing::with_mods(mods, || {
            with_game(|game| {
                let registry = game.pack.assets.registry;
                let transforms = game.state_transforms().unwrap();
                // A server resolves its parts against its tags and publishes them.
                game.options.dedicated = Some(Vec::new());
                game.resolve_parts().unwrap();
                let index = native_worldgen_parts::index().unwrap();
                *OTHER.lock().unwrap_or_else(PoisonError::into_inner) = index
                    .to_api(registry.default_state("minecraft:stone").unwrap())
                    .ok();
                let root = std::env::temp_dir().join("horizon-mirror-no-settings");
                let load = LoadContext::new(
                    DataLoadOrigin::ServerDataLoad,
                    Arc::new(LoadInputs::new(BTreeMap::new(), root)),
                    [],
                );
                horizon_world::native_worldgen_hooks::publish_context(Arc::new(
                    load.worldgen_context([]),
                ));
                // `/place template … none left_right`: LEFT_RIGHT turns north to south.
                let place = |name: &str| {
                    let state = facing(registry, name, "north");
                    let table = transforms.mirror(state, Mirror::LeftRight);
                    mirror(state, [4, 64, 2], Mirror::LeftRight, table)
                };
                // No part answers for the blast furnace: the game's own mirror.
                assert_eq!(
                    place("minecraft:blast_furnace"),
                    facing(registry, "minecraft:blast_furnace", "south")
                );
                assert_eq!(
                    place("minecraft:furnace"),
                    facing(registry, "minecraft:furnace", "east")
                );
                let asked = ASKED.lock().unwrap_or_else(PoisonError::into_inner).clone();
                let north = index
                    .to_api(facing(registry, "minecraft:furnace", "north"))
                    .unwrap();
                assert_eq!(asked, [(north, [4, 64, 2], StructureMirror::LeftRight)]);
                // A state of another block, and a panicking part, keep the game's state.
                for name in ["minecraft:smoker", "minecraft:lectern"] {
                    assert_eq!(place(name), facing(registry, name, "south"));
                }
            });
        });
    }
}
