//! Code-defined particle providers, as a client mod registers them in `register_particle_providers`
//! (NeoForge's `RegisterParticleProvidersEvent` and `ParticleProvider`).
//!
//! A provider owns one of the mod's own particle types, named as `ParticleOptions::named` names it
//! (`mymod:spark`). The particle is built as a declarative one is (the sprite set and the
//! `horizon:behaviour` of `assets/<namespace>/particles/<path>.json` give its spawn values) and the
//! provider then moves it every tick. The game resolves a type's provider once, when the particle
//! sprite sets load, so a tick goes to the provider that owns the particle and to no other.
use std::{collections::BTreeMap, sync::Arc};

/// One particle of a provider's type, as its tick reads and writes it: the fields of vanilla's
/// `Particle` a `tick` moves. Plain numbers, so a tick allocates nothing, and one value for
/// native and wasm mods alike.
#[derive(Clone, Debug, PartialEq)]
// exhaustive: the game builds it for each tick and a mod only edits its fields
#[derive(horizon_mod_api_macros::Wire)]
pub struct ModParticle {
    /// `Particle.x/y/z`: the position now. A tick moves the particle by writing it.
    pub position: [f64; 3],
    /// `Particle.xo/yo/zo`: where it was a tick ago, which a frame interpolates from. The game
    /// sets it to `position` before each tick; a tick that teleports the particle sets it too.
    pub previous: [f64; 3],
    /// `Particle.xd/yd/zd`: the velocity the spawn gave it (the declared one, or the spawn
    /// call's). The game applies no vanilla motion to a provider's particle, so a tick moves
    /// `position` by it, or not.
    pub velocity: [f64; 3],
    /// `Particle.age`, the ticks this particle has run: 1 on its first tick. The game advances it
    /// before each tick.
    pub age: i32,
    /// `Particle.lifetime`: the particle expires on the tick after `age` reaches it. A tick may
    /// change it.
    pub lifetime: i32,
    /// `SingleQuadParticle.quadSize`: the billboard's half-width in blocks.
    pub size: f32,
    /// `Particle.rCol/gCol/bCol/alpha`, each 0 to 1.
    pub rgba: [f32; 4],
    /// The sprite drawn, an index in the sprite set `particles/<path>.json` lists (the last one
    /// when it is past the list).
    pub frame: u32,
    /// `Particle.remove()`: set it to expire the particle before its lifetime is up.
    pub removed: bool,
    /// Four numbers that stay with this particle from one tick to the next, zero when it
    /// spawns.
    pub state: [f64; 4],
    /// How bright the quad is drawn: none for the world's light at its position (vanilla's
    /// default `getLightCoords`), `Some(n)` for at least block light `n` (0 to 15) there, and
    /// `Some(15)` for full bright, vanilla's `getLightCoords` returning 240 (a firefly, a spark,
    /// an amethyst sparkle).
    pub light: Option<u8>,
    /// How the quad turns: toward the camera by default.
    pub facing: ParticleFacing,
    /// `Particle.roll`, in radians: the quad turned about its facing axis (about the up axis for
    /// `Flat`). The game keeps the last tick's roll to interpolate a frame from.
    pub roll: f32,
    /// `Particle.hasPhysics`: the tick's move from `previous` to `position` is cut short by the
    /// blocks' collision shapes (`Entity.collideBoundingBox`, a box as wide and tall as the
    /// particle's declared size), as vanilla moves a particle that has physics. A velocity
    /// component that was blocked is zeroed. A provider that sets it also decides the gravity
    /// and friction itself, as the game applies none.
    pub physics: bool,
    /// `Particle.onGround`: the last move with physics came down on a block. Read-only: the game
    /// writes it, a provider's write is ignored.
    pub on_ground: bool,
    /// The quad's height as a multiple of its width: 1 for the square billboard, 2 for a quad
    /// stretched to twice its height (the small chimney push of Steam 'n' Rails). The width is
    /// still `size`; the stretch runs along the quad's own up axis, about its centre. 0 to 16;
    /// a value that is not finite removes the particle, as a bad `size` does.
    pub stretch: f32,
    /// Further quads drawn with this particle's sprite, light, roll and stretch (a thicker puff
    /// of smoke is the particle and two smaller, fainter copies shifted along the view axis).
    /// At most four; the rest are dropped, and so is an entry with a value that is
    /// not finite. Empty when the particle spawns.
    pub extra: Vec<ParticleExtraQuad>,
}

