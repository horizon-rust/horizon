use super::*;

impl Game<'_> {
    /// The client is about to draw the rain or snow column at (`x`, `z`) or its splash
    /// particles: `height` starts at the motion-blocking height (the lowest y the column
    /// reaches), and a mod may raise it so the weather stops above its own shelter (an
    /// umbrella). Asked per column of the weather view each frame. Client-side.
    pub(in crate::game) fn native_precipitation_height(&self, x: i32, z: i32, height: &mut i32) {
        if !mod_api::__private::listened(mod_api::HookId::PrecipitationHeight) {
            return;
        }
        self.fire_precipitation_height(x, z, height);
    }
}
