use super::*;

impl GameLevel<'_> {
    pub(in crate::game) fn native_pressure_plate_change(
        &self,
        dimension: LevelDimension,
        pos: BlockPos,
        state: BlockStateId,
        from: i32,
        to: i32,
        canceled: &mut bool,
    ) {
        self.fire_pressure_plate_change(dimension, pos, state, from, to, canceled);
    }
}
