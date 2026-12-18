//! The `weather_column` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// A column of falling rain or snow (`WeatherEffectRenderer`, one per block column within the
    /// weather radius) is about to be drawn this frame, at column `x`, `z`; `snow` says which it is.
    /// `tint` starts as None (white, the texture as it is) and may be set to a colour as red, green and
    /// blue from 0 to 1, which the column's texture is multiplied by; the column's own alpha stays.
    /// `sprite` starts as None (vanilla's rain or snow sprite) and may name another sprite of the
    /// game's texture atlas (`namespace:path` under `textures/`, such as `mymod:environment/rain`);
    /// a name the atlas does not have leaves vanilla's. Asked once per column per frame, only while
    /// a mod listens (and not while a shader pack draws the weather itself). Client-side. Diverges from
    /// upstream: new hook (Java mods mix into `LevelRenderer.renderSnowAndRain`, as Subtle Effects does
    /// to tint rain with the biome's water colour).
    #[hook(
        side = "client",
        contract = "listen",
        neoforge = "none (vanilla WeatherEffectRenderer; Java mods mix into it)",
        cancellable = false
    )]
    fn weather_column();
}