/// One more quad of a particle (`ModParticle::extra`): the particle's own quad shifted, scaled
/// and made fainter.
#[derive(Clone, Copy, Debug, PartialEq)]
// exhaustive: a plain value a mod builds with a literal and the game reads
#[derive(horizon_mod_api_macros::Wire)]
pub struct ParticleExtraQuad {
    /// Where the quad's centre lies from the particle's, in the camera's space (x right, y up, z
    /// along the view axis) and in multiples of the particle's `size`, so it grows and shrinks
    /// with the particle.
    pub offset: [f32; 3],
    /// The quad's size as a multiple of the particle's own (0 to 16).
    pub scale: f32,
    /// What the particle's alpha is multiplied by for this quad (0 to 1).
    pub alpha: f32,
}

/// How a provider's particle quad is turned (`ModParticle::facing`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
// exhaustive: a closed set the game matches without a wildcard
#[derive(horizon_mod_api_macros::Wire)]
pub enum ParticleFacing {
    /// Faces the camera (vanilla's billboard).
    #[default]
    Billboard,
    /// Faces the camera turning around the vertical axis only.
    AroundY,
    /// Lies flat on the horizontal plane, its face up (ripples, rings on the ground, slime and egg
    /// splats); `roll` turns it about the up axis.
    Flat,
    /// Stands along its velocity, facing the camera around it (a spark streak).
    Movement,
    /// Fixed in the world's axes, its front facing south.
    Fixed,
}

/// The fluid in a block (`FluidState`), as a provider's tick reads it.
#[derive(Clone, Debug, PartialEq)]
// exhaustive: the game builds it for each read and a mod only reads its fields
#[derive(horizon_mod_api_macros::Wire)]
pub struct ParticleFluid {
    /// The fluid's name: `minecraft:water`, `minecraft:lava`, or `modded` for a mod's fluid.
    pub name: String,
    /// `FluidState.getHeight`: how far the fluid fills the block, 0 to 1 (1 when the same fluid
    /// stands above it).
    pub height: f32,
    /// `FluidState.isSource`.
    pub source: bool,
}

/// The client's level as a particle provider's tick reads it (`ParticleProvider::tick_in_world`):
/// the block and the fluid at a position, as of this client tick. Reads only. A block in an
/// unloaded chunk reads as air.
pub trait ParticleWorld {
    /// The name of the block at `pos` (`minecraft:water_cauldron`); air where no chunk is loaded
    /// (`minecraft:air`), empty for a state the game has no name for.
    fn block_name(&self, pos: [i32; 3]) -> String;
    /// One block state property at `pos` (`level` of a cauldron, `lit` of a campfire) as its
    /// name (`3`, `true`); None when the block has no such property, and when this engine
    /// build did not give the particle engine the block registry (a test scene).
    fn block_property(&self, pos: [i32; 3], key: &str) -> Option<String>;
    /// The fluid in the block at `pos` (`Level.getFluidState`): None where there is none. A
    /// waterlogged block reads as water.
    fn fluid(&self, pos: [i32; 3]) -> Option<ParticleFluid>;
}

