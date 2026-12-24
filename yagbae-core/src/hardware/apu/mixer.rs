//! The mixer: the six channels' levels into the DAC's unsigned 10-bit stereo sample.
//! Values from GBATEK ("GBA Sound Control Registers", "Max Output Levels").
//!
//! This is the y axis's last stage. Each source already comes in at one amplitude scale
//! (`level.rs`). The enabled sources are summed, the DAC's bias (`SOUNDBIAS`'s, `0x200` by
//! default) lifts the signed sum into the DAC's unsigned 10-bit range, the sum is quantized to
//! the DAC's depth (`SOUNDBIAS`'s amplitude resolution: 9, 8, 7 or 6 bits), and values outside
//! `0..=0x3FF` are clipped.
//!
//! Volumes are split by when they apply. A channel's own volume (the square/noise envelope, the
//! wave level, a FIFO's 50/100%) is already in its `Level`, from `level.rs`. The mixer applies
//! only the *global* ones.
//!
//! The register bits live in `apu.rs`, which builds `Control`; this module knows only volumes,
//! enables, the bias, the depth and shares.

use super::level::{Gain, Level};

/// The mixer's output type lives with the rest of the host-output path (`audio.rs`).
pub use crate::audio::Sample;

/// The DAC's output (GBATEK): 10 bits, unsigned.
const MIN: i32 = 0;
const MAX: i32 = 0x3FF;
/// A FIFO's share of the mix against a PSG channel's: GBATEK, ±0x200 vs ±0x80.
const FIFO_SHARE: i32 = 4;

/// The six channels' levels at the instant being mixed, as `level.rs` normalizes them (±`FULL`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sources {
    /// PSG channels 1–4.
    pub psg: [Level; 4],
    /// Direct Sound FIFOs A and B.
    pub fifo: [Level; 2],
}

/// One output's mix settings, from `SOUNDCNT_L` and `SOUNDCNT_H`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputMix {
    /// The PSG channels' shared gain: the master volume composed with the PSG volume.
    pub psg: Gain,
    /// The PSG channels enabled, bit 0 = channel 1.
    pub psg_enabled: u8,
    /// The FIFOs enabled, bit 0 = A.
    pub fifo_enabled: u8,
}

/// The mixer's control inputs: one `OutputMix` per side, and the DAC's shared bias.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Control {
    pub left: OutputMix,
    pub right: OutputMix,
    /// The DAC's bias, from `SOUNDBIAS`: added to the signed mix, the midpoint of the output at
    /// the reset value (`0x200`).
    pub bias: i32,
    /// The DAC's depth in bits, from `SOUNDBIAS`'s amplitude resolution: 9, 8, 7 or 6. The
    /// output is quantized to this many levels.
    pub bits: u8,
}

impl Control {
    /// Mix one stereo sample: scale each enabled source, sum, bias, clip.
    #[allow(dead_code)]
    pub fn mix(&self, sources: Sources) -> Sample {
        Sample { left: self.mix_output(&self.left, sources), right: self.mix_output(&self.right, sources) }
    }

    /// One output: each enabled PSG channel scaled by the shared gain, then each enabled FIFO
    /// at its share, summed, lifted by the bias and clipped.

    fn mix_output(&self, output: &OutputMix, sources: Sources) -> u16 {
        let mut sum: Level = 0;
        for (channel, &level) in sources.psg.iter().enumerate() {
            if output.psg_enabled & (1 << channel) != 0 {
                sum += output.psg.scale_level(level);
            }
        }
        for (fifo, &level) in sources.fifo.iter().enumerate() {
            if output.fifo_enabled & (1 << fifo) != 0 {
                sum += level * FIFO_SHARE;
            }
        }
        quantize((sum + self.bias).clamp(MIN, MAX), self.bits) as u16
    }
}

/// The DAC's resolution: the PWM represents `2^bits` levels across the 10-bit range, so the low
/// `10 - bits` bits are dropped (a coarser grid over the same range, not a smaller one).
fn quantize(value: i32, bits: u8) -> i32 {
    let shift = 10 - u32::from(bits);
    (value >> shift) << shift
}

#[cfg(test)]
mod tests;
