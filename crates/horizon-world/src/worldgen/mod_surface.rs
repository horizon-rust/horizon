//! Surface column hooks a mod registers, handed over once at startup and run by the surface
//! stage for every column whose biome a hook named, right before the stage's own
//! eroded-badlands step (the injection point of a Java mod's mixin into
//! `SurfaceSystem.buildSurface`, as Nature's Spirit's pillars use). Like a mod's feature type it
//! runs on the worldgen worker threads, so it keeps no mutable state and has no `Host`.
//!
//! The noises a hook names are looked up in the world's noise table when the world opens
//! (`RandomState.getOrCreateNoise`: the same definitions and seeding the surface rules use); a
//! hook naming a noise the world doesn't have is skipped, with a warning, and the rest run.
use super::material_extensions::{ExtensionError, MaterialColumn};
use crate::registry::{BlockRegistry, BlockStateId};
use horizon_core::noise::Noise;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

/// A hook's engine side, as the executable's adapter sees it.
pub trait ModSurfaceHook: Send + Sync {
    /// The biomes (namespaced ids) the hook runs in.
    fn biomes(&self) -> &[Box<str>];
    /// The world noises (namespaced ids) the hook reads, in the order [`ModSurfaceColumn::noise`]
    /// indexes them.
    fn noises(&self) -> &[Box<str>];
    /// Run on one column. A panic in it is not caught: it unwinds out of the surface stage, to
    /// the worker's panic policy.
    fn run(&self, column: &mut dyn ModSurfaceColumn);
}

/// One column of the surface stage, as a hook sees it. Once a read fails, reads answer `None`
/// and writes `false`; the failure is the stage's result.
pub trait ModSurfaceColumn {
    /// The block registry the state ids belong to.
    fn registry(&self) -> &'static BlockRegistry;
    /// The column's world X.
    fn x(&self) -> i32;
    /// The column's world Z.
    fn z(&self) -> i32;
    /// The first free Y above the column's `WORLD_SURFACE_WG` heightmap.
    fn surface_y(&self) -> i32;
    /// The lowest block Y of the chunk.
    fn min_y(&self) -> i32;
    /// The column's biome id.
    fn biome(&self) -> &str;
    /// The level's default block.
    fn default_block(&self) -> BlockStateId;
    /// The `index`th noise the hook named at (`x`, `y`, `z`); `0.0` past the list.
    fn noise(&self, index: usize, x: f64, y: f64, z: f64) -> f64;
    /// The block at `y`.
    fn block(&mut self, y: i32) -> Option<BlockStateId>;
    /// Write `state` at `y`.
    fn set_block(&mut self, y: i32, state: BlockStateId) -> bool;
}

/// The installed hooks, in registration order.
pub type ModSurfaceHooks = Vec<Arc<dyn ModSurfaceHook>>;

static MOD_SURFACE_HOOKS: OnceLock<ModSurfaceHooks> = OnceLock::new();

/// Install the process-wide table once; a second installation keeps the first.
pub fn install_mod_surface_hooks(hooks: ModSurfaceHooks) -> Result<(), ModSurfaceHooks> {
    MOD_SURFACE_HOOKS.set(hooks)
}

/// The installed hooks: none until the executable installs the mods'.
pub fn mod_surface_hooks() -> ModSurfaceHooks {
    MOD_SURFACE_HOOKS.get().cloned().unwrap_or_default()
}

struct Resolved {
    hook: Arc<dyn ModSurfaceHook>,
    biomes: BTreeSet<Box<str>>,
    noises: Vec<Arc<dyn Noise>>,
}

/// The hooks of one world, their noises resolved against its noise table.
#[derive(Default)]
pub struct ModSurfaceColumns {
    hooks: Vec<Resolved>,
    env: Option<(BlockStateId, &'static BlockRegistry)>,
}

impl ModSurfaceColumns {
    /// No hooks.
    pub fn none() -> Self {
        Self::default()
    }

