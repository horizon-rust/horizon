//! Native tree decorator type adapter: the mods' `TreeDecoratorType`s as the engine's. The game
//! decodes each decorator's config against the type's schema, running no mod code; the mod's code
//! runs only to place, and the worker block snapshot it needs is looked up then, from the placing
//! world's registry.
use super::native_worldgen::WorkerResources;
use horizon_client::crash::{ModCall, ModGuard, enter_native_mod};
use horizon_world::worldgen::mod_features::{
    ModTreeDecorator, ModTreeDecoratorType, ModTreeDecoratorTypes,
    ModTreeDecoratorWorld, install_mod_tree_decorator_types,
};
use mod_api::{
    BlockKey, BlockMetadata, BlockState, DatapackEntry, DatapackField, TreeDecoratorContext,
    TreeDecoratorType, feature::RandomSource,
};
use std::sync::Arc;

/// Who a call into a type's code belongs to: a panic in it is not caught and takes the game's
/// crash path, whose report names the mod, the method and the type.
#[derive(Clone, Copy)]
struct Owner {
    mod_id: &'static str,
    id: &'static str,
}
impl Owner {
    fn enter(self, hook: &'static str) -> ModGuard {
        enter_native_mod(ModCall {
            id: self.mod_id,
            hook,
            part: Some(self.id),
        })
    }
}

struct TypeAdapter {
    owner: Owner,
    config: Arc<[DatapackField]>,
    decorator_type: Arc<dyn TreeDecoratorType>,
}
impl ModTreeDecoratorType for TypeAdapter {
    fn decode(&self, json: &str) -> Result<Arc<dyn ModTreeDecorator>, String> {
        let config = mod_api::__private::decode_feature_config(&self.config, json)
            .map_err(|error| format!("config: {error:?}"))?;
        Ok(Arc::new(DecoratorAdapter {
            owner: self.owner,
            config,
            decorator_type: self.decorator_type.clone(),
        }))
    }
}

struct DecoratorAdapter {
    owner: Owner,
    config: DatapackEntry,
    decorator_type: Arc<dyn TreeDecoratorType>,
}
impl ModTreeDecorator for DecoratorAdapter {
    fn place(
        &self,
        world: &mut dyn ModTreeDecoratorWorld,
        logs: &[[i32; 3]],
        leaves: &[[i32; 3]],
        roots: &[[i32; 3]],
    ) -> Result<(), String> {
        // Looked up per placement, not at decode: the registry's snapshot is bound when its
        // block definitions resolve, which can come after worldgen data first loads.
        let registry = world
            .registry()
            .ok_or("the placing world has no block registry")?;
        let worker = WorkerResources::shared(registry)
            .map_err(|_| "the placing world's mod block states are not bound yet")?;
        let mut context = Placing {
            world,
            worker: &worker,
            config: &self.config,
        };
        let _call = self.owner.enter("place");
        self.decorator_type
            .place(&mut context, logs, leaves, roots)
            .map_err(|error| error.to_string())
    }
}

