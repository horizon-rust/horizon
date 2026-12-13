//! Upstream prose, retained with fork routing described in the modding book.
pub trait Notes {
    #[notes = "`sound_play` intercepts actual client sound starts and live parameter updates. `SoundPlayback` identifies the instance, event, source, position, relative flag and whether it is starting. Edit base volume/pitch/`effects` (per-sound gain, low-pass/high-pass filters and shared room/hall/cavern reverb sends) transiently or cancel before subtitles/backend writes; invalid edits cancel. Only ticking sounds receive live refreshes (`starting == false`). No Host/world borrow is supplied; runs on the game thread; use existing client hooks for world/acoustics state. Bundles need \"hooks\": @API:sound_play@."]
    fn sound_play();
}
