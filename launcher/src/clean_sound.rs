use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use horizon_launcher::instances;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

const QUIET: Duration = Duration::from_secs(3);
const LOUDNESS: f32 = 0.4;
const FADE: f32 = 0.12;
const WOBBLE: f32 = 0.1;
const MOST: usize = 24;
const LARGEST: u64 = 4 << 20;

struct Clip {
    rate: f32,
    samples: Vec<f32>,
}

struct Voice {
    clip: Arc<Clip>,
    at: f64,
    speed: f64,
    gain: [f32; 2],
    fading: Option<f32>,
}

#[derive(Default)]
struct Mixer {
    voices: Vec<Voice>,
}

impl Mixer {
    fn fill(&mut self, out: &mut [f32], channels: usize, rate: f32) {
        out.fill(0.);
        for voice in &mut self.voices {
            let step = f64::from(voice.clip.rate / rate) * voice.speed;
            for frame in out.chunks_exact_mut(channels) {
                let (at, part) = (voice.at as usize, voice.at.fract() as f32);
                let Some(sample) = voice.clip.samples.get(at) else {
                    break;
                };
                let next = voice.clip.samples.get(at + 1).unwrap_or(&0.);
                let left = voice.fading.map_or(1., |left| left / FADE);
                let heard = (sample + (next - sample) * part) * left;
                match frame {
                    [only] => *only += heard * (voice.gain[0] + voice.gain[1]) / 2.,
                    [left, right, ..] => {
                        *left += heard * voice.gain[0];
                        *right += heard * voice.gain[1];
                    }
                    [] => {}
                }
                voice.at += step;
                voice.fading = voice.fading.map(|left| (left - 1. / rate).max(0.));
            }
        }
        out.iter_mut().for_each(|s| *s = s.clamp(-1., 1.));
        self.voices
            .retain(|v| (v.at as usize) < v.clip.samples.len() && v.fading != Some(0.));
    }

    fn hush(&mut self) {
        for voice in &mut self.voices {
            voice.fading.get_or_insert(FADE);
        }
    }
}

struct Variant {
    file: PathBuf,
    gain: f32,
    pitch: f32,
}

type Library = HashMap<String, Vec<Variant>>;