/// The engine's tree world, as a [`TreeDecoratorContext`]. The tree's random is the world's own
/// draws, so the context is its own [`RandomSource`].
struct Placing<'a> {
    world: &'a mut dyn ModTreeDecoratorWorld,
    worker: &'a WorkerResources,
    config: &'a DatapackEntry,
}
impl RandomSource for Placing<'_> {
    fn next_int(&mut self) -> i32 {
        self.world.next_int()
    }
    fn next_int_bound(&mut self, bound: i32) -> i32 {
        self.world.next_int_bound(bound)
    }
    fn next_long(&mut self) -> i64 {
        self.world.next_long()
    }
    fn next_boolean(&mut self) -> bool {
        self.world.next_boolean()
    }
    fn next_float(&mut self) -> f32 {
        self.world.next_float()
    }
    fn next_double(&mut self) -> f64 {
        self.world.next_double()
    }
    fn next_gaussian(&mut self) -> f64 {
        self.world.next_gaussian()
    }
}
impl TreeDecoratorContext for Placing<'_> {
    fn metadata(&self) -> &dyn BlockMetadata {
        self.worker.metadata
    }
    fn config(&self) -> &DatapackEntry {
        self.config
    }
    fn random(&mut self) -> &mut dyn RandomSource {
        self
    }
    fn is_air(&mut self, pos: [i32; 3]) -> bool {
        self.world.is_air(pos)
    }
    fn block(&mut self, pos: [i32; 3]) -> Option<BlockState> {
        let state = self.world.block(pos)?;
        self.worker.index.to_api(state).ok()
    }
    fn set_block(&mut self, pos: [i32; 3], state: BlockState) -> bool {
        let Ok(state) = self.worker.index.to_engine(state) else {
            return false;
        };
        self.world.set_block(pos, state)
    }
    fn state(&self, block: BlockKey) -> BlockState {
        self.worker.state(block)
    }
    fn state_with(&self, block: BlockKey, properties: &[(&str, &str)]) -> BlockState {
        match self.world.registry() {
            Some(registry) => self.worker.state_with(registry, block, properties),
            None => self.worker.state(block),
        }
    }
}

fn installed_tree_decorator_types() -> ModTreeDecoratorTypes {
    mod_api::__private::tree_decorator_type_declarations()
        .into_iter()
        .map(|declaration| {
            let adapter = TypeAdapter {
                owner: Owner {
                    mod_id: declaration.mod_id,
                    id: declaration.id,
                },
                config: declaration.config,
                decorator_type: declaration.decorator_type,
            };
            (
                declaration.id.to_owned(),
                Arc::new(adapter) as Arc<dyn ModTreeDecoratorType>,
            )
        })
        .collect()
}

