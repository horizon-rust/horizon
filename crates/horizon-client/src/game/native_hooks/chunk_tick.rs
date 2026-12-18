use super::*;

impl Game<'_> {
    /// A ticking chunk got its tick (`ServerLevel.tickChunk`'s tail): `chunk` is `[x, z]`, `raining`
    /// and `thundering` the level's weather. Server-side.
    pub(in crate::game) fn native_chunk_tick(
        &mut self,
        level: mod_api::LevelRef,
        chunk: [i32; 2],
        raining: bool,
        thundering: bool,
    ) {
        self.fire_chunk_tick(level, chunk, raining, thundering);
    }
}