fn library(resources: &Path) -> Result<Library, String> {
    let home = resources.join("assets/minecraft");
    let list = home.join("sounds.json");
    let failed = |e: String| format!("{}: {e}", list.display());
    let bytes = instances::read_capped(&list, LARGEST).map_err(|e| failed(e.to_string()))?;
    let all: HashMap<String, serde_json::Value> =
        serde_json::from_slice(&bytes).map_err(|e| failed(e.to_string()))?;
    let variant = |sound: &serde_json::Value| {
        let name = sound.as_str().or_else(|| sound["name"].as_str())?;
        let name = name.strip_prefix("minecraft:").unwrap_or(name);
        let plain = name
            .split('/')
            .all(|part| !part.is_empty() && !part.contains(['.', '\\', ':']));
        let number = |key: &str| sound[key].as_f64().unwrap_or(1.) as f32;
        (plain && sound["type"] != "event").then(|| Variant {
            file: home.join("sounds").join(format!("{name}.ogg")),
            gain: number("volume"),
            pitch: number("pitch"),
        })
    };
    let used = crate::clean_idle::sound_names();
    let kept = all
        .into_iter()
        .filter(|(event, _)| used.contains(&event.as_str()));
    Ok(kept
        .map(|(event, entry)| {
            (
                event,
                entry["sounds"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(variant)
                    .collect(),
            )
        })
        .collect())
}

fn decode(file: &Path) -> Result<Clip, String> {
    use symphonia::core::audio::SampleBuffer;
    use symphonia::core::{io::MediaSourceStream, probe::Hint};
    let failed = |e: String| format!("{}: {e}", file.display());
    let bytes = instances::read_capped(file, LARGEST).map_err(|e| failed(e.to_string()))?;
    let stream = MediaSourceStream::new(Box::new(std::io::Cursor::new(bytes)), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("ogg");
    let probe = symphonia::default::get_probe();
    let mut format = probe
        .format(&hint, stream, &Default::default(), &Default::default())
        .map_err(|e| failed(e.to_string()))?
        .format;
    let track = format
        .default_track()
        .ok_or_else(|| failed("no sound in it".into()))?;
    let codecs = symphonia::default::get_codecs();
    let mut decoder = codecs
        .make(&track.codec_params, &Default::default())
        .map_err(|e| failed(e.to_string()))?;
    let (mut samples, mut rate) = (Vec::new(), 0);
    while let Ok(packet) = format.next_packet() {
        let heard = decoder.decode(&packet).map_err(|e| failed(e.to_string()))?;
        let spec = *heard.spec();
        rate = spec.rate;
        let mut buffer = SampleBuffer::<f32>::new(heard.capacity() as u64, spec);
        buffer.copy_interleaved_ref(heard);
        let channels = spec.channels.count();
        samples.extend(
            buffer
                .samples()
                .chunks_exact(channels)
                .map(|f| f.iter().sum::<f32>() / channels as f32),
        );
    }
    if samples.is_empty() {
        return Err(failed("no sound in it".into()));
    }
    Ok(Clip {
        rate: rate as f32,
        samples,
    })
}

fn open(mixer: &Arc<Mutex<Mixer>>, broken: &Arc<AtomicBool>) -> Result<cpal::Stream, String> {
    fn start<T: SizedSample + FromSample<f32>>(
        device: &cpal::Device,
        config: &cpal::StreamConfig,
        mixer: Arc<Mutex<Mixer>>,
        broken: Arc<AtomicBool>,
    ) -> Result<cpal::Stream, cpal::BuildStreamError> {
        let (channels, rate) = (usize::from(config.channels), config.sample_rate.0 as f32);
        let mut mixed = Vec::new();
        let fill = move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
            mixed.resize(out.len(), 0.);
            mixer
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .fill(&mut mixed, channels, rate);
            for (out, sample) in out.iter_mut().zip(&mixed) {
                *out = T::from_sample(*sample);
            }
        };
        let stopped = move |e| {
            eprintln!("The launcher's sound stopped: {e}");
            broken.store(true, Ordering::Relaxed);
        };
        device.build_output_stream(config, fill, stopped, None)
    }
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("No speakers or headphones")?;
    let found = device.default_output_config().map_err(|e| e.to_string())?;
    let (config, mixer, broken) = (found.config(), mixer.clone(), broken.clone());
    let stream = match found.sample_format() {
        SampleFormat::F32 => start::<f32>(&device, &config, mixer, broken),
        SampleFormat::I32 => start::<i32>(&device, &config, mixer, broken),
        SampleFormat::I16 => start::<i16>(&device, &config, mixer, broken),
        other => return Err(format!("The sound device wants {other}")),
    };
    let stream = stream.map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

enum Told {
    Ready,
    Play {
        event: &'static str,
        gain: f32,
        side: f32,
    },
    Hush,
}

pub(super) struct Speaker(mpsc::Sender<Told>);

impl Speaker {
    pub(super) fn new(resources: PathBuf) -> Option<Self> {
        if std::env::var_os("HORIZON_NO_AUDIO").is_some() {
            return None;
        }
        let (tell, told) = mpsc::channel();
        let thread = std::thread::Builder::new().name("character-sounds".into());
        match thread.spawn(move || speak(&resources, &told)) {
            Ok(_) => Some(Self(tell)),
            Err(e) => {
                eprintln!("No character sounds: {e}");
                None
            }
        }
    }

    fn tell(&self, told: Told) {
        let _ = self.0.send(told);
    }

    pub(super) fn ready(&self) {
        self.tell(Told::Ready);
    }

    pub(super) fn play(&self, event: &'static str, gain: f32, side: f32) {
        self.tell(Told::Play { event, gain, side });
    }

    pub(super) fn hush(&self) {
        self.tell(Told::Hush);
    }
}

fn learn(known: &mut Option<Library>, resources: &Path) {
    if known.is_none() {
        match library(resources) {
            Ok(library) => *known = Some(library),
            Err(e) => eprintln!("No character sounds: {e}"),
        }
    }
}

fn speak(resources: &Path, told: &mpsc::Receiver<Told>) {
    let mut known = None;
    let mixer = Arc::new(Mutex::new(Mixer::default()));
    let broken = Arc::new(AtomicBool::new(false));
    let mut stream = None;
    let mut clips: HashMap<PathBuf, Arc<Clip>> = HashMap::new();
    let mut played = std::process::id();
    loop {
        let next = match stream {
            Some(_) => told.recv_timeout(QUIET),
            None => told.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let mixing = || mixer.lock().unwrap_or_else(PoisonError::into_inner);
        if broken.swap(false, Ordering::Relaxed) {
            stream = None;
            mixing().voices.clear();
        }
        let next = match next {
            Ok(next) => next,
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {
                if mixing().voices.is_empty() {
                    stream = None;
                    clips.clear();
                }
                continue;
            }
        };
        if matches!(next, Told::Hush) {
            mixing().hush();
            continue;
        }
        if matches!(next, Told::Ready) {
            learn(&mut known, resources);
        }
        let Some(library) = &known else {
            continue;
        };
        if stream.is_none() {
            match open(&mixer, &broken) {
                Ok(opened) => stream = Some(opened),
                Err(e) => {
                    eprintln!("No character sounds: {e}");
                    continue;
                }
            }
        }
        let Told::Play { event, gain, side } = next else {
            continue;
        };
        played = played.wrapping_add(1);
        let chance = |k: u32| crate::rain::hash(played.wrapping_mul(3) + k);
        let variants = library.get(event).map_or(&[][..], Vec::as_slice);
        let Some(variant) = variants.get((chance(0) * variants.len() as f32) as usize) else {
            continue;
        };
        let clip = match clips.get(&variant.file) {
            Some(clip) => clip.clone(),
            None => match decode(&variant.file) {
                Ok(clip) => clips
                    .entry(variant.file.clone())
                    .or_insert(Arc::new(clip))
                    .clone(),
                Err(e) => {
                    eprintln!("{e}");
                    continue;
                }
            },
        };
        let gain = gain * variant.gain * LOUDNESS;
        let mut mixer = mixing();
        if mixer.voices.len() < MOST {
            mixer.voices.push(Voice {
                clip,
                at: 0.,
                speed: f64::from(variant.pitch * (1. + WOBBLE * (chance(1) - 0.5))),
                gain: [gain * (1. - side.max(0.)), gain * (1. + side.min(0.))],
                fading: None,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voice(gain: [f32; 2]) -> Voice {
        let clip = Arc::new(Clip {
            rate: 100.,
            samples: vec![0.5; 100],
        });
        Voice {
            clip,
            at: 0.,
            speed: 1.,
            gain,
            fading: None,
        }
    }

    #[test]
    fn voices_are_added_up_and_let_go_when_they_end() {
        let mut mixer = Mixer {
            voices: vec![voice([1., 0.]), voice([0.5, 0.5])],
        };
        let mut out = [9.; 80];
        mixer.fill(&mut out, 2, 100.);
        assert_eq!(out[..2], [0.75, 0.25]);
        assert_eq!(mixer.voices.len(), 2);
        mixer.fill(&mut [0.; 400], 2, 100.);
        assert!(mixer.voices.is_empty());
        mixer.fill(&mut out, 2, 100.);
        assert_eq!(out, [0.; 80]);
    }

    #[test]
    fn many_voices_never_get_louder_than_the_loudest() {
        let mut mixer = Mixer {
            voices: (0..9).map(|_| voice([1.; 2])).collect(),
        };
        let mut out = [0.; 20];
        mixer.fill(&mut out, 1, 100.);
        assert_eq!(out, [1.; 20]);
    }

    #[test]
    fn hushing_fades_out_fast() {
        let mut mixer = Mixer {
            voices: vec![voice([1.; 2])],
        };
        mixer.hush();
        let mut out = [0.; 40];
        mixer.fill(&mut out, 1, 100.);
        assert!(out[0] > out[5] && out[5] > out[10] && out[20] == 0.);
        assert!(mixer.voices.is_empty());
    }

    #[test]
    fn sounds_that_come_later_are_found() {
        let dir = tempfile::tempdir().unwrap();
        let mut known = None;
        learn(&mut known, dir.path());
        assert!(known.is_none());
        let home = dir.path().join("assets/minecraft");
        std::fs::create_dir_all(&home).unwrap();
        let list = r#"{"entity.wolf.ambient": {"sounds": ["mob/bark"]}}"#;
        std::fs::write(home.join("sounds.json"), list).unwrap();
        learn(&mut known, dir.path());
        assert_eq!(known.unwrap().len(), 1);
    }

    #[test]
    fn a_sound_list_cannot_point_outside_the_sounds() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("assets/minecraft");
        std::fs::create_dir_all(&home).unwrap();
        let list = r#"{"entity.wolf.ambient": {"sounds": ["mob/bark", "../../up", "C:/up", {"name": "minecraft:mob/low", "volume": 0.5}]},
            "music.menu": {"sounds": ["music/one"]}}"#;
        std::fs::write(home.join("sounds.json"), list).unwrap();
        let library = library(dir.path()).unwrap();
        assert_eq!(library.len(), 1);
        let files: Vec<_> = library["entity.wolf.ambient"]
            .iter()
            .map(|v| (v.file.clone(), v.gain))
            .collect();
        let at = |name: &str| home.join("sounds").join(name);
        assert_eq!(files, [(at("mob/bark.ogg"), 1.), (at("mob/low.ogg"), 0.5)]);
    }
}