    /// `hooks` resolved against the world's `noises` (by full id), its default block and its
    /// block registry. A hook naming a noise the world lacks is left out.
    pub fn resolve(
        hooks: &[Arc<dyn ModSurfaceHook>],
        noises: &BTreeMap<String, Arc<dyn Noise>>,
        default_block: BlockStateId,
        registry: &'static BlockRegistry,
    ) -> Self {
        let mut resolved = Vec::new();
        for hook in hooks {
            let found: Option<Vec<_>> = hook
                .noises()
                .iter()
                .map(|id| noises.get(id.as_ref()).cloned())
                .collect();
            let Some(found) = found else {
                let missing: Vec<&str> = hook
                    .noises()
                    .iter()
                    .filter(|id| !noises.contains_key(id.as_ref()))
                    .map(|id| id.as_ref())
                    .collect();
                log::warn!(
                    "Mod surface column hook skipped: this world has no noise {}",
                    missing.join(", ")
                );
                continue;
            };
            resolved.push(Resolved {
                hook: hook.clone(),
                biomes: hook.biomes().iter().cloned().collect(),
                noises: found,
            });
        }
        Self {
            hooks: resolved,
            env: Some((default_block, registry)),
        }
    }

    /// Whether no hook runs in this world.
    pub fn is_empty(&self) -> bool {
        self.hooks.is_empty()
    }

    /// Whether `possible` accepts the name of any biome a hook runs in: the surface stage asks
    /// with the biomes that can occur around the chunk, so it reads no biome where none can.
    pub fn any_biome(&self, mut possible: impl FnMut(&str) -> bool) -> bool {
        self.hooks
            .iter()
            .flat_map(|hook| hook.biomes.iter())
            .any(|biome| possible(biome))
    }

    /// Whether some hook runs in `biome`.
    pub fn runs_in(&self, biome: &str) -> bool {
        self.hooks.iter().any(|hook| hook.biomes.contains(biome))
    }

