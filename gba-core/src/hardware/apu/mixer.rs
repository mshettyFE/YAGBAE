//! The mixer: the six channels' levels into the DAC's unsigned 10-bit stereo sample.
//! Values from GBATEK ("GBA Sound Control Registers", "Max Output Levels").
//!
//! This is the y axis's last stage. Each source already comes in at one amplitude scale
//! (`level.rs`). The enabled sources are summed, the bias (0x200)
//! lifts the signed sum into the DAC's unsigned 10-bit range, and values outside `0..=0x3FF`
//! are clipped.
//!
//! Volumes are split by when they apply. A channel's own volume (the square/noise envelope, the
//! wave level, a FIFO's 50/100%) is already in its `Level`, from `level.rs`. The mixer applies
//! only the *global* ones.
//!
//! The register bits live in `apu.rs`, which builds `Control`; this module knows only volumes,
//! enables and shares.

use super::level::{Gain, Level};

/// The DAC's bias (GBATEK): added to the signed mix; the midpoint of the unsigned output.
const BIAS: i32 = 0x200;
/// The DAC's output (GBATEK): 10 bits, unsigned.
const MIN: i32 = 0;
const MAX: i32 = 0x3FF;
/// A FIFO's share of the mix against a PSG channel's: GBATEK, ±0x200 vs ±0x80.
const FIFO_SHARE: i32 = 4;

/// One mixed stereo sample: an unsigned 10-bit DAC code per side, `0..=0x3FF`, the bias at
/// silence.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sample {
    pub left: u16,
    pub right: u16,
}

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

/// The mixer's control inputs: one `OutputMix` per side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Control {
    pub left: OutputMix,
    pub right: OutputMix,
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
        (sum + BIAS).clamp(MIN, MAX) as u16
    }
}

#[cfg(test)]
mod tests;
