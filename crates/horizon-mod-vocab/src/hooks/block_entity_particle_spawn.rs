//! The `block_entity_particle_spawn` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The mod block entity `entity` at `pos` in `level` needs to spawn custom
    /// particles. `particle_type` is the particle identifier, `count` is the
    /// number of particles to spawn. Fires on the client when a machine needs
    /// to spawn custom particles (smoke from a chimney, sparks from a grinder).
    /// `entity` is read-only.
    #[hook(
        side = "client",
        contract = "listen",
        scope = "block_entity",
        key = "entity",
        neoforge = "none (vanilla BlockEntity has no particle spawn event; NeoForge adds no extension)"
    )]
    fn block_entity_particle_spawn(
        entity: BlockEntityRef,
        pos: [i32; 3],
        level: LevelRef,
        particle_type: &str,
        count: u32,
    );
}
