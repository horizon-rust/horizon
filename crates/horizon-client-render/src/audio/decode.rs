//! Ogg/Vorbis sound decoding and bounded LRU buffer cache.
use horizon_assets::resource_source::Resource;
use std::{collections::HashMap, sync::Arc};

/// Decoded interleaved samples, their rate and channel count (`None`: the file did not load).
pub(super) type Samples = Option<(Arc<Vec<f32>>, u32, u16)>;

/// Decoded static sounds (`SoundBufferLibrary`'s buffers), dropped least
/// recently used first past `CACHE_BYTES`: kept forever, every sound heard in
/// a session stayed (up to 1.4 GiB of samples, villages playing hundreds).
#[derive(Default)]
pub(super) struct SoundCache {
    pub(super) entries: HashMap<String, (Samples, u64)>,
    pub(super) bytes: usize,
    clock: u64,
}

pub(super) const CACHE_BYTES: usize = 64 << 20;

impl SoundCache {
    pub(super) fn get(&mut self, key: &str) -> Option<Samples> {
        self.clock += 1;
        let entry = self.entries.get_mut(key)?;
        entry.1 = self.clock;
        Some(entry.0.clone())
    }
    pub(super) fn insert(&mut self, key: String, samples: Samples) {
        self.clock += 1;
        self.bytes += Self::size(&samples);
        if let Some((old, _)) = self.entries.insert(key, (samples, self.clock)) {
            self.bytes -= Self::size(&old);
        }
        while self.bytes > CACHE_BYTES && self.entries.len() > 1 {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some((gone, _)) = self.entries.remove(&oldest) {
                self.bytes -= Self::size(&gone);
            }
        }
    }
    fn size(samples: &Samples) -> usize {
        samples
            .as_ref()
            .map_or(0, |(s, _, _)| s.len() * std::mem::size_of::<f32>())
    }
}

pub(super) fn decode(resource: &Resource) -> Option<(Vec<f32>, u32, u16)> {
    use symphonia::core::{
        audio::SampleBuffer, codecs::DecoderOptions, formats::FormatOptions, io::MediaSourceStream,
        meta::MetadataOptions, probe::Hint,
    };
    let file = std::io::Cursor::new(resource.read().ok()?);
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("ogg");
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            stream,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .ok()?;
    let mut format = probed.format;
    let track = format.default_track()?;
    let id = track.id;
    let rate = track.codec_params.sample_rate?;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .ok()?;
    let estimated = track
        .codec_params
        .n_frames
        .and_then(|n| {
            let ch = track.codec_params.channels.map_or(1, |c| c.count().min(2));
            usize::try_from(n).ok()?.checked_mul(ch)
        })
        .unwrap_or(0);
    // Cap preallocation so malformed headers cannot force an excessive upfront allocation.
    let mut samples = Vec::with_capacity(estimated.min(4 * 1024 * 1024));
    let mut sample_buf: Option<SampleBuffer<f32>> = None;
    let mut channels = 0u16;
    while let Ok(packet) = format.next_packet() {
        if packet.track_id() != id {
            continue;
        }
        let Ok(buffer) = decoder.decode(&packet) else {
            continue;
        };
        let spec = *buffer.spec();
        let frame_channels = spec.channels.count().max(1);
        let needed = buffer.capacity().saturating_mul(spec.channels.count());
        let decoded = match &mut sample_buf {
            Some(buf) if buf.capacity() >= needed => buf,
            slot => slot.insert(SampleBuffer::<f32>::new(buffer.capacity() as u64, spec)),
        };
        decoded.copy_interleaved_ref(buffer);
        if channels == 0 {
            channels = frame_channels.min(2) as u16;
        }
        if frame_channels <= 2 {
            samples.extend_from_slice(decoded.samples());
        } else {
            // OpenAL plays multi-channel buffers direct; a stereo output hears the odd/even split.
            for frame in decoded.samples().chunks(frame_channels) {
                let (mut left, mut right) = (0.0, 0.0);
                let (mut lefts, mut rights) = (0.0f32, 0.0f32);
                for (i, sample) in frame.iter().enumerate() {
                    if i.is_multiple_of(2) {
                        left += sample;
                        lefts += 1.0;
                    } else {
                        right += sample;
                        rights += 1.0;
                    }
                }
                samples.push(left / lefts.max(1.0));
                samples.push(right / rights.max(1.0));
            }
        }
    }
    if channels == 0 {
        return None;
    }
    // Trim exponential growth slack so cached sounds and streamed music hold only their samples.
    samples.shrink_to_fit();
    Some((samples, rate, channels))
}
