use super::*;

impl Game<'_> {
    /// The fire overlay is drawn this frame: a mod may lower it and change its alpha. Client-side.
    pub(in crate::game) fn native_fire_overlay(&self, partial_tick: f32, lower: &mut f32, alpha: &mut f32) {
        self.fire_fire_overlay(partial_tick, lower, alpha);
    }
}
