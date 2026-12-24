//! The resampler: the DAC's samples, at `SOUNDBIAS`'s rate, converted to the audio device's
//! rate.
//!
//! The queue (`audio.rs`) carries samples at whatever rate the core produced them, and the
//! device consumes at a fixed rate, so someone has to convert. This is that someone, on the
//! consuming side (`crate::audio::Consumer`'s reader).
//!
//! It is a band-limited interpolator: every output sample is a weighted sum of the input
//! samples around its fractional position, weighted by a windowed `sinc`. A `sinc` is the ideal
//! low-pass, so the same kernel does both jobs:
//!
//! - **upsampling** (`dac < device`, the common case: 32.768 kHz into 44.1/48 kHz) —
//!   interpolation, no aliasing to prevent;
//! - **downsampling** (`dac > device`, a raised `SOUNDBIAS` cycle: up to 262.144 kHz) — the
//!   same kernel is stretched by `rho = max(1, ratio)`, lowering its cutoff to the device's
//!   Nyquist so content above it can't fold back.
//!
//! Streaming state is a fractional **position** (where the next output sits among the buffered
//! input, in input samples) and the buffered input itself.
use std::collections::VecDeque;

use super::Sample;

/// The kernel's half-width in `sinc` lobes (zero crossings each side) at the reference rate.
/// More lobes = sharper cutoff and a longer kernel; this is plenty for the GBA's 8-bit-ish
/// sources.
const LOBES: f64 = 8.0;
/// Table entries per lobe: how finely the kernel is sampled for linear interpolation.
const TABLE_STEPS: usize = 512;
/// The input buffer's initial room, so the steady state doesn't reallocate in the callback.
const INITIAL_BUFFER: usize = 4096;

/// Converts the DAC's sample stream to the device's rate. See the module docs.
pub struct Resampler {
    dac_rate: u32,
    device_rate: u32,
    /// Input samples per output sample: `dac_rate / device_rate`.
    ratio: f64,
    /// `max(1, ratio)`: the kernel's stretch, and the reciprocal of its cutoff.
    rho: f64,
    /// The kernel's half-width in input samples: `rho * LOBES`.
    half: f64,
    /// The next output's position, in input samples, relative to `buffer[0]`.
    position: f64,
    /// Input samples not yet passed, oldest first. Ranges over the kernel's support.
    buffer: VecDeque<Sample>,
    /// `kernel(x)` for `x` in `[0, LOBES]`, sampled every `1/TABLE_STEPS` for linear
    /// interpolation.
    table: Vec<f32>,
}

impl Resampler {
    /// A resampler converting from `dac_rate` to `device_rate`.
    pub fn new(dac_rate: u32, device_rate: u32) -> Resampler {
        let table = (0..=(LOBES * TABLE_STEPS as f64) as usize).map(|i| kernel(i as f64 / TABLE_STEPS as f64) as f32).collect();
        // Put garbage values in ratio, rho half. Update to be consistent with dac_rate
        let mut resampler = Resampler {
            dac_rate: 0,
            device_rate: device_rate.max(1),
            ratio: 1.0,
            rho: 1.0,
            half: LOBES,
            position: 0.0,
            buffer: VecDeque::with_capacity(INITIAL_BUFFER),
            table,
        };
        resampler.set_dac_rate(dac_rate);
        resampler
    }

    /// The input rate changed: the next `next` uses the new ratio. The
    /// buffered input and the position carry over.
    pub fn set_dac_rate(&mut self, dac_rate: u32) {
        self.dac_rate = dac_rate.max(1);
        self.ratio = self.dac_rate as f64 / self.device_rate as f64;
        self.rho = self.ratio.max(1.0);
        self.half = self.rho * LOBES;
    }

    pub fn dac_rate(&self) -> u32 {
        self.dac_rate
    }

    pub fn device_rate(&self) -> u32 {
        self.device_rate
    }

    /// Input samples per output sample.
    pub fn ratio(&self) -> f64 {
        self.ratio
    }

    /// Queue one input sample.
    pub fn push(&mut self, sample: Sample) {
        self.buffer.push_back(sample);
    }

    /// The next output sample, or `None` while the kernel's look-ahead isn't buffered yet (push
    /// more and ask again). Never blocks.
    #[allow(clippy::should_implement_trait, reason = "a push-driven pull API, not a collection iterator")]
    pub fn next(&mut self) -> Option<Sample> {
        let len = self.buffer.len();
        if self.position + self.half >= len as f64 {
            return None;
        }
        let lo = (self.position - self.half).ceil().max(0.0) as usize;
        let hi = ((self.position + self.half).floor() as usize).min(len - 1);
        let mut left = 0.0;
        let mut right = 0.0;
        for k in lo..=hi {
            let sample = self.buffer[k];
            let weight = self.weight(self.position, k);
            left += sample.left as f64 * weight;
            right += sample.right as f64 * weight;
        }
        // Advance, then forget what the next window can no longer reach. Dropping keeps the
        // position near `half` (it never grows), so the fractional arithmetic stays precise.
        self.position += self.ratio;
        let drop = (self.position - self.half).ceil().max(0.0) as usize;
        let drop = drop.min(self.buffer.len());
        if drop > 0 {
            self.buffer.drain(..drop);
            self.position -= drop as f64;
        }
        Some(Sample { left: code(left), right: code(right) })
    }

    /// The weight input sample `index` contributes to an output at fractional `position` (both
    /// measured in input samples): the windowed sinc at the sample's normalised distance,
    /// `K(u) = kernel(|u| / rho) / rho`, where `u = position - index`.
    fn weight(&self, position: f64, index: usize) -> f64 {
        let x = (position - index as f64).abs() / self.rho;
        if x >= LOBES {
            return 0.0;
        }
        // `kernel` sampled into `table`; interpolate the two nearest entries.
        let t = x * TABLE_STEPS as f64;
        let i = t as usize;
        let frac = t - i as f64;
        let a = self.table[i] as f64;
        let b = self.table.get(i + 1).copied().unwrap_or(0.0) as f64;
        // The 1/rho keeps a constant input constant
        (a + (b - a) * frac) / self.rho
    }
}

/// The windowed sinc itself, `sinc(x) * hann(x)`: the shape the table samples and `weight`
/// evaluates. Support `[-LOBES, LOBES]`, zero beyond.
fn kernel(x: f64) -> f64 {
    sinc(x) * hann(x)
}

/// `sin(pi x)/(pi x)`, 1 at 0.
fn sinc(x: f64) -> f64 {
    if x == 0.0 {
        1.0
    } else {
        let p = std::f64::consts::PI * x;
        p.sin() / p
    }
}

/// A Hann window over `[-LOBES, LOBES]`, 1 at the centre.
fn hann(x: f64) -> f64 {
    0.5 * (1.0 + (std::f64::consts::PI * x / LOBES).cos())
}

/// A weighted sum back to a DAC code, rounded and clamped to the 10-bit range (the kernel can
/// ring slightly past the inputs it combines).
fn code(value: f64) -> u16 {
    value.round().clamp(0.0, 0x3FF as f64) as u16
}

#[cfg(test)]
mod tests;