/// Hand the tree decorator types the mods registered to the engine, before any world opens.
pub(in crate::game) fn install() {
    if install_mod_tree_decorator_types(installed_tree_decorator_types()).is_err() {
        log::warn!("Mod tree decorator types already installed; keeping the first table");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::api_values::install_parts;
    use horizon_world::registry::{BlockRegistry, BlockStateId};
    use horizon_world::worldgen::mod_features::ModFeatureRandom;
    use mod_api::{
        DatapackFieldKind, DatapackValue, FeatureError, Hooks, ModEntry, Registrar,
        RegistrationContext,
    };

    /// `{"type": "test:cap", "chance": c}`: with the draw below `chance` (a percentage), a block
    /// above the lowest log when that cell is air, the cell's block read through the context.
    struct Cap {
        block: BlockKey,
    }
    fn cap_config() -> Vec<DatapackField> {
        vec![DatapackField::required(
            "chance",
            DatapackFieldKind::Int { min: 0, max: 100 },
        )]
    }
    impl TreeDecoratorType for Cap {
        fn place(
            &self,
            context: &mut dyn TreeDecoratorContext,
            logs: &[[i32; 3]],
            _: &[[i32; 3]],
            _: &[[i32; 3]],
        ) -> Result<(), FeatureError> {
            let Some(DatapackValue::Int(chance)) = context.config().get("chance").cloned() else {
                return Ok(());
            };
            let Some(log) = logs.first().copied() else {
                return Ok(());
            };
            if context.random().next_int_bound(100) >= chance as i32 {
                return Ok(());
            }
            let above = [log[0], log[1] + 1, log[2]];
            if context.is_air(above) {
                let state = context.state(self.block);
                context.set_block(above, state);
            }
            Ok(())
        }
    }

    /// Air everywhere, a recorded write list, and a random whose bounded draws are always `draw`.
    struct Tree {
        registry: &'static BlockRegistry,
        draw: i32,
        writes: Vec<([i32; 3], BlockStateId)>,
    }
    impl ModFeatureRandom for Tree {
        fn next_int(&mut self) -> i32 {
            self.draw
        }
        fn next_int_bound(&mut self, _: i32) -> i32 {
            self.draw
        }
        fn next_long(&mut self) -> i64 {
            0
        }
        fn next_float(&mut self) -> f32 {
            0.0
        }
        fn next_double(&mut self) -> f64 {
            0.0
        }
        fn next_boolean(&mut self) -> bool {
            false
        }
        fn next_gaussian(&mut self) -> f64 {
            0.0
        }
    }
    impl ModTreeDecoratorWorld for Tree {
        fn registry(&self) -> Option<&BlockRegistry> {
            Some(self.registry)
        }
        fn block(&mut self, _: [i32; 3]) -> Option<BlockStateId> {
            self.registry.default_state("minecraft:air")
        }
        fn is_air(&mut self, _: [i32; 3]) -> bool {
            true
        }
        fn set_block(&mut self, position: [i32; 3], state: BlockStateId) -> bool {
            self.writes.push((position, state));
            true
        }
    }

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

    /// The engine finds the mod's decorator type under its namespaced id; the decoded decorator
    /// reads its config, draws from the tree's random and writes the mod's block through the
    /// tree's world, in the engine's state ids.
    #[test]
    fn a_registered_decorator_type_decodes_and_places_through_the_tree_world() {
        struct Registers;
        #[mod_api::__subscriptions]
        impl Hooks for Registers {
            fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
                let block = r.block_key("minecraft:stone");
                r.register_tree_decorator_type("cap", cap_config(), Cap { block });
            }
        }
        install_parts(&[ModEntry::new("test", Box::new(Registers))]).unwrap();
        let types = installed_tree_decorator_types();
        let cap = types["test:cap"]
            .decode(r#"{"type":"test:cap","chance":50}"#)
            .unwrap();
        let registry = registry();
        let stone = registry.default_state("minecraft:stone").unwrap();
        // A draw under the chance places the block above the lowest log.
        let mut tree = Tree {
            registry,
            draw: 10,
            writes: Vec::new(),
        };
        cap.place(&mut tree, &[[3, 64, 3], [3, 65, 3]], &[], &[]).unwrap();
        assert_eq!(tree.writes, [([3, 65, 3], stone)]);
        // A draw over it places nothing.
        let mut tree = Tree {
            registry,
            draw: 90,
            writes: Vec::new(),
        };
        cap.place(&mut tree, &[[3, 64, 3]], &[], &[]).unwrap();
        assert!(tree.writes.is_empty());
        // A config the schema refuses leaves the decorator undecoded, naming the field.
        let refused = |json: &str| types["test:cap"].decode(json).err().unwrap_or_default();
        assert!(refused(r#"{"type":"test:cap","chance":500}"#).contains("chance"));
        assert!(refused(r#"{"type":"test:cap"}"#).contains("MissingField"));
        assert!(refused(r#"{"type":"test:cap","chance":1,"x":2}"#).contains("UnknownField"));
    }

    /// Each type a mod may not register is refused at startup, naming the mod.
    #[test]
    fn invalid_decorator_types_refuse_registration() {
        struct Invalid;
        #[mod_api::__subscriptions]
        impl Hooks for Invalid {
            fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
                let block = r.block_key("minecraft:stone");
                r.register_tree_decorator_type("cap", cap_config(), Cap { block });
                r.register_tree_decorator_type("cap", cap_config(), Cap { block });
                r.register_tree_decorator_type("other:cap", cap_config(), Cap { block });
                let typed = vec![DatapackField::required(
                    "type",
                    DatapackFieldKind::Int { min: 0, max: 1 },
                )];
                r.register_tree_decorator_type("typed", typed, Cap { block });
            }
        }
        let errors = install_parts(&[ModEntry::new("test", Box::new(Invalid))]).unwrap_err();
        let expected = [
            "test registered tree decorator type test:cap twice",
            "test declares \"other:cap\" in unowned namespace \"other\"",
            "test registered tree decorator type test:typed with a config field named",
        ];
        assert_eq!(errors.len(), expected.len(), "{errors:?}");
        for (error, expected) in errors.iter().zip(expected) {
            assert!(error.contains(expected), "{error}");
        }
    }
}
