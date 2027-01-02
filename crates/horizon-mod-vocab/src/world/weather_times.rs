//! The weather's timers, as `set_weather` writes them and a mod reads them back.

/// The level's stored weather timers (vanilla's `WeatherData`), in ticks.
/// The timers do not count down while the `advance_weather` game rule is off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub struct WeatherTimes {
    /// Ticks the weather is held clear for, as `/weather clear` sets; 0 when it runs its own
    /// course.
    pub clear_ticks: i32,
    /// Remaining ticks on the rain timer.
    pub rain_ticks: i32,
    /// Remaining ticks on the thunder timer.
    pub thunder_ticks: i32,
    /// Whether the weather is set to rain. The rain fades in and out, so `is_raining` can lag.
    pub raining: bool,
    /// Whether the weather is set to thunder.
    pub thundering: bool,
}

impl WeatherTimes {
    /// The timers and what they are counting toward.
    pub fn new(
        clear_ticks: i32,
        rain_ticks: i32,
        thunder_ticks: i32,
        raining: bool,
        thundering: bool,
    ) -> Self {
        Self {
            clear_ticks,
            rain_ticks,
            thunder_ticks,
            raining,
            thundering,
        }
    }
}
