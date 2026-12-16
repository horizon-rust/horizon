//! The shapes mod blocks with `dynamic_shape` take from their block entity: asked of the
//! `block_entity_shape` parts when the block's state or the entity's data changes, stored in
//! `World::dynamic_shapes`, and read from there by collision, selection and ray tests on both
//! sides. Nothing runs for a game without such blocks.
use super::{Game, native_block_entity_refs::save_without_metadata};
use horizon_client::{containers::BlockEntity, world::DynamicShapes};
use horizon_core::{
    geometry::{Aabb, ShapeOp, Vec3, VoxelShape},
    nbt::Compound,
    position::BlockPos,
};
use horizon_world::registry::BlockStateId;
use mod_api::BlockEntityShapeKind;

/// The most boxes one answered shape may have.
const MAX_BOXES: usize = 64;

/// The boxes (`[min_x, min_y, min_z, max_x, max_y, max_z]`, block units) as one shape; None for
/// a list that is too long, not finite or inverted.
pub(in crate::game) fn shape_from_boxes(boxes: &[[f64; 6]]) -> Option<VoxelShape> {
    if boxes.len() > MAX_BOXES {
        return None;
    }
    let mut shape = VoxelShape::empty();
    for b in boxes {
        if b.iter().any(|v| !v.is_finite()) || b[0] > b[3] || b[1] > b[4] || b[2] > b[5] {
            return None;
        }
        let part = VoxelShape::from_box(Aabb::new(
            Vec3::new(b[0], b[1], b[2]),
            Vec3::new(b[3], b[4], b[5]),
        ))
        .ok()?;
        shape = shape.join_unoptimized(&part, ShapeOp::OR).ok()?;
    }
    shape.optimized().ok()
}

impl Game<'_> {
    /// Brings `World::dynamic_shapes` up to date for every mod block entity: asks the parts
    /// again where the state or the entity's write count changed, drops what is gone. Runs at
    /// the end of each block entity pass, next to `sync_shulkers`.
    pub(in crate::game) fn sync_dynamic_shapes(&mut self) {
        if !self.collision.cached_shapes().has_dynamic_shapes() {
            if !self.world.dynamic_shapes.is_empty() {
                self.world.dynamic_shapes.clear();
            }
            return;
        }
        let keys: Vec<(i32, i32, i32)> = (&self.world.block_entities)
            .into_iter()
            .filter(|(_, entity)| matches!(entity, BlockEntity::Mod(_)))
            .map(|(pos, _)| *pos)
            .collect();
        for key in &keys {
            self.refresh_dynamic_shape(*key);
        }
        let stale: Vec<[i32; 3]> = self
            .world
            .dynamic_shapes
            .keys()
            .copied()
            .filter(|p| !keys.contains(&(p[0], p[1], p[2])))
            .collect();
        for pos in stale {
            self.world.dynamic_shapes.remove(&pos);
        }
    }

    /// What the parts answered for the `dynamic_shape` block `state` at `pos`, if it was answered
    /// for that state.
    pub(in crate::game) fn dynamic_shape_entry(
        &self,
        pos: [i32; 3],
        state: BlockStateId,
    ) -> Option<&DynamicShapes> {
        self.world
            .dynamic_shapes
            .get(&pos)
            .filter(|entry| entry.state == state)
    }

    /// Asks the parts for the shapes at `key` if its state or its block entity's data changed
    /// since they were last asked. Also called when the entity's data is written (`merge_data`),
    /// so the same tick's physics and picking see the new shape.
    pub(in crate::game) fn refresh_dynamic_shape(&mut self, key: (i32, i32, i32)) {
        let pos = [key.0, key.1, key.2];
        let state = self.world.block(key.0, key.1, key.2);
        if !self.collision.cached_shapes().is_dynamic_shape(state) {
            self.world.dynamic_shapes.remove(&pos);
            return;
        }
        let revision = match self.world.block_entities.get(&key) {
            Some(BlockEntity::Mod(entity)) => {
                Some((entity.revision().identity(), entity.revision().changes()))
            }
            _ => None,
        };
        if self
            .world
            .dynamic_shapes
            .get(&pos)
            .is_some_and(|entry| entry.state == state && entry.revision == revision)
        {
            return;
        }
        let nbt = self.world.block_entities.get(&key).and_then(|entity| {
            save_without_metadata(&self.world, key, entity, &self.res.facts().get(state).name)
        });
        let ask = |kind| self.ask_block_entity_shape(pos, state, kind, nbt.as_ref());
        let entry = DynamicShapes {
            state,
            revision,
            outline: ask(BlockEntityShapeKind::Outline),
            collision: ask(BlockEntityShapeKind::Collision),
            interaction: ask(BlockEntityShapeKind::Interaction),
        };
        self.world.dynamic_shapes.insert(pos, entry);
    }

    fn ask_block_entity_shape(
        &self,
        pos: [i32; 3],
        state: BlockStateId,
        kind: BlockEntityShapeKind,
        nbt: Option<&Compound>,
    ) -> Option<VoxelShape> {
        let mut boxes: Option<Vec<[f64; 6]>> = None;
        if let Err(error) = horizon_client::crash::contain(|| {
            self.native_block_entity_shape(crate::game::native_hooks::BlockEntityShapeCall {
                pos: BlockPos::new(pos[0], pos[1], pos[2]),
                state,
                kind,
                nbt,
                shape: &mut boxes,
            });
        }) {
            log::warn!("block_entity_shape callback failed: {error}");
            return None;
        }
        let boxes = boxes?;
        let shape = shape_from_boxes(&boxes);
        if shape.is_none() {
            log::warn!(
                "block_entity_shape answered {} boxes at {pos:?} that are too many (more than {MAX_BOXES}), not finite or inverted; the declared shape is used",
                boxes.len()
            );
        }
        shape
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boxes_become_their_union() {
        let shape = shape_from_boxes(&[[0.0, 0.0, 0.0, 1.0, 0.25, 1.0], [0.0, 0.25, 0.0, 0.25, 1.0, 0.25]])
            .unwrap();
        assert!(!shape.is_empty());
        assert_eq!(shape.max(horizon_core::geometry::Axis::Y), 1.0);
        assert_eq!(shape.min(horizon_core::geometry::Axis::Y), 0.0);
    }

    #[test]
    fn no_boxes_is_the_empty_shape() {
        assert!(shape_from_boxes(&[]).unwrap().is_empty());
    }

    #[test]
    fn a_box_may_reach_out_of_its_cell() {
        let shape = shape_from_boxes(&[[0.0, 0.0, 0.0, 1.0, 1.5, 1.0]]).unwrap();
        assert_eq!(shape.max(horizon_core::geometry::Axis::Y), 1.5);
    }

    #[test]
    fn refuses_inverted_non_finite_and_too_many_boxes() {
        assert!(shape_from_boxes(&[[1.0, 0.0, 0.0, 0.0, 1.0, 1.0]]).is_none());
        assert!(shape_from_boxes(&[[0.0, 0.0, 0.0, f64::NAN, 1.0, 1.0]]).is_none());
        let many = vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]; MAX_BOXES + 1];
        assert!(shape_from_boxes(&many).is_none());
        let at_the_cap = vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]; MAX_BOXES];
        assert!(shape_from_boxes(&at_the_cap).is_some());
    }
}
