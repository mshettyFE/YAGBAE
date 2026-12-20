//! A noise channel's waveform: the polynomial counter (LFSR) that produces its high/low.
//! Values from GBATEK ("GBA Sound Channel 4").
//!
//! The counter is a right-shifting LFSR: the bit shifted out is the output, and when it is set
//! the feedback mask is XORed back in. It takes a seed on start/restart and repeats after 32767
//! steps (15-bit) or 127 (7-bit).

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
}

impl Default for Noise {
    fn default() -> Noise {
        // Power-on is 15-bit mode, so its seed.
        Noise { lfsr: SEED_15 }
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

    /// Channel 4 was (re)started: the counter takes its seed for the current width.
    pub fn restart(&mut self, width7: bool) {
        self.lfsr = if width7 { SEED_7 } else { SEED_15 };
    }
}

#[cfg(test)]
mod tests;
