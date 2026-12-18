use super::*;

impl Game<'_> {
    /// The night vision effect's strength this frame: `scale` is vanilla's, a mod may change it.
    /// Client-side.
    pub(in crate::game) fn native_night_vision_scale(
        &self,
        ticks_left: i32,
        partial_tick: f32,
        scale: &mut f32,
    ) {
        self.fire_night_vision_scale(ticks_left, partial_tick, scale);
    }
}
