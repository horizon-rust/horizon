//! Data-driven particle coordinates and movement for `SpawnParticlesEffect`.
use horizon_core::random::RandomSource;
use horizon_world::worldgen::value_provider::FloatProvider;
use serde_json::Value;

/// Arguments to `ServerLevel.sendParticles`. With count zero the client makes
/// one particle, multiplying each delta by the speed after packet narrowing.
pub struct ParticleSpawn {
    pub pos: [f64; 3],
    pub delta: [f64; 3],
    pub speed: f32,
}

fn number(value: &Value, key: &str, default: f32) -> Option<f32> {
    match value.as_object()?.get(key) {
        Some(n) => Some(n.as_f64()? as f32).filter(|n| n.is_finite()),
        None => Some(default),
    }
}

fn provider(value: &Value, key: &str) -> Option<FloatProvider> {
    match value.as_object()?.get(key) {
        None => Some(FloatProvider::Constant(0.0)),
        Some(n) => FloatProvider::from_json(&n.to_string()).ok(),
    }
}

struct PositionSource {
    scale: Option<f32>,
    offset: f32,
}

impl PositionSource {
    fn decode(value: &Value) -> Option<Self> {
        let scale = number(value, "scale", 1.0)?;
        let scale = match value["type"].as_str()? {
            "entity_position" if scale == 1.0 => None,
            "in_bounding_box" if scale > 0.0 => Some(scale),
            _ => return None,
        };
        Some(Self {
            scale,
            offset: number(value, "offset", 0.0)?,
        })
    }

    fn coordinate(&self, pos: f64, center: f64, span: f32, random: &mut impl RandomSource) -> f64 {
        let x = match self.scale {
            Some(scale) => center + (random.next_double() - 0.5) * f64::from(span * scale),
            None => pos,
        };
        x + f64::from(self.offset)
    }
}

struct VelocitySource {
    scale: f32,
    base: FloatProvider,
}

impl VelocitySource {
    fn decode(value: &Value) -> Option<Self> {
        Some(Self {
            scale: number(value, "movement_scale", 0.0)?,
            base: provider(value, "base")?,
        })
    }

    fn velocity(&self, movement: f64, random: &mut impl RandomSource) -> f64 {
        movement * f64::from(self.scale) + f64::from(self.base.sample(random))
    }
}

/// `SpawnParticlesEffect.apply`: sample X, Y, Z, then their velocities, then
/// speed. Only the in-box position sources consume a draw.
pub fn sample(
    effect: &Value,
    [x, y, z]: [f64; 3],
    movement: [f64; 3],
    [width, height]: [f32; 2],
    random: &mut impl RandomSource,
) -> Option<ParticleSpawn> {
    let horizontal = PositionSource::decode(&effect["horizontal_position"])?;
    let vertical = PositionSource::decode(&effect["vertical_position"])?;
    let horizontal_velocity = VelocitySource::decode(&effect["horizontal_velocity"])?;
    let vertical_velocity = VelocitySource::decode(&effect["vertical_velocity"])?;
    let speed = provider(effect, "speed")?;
    Some(ParticleSpawn {
        pos: [
            horizontal.coordinate(x, x, width, random),
            vertical.coordinate(y, y + f64::from(height / 2.0), height, random),
            horizontal.coordinate(z, z, width, random),
        ],
        delta: [
            horizontal_velocity.velocity(movement[0], random),
            vertical_velocity.velocity(movement[1], random),
            horizontal_velocity.velocity(movement[2], random),
        ],
        speed: speed.sample(random),
    })
}
