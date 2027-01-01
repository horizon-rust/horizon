//! One movement obstacle per entity, even for shapes with several solid parts.
//! This keeps vehicle exclusions, spatial indexing and LAN history per entity.

use glam::{DQuat, DVec3};
use horizon_core::geometry::{Aabb, OrientedBox, Vec3};
use mod_api::ColliderBox;
use std::sync::{Arc, Mutex};

/// A general entity's immutable local shape. The same row can be queried by
/// several movers in a tick. Share the transformed parts until its pose changes.
#[derive(Debug)]
pub struct CompoundCollider {
    boxes: Arc<[ColliderBox]>,
    posed: Mutex<Option<Arc<PosedCollider>>>,
}

impl PartialEq for CompoundCollider {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other) || self.boxes == other.boxes
    }
}

impl CompoundCollider {
    pub const MAX_BOXES: usize = 256;

    /// Validate an entire replacement before publishing it, including on receipt
    /// from a server. An empty list is the separate reset operation.
    pub fn new(boxes: &[ColliderBox]) -> Option<Arc<Self>> {
        if boxes.is_empty()
            || boxes.len() > Self::MAX_BOXES
            || !boxes.iter().all(|b| {
                b.center.iter().all(|c| c.abs() <= 128.0)
                    && b.size.iter().all(|s| (0.0001..=128.0).contains(s))
                    && b.rotation.iter().all(|v| v.is_finite())
                    && b.rotation.iter().any(|v| *v != 0.0)
            })
        {
            return None;
        }
        Some(Arc::new(Self {
            boxes: boxes.into(),
            posed: Mutex::default(),
        }))
    }

    pub fn boxes(&self) -> &[ColliderBox] {
        &self.boxes
    }

    /// The same world-space transform for snapshots and intermediate turns.
    /// Keep the angles in f64 until the sweep has resolved very thin parts.
    pub(super) fn pose(
        position: Vec3,
        [yaw, pitch]: [f64; 2],
    ) -> impl Fn(&ColliderBox) -> OrientedBox {
        // Vanilla's forward is +Z, positive yaw faces west and positive pitch looks down.
        let body = DQuat::from_rotation_y(-yaw) * DQuat::from_rotation_x(pitch);
        let vec = |v: DVec3| Vec3::new(v.x, v.y, v.z);
        move |b| {
            let center = position.add_vector(vec(body * DVec3::from_array(b.center)));
            let local = DQuat::from_array(b.rotation.map(f64::from)).normalize();
            let turn = body * local;
            OrientedBox::new(
                center,
                vec(DVec3::from_array(b.size) * 0.5),
                [DVec3::X, DVec3::Y, DVec3::Z].map(|v| vec(turn * v)),
            )
        }
    }

    pub fn at(&self, position: Vec3, rotation: [f32; 2]) -> EntityObstacle {
        let mut cache = self.posed.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(shape) = cache.as_ref()
            && shape.position == position
            && shape.rotation == rotation
        {
            return EntityObstacle::Compound(shape.clone());
        }
        let angles = rotation.map(|v| f64::from(v).to_radians());
        let parts = self
            .boxes
            .iter()
            .map(Self::pose(position, angles))
            .collect();
        let shape = Arc::new(PosedCollider::new(
            position,
            rotation,
            self.boxes.clone(),
            parts,
        ));
        *cache = Some(shape.clone());
        EntityObstacle::Compound(shape)
    }
}

/// A snapshot of a compound's world-space geometry. Only the broad phase
/// uses its enclosing bounds.
#[derive(Debug, PartialEq)]
pub struct PosedCollider {
    position: Vec3,
    rotation: [f32; 2],
    local: Arc<[ColliderBox]>,
    bounds: Aabb,
    parts: Vec<OrientedBox>,
}

impl PosedCollider {
    fn new(
        position: Vec3,
        rotation: [f32; 2],
        local: Arc<[ColliderBox]>,
        parts: Vec<OrientedBox>,
    ) -> Self {
        let bounds = parts
            .iter()
            .map(OrientedBox::bounds)
            .reduce(Aabb::union_bounds)
            .expect("validated nonempty compound");
        Self {
            position,
            rotation,
            local,
            bounds,
            parts,
        }
    }

    /// The original pose and local geometry, before any network tolerance inset.
    /// A replay can rebuild the same shape even after its entity has moved.
    pub fn source(&self) -> (Vec3, [f32; 2], &[ColliderBox]) {
        (self.position, self.rotation, &self.local)
    }

    pub fn parts(&self) -> &[OrientedBox] {
        &self.parts
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum EntityObstacle {
    Aligned(Aabb),
    Compound(Arc<PosedCollider>),
}

impl From<Aabb> for EntityObstacle {
    fn from(value: Aabb) -> Self {
        Self::Aligned(value)
    }
}

impl EntityObstacle {
    pub fn bounds(&self) -> Aabb {
        match self {
            Self::Aligned(b) => *b,
            Self::Compound(shape) => shape.bounds,
        }
    }

    pub fn intersects(&self, area: Aabb) -> bool {
        match self {
            Self::Aligned(b) => b.intersects(area),
            Self::Compound(shape) => {
                shape.bounds.intersects(area) && shape.parts.iter().any(|b| b.intersects(area))
            }
        }
    }

    /// The guaranteed occupied volume for a stationary snapshot when a
    /// client's decoded coordinates can differ by `error` on each axis.
    pub fn inset(&self, error: f64) -> Option<Self> {
        match self {
            Self::Aligned(b) => {
                if b.size().components().iter().any(|v| *v <= error * 2.0) {
                    return None;
                }
                Some(Self::Aligned(b.deflate(Vec3::new(error, error, error))))
            }
            Self::Compound(shape) => {
                // In any local direction the projection of the error is at
                // most the length of the world-space error vector.
                let parts: Vec<_> = shape
                    .parts
                    .iter()
                    .filter_map(|b| b.inset(error * 3.0_f64.sqrt()))
                    .collect();
                (!parts.is_empty()).then(|| {
                    Self::Compound(Arc::new(PosedCollider::new(
                        shape.position,
                        shape.rotation,
                        shape.local.clone(),
                        parts,
                    )))
                })
            }
        }
    }
}
