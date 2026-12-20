//! A noise channel's waveform: the polynomial counter (LFSR) that produces its high/low, and the
//! volume envelope (`envelope.rs`). Values from GBATEK ("GBA Sound Channel 4").
//!
//! The counter is a right-shifting LFSR: the bit shifted out is the output, and when it is set
//! the feedback mask is XORed back in. It takes a seed on start/restart and repeats after 32767
//! steps (15-bit) or 127 (7-bit).

use super::envelope::Envelope;
use super::level::{psg_gain, psg_level, Level};

/// The feedback mask and seed for each width, GBATEK ("Noise Random Generator"):
/// `X = X SHR 1, IF carry THEN Out=HIGH, X = X XOR mask`, seeded `0x4000` / `0x40`.
const MASK_15: u16 = 0x6000;
const SEED_15: u16 = 0x4000;
const MASK_7: u16 = 0x60;
const SEED_7: u16 = 0x40;

/// A noise channel's polynomial counter.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Noise {
    lfsr: u16,
    /// The volume envelope.
    envelope: Envelope,
}

impl Default for Noise {
    fn default() -> Noise {
        // Power-on is 15-bit mode, so its seed.
        Noise { lfsr: SEED_15, envelope: Envelope::default() }
    }
}

impl Noise {
    /// Shift the counter one step and return its output level. `width7` is the counter-width
    /// bit of `SOUND4CNT_H` (bit 3): 7 bits rather than 15.
    #[allow(dead_code)]
    pub fn step(&mut self, width7: bool) -> bool {
        let carry = self.lfsr & 1 != 0;
        self.lfsr >>= 1;
        if carry {
            self.lfsr ^= if width7 { MASK_7 } else { MASK_15 };
        }
        carry
    }

    /// The level this step: the counter's bit at the envelope's current volume (`level.rs`).
    #[allow(dead_code)]
    pub fn level(&mut self, width7: bool) -> Level {
        psg_level(self.step(width7), psg_gain(self.volume()))
    }

    /// Channel 4 was (re)started: the counter takes its seed for the current width, and the
    /// envelope reloads from its control register (`SOUND4CNT_L` bits 8–15).
    pub fn restart(&mut self, width7: bool, control: u16) {
        self.lfsr = if width7 { SEED_7 } else { SEED_15 };
        self.envelope.restart(control);
    }

    /// One frame-sequencer tick (64 Hz): step the volume envelope.
    pub fn envelope_step(&mut self) {
        self.envelope.step();
    }

    /// The envelope's current volume, 0–15.
    #[allow(dead_code)]
    pub fn volume(&self) -> u8 {
        self.envelope.volume()
    }
}

#[cfg(test)]
mod tests;
