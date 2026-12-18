use super::*;

impl Game<'_> {
    /// A column of rain or snow is about to be drawn: a mod may tint it and name another sprite.
    /// Client-side.
    pub(in crate::game) fn native_weather_column(
        &self,
        x: i32,
        z: i32,
        snow: bool,
        tint: &mut Option<[f32; 3]>,
        sprite: &mut Option<String>,
    ) {
        self.fire_weather_column(x, z, snow, tint, sprite);
    }
}
