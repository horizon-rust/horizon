//! What the graphics benchmark may suggest, and what its measurements say about each change.
//! The player's main settings (distances, smooth lighting, anti-aliasing, shaders) are never here.

use serde::{Deserialize, Serialize};

use crate::{Frames, Gpu, HISTOGRAM_EDGES_MS};

pub const RESULTS_VERSION: u32 = 2;
/// A difference in FPS under this is not told apart from noise.
pub const NOISE: f64 = 0.03;
/// Another graphics API is measured in a game of its own, which is noisier.
pub const API_NOISE: f64 = 0.05;
/// How much longer one side's frame takes before it counts as the limit.
const LIMIT_MARGIN: f64 = 1.15;
const STUTTER_MS: f64 = 50.0;
/// The setting a graphics API suggestion changes.
pub const API_KEY: &str = "graphicsApi";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Limit {
    Cpu,
    Gpu,
    Even,
    Unknown,
}

impl Limit {
    /// Which side holds a frame up, from the median time each took.
    pub fn of(cpu_ms: Option<f64>, gpu_ms: Option<f64>) -> Self {
        match (cpu_ms, gpu_ms) {
            (Some(cpu), Some(gpu)) if gpu > cpu * LIMIT_MARGIN => Self::Gpu,
            (Some(cpu), Some(gpu)) if cpu > gpu * LIMIT_MARGIN => Self::Cpu,
            (Some(_), Some(_)) => Self::Even,
            _ => Self::Unknown,
        }
    }
}

/// Which values of a setting a candidate is a cut from.
#[derive(Clone, Copy, Debug)]
enum From {
    /// A distance beyond which things are drawn simpler, 0 never: off, or farther than suggested.
    Beyond,
    /// A number larger than suggested.
    Above,
    /// Any other value.
    Other,
}

#[derive(Debug)]
pub struct Candidate {
    /// The setting's key in `options.txt` or `horizon-graphics.txt`.
    pub key: &'static str,
    pub value: &'static str,
    from: From,
}

const fn candidate(key: &'static str, value: &'static str, from: From) -> Candidate {
    Candidate { key, value, from }
}

pub const CANDIDATES: [Candidate; 13] = [
    candidate("simpleDistantChunks", "8", From::Beyond),
    candidate("simpleDistantLighting", "8", From::Beyond),
    candidate("simpleDistantDecorations", "16", From::Beyond),
    candidate("simpleDistantMobs", "24", From::Beyond),
    candidate("improvedTransparency", "false", From::Other),
    candidate("renderClouds", "false", From::Other),
    candidate("particles", "2", From::Other),
    candidate("entityShadows", "false", From::Other),
    candidate("mipmapLevels", "0", From::Above),
    candidate("biomeBlendRadius", "0", From::Above),
    candidate("entityDistanceScaling", "0.5", From::Above),
    candidate("weatherRadius", "5", From::Above),
    candidate("cutoutLeaves", "false", From::Other),
];

impl Candidate {
    /// Whether going from `current` to the suggested value draws less.
    pub fn cuts(&self, current: &str) -> bool {
        let numbers = || {
            Some((
                current.parse::<f64>().ok()?,
                self.value.parse::<f64>().ok()?,
            ))
        };
        match self.from {
            From::Beyond => numbers().is_some_and(|(now, to)| now == 0.0 || now > to),
            From::Above => numbers().is_some_and(|(now, to)| now > to),
            From::Other => current != self.value,
        }
    }
}

/// One change to measure: the setting, the suggested value and the player's own.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub key: String,
    pub value: String,
    pub before: String,
}

/// What a benchmark worker is asked to do.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Plan {
    /// Empty: only the baseline is measured, as another graphics API's run is.
    pub changes: Vec<Change>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    pub avg_fps: f64,
    pub low_1pct_fps: f64,
    pub stutters: u64,
    pub cpu_ms: Option<f64>,
    pub gpu_ms: Option<f64>,
}

impl Sample {
    pub fn of(frames: &Frames) -> Self {
        let stutter_bucket = HISTOGRAM_EDGES_MS.partition_point(|&edge| edge < STUTTER_MS);
        Self {
            avg_fps: frames.avg_fps,
            low_1pct_fps: frames.low_1pct_fps,
            stutters: frames
                .histogram
                .get(stutter_bucket..)
                .map_or(0, |slow| slow.iter().sum()),
            cpu_ms: frames.cpu_p50_ms,
            gpu_ms: frames.gpu_p50_ms,
        }
    }

