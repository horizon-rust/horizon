//! Opt-in, compiled particle behavior. The ordinary engine still owns the
//! particle, its sprite set, interpolation, rendering and total count limits.
use super::{Particle, ParticleLevel, ParticleOptions};
use mod_api::{ModParticle, ParticleFacing, ParticleProvider};
use super::{Light, polytone_gpu::Orientation};
use std::{collections::BTreeMap, fmt::Debug, sync::Arc, sync::OnceLock};

/// Requests made by one particle tick, submitted through normal spawn limits.
#[derive(Default)]
pub struct ParticleUpdate {
    /// An index in this particle's declared sprite set. Out-of-range is clamped.
    pub frame: Option<usize>,
    pub spawned: Vec<(ParticleOptions, [f64; 3], [f64; 3])>,
}

/// Owned behavior for a compiled native particle. Cloning a particle clones its
/// controller state. Do not retain world references; inspect `level` each tick.
pub trait ParticleController: Clone + Debug + Send + Sync + 'static {
    /// Call `particle.advance_age()` for ordinary lifetime/interpolation, or
    /// explicitly maintain those fields for an overridden source tick.
    fn tick(&mut self, particle: &mut Particle, level: &ParticleLevel<'_>) -> ParticleUpdate;
}

pub(super) trait Controller: Debug + Send + Sync {
    fn tick(&mut self, particle: &mut Particle, level: &ParticleLevel<'_>) -> ParticleUpdate;
    fn clone_box(&self) -> Box<dyn Controller>;
}
impl<T: ParticleController> Controller for T {
    fn tick(&mut self, particle: &mut Particle, level: &ParticleLevel<'_>) -> ParticleUpdate {
        ParticleController::tick(self, particle, level)
    }
    fn clone_box(&self) -> Box<dyn Controller> {
        Box::new(self.clone())
    }
}
impl Clone for Box<dyn Controller> {
    fn clone(&self) -> Self {
        self.clone_box()
    }
}

/// The mods' particle providers by type name: set once at start, before the resources first load,
/// and read by every engine built after.
static REGISTERED: OnceLock<BTreeMap<String, Arc<dyn ParticleProvider>>> = OnceLock::new();

/// Sets the native and wasm mods' particle providers (`register_particle_providers`), once, before
/// the resources first load; each engine then resolves its sprite sets' providers at every load.
/// False when already set.
pub fn register_particle_providers(providers: BTreeMap<String, Arc<dyn ParticleProvider>>) -> bool {
    REGISTERED.set(providers).is_ok()
}

/// The providers registered under a vanilla particle's name (`minecraft:<name>`), by type: the
/// engine runs them after the type's own tick (see [`post_tick`]).
pub(super) fn registered_vanilla() -> crate::fast_hash::FxHashMap<super::ParticleType, Arc<dyn ParticleProvider>> {
    registered()
        .iter()
        .filter(|(name, _)| name.starts_with("minecraft:"))
        .filter_map(|(name, provider)| Some((super::ParticleType::from_name(name)?, provider.clone())))
        .collect()
}

/// A mod provider's turn on a vanilla particle, after the particle's own tick: the provider sees
/// the particle as a `ModParticle` and may change its light, facing, roll, size, colour, velocity
/// and lifetime, or remove it. Position stays the vanilla tick's (the provider moves nothing),
/// physics is the vanilla type's own. `frame` and `on_ground` are as the particle has them.
pub(super) fn post_tick(provider: &dyn ParticleProvider, particle: &mut Particle, level: &ParticleLevel<'_>) {
    let mut view = ModParticle {
        position: particle.position,
        previous: particle.previous,
        velocity: particle.velocity,
        age: particle.age,
        lifetime: particle.lifetime,
        size: particle.size,
        rgba: particle.rgba,
        frame: 0,
        removed: false,
        state: particle.post_state,
        light: light_of(particle.light),
        facing: facing_of(particle.orientation),
        roll: particle.roll,
        physics: particle.has_physics,
        on_ground: particle.on_ground,
        stretch: particle.stretch,
        extra: particle.extra.as_deref().map(<[_]>::to_vec).unwrap_or_default(),
    };
    let (light, facing, position, physics) = (view.light, view.facing, view.position, view.physics);
    provider.tick_in_world(&mut view, &ProviderWorld { level });
    let finite = |v: &[f64; 3]| v.iter().all(|c| c.abs() <= LIMIT);
    if view.removed
        || !finite(&view.velocity)
        || !view.size.is_finite()
        || !view.rgba.iter().all(|c| c.is_finite())
        || !view.roll.is_finite()
        || !view.stretch.is_finite()
    {
        particle.remove();
        return;
    }
    keep_quads(particle, &view);
    let _ = (position, physics);
    particle.velocity = view.velocity;
    particle.lifetime = view.lifetime;
    particle.size = view.size.clamp(0.0, 16.0);
    particle.rgba = view.rgba.map(|c| c.clamp(0.0, 1.0));
    particle.roll = view.roll;
    particle.post_state = view.state;
    if view.light != light {
        particle.light = match view.light {
            None => Light::World,
            Some(n) if n >= 15 => Light::FullBright,
            Some(n) => Light::MinBlock(n),
        };
    }
    if view.facing != facing {
        particle.orientation = orientation_of(view.facing);
    }
}

/// The block registry `ParticleWorld::block_property` reads state properties from: set once by the
/// client, as the providers are. Without it (a test scene) no property reads.
static BLOCK_REGISTRY: OnceLock<&'static horizon_world::registry::BlockRegistry> = OnceLock::new();

/// Gives the particle engine the block registry, once; later calls are ignored.
pub fn set_block_registry(registry: &'static horizon_world::registry::BlockRegistry) {
    let _ = BLOCK_REGISTRY.set(registry);
}

/// What a provider's tick reads of the client's level (`ParticleWorld`).
struct ProviderWorld<'a, 'l> {
    level: &'a ParticleLevel<'l>,
}
impl mod_api::ParticleWorld for ProviderWorld<'_, '_> {
    fn block_name(&self, pos: [i32; 3]) -> String {
        let state = self.level.block(pos[0], pos[1], pos[2]);
        self.level
            .facts
            .states
            .get(state.0 as usize)
            .map_or_else(String::new, |s| s.name.to_string())
    }
    fn block_property(&self, pos: [i32; 3], key: &str) -> Option<String> {
        let state = self.level.block(pos[0], pos[1], pos[2]);
        BLOCK_REGISTRY
            .get()?
            .state(state)?
            .properties
            .get(key)
            .cloned()
    }
    fn fluid(&self, pos: [i32; 3]) -> Option<mod_api::ParticleFluid> {
        let (fluid, height) = self.level.fluid(pos);
        let name = match fluid {
            super::Fluid::None => return None,
            super::Fluid::Water => "minecraft:water",
            super::Fluid::Lava => "minecraft:lava",
            super::Fluid::Modded => "modded",
        };
        Some(mod_api::ParticleFluid {
            name: name.to_owned(),
            height: height as f32,
            source: self.level.fluid_source(pos).1,
        })
    }
}

/// What [`register_particle_providers`] set; none before.
pub(super) fn registered() -> &'static BTreeMap<String, Arc<dyn ParticleProvider>> {
    static NONE: BTreeMap<String, Arc<dyn ParticleProvider>> = BTreeMap::new();
    REGISTERED.get().unwrap_or(&NONE)
}