    /// Run every hook that names `biome` on the column (`x`, `z`) whose first free Y is
    /// `surface_y`, in registration order. Answers whether one ran.
    pub fn run<C: MaterialColumn>(
        &self,
        column: &mut C,
        biome: &str,
        [x, z]: [i32; 2],
        surface_y: i32,
        min_y: i32,
    ) -> Result<bool, ExtensionError<C::Error>> {
        let Some((default_block, registry)) = self.env else {
            return Ok(false);
        };
        let mut ran = false;
        let mut error = None;
        for hook in &self.hooks {
            if !hook.biomes.contains(biome) {
                continue;
            }
            ran = true;
            let mut view = HookColumn {
                column: &mut *column,
                error: &mut error,
                noises: &hook.noises,
                registry,
                default_block,
                biome,
                x,
                z,
                surface_y,
                min_y,
            };
            hook.hook.run(&mut view);
            if let Some(error) = error.take() {
                return Err(ExtensionError::Column(error));
            }
        }
        Ok(ran)
    }
}

/// The stage's column behind the object-safe [`ModSurfaceColumn`].
struct HookColumn<'a, C: MaterialColumn> {
    column: &'a mut C,
    error: &'a mut Option<C::Error>,
    noises: &'a [Arc<dyn Noise>],
    registry: &'static BlockRegistry,
    default_block: BlockStateId,
    biome: &'a str,
    x: i32,
    z: i32,
    surface_y: i32,
    min_y: i32,
}
impl<C: MaterialColumn> ModSurfaceColumn for HookColumn<'_, C> {
    fn registry(&self) -> &'static BlockRegistry {
        self.registry
    }
    fn x(&self) -> i32 {
        self.x
    }
    fn z(&self) -> i32 {
        self.z
    }
    fn surface_y(&self) -> i32 {
        self.surface_y
    }
    fn min_y(&self) -> i32 {
        self.min_y
    }
    fn biome(&self) -> &str {
        self.biome
    }
    fn default_block(&self) -> BlockStateId {
        self.default_block
    }
    fn noise(&self, index: usize, x: f64, y: f64, z: f64) -> f64 {
        self.noises
            .get(index)
            .map_or(0.0, |noise| f64::from(noise.get3(x, y, z)))
    }
    fn block(&mut self, y: i32) -> Option<BlockStateId> {
        if self.error.is_some() {
            return None;
        }
        match self.column.block(y) {
            Ok(state) => Some(state),
            Err(error) => {
                *self.error = Some(error);
                None
            }
        }
    }
    fn set_block(&mut self, y: i32, state: BlockStateId) -> bool {
        if self.error.is_some() {
            return false;
        }
        match self.column.set_block(y, state) {
            Ok(()) => true,
            Err(error) => {
                *self.error = Some(error);
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_core::noise::NanRange;
    use std::sync::Mutex;

    #[derive(Debug)]
    struct Const(f32);
    impl Noise for Const {
        fn range(&self) -> Result<[f32; 2], NanRange> {
            Ok([self.0; 2])
        }
        fn get2(&self, _: f64, _: f64) -> f32 {
            self.0
        }
        fn get3(&self, x: f64, y: f64, z: f64) -> f32 {
            self.0 + (x + y + z) as f32
        }
    }

    fn registry() -> &'static BlockRegistry {
        Box::leak(Box::new(
            BlockRegistry::from_facts_json(
                br#"{"states":[["air",true,false,"","minecraft:air"],["stone",false,false,"","minecraft:stone"],["sand",false,false,"","minecraft:sand"]],"defaults":{"minecraft:air":0,"minecraft:stone":1,"minecraft:sand":2}}"#
                    .as_slice(),
            )
            .unwrap(),
        ))
    }
    const AIR: BlockStateId = BlockStateId(0);
    const STONE: BlockStateId = BlockStateId(1);
    const SAND: BlockStateId = BlockStateId(2);

    /// A column of 16 blocks from y -4: stone to y 3, air above; reads at or above `fails_at`
    /// fail.
    struct Col {
        blocks: Vec<BlockStateId>,
        fails_at: i32,
    }
    impl Col {
        fn new() -> Self {
            let blocks = (-4..12).map(|y| if y <= 3 { STONE } else { AIR }).collect();
            Self {
                blocks,
                fails_at: i32::MAX,
            }
        }
    }
    impl MaterialColumn for Col {
        type Error = String;
        fn block(&mut self, y: i32) -> Result<BlockStateId, String> {
            if y >= self.fails_at {
                return Err(format!("read at {y}"));
            }
            Ok(self.blocks.get((y + 4) as usize).copied().unwrap_or(AIR))
        }
        fn set_block(&mut self, y: i32, state: BlockStateId) -> Result<(), String> {
            if let Some(slot) = self.blocks.get_mut((y + 4) as usize) {
                *slot = state;
            }
            Ok(())
        }
        fn is_air(&self, state: BlockStateId) -> bool {
            state == AIR
        }
        fn same_block(&self, left: BlockStateId, right: BlockStateId) -> bool {
            left == right
        }
    }

    /// Runs in `biomes`, reads the noises `names`, and writes the level's default block over the
    /// two blocks from the column's surface up; notes what it saw.
    struct Pillar {
        biomes: Vec<Box<str>>,
        names: Vec<Box<str>>,
        seen: Mutex<Vec<String>>,
    }
    impl Pillar {
        fn new(biomes: &[&str], names: &[&str]) -> Arc<Self> {
            Arc::new(Self {
                biomes: biomes.iter().map(|b| (*b).into()).collect(),
                names: names.iter().map(|n| (*n).into()).collect(),
                seen: Mutex::new(Vec::new()),
            })
        }
    }
    impl ModSurfaceHook for Pillar {
        fn biomes(&self) -> &[Box<str>] {
            &self.biomes
        }
        fn noises(&self) -> &[Box<str>] {
            &self.names
        }
        fn run(&self, column: &mut dyn ModSurfaceColumn) {
            let top = column.surface_y();
            let n0 = column.noise(0, 1.0, 2.0, 3.0);
            let n1 = column.noise(1, 0.0, 0.0, 0.0);
            let n9 = column.noise(9, 1.0, 1.0, 1.0);
            let below = column.block(top - 1);
            self.seen.lock().unwrap().push(format!(
                "{},{} top {top} min {} {} default {:?} n0 {} n1 {} n9 {} below {:?}",
                column.x(),
                column.z(),
                column.min_y(),
                column.biome(),
                column.default_block(),
                n0,
                n1,
                n9,
                below,
            ));
            let default = column.default_block();
            for y in top..top + 2 {
                column.set_block(y, default);
            }
        }
    }

    fn world_noises() -> BTreeMap<String, Arc<dyn Noise>> {
        BTreeMap::from([
            ("test:a".to_owned(), Arc::new(Const(0.5)) as Arc<dyn Noise>),
            ("test:b".to_owned(), Arc::new(Const(-2.0)) as Arc<dyn Noise>),
        ])
    }

    /// A hook runs only in the biomes it named, with the column's coordinates, first free Y,
    /// biome, the level's default block and the world's noises by the order it listed them;
    /// its writes land in the column.
    #[test]
    fn a_hook_runs_in_its_biomes_with_the_columns_facts() {
        let pillar = Pillar::new(&["test:sugi", "test:dunes"], &["test:b", "test:a"]);
        let hooks: ModSurfaceHooks = vec![pillar.clone()];
        let columns = ModSurfaceColumns::resolve(&hooks, &world_noises(), SAND, registry());
        assert!(!columns.is_empty());
        assert!(columns.runs_in("test:dunes") && !columns.runs_in("test:plains"));

        let mut col = Col::new();
        assert!(!columns.run(&mut col, "test:plains", [5, -7], 4, -4).unwrap());
        assert_eq!(col.blocks[8..10], [AIR, AIR]);
        assert!(pillar.seen.lock().unwrap().is_empty());

        assert!(columns.run(&mut col, "test:sugi", [5, -7], 4, -4).unwrap());
        // the default block (sand here) written at y 4 and 5
        assert_eq!(col.blocks[8..11], [SAND, SAND, AIR]);
        // noise 0 is test:b (-2 + 1 + 2 + 3), noise 1 is test:a (0.5), past the list 0.0
        assert_eq!(
            *pillar.seen.lock().unwrap(),
            ["5,-7 top 4 min -4 test:sugi default BlockStateId(2) n0 4 n1 0.5 n9 0 below Some(BlockStateId(1))"]
        );
    }

    /// The surface stage asks which hook biomes can occur around a chunk before it reads any biome.
    #[test]
    fn the_stage_can_ask_whether_any_hook_biome_may_occur() {
        let hooks: ModSurfaceHooks = vec![Pillar::new(&["test:sugi"], &[]), Pillar::new(&["test:dunes"], &[])];
        let columns = ModSurfaceColumns::resolve(&hooks, &world_noises(), STONE, registry());
        let mut asked = Vec::new();
        assert!(columns.any_biome(|name| {
            asked.push(name.to_owned());
            name == "test:dunes"
        }));
        assert_eq!(asked, ["test:sugi", "test:dunes"]);
        assert!(!columns.any_biome(|_| false));
        assert!(!ModSurfaceColumns::none().any_biome(|_| true));
        assert!(ModSurfaceColumns::none().is_empty());
    }

    /// A hook naming a noise the world lacks is left out, the others still run, in
    /// registration order.
    #[test]
    fn a_hook_with_a_missing_noise_is_skipped_and_the_others_run_in_order() {
        let missing = Pillar::new(&["test:sugi"], &["test:a", "test:nope"]);
        let first = Pillar::new(&["test:sugi"], &["test:a"]);
        let second = Pillar::new(&["test:sugi"], &[]);
        let hooks: ModSurfaceHooks = vec![first.clone(), missing.clone(), second.clone()];
        let columns = ModSurfaceColumns::resolve(&hooks, &world_noises(), STONE, registry());
        let mut col = Col::new();
        assert!(columns.run(&mut col, "test:sugi", [0, 0], 4, -4).unwrap());
        assert_eq!(first.seen.lock().unwrap().len(), 1);
        assert_eq!(second.seen.lock().unwrap().len(), 1);
        assert!(missing.seen.lock().unwrap().is_empty());
    }

    /// A failed read ends the hook's view of the column and is the stage's error.
    #[test]
    fn a_failed_read_is_the_stages_error_and_later_writes_are_refused() {
        let pillar = Pillar::new(&["test:sugi"], &[]);
        let hooks: ModSurfaceHooks = vec![pillar.clone()];
        let columns = ModSurfaceColumns::resolve(&hooks, &world_noises(), STONE, registry());
        let mut col = Col::new();
        col.fails_at = 3;
        let result = columns.run(&mut col, "test:sugi", [0, 0], 4, -4);
        assert!(
            matches!(result, Err(ExtensionError::Column(ref e)) if e == "read at 3"),
            "{result:?}"
        );
        // the hook's writes after the failed read were refused
        assert_eq!(col.blocks[8..10], [AIR, AIR]);
    }
}
