//! The audio sink: a cpal output stream fed by the shared driver (`yagbae_core::audio::Output`).
//!
//! The core mixes at the DAC's rate (`SOUNDBIAS`); this resamples to the device's rate and hands
//! the result to cpal. `Audio` owns the stream — dropping it stops playback — and the DAC rate
//! and bias, which the frontend keeps current from `Gba::audio_rate` / `Gba::audio_bias` and the
//! callback reads on each buffer.
//!
//! The driver (`Output::fill`) is shared with the headless `wav` dump; only the sink differs.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU16, AtomicU32, AtomicUsize, Ordering};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use yagbae_core::audio::{Consumer, Output, Sample};

/// How many DAC-rate samples the core may queue ahead of the device. A few frames' worth; it
/// only sets the latency/underrun tradeoff.
pub const QUEUE: usize = 8192;

/// The playing cpal stream, and the DAC rate and bias its callback reads.
pub struct Audio {
    /// Kept alive: dropping the stream stops playback.
    _stream: cpal::Stream,
    /// The current DAC rate (`SOUNDBIAS`), stored by the frontend and read by the callback.
    dac_rate: Arc<AtomicU32>,
    /// The current DAC bias (`SOUNDBIAS`), the level silence sits at, likewise.
    bias: Arc<AtomicU16>,
    /// Frames the device asked for but the queue couldn't supply, since start: the crackle
    /// signal, read by the overlay.
    underruns: Arc<AtomicUsize>,
    /// The output volume, 0-100 (%), read by the callback.
    volume: Arc<AtomicU8>,
}

impl Audio {
    /// Start playing `consumer` on the default output device, resampling from `dac_rate` and
    /// centering on `bias`. `Err` is why there is no sound; the caller logs it and runs silent.
    pub fn start(consumer: Consumer, dac_rate: u32, bias: u16, volume: u8) -> Result<Audio, String> {
        let device = cpal::default_host().default_output_device().ok_or_else(|| "no output device".to_string())?;
        let supported = device.default_output_config().map_err(|error| format!("no output config: {error}"))?;
        let sample_format = supported.sample_format();
        let config = supported.config();
        let channels = config.channels as usize;
        let device_rate = config.sample_rate;
        let rate = Arc::new(AtomicU32::new(dac_rate));
        let bias = Arc::new(AtomicU16::new(bias));
        let volume = Arc::new(AtomicU8::new(volume.min(100)));
        let underruns = Arc::new(AtomicUsize::new(0));
        let output = Output::new(consumer, dac_rate, device_rate);

        // F32 and I16 cover the common outputs; anything else runs silent rather than guessing.
        let stream = match sample_format {
            cpal::SampleFormat::F32 => {
                let (mut output, rate, bias, underruns, volume, mut scratch) =
                    (output, Arc::clone(&rate), Arc::clone(&bias), Arc::clone(&underruns), Arc::clone(&volume), Vec::new());
                device.build_output_stream(
                    config,
                    move |data: &mut [f32], _| {
                        let frames = data.len() / channels;
                        let produced = resample(&mut output, &rate, &mut scratch, frames);
                        if produced < frames {
                            underruns.fetch_add(frames - produced, Ordering::Relaxed);
                        }
                        let bias = bias.load(Ordering::Relaxed);
                        let gain = volume.load(Ordering::Relaxed) as f32 / 100.0;
                        for (frame, chunk) in data.chunks_mut(channels).enumerate().take(produced) {
                            let [left, right] = scratch[frame].to_f32(bias);
                            interleave(chunk, left * gain, right * gain);
                        }
                        for out in &mut data[produced * channels..] {
                            *out = 0.0; // underrun: silence
                        }
                    },
                    |error| eprintln!("audio: {error}"),
                    None,
                )
            }
            cpal::SampleFormat::I16 => {
                let (mut output, rate, bias, underruns, volume, mut scratch) =
                    (output, Arc::clone(&rate), Arc::clone(&bias), Arc::clone(&underruns), Arc::clone(&volume), Vec::new());
                device.build_output_stream(
                    config,
                    move |data: &mut [i16], _| {
                        let frames = data.len() / channels;
                        let produced = resample(&mut output, &rate, &mut scratch, frames);
                        if produced < frames {
                            underruns.fetch_add(frames - produced, Ordering::Relaxed);
                        }
                        let bias = bias.load(Ordering::Relaxed);
                        let gain = volume.load(Ordering::Relaxed) as i32;
                        for (frame, chunk) in data.chunks_mut(channels).enumerate().take(produced) {
                            let [left, right] = scratch[frame].to_i16(bias);
                            interleave(chunk, (left as i32 * gain / 100) as i16, (right as i32 * gain / 100) as i16);
                        }
                        for out in &mut data[produced * channels..] {
                            *out = 0; // underrun: silence
                        }
                    },
                    |error| eprintln!("audio: {error}"),
                    None,
                )
            }
            format => return Err(format!("unsupported sample format {format:?}")),
        }
        .map_err(|error| format!("couldn't build the output stream: {error}"))?;
        stream.play().map_err(|error| format!("couldn't start the stream: {error}"))?;
        Ok(Audio { _stream: stream, dac_rate: rate, bias, underruns, volume })
    }

    /// The DAC rate changed (`SOUNDBIAS`); the callback picks it up on the next buffer.
    pub fn set_dac_rate(&self, rate: u32) {
        self.dac_rate.store(rate, Ordering::Relaxed);
    }

    /// The DAC bias changed (`SOUNDBIAS`); likewise.
    pub fn set_bias(&self, bias: u16) {
        self.bias.store(bias, Ordering::Relaxed);
    }

    /// The output volume changed (0-100%); the callback applies it on the next buffer.
    pub fn set_volume(&self, volume: u8) {
        self.volume.store(volume.min(100), Ordering::Relaxed);
    }

    /// Frames the device asked for but the queue couldn't supply, since start (crackle).
    pub fn underruns(&self) -> usize {
        self.underruns.load(Ordering::Relaxed)
    }
}

/// Refill `scratch` with `frames` resampled frames at the current DAC rate. Returns how many
/// were produced; a short count is an underrun.
fn resample(output: &mut Output, dac_rate: &AtomicU32, scratch: &mut Vec<Sample>, frames: usize) -> usize {
    output.set_dac_rate(dac_rate.load(Ordering::Relaxed));
    scratch.resize(frames, Sample::default());
    output.fill(&mut scratch[..frames])
}

/// One frame into the device's interleaved channels: left, right, then silence on any extra.
fn interleave<T: Copy + Default>(chunk: &mut [T], left: T, right: T) {
    for (channel, out) in chunk.iter_mut().enumerate() {
        *out = if channel == 0 {
            left
        } else if channel == 1 {
            right
        } else {
            T::default()
        };
    }
}