/// A mod's particle provider: NeoForge's `ParticleProvider`, held by the game for every particle
/// of its type. Particles of a type share one provider, so per-particle data lives in
/// [`ModParticle::state`], not in the provider.
///
/// A tick has no `Host` and no level: the engine ticks particles inside the render crate, which
/// reaches no gameplay. A provider that needs the world reads it in a hook and keeps what it read.
pub trait ParticleProvider: Send + Sync + 'static {
    /// `Particle.tick` with a read of the client's level: what the game calls. The default
    /// ignores `world` and runs [`tick`](Self::tick), so a provider that does not read the
    /// world implements `tick` alone. A provider that does (a drip that lands on a cauldron or
    /// in a fluid, a particle that dies on a hot block) overrides this and still implements
    /// `tick` (which the game never calls then). Reads only: it spawns nothing and plays
    /// nothing, as `tick` does not; a provider that has to spawn something notes it and
    /// spawns it from a hook on the next client tick.
    fn tick_in_world(&self, particle: &mut ModParticle, world: &dyn ParticleWorld) {
        let _ = world;
        self.tick(particle);
    }
    /// `Particle.tick`: advance `particle` by one tick. The game has set `previous` and `age`
    /// already and expires the particle once `age` passes `lifetime`; the tick sets `position`,
    /// `frame`, `size`, `rgba`, `lifetime` and `removed`. A number that is not finite expires the
    /// particle.
    fn tick(&self, particle: &mut ModParticle);
}

/// The particle provider registry `register_particle_providers` hands out: NeoForge's
/// `RegisterParticleProvidersEvent`.
pub trait ParticleProviders {
    /// `registerSpriteSet(type, provider)`: `provider` moves every particle of the type `name`
    /// (`mymod:spark`), whose sprite set is `assets/mymod/particles/spark.json`. A later
    /// registration for a name replaces the earlier one. A name no sprite set matches is logged
    /// and its particles draw nothing, as any `named` type without its sprite set does.
    fn register(&mut self, name: String, provider: Arc<dyn ParticleProvider>);
}

// no wire: process-local listener or callback storage; trait objects are invoked through host dispatch, not serialized.
/// The game's [`ParticleProviders`]: the registrations by name.
#[derive(Default)]
// exhaustive: its field is private; the game builds it
pub struct ParticleProviderRegistry {
    providers: BTreeMap<String, Arc<dyn ParticleProvider>>,
}

impl ParticleProviders for ParticleProviderRegistry {
    fn register(&mut self, name: String, provider: Arc<dyn ParticleProvider>) {
        self.providers.insert(name, provider);
    }
}

impl ParticleProviderRegistry {
    /// Each type's provider, the last registration for a name winning.
    pub fn into_providers(self) -> BTreeMap<String, Arc<dyn ParticleProvider>> {
        self.providers
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Drift(f64);
    impl ParticleProvider for Drift {
        fn tick(&self, particle: &mut ModParticle) {
            particle.position[0] += self.0;
        }
    }

    fn particle() -> ModParticle {
        ModParticle {
            position: [0.0; 3],
            previous: [0.0; 3],
            velocity: [0.0; 3],
            age: 1,
            lifetime: 20,
            size: 0.1,
            rgba: [1.0; 4],
            frame: 0,
            removed: false,
            state: [0.0; 4],
            light: None,
            facing: ParticleFacing::Billboard,
            roll: 0.0,
            physics: false,
            on_ground: false,
            stretch: 1.0,
            extra: Vec::new(),
        }
    }

    struct Void;
    impl ParticleWorld for Void {
        fn block_name(&self, _: [i32; 3]) -> String {
            "minecraft:air".into()
        }
        fn block_property(&self, _: [i32; 3], _: &str) -> Option<String> {
            None
        }
        fn fluid(&self, _: [i32; 3]) -> Option<ParticleFluid> {
            None
        }
    }

    #[test]
    fn a_provider_without_a_world_read_is_ticked_through_tick_in_world() {
        let mut p = particle();
        Drift(0.5).tick_in_world(&mut p, &Void);
        assert_eq!(p.position[0], 0.5, "the default runs tick");
    }

    #[test]
    fn a_later_registration_for_a_name_replaces_the_earlier_one() {
        let mut registry = ParticleProviderRegistry::default();
        registry.register("mymod:a".into(), Arc::new(Drift(1.0)));
        registry.register("mymod:b".into(), Arc::new(Drift(2.0)));
        registry.register("mymod:a".into(), Arc::new(Drift(3.0)));
        let providers = registry.into_providers();
        assert_eq!(providers.len(), 2);
        let (mut a, mut b) = (particle(), particle());
        providers["mymod:a"].tick(&mut a);
        providers["mymod:b"].tick(&mut b);
        assert_eq!((a.position[0], b.position[0]), (3.0, 2.0));
    }
}
