use super::*;

impl Game<'_> {
    /// The bottle has landed but has yet to affect the world.
    pub(in crate::game) fn native_potion_splash_pre(
        &mut self,
        item: &str,
        pos: [f64; 3],
        canceled: &mut bool,
    ) {
        self.fire_potion_splash_pre(item, pos, canceled);
    }
}