/// How far from the origin a provider may move a particle: the world border's limit. Past it, or
/// not a number, the particle expires rather than reach the renderer.
const LIMIT: f64 = 3.0e7;

/// The controller of a particle of a mod's code-defined type. It owns the particle's behaviour for
/// the engine: age and expiry stay the engine's, the motion is the provider's. Holds the provider
/// the type resolved to when its sprite sets loaded, so a tick dispatches straight to it.
#[derive(Clone)]
pub(super) struct Provided {
    provider: Arc<dyn ParticleProvider>,
    /// `ModParticle::state`, kept from one tick to the next.
    state: [f64; 4],
    /// The frame of the sprite set drawn, as the provider last saw it.
    frame: u32,
    /// `ModParticle::physics`, kept from one tick to the next: off at spawn whatever the declared
    /// particle's own collision is, as a provider's particle never collided before it.
    physics: bool,
}
impl Debug for Provided {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Provided")
            .field("state", &self.state)
            .field("frame", &self.frame)
            .finish_non_exhaustive()
    }
}
impl Provided {
    pub(super) fn new(provider: Arc<dyn ParticleProvider>, frame: u32, data: [f32; 4]) -> Self {
        Self {
            provider,
            state: data.map(f64::from),
            frame,
            physics: false,
        }
    }
}
/// The most extra quads one particle may draw (`ModParticle::extra`).
const MAX_EXTRA_QUADS: usize = 4;

