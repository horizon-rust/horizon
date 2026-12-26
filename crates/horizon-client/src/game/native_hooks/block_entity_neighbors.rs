use super::*;
impl GameLevel<'_> {
    pub(in crate::game) fn native_on_neighbor_change(
        &self,
        dimension: LevelDimension,
        pos: BlockPos,
        state: BlockStateId,
        neighbor: BlockPos,
    ) {
        self.fire_on_neighbor_change(dimension, pos, state, neighbor);
    }
    pub(in crate::game) fn native_weak_changes(
        &self,
        dimension: LevelDimension,
        pos: BlockPos,
        state: BlockStateId,
        receive: &mut bool,
    ) {
        self.fire_weak_changes(dimension, pos, state, receive);
    }
}

impl horizon_world::level::BlockEntityNeighbors for GameLevel<'_> {
    fn observe_block_entity_neighbor(
        &self,
        pos: BlockPos,
        state: BlockStateId,
        neighbor: BlockPos,
    ) {
        if self.native_authoritative {
            self.native_on_neighbor_change(self.dimension, pos, state, neighbor);
            
            // Fire block_entity_neighbor_changed hook for mod block entities
            // that might care about neighbor changes
            if let Some(mod_entity) = self.world.block_entity(pos).mod_entity() {
                // Capture neighbor state BEFORE the change boundary
                let old_neighbor_state = self.world.block(neighbor.x, neighbor.y, neighbor.z).0;
                let level_ref = self.native_level_here().unwrap();
                
                // Build proper BlockStateRecord from engine state IDs
                let old_record = mod_api::BlockStateRecord::new(
                    mod_api::BlockKey::new(self.world.block(pos).0.to_string(), 0),
                    old_neighbor_state as u16
                );
                let new_record = mod_api::BlockStateRecord::new(
                    mod_api::BlockKey::new(self.world.block(pos).0.to_string(), 0),
                    state as u16
                );
                
                self.fire_block_entity_neighbor_changed(
                    mod_api::BlockEntityRef::new(mod_entity.id(), pos.x, pos.y, pos.z),
                    level_ref,
                    old_record,
                    new_record,
                );
            }
        }
    }
    fn receives_weak_changes(&self, pos: BlockPos, state: BlockStateId) -> bool {
        let mut receive = false;
        if self.native_authoritative {
            self.native_weak_changes(self.dimension, pos, state, &mut receive);
        }
        receive
    }
}
