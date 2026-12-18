//! Native surface column hook adapter: the mods' `SurfaceColumnHook`s as the engine's. The game
//! hands the surface stage the hooks once at startup; the stage runs one for every column whose
//! biome it named, with the noises it listed looked up in the world's noise table when the world
//! opens. The block snapshot the mod's states are built from is looked up per column, from the
//! placing world's registry, as a feature's is.
use super::native_worldgen::WorkerResources;
use horizon_client::crash::{ModCall, enter_native_mod};
use horizon_world::worldgen::mod_surface::{
    ModSurfaceColumn, ModSurfaceHook, ModSurfaceHooks, install_mod_surface_hooks,
};
use mod_api::{BlockMetadata, BlockState, SurfaceColumnContext, SurfaceColumnHook};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

struct HookAdapter {
    mod_id: &'static str,
    biomes: &'static [Box<str>],
    noises: &'static [Box<str>],
    hook: Arc<dyn SurfaceColumnHook>,
}
impl ModSurfaceHook for HookAdapter {
    fn biomes(&self) -> &[Box<str>] {
        self.biomes
    }
    fn noises(&self) -> &[Box<str>] {
        self.noises
    }
    fn run(&self, column: &mut dyn ModSurfaceColumn) {
        static UNBOUND_WARNED: AtomicBool = AtomicBool::new(false);
        let Ok(worker) = WorkerResources::shared(column.registry()) else {
            if !UNBOUND_WARNED.swap(true, Ordering::Relaxed) {
                log::warn!(
                    "Mod {} surface column hook skipped: the world's mod block states are not bound yet",
                    self.mod_id
                );
            }
            return;
        };
        let mut context = Context {
            column,
            worker: &worker,
        };
        let _call = enter_native_mod(ModCall {
            id: self.mod_id,
            hook: "surface_column",
            part: None,
        });
        self.hook.column(&mut context);
    }
}

/// The engine's column, as a [`SurfaceColumnContext`].
struct Context<'a> {
    column: &'a mut dyn ModSurfaceColumn,
    worker: &'a WorkerResources,
}
impl SurfaceColumnContext for Context<'_> {
    fn metadata(&self) -> &dyn BlockMetadata {
        self.worker.metadata
    }
    fn x(&self) -> i32 {
        self.column.x()
    }
    fn z(&self) -> i32 {
        self.column.z()
    }
    fn surface_y(&self) -> i32 {
        self.column.surface_y()
    }
    fn min_y(&self) -> i32 {
        self.column.min_y()
    }
    fn biome(&self) -> &str {
        self.column.biome()
    }
    fn default_block(&self) -> BlockState {
        self.worker
            .index
            .to_api(self.column.default_block())
            .unwrap_or_else(|_| self.worker.air())
    }
    fn noise(&self, index: usize, x: f64, y: f64, z: f64) -> f64 {
        self.column.noise(index, x, y, z)
    }
    fn is_air(&self, state: BlockState) -> bool {
        self.worker.is_air(state)
    }
    fn block(&mut self, y: i32) -> Option<BlockState> {
        let state = self.column.block(y)?;
        self.worker.index.to_api(state).ok()
    }
    fn set_block(&mut self, y: i32, state: BlockState) -> bool {
        match self.worker.index.to_engine(state) {
            Ok(state) => self.column.set_block(y, state),
            Err(_) => false,
        }
    }
}

fn installed_surface_column_hooks() -> ModSurfaceHooks {
    mod_api::__private::surface_column_hook_declarations()
        .into_iter()
        .map(|declaration| {
            Arc::new(HookAdapter {
                mod_id: declaration.mod_id,
                biomes: declaration.biomes,
                noises: declaration.noises,
                hook: declaration.hook,
            }) as Arc<dyn ModSurfaceHook>
        })
        .collect()
}

/// Hand the surface column hooks the mods registered to the engine, before any world opens.
pub(in crate::game) fn install() {
    if install_mod_surface_hooks(installed_surface_column_hooks()).is_err() {
        log::warn!("Mod surface column hooks already installed; keeping the first table");
    }
}

#[cfg(test)]
#[path = "native_surface_columns/tests.rs"]
mod tests;