    /// The mean of the runs of the player's own settings.
    pub fn mean(samples: &[Sample]) -> Option<Self> {
        let n = samples.len() as f64;
        let mean = |f: fn(&Sample) -> f64| samples.iter().map(f).sum::<f64>() / n;
        let side = |f: fn(&Sample) -> Option<f64>| {
            let values: Vec<f64> = samples.iter().filter_map(f).collect();
            (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
        };
        (!samples.is_empty()).then(|| Self {
            avg_fps: mean(|s| s.avg_fps),
            low_1pct_fps: mean(|s| s.low_1pct_fps),
            stutters: samples.iter().map(|s| s.stutters).sum::<u64>() / samples.len() as u64,
            cpu_ms: side(|s| s.cpu_ms),
            gpu_ms: side(|s| s.gpu_ms),
        })
    }

    pub fn limit(&self) -> Limit {
        Limit::of(self.cpu_ms, self.gpu_ms)
    }
}

/// The average FPS a change made over the baseline runs before and after it, as a
/// fraction; negative when it was slower, and 0 within `noise`, which those two runs'
/// spread may widen.
pub fn difference(before: &Sample, with: &Sample, after: &Sample, noise: f64) -> Option<f64> {
    let base = (before.avg_fps + after.avg_fps) / 2.0;
    if !(base > 0.0 && with.avg_fps.is_finite()) {
        return None;
    }
    let noise = noise.max((before.avg_fps - after.avg_fps).abs() / base);
    let difference = with.avg_fps / base - 1.0;
    Some(if difference.abs() > noise {
        difference
    } else {
        0.0
    })
}

/// [`difference`] where it is a gain.
pub fn gain(before: &Sample, with: &Sample, after: &Sample, noise: f64) -> Option<f64> {
    difference(before, with, after, noise).filter(|&gain| gain > 0.0)
}

/// A measured change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Suggestion {
    #[serde(flatten)]
    pub change: Change,
    /// The average FPS it gained on its own, as a fraction; negative when it lost.
    pub gain: f64,
    /// A screenshot of the scene with it, next to [`Results::screenshot`]; empty when it
    /// changes nothing a picture shows.
    pub screenshot: String,
    /// What `screenshot` is compared with, where that isn't [`Results::screenshot`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
}

/// One graphics API's measurement.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ApiRun {
    pub api: String,
    /// `None`: it didn't run on this computer.
    pub sample: Option<Sample>,
}

/// What a run found. The worker writes it; the game keeps it until the next run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Results {
    pub version: u32,
    /// The player's settings as measured.
    pub baseline: Sample,
    /// The screenshot every suggestion's is compared with.
    pub screenshot: String,
    pub suggestions: Vec<Suggestion>,
    /// Extra settings were tried, not only the player's own measured.
    #[serde(default)]
    pub tested: bool,
    /// Every graphics API measured, the one in use first; empty until they are tested.
    #[serde(default)]
    pub apis: Vec<ApiRun>,
    /// The hardware and build measured, set by the game that keeps the results.
    #[serde(default)]
    pub identity: Identity,
}

/// What results hold for: another GPU, driver or game build may answer differently.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Identity {
    pub gpu_name: String,
    pub driver: String,
    pub game_build: String,
}

impl Identity {
    pub fn new(gpu: &Gpu, game_build: impl Into<String>) -> Self {
        Self {
            gpu_name: gpu.name.trim().to_owned(),
            driver: gpu.driver.trim().to_owned(),
            game_build: game_build.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fps(avg_fps: f64) -> Sample {
        Sample {
            avg_fps,
            low_1pct_fps: avg_fps,
            stutters: 0,
            cpu_ms: None,
            gpu_ms: None,
        }
    }

    #[test]
    fn a_gain_counts_only_beyond_the_noise_between_baselines() {
        // 100 and 100 around 120: a fifth faster.
        let steady = gain(&fps(100.0), &fps(120.0), &fps(100.0), API_NOISE).unwrap();
        assert!((steady - 0.2).abs() < 1e-9);
        // 2% is under the floor; 20% is under baselines that themselves moved 40%.
        assert_eq!(gain(&fps(100.0), &fps(102.0), &fps(100.0), API_NOISE), None);
        assert_eq!(gain(&fps(80.0), &fps(120.0), &fps(120.0), API_NOISE), None);
        // A loss is reported as one, and as nothing within the noise.
        let loss = |with| difference(&fps(100.0), &fps(with), &fps(100.0), NOISE).unwrap();
        assert!((loss(80.0) + 0.2).abs() < 1e-9);
        assert_eq!(loss(98.0), 0.0);
    }

    #[test]
    fn only_a_setting_that_draws_more_than_the_suggestion_is_a_candidate() {
        let of = |key: &str| CANDIDATES.iter().find(|c| c.key == key).unwrap();
        let distant = of("simpleDistantChunks");
        assert!(distant.cuts("0") && distant.cuts("16"));
        assert!(!distant.cuts("8"));
        assert!(!of("mipmapLevels").cuts("0"));
        assert!(of("renderClouds").cuts("true") && !of("renderClouds").cuts("false"));
    }
}
