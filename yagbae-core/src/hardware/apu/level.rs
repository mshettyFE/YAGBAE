//! A channel's raw output code as the signed, **normalized** level it contributes.
//!
//! Normalizing to a PSG's ±0x80 makes the mixer's FIFO weight ×4.

/// A signed amplitude: a channel at full volume spans `-FULL..=FULL`.
pub type Level = i32;

/// The full-scale magnitude of a `Level`: the unit every channel normalizes to. A magnitude, so
/// unsigned. It happens to equal a PSG's share of the mix, which makes the mixer's PSG weight 1
/// (and its FIFO weight 4); the shares, the bias and the clip belong to the mixer.
pub const FULL: u32 = 0x80;

/// Maximum gain value: magnitudes run `0..=GAIN_FULL`, the same units for every channel.
const GAIN_FULL: u32 = 256;

/// A percentage volume's full scale
const PERCENT_FULL: u32 = 100;

/// The PSG master-volume field's full-scale value: `SOUNDCNT_L` bits 0-2 (right) and 4-6 (left),
/// 3 bits, so `2^3 - 1`.
const MASTER_VOLUME_FULL: u8 = 7;

/// The envelope volume field's full-scale value: the square/noise control bits 12-15, 4 bits,
/// so `2^4 - 1`.
const ENVELOPE_FULL: u8 = 15;

/// A 2-bit volume field's mask: the wave volume (`SOUND3CNT_H` bits 13-14) and the PSG volume
/// (`SOUNDCNT_H` bits 0-1).
const VOLUME_MASK: u8 = 0b11;

/// The channels' sample depths, in bits: a PSG bit, a 4-bit wave digit, an 8-bit Direct Sound
/// sample. A signed code of `n` bits reaches a magnitude of `2^(n-1)`.
const PSG_BITS: u32 = 1;
const WAVE_BITS: u32 = 4;
const FIFO_BITS: u32 = 8;

/// The full-scale magnitude of a signed `bits`-bit code: `2^(bits-1)`.
const fn full_magnitude(bits: u32) -> u8 {
    assert!(bits >= 1 && bits <= 8);
    1 << (bits - 1)
}

/// A channel's volume as a normalized fraction of full scale. A factor, not a `Level`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gain(u32);

impl Gain {
    /// `value` (a raw code, at most 8-bit, whose full scale is ±`value_full`) scaled to ±`FULL`
    /// and by the gain, signed by `value`: everything up to the sign is a magnitude.
    fn scale(self, value: i8, value_full: u8) -> Level {
        let magnitude = value.unsigned_abs() as u32 * FULL * self.0 / (value_full as u32 * GAIN_FULL);
        let magnitude = magnitude as Level;
        if value < 0 { -magnitude } else { magnitude }
    }

    /// Scale a normalized `Level` (already \pm`FULL`, from the `_level` functions) by this gain.
    pub fn scale_level(self, level: Level) -> Level {
        level * self.0 as Level / GAIN_FULL as Level
    }

    /// This gain composed with `other`.
    pub fn then(self, other: Gain) -> Gain {
        Gain(self.0 * other.0 / GAIN_FULL)
    }
}

/// A square or noise channel's volume: the envelope volume (0–15).
/// *verify*: the envelope-to-gain scaling.
pub fn psg_gain(volume: u8) -> Gain {
    Gain(volume.min(ENVELOPE_FULL) as u32 * GAIN_FULL / ENVELOPE_FULL as u32)
}

/// `SOUND3CNT_H`'s wave volume (bits 13–14): mute, 100%, 50% or 25%. Bit 15 forces 75%.
pub fn wave_gain(volume: u8, force75: bool) -> Gain {
    let scaling_factor = if force75 { 75 } else { [0, PERCENT_FULL, 50, 25][(volume & VOLUME_MASK) as usize] };
    Gain(scaling_factor * GAIN_FULL / PERCENT_FULL)
}

/// `SOUNDCNT_H`'s FIFO volume bit: 50% or 100%.
pub fn fifo_gain(volume100: bool) -> Gain {
    Gain(if volume100 { PERCENT_FULL } else { 50 } * GAIN_FULL / PERCENT_FULL)
}

/// `SOUNDCNT_L` bits 0-2 / 4-6: the PSG channels' master volume (0-7) for one side.
pub fn master_gain(volume: u8) -> Gain {
    Gain((volume & MASTER_VOLUME_FULL) as u32 * GAIN_FULL / MASTER_VOLUME_FULL as u32)
}

/// `SOUNDCNT_H` bits 0-1: the PSG channels' volume. *verify*: value 3 is "Prohibited"; 100% here.
pub fn psg_volume_gain(volume: u8) -> Gain {
    Gain([25, 50, PERCENT_FULL, PERCENT_FULL][(volume & VOLUME_MASK) as usize] * GAIN_FULL / PERCENT_FULL)
}

/// A square or noise channel's level: its high/low bit at `gain`.
pub fn psg_level(high: bool, gain: Gain) -> Level {
    gain.scale(if high { 1 } else { -1 }, full_magnitude(PSG_BITS))
}

/// The wave channel's level: its 4-bit digit centered at 8, at `gain`.
pub fn wave_level(digit: u8, gain: Gain) -> Level {
    let full = full_magnitude(WAVE_BITS);
    gain.scale(digit as i8 - full as i8, full)
}

/// A Direct Sound FIFO's level: its signed 8-bit sample at `gain`.
pub fn fifo_level(sample: u8, gain: Gain) -> Level {
    gain.scale(sample as i8, full_magnitude(FIFO_BITS))
}

#[cfg(test)]
mod tests;