/// Takes a provider's `stretch` and `extra` quads onto the particle: the stretch clamped to 0 to 16,
/// the first `MAX_EXTRA_QUADS` entries whose numbers are all finite kept with scale 0 to 16 and
/// alpha 0 to 1. A tick that leaves them as it read them allocates nothing.
fn keep_quads(particle: &mut Particle, view: &ModParticle) {
    particle.stretch = view.stretch.clamp(0.0, 16.0);
    let wanted = view.extra.iter().filter(|q| {
        q.offset.iter().chain([&q.scale, &q.alpha]).all(|v| v.is_finite())
    });
    let wanted: Vec<mod_api::ParticleExtraQuad> = wanted
        .take(MAX_EXTRA_QUADS)
        .map(|q| mod_api::ParticleExtraQuad {
            offset: q.offset,
            scale: q.scale.clamp(0.0, 16.0),
            alpha: q.alpha.clamp(0.0, 1.0),
        })
        .collect();
    if particle.extra.as_deref().unwrap_or_default() != wanted.as_slice() {
        particle.extra = (!wanted.is_empty()).then(|| wanted.into_boxed_slice());
    }
}
/// The light a provider reads: the world's, or the brightness the particle was given.
fn light_of(light: Light) -> Option<u8> {
    match light {
        Light::FullBright => Some(15),
        Light::MinBlock(n) => Some(n.min(15)),
        _ => None,
    }
}
fn facing_of(orientation: Orientation) -> ParticleFacing {
    match orientation {
        Orientation::Camera => ParticleFacing::Billboard,
        Orientation::AroundY => ParticleFacing::AroundY,
        Orientation::Flat => ParticleFacing::Flat,
        Orientation::Movement => ParticleFacing::Movement,
        Orientation::Fixed => ParticleFacing::Fixed,
    }
}
fn orientation_of(facing: ParticleFacing) -> Orientation {
    match facing {
        ParticleFacing::Billboard => Orientation::Camera,
        ParticleFacing::AroundY => Orientation::AroundY,
        ParticleFacing::Flat => Orientation::Flat,
        ParticleFacing::Movement => Orientation::Movement,
        ParticleFacing::Fixed => Orientation::Fixed,
    }
}
impl ParticleController for Provided {
    fn tick(&mut self, particle: &mut Particle, level: &ParticleLevel<'_>) -> ParticleUpdate {
        if !particle.advance_age() {
            return ParticleUpdate::default();
        }
        let mut view = ModParticle {
            position: particle.position,
            previous: particle.previous,
            velocity: particle.velocity,
            age: particle.age,
            lifetime: particle.lifetime,
            size: particle.size,
            rgba: particle.rgba,
            frame: self.frame,
            removed: false,
            state: self.state,
            light: light_of(particle.light),
            facing: facing_of(particle.orientation),
            roll: particle.roll,
            physics: self.physics,
            on_ground: particle.on_ground,
            stretch: particle.stretch,
            extra: particle.extra.as_deref().map(<[_]>::to_vec).unwrap_or_default(),
        };
        let (light, facing) = (view.light, view.facing);
        self.provider.tick_in_world(&mut view, &ProviderWorld { level });
        let finite = |v: &[f64; 3]| v.iter().all(|c| c.abs() <= LIMIT);
        if view.removed
            || !finite(&view.position)
            || !finite(&view.previous)
            || !finite(&view.velocity)
            || !view.size.is_finite()
            || !view.rgba.iter().all(|c| c.is_finite())
            || !view.roll.is_finite()
            || !view.stretch.is_finite()
        {
            particle.remove();
            return ParticleUpdate::default();
        }
        keep_quads(particle, &view);
        let from = particle.position;
        particle.position = view.position;
        particle.previous = view.previous;
        particle.velocity = view.velocity;
        particle.lifetime = view.lifetime;
        // The declarative range of a mod particle's size (`horizon:behaviour`) and of its colour.
        particle.size = view.size.clamp(0.0, 16.0);
        particle.rgba = view.rgba.map(|c| c.clamp(0.0, 1.0));
        self.state = view.state;
        // A light or facing the provider left as it read it stays what the type declared.
        if view.light != light {
            particle.light = match view.light {
                None => Light::World,
                Some(n) if n >= 15 => Light::FullBright,
                Some(n) => Light::MinBlock(n),
            };
        }
        if view.facing != facing {
            particle.orientation = orientation_of(view.facing);
        }
        particle.roll = view.roll;
        self.physics = view.physics;
        particle.has_physics = view.physics;
        if view.physics {
            // `Particle.move`: from where it was, as far as the blocks let it go.
            let d = std::array::from_fn(|i| view.position[i] - from[i]);
            particle.position = from;
            particle.bb = super::aabb_at(from, particle.bb_width, particle.bb_height);
            particle.move_by(level, d);
        }
        let frame = (view.frame != self.frame).then_some(view.frame as usize);
        self.frame = view.frame;
        ParticleUpdate {
            frame,
            ..ParticleUpdate::default()
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::*;
    use super::{Orientation, Provided, light_of};
    use mod_api::{ModParticle, ParticleFacing, ParticleProvider};
    use std::sync::Arc;
    use {
        horizon_core::nbt::Tag,
        horizon_world::{
            DATA_VERSION,
            collision::CachedCollisionRegistry,
            registry::{BlockRegistry, BlockStateId},
        },
    };
    #[derive(Clone, Debug)]
    struct Moving(u32);
    impl ParticleController for Moving {
        fn tick(&mut self, p: &mut Particle, _: &ParticleLevel<'_>) -> ParticleUpdate {
            if p.advance_age() {
                self.0 += 1;
                p.position[0] += f64::from(self.0);
            }
            ParticleUpdate {
                frame: Some(self.0 as usize),
                ..Default::default()
            }
        }
    }
    /// An empty world with no blocks, which a tick reads nothing of.
    pub(in crate::particles) struct Scene {
        world: World,
        facts: BlockFacts,
        collision: BlockCollisionRegistry<'static>,
    }
    impl Scene {
        pub(in crate::particles) fn new() -> Self {
            // Leaked: the collision registry borrows it for as long as the scene lives.
            let registry: &'static BlockRegistry = Box::leak(Box::new(
                BlockRegistry::from_nbt(&Tag::compound([
                    ("DataVersion", Tag::Int(DATA_VERSION)),
                    (
                        "states",
                        Tag::List(vec![Tag::String("minecraft:air".into())]),
                    ),
                    ("defaults", Tag::compound([("minecraft:air", Tag::Int(0))])),
                ]))
                .unwrap(),
            ));
            let cached = CachedCollisionRegistry::from_nbt(
                &Tag::compound([
                    ("DataVersion", Tag::Int(DATA_VERSION)),
                    (
                        "states",
                        Tag::List(vec![Tag::String("minecraft:air".into())]),
                    ),
                    ("shapes", Tag::List(vec![])),
                    ("cached_shapes", Tag::IntArray(vec![-1])),
                ]),
                registry,
            )
            .unwrap();
            let collision = BlockCollisionRegistry::new(std::sync::Arc::new(cached)).unwrap();
            let facts = BlockFacts {
                states: Default::default(),
                air: BlockStateId(0),
                woods: HashMap::new(),
                sign_texts: HashMap::new(),
                experience: Default::default(),
            };
            Self {
                world: World::new(BlockStateId(0), 0),
                facts,
                collision,
            }
        }
        pub(in crate::particles) fn level(&self) -> ParticleLevel<'_> {
            ParticleLevel {
                world: &self.world,
                facts: &self.facts,
                collision: &self.collision,
                player: None,
                cached_chunk: std::cell::Cell::new(None),
            }
        }
    }
    fn engine() -> ParticleEngine {
        let mut e = ParticleEngine::new(
            &ResourceSource::indexed(Default::default()),
            &HashMap::new(),
            &HashSet::new(),
        );
        e.mod_sets.insert(
            "example:orbit".into(),
            ModSet {
                set: 0,
                behaviour: None,
                provider: None,
                group: None,
            },
        );
        e.set_sprites.push(vec![0, 1]);
        e.rects = vec![
            Some(Rect {
                u0: 0.0,
                v0: 0.0,
                u1: 1.0,
                v1: 1.0,
                w: 16,
                h: 16
            });
            2
        ];
        e
    }
    #[test]
    fn controlled_particle_keeps_owned_motion_sprite_interpolation_and_expiry() {
        let scene = Scene::new();
        let level = scene.level();
        let mut e = engine();
        let mut p = e
            .controlled("example:orbit", [0.0; 3], true, Moving(0))
            .unwrap();
        p.lifetime = 2;
        p.rgba[3] = 0.5;
        p.velocity = [99.0; 3]; // no vanilla drift may leak into the custom tick
        let mut copy = p.clone();
        e.tick_particle(&mut p, &level);
        e.tick_particle(&mut p, &level);
        e.tick_particle(&mut copy, &level);
        assert_eq!((p.position, p.previous), ([3.0, 0.0, 0.0], [1.0, 0.0, 0.0]));
        assert_eq!(copy.position, [1.0, 0.0, 0.0]); // controller state cloned independently
        assert!(matches!(p.sprite, Sprite::Index(1))); // clamped frame
        p.size = 0.1;
        e.particles.push(p.clone());
        let mut vertices = Vec::new();
        e.render(
            DVec3::ZERO,
            glam::Quat::IDENTITY,
            0.5,
            &|_| 0,
            &mut vertices,
        );
        assert_eq!(vertices.len(), 4);
        assert!(vertices.iter().all(
            |v| v.color >> 24 == 127 && v.layer & crate::gfx::TRANSLUCENT_PARTICLE_OVERLAY != 0
        ));
        e.particles[0].set_visible(false);
        vertices.clear();
        e.render(
            DVec3::ZERO,
            glam::Quat::IDENTITY,
            0.5,
            &|_| 0,
            &mut vertices,
        );
        assert!(vertices.is_empty());
        assert_eq!(e.particles[0].age, 2);
        e.push(copy);
        e.reload(
            &ResourceSource::indexed(Default::default()),
            &HashMap::new(),
            &HashSet::new(),
        );
        assert!(e.pending.is_empty());
        vertices.clear();
        e.render(
            DVec3::ZERO,
            glam::Quat::IDENTITY,
            0.5,
            &|_| 0,
            &mut vertices,
        );
        assert!(vertices.is_empty());
        e.tick_particle(&mut p, &level);
        assert!(p.removed);
        assert_eq!(p.position, [3.0, 0.0, 0.0]);
    }
    /// Counts its ticks, so a test sees which calls a particle's expiry skipped.
    #[derive(Default)]
    struct Probe(std::sync::atomic::AtomicUsize);
    impl ParticleProvider for Probe {
        fn tick(&self, particle: &mut ModParticle) {
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            particle.position[0] = f64::from(particle.age) * 2.0;
            particle.position[1] = particle.state[0];
            particle.state[0] += 0.5;
            particle.frame = particle.age as u32;
            if particle.age == 3 {
                particle.removed = true;
                particle.position[0] = 999.0;
            }
        }
    }
    struct Broken(fn(&mut ModParticle));
    impl ParticleProvider for Broken {
        fn tick(&self, particle: &mut ModParticle) {
            self.0(particle);
        }
    }
    fn provided(e: &mut ParticleEngine, provider: Arc<dyn ParticleProvider>) -> Particle {
        e.mod_sets.get_mut("example:orbit").unwrap().provider = Some(provider);
        e.make(
            &ParticleOptions::named("example:orbit"),
            [1.0; 3],
            [0.0; 3],
            5,
        )
        .unwrap()
    }
    #[test]
    fn a_providers_particle_moves_changes_frame_and_expires_by_its_tick() {
        let scene = Scene::new();
        let level = scene.level();
        let mut e = engine();
        let probe = Arc::new(Probe::default());
        let mut p = provided(&mut e, probe.clone());
        p.lifetime = 20;
        let mut copy = p.clone();
        e.tick_particle(&mut p, &level);
        assert_eq!((p.position, p.previous), ([2.0, 0.0, 1.0], [1.0; 3]));
        e.tick_particle(&mut p, &level);
        assert_eq!((p.position, p.previous), ([4.0, 0.5, 1.0], [2.0, 0.0, 1.0]));
        assert!(matches!(p.sprite, Sprite::Index(1))); // frame 2, clamped to the 2-sprite set
        // State is per particle: the copy starts from zero state, not the original's.
        e.tick_particle(&mut copy, &level);
        assert_eq!(copy.position, [2.0, 0.0, 1.0]);
        // The third tick of `p` removes it before its 20-tick lifetime, and its writes are dropped.
        e.tick_particle(&mut p, &level);
        assert!(p.removed);
        assert_eq!(p.position, [4.0, 0.5, 1.0]);
    }
    /// Draws full bright and flat, rolls, and moves with physics.
    struct Flat;
    impl ParticleProvider for Flat {
        fn tick(&self, particle: &mut ModParticle) {
            particle.light = Some(15);
            particle.facing = ParticleFacing::Flat;
            particle.roll += 1.0;
            particle.physics = true;
            particle.position[1] -= 0.5;
        }
    }
    /// Leaves what it reads as it is, except the light, which it hands back to the world.
    struct Keep;
    impl ParticleProvider for Keep {
        fn tick(&self, particle: &mut ModParticle) {
            assert_eq!(particle.light, Some(15));
            assert_eq!(particle.facing, ParticleFacing::Flat);
            assert_eq!(particle.roll, 1.0);
            assert!(!particle.on_ground);
            particle.light = None;
            particle.on_ground = true; // ignored: the game writes it
        }
    }
    #[test]
    fn a_providers_particle_can_glow_lie_flat_roll_and_move_with_physics() {
        let scene = Scene::new();
        let level = scene.level();
        let mut e = engine();
        let mut p = provided(&mut e, Arc::new(Flat));
        assert!(p.light == Light::World && p.orientation == Orientation::Camera);
        e.tick_particle(&mut p, &level);
        assert!(p.light == Light::FullBright);
        assert!(p.orientation == Orientation::Flat);
        assert!(p.has_physics);
        assert_eq!((p.roll, p.o_roll), (1.0, 0.0));
        // nothing is in its way in an empty world: the move is the provider's
        assert_eq!(p.position, [1.0, 0.5, 1.0]);
        assert!(!p.on_ground);
        // the provider reads back what the game holds, and may change it
        e.mod_sets.get_mut("example:orbit").unwrap().provider = Some(Arc::new(Keep));
        p.controller = Some(Box::new(Provided::new(Arc::new(Keep), 0, [0.0; 4])));
        e.tick_particle(&mut p, &level);
        assert!(p.light == Light::World);
        assert!(p.orientation == Orientation::Flat && !p.on_ground);
        assert_eq!((p.roll, p.o_roll), (1.0, 1.0));
        // a light of block level 7 asks for at least that
        assert_eq!(light_of(Light::MinBlock(7)), Some(7));
        assert_eq!(light_of(Light::Block15), None);
    }
    #[test]
    fn the_engine_expires_a_providers_particle_at_its_lifetime_without_calling_the_provider() {
        let scene = Scene::new();
        let level = scene.level();
        let mut e = engine();
        let probe = Arc::new(Probe::default());
        let mut p = provided(&mut e, probe.clone());
        p.lifetime = 2;
        for _ in 0..2 {
            e.tick_particle(&mut p, &level);
            assert!(!p.removed);
        }
        e.tick_particle(&mut p, &level);
        assert!(p.removed);
        assert_eq!(probe.0.load(std::sync::atomic::Ordering::Relaxed), 2);
    }
    #[test]
    fn a_provider_cannot_hand_the_renderer_a_bad_number() {
        let scene = Scene::new();
        let level = scene.level();
        let mut e = engine();
        let bad: [fn(&mut ModParticle); 5] = [
            |p| p.position[1] = f64::NAN,
            |p| p.position[0] = f64::INFINITY,
            |p| p.position[2] = 1.0e300,
            |p| p.velocity[0] = f64::NEG_INFINITY,
            |p| p.size = f32::NAN,
        ];
        for tick in bad {
            let mut p = provided(&mut e, Arc::new(Broken(tick)));
            e.tick_particle(&mut p, &level);
            assert!(p.removed);
            assert_eq!(p.position, [1.0; 3]);
        }
        let mut p = provided(
            &mut e,
            Arc::new(Broken(|p| {
                p.size = 1.0e9;
                p.rgba = [2.0, -1.0, 0.5, 9.0];
                p.frame = u32::MAX;
                p.lifetime = i32::MIN;
                p.age = i32::MAX;
            })),
        );
        e.tick_particle(&mut p, &level);
        assert!(!p.removed);
        assert_eq!((p.size, p.rgba), (16.0, [1.0, 0.0, 0.5, 1.0]));
        assert!(matches!(p.sprite, Sprite::Index(1)));
        assert_eq!((p.lifetime, p.age), (i32::MIN, 1)); // the age stays the engine's
        e.tick_particle(&mut p, &level);
        assert!(p.removed);
    }
    #[test]
    fn a_provider_sets_the_stretch_and_extra_quads_and_bad_ones_are_dropped() {
        use mod_api::ParticleExtraQuad as Q;
        let scene = Scene::new();
        let level = scene.level();
        let mut e = engine();
        // A fresh particle is square and has no extra quads.
        let mut p = provided(&mut e, Arc::new(Broken(|_| {})));
        assert_eq!((p.stretch, p.extra.is_none()), (1.0, true));
        let mut p = provided(
            &mut e,
            Arc::new(Broken(|p| {
                p.stretch = 2.0;
                let q = |x| Q { offset: [x, 0.0, 0.3], scale: 0.5, alpha: 0.75 };
                p.extra = vec![
                    q(0.1),
                    Q { offset: [f32::NAN, 0.0, 0.0], scale: 1.0, alpha: 1.0 }, // not finite: dropped
                    Q { offset: [0.0; 3], scale: f32::INFINITY, alpha: 1.0 },   // not finite: dropped
                    q(0.2),
                    q(0.3),
                    q(0.4),
                    q(0.5), // the fifth good one is past the limit
                    Q { offset: [0.0; 3], scale: 99.0, alpha: 9.0 },
                ];
            })),
        );
        e.tick_particle(&mut p, &level);
        assert!(!p.removed);
        assert_eq!(p.stretch, 2.0);
        let extra = p.extra.as_deref().unwrap();
        assert_eq!(extra.len(), 4);
        assert_eq!(extra[0], Q { offset: [0.1, 0.0, 0.3], scale: 0.5, alpha: 0.75 });
        assert_eq!(extra[3].offset[0], 0.4);
        // A provider reads them back as it left them, and a tick that changes nothing keeps them.
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        struct Reads(Arc<std::sync::Mutex<Vec<(f32, usize)>>>);
        impl ParticleProvider for Reads {
            fn tick(&self, particle: &mut ModParticle) {
                self.0.lock().unwrap().push((particle.stretch, particle.extra.len()));
            }
        }
        e.mod_sets.get_mut("example:orbit").unwrap().provider = Some(Arc::new(Reads(seen.clone())));
        let mut copy = p.clone();
        p.controller = Some(Box::new(Provided::new(Arc::new(Reads(seen.clone())), 0, [0.0; 4])));
        e.tick_particle(&mut p, &level);
        assert_eq!(*seen.lock().unwrap(), vec![(2.0, 4)]);
        assert_eq!(p.extra.as_deref().unwrap().len(), 4);
        // The clone has its own copy.
        copy.extra = None;
        assert_eq!(p.extra.as_deref().unwrap().len(), 4);
        // A stretch past the range is clamped; one that is not a number removes the particle.
        let mut p = provided(&mut e, Arc::new(Broken(|p| p.stretch = 1.0e9)));
        e.tick_particle(&mut p, &level);
        assert!(!p.removed);
        assert_eq!(p.stretch, 16.0);
        for bad in [f32::NAN, f32::INFINITY] {
            struct Stretch(f32);
            impl ParticleProvider for Stretch {
                fn tick(&self, particle: &mut ModParticle) {
                    particle.stretch = self.0;
                }
            }
            let mut p = provided(&mut e, Arc::new(Stretch(bad)));
            e.tick_particle(&mut p, &level);
            assert!(p.removed);
        }
    }
    #[test]
    fn a_type_resolves_to_its_provider_at_load_and_other_types_stay_declarative() {
        let dir =
            std::env::temp_dir().join(format!("horizon-provider-sets-{}", std::process::id()));
        let particles = dir.join("assets/mymod/particles");
        std::fs::create_dir_all(&particles).unwrap();
        for name in ["orbit", "plain"] {
            std::fs::write(
                particles.join(format!("{name}.json")),
                br#"{"textures":["mymod:one","mymod:two"],"horizon:behaviour":{"lifetime":7,"size":[0.3,0.3]}}"#,
            )
            .unwrap();
        }
        let mut e = engine();
        e.providers
            .insert("mymod:orbit".into(), Arc::new(Probe::default()));
        e.providers
            .insert("mymod:unmatched".into(), Arc::new(Probe::default()));
        e.reload(
            &ResourceSource::directory(dir.clone()),
            &HashMap::new(),
            &HashSet::new(),
        );
        assert!(e.mod_sets["mymod:orbit"].provider.is_some());
        assert!(e.mod_sets["mymod:plain"].provider.is_none());
        assert!(!e.mod_sets.contains_key("mymod:unmatched"));
        let orbit = e
            .make(
                &ParticleOptions::named("mymod:orbit"),
                [0.0; 3],
                [0.0; 3],
                3,
            )
            .unwrap();
        // The declared spawn values seed it, and its sprite is drawn by frame from the set.
        assert!(orbit.controller.is_some());
        assert_eq!((orbit.lifetime, orbit.size), (7, 0.3));
        assert_eq!(orbit.set, Some(e.mod_sets["mymod:orbit"].set));
        let plain = e
            .make(
                &ParticleOptions::named("mymod:plain"),
                [0.0; 3],
                [0.0; 3],
                3,
            )
            .unwrap();
        assert!(plain.controller.is_none());
        assert!(matches!(plain.behaviour, Behaviour::Mod { .. }));
        let _ = std::fs::remove_dir_all(dir);
    }
    #[test]
    fn controlled_spawn_respects_distance_settings_and_declared_sprite_sets() {
        let mut e = engine();
        assert!(
            e.controlled("example:missing", [0.0; 3], true, Moving(0))
                .is_none()
        );
        assert!(
            e.controlled("example:orbit", [33.0, 0.0, 0.0], true, Moving(0))
                .is_none()
        );
        assert!(
            e.controlled("example:orbit", [f64::NAN, 0.0, 0.0], true, Moving(0))
                .is_none()
        );
        assert!(
            e.controlled("example:orbit", [32.0, 0.0, 0.0], true, Moving(0))
                .is_some()
        );
        e.particle_level = 2;
        assert!(
            e.controlled("example:orbit", [0.0; 3], true, Moving(0))
                .is_none()
        );
    }
}
