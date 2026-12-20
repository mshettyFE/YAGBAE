//! Channel 3's Wave RAM: two 32-digit (4-bit) banks, with the playback rotation baked into the
//! stored words, so the CPU's 16-byte window (`0x090`–`0x09E`) reads and writes them directly.
//!
//! `SOUND3CNT_L` bit 5 picks one bank (32 digits) or two (64); bit 6 is the bank that plays (and
//! that playback starts on). The CPU's window always reaches the *other* bank, or bank 1 while
//! the master enable is clear.
//!
//! The register is a shift register: each sample tick outputs the 4 least-significant bits and
//! rotates the played range by one digit. One bank rotates its own four 32-bit words; two banks
//! rotate all eight as one 64-digit register.
//!
//! *verify*: the digit order and rotation direction. GBATEK says only that the register shifts
//! and the 4 least-significant bits come out; this model's exact permutation is unverified.
//!

use crate::bits::{bits, merge_bits};
use crate::hardware::io::ByteMask;

use super::level::{wave_level, Gain, Level};
use super::{WAVE_FIRST, WAVE_LAST};

/// A 4-bit digit: the wave channel's sample, and the unit the register shifts by.
const DIGIT_BITS: u32 = 4;
/// Bits in a byte.
const BYTE_BITS: u32 = u8::BITS;
/// The 32-bit words the register shifts.
const WORD_BYTES: u32 = size_of::<u32>() as u32;
/// A halfword: the width the CPU's window is read and written in.
const HALFWORD_BYTES: u32 = size_of::<u16>() as u32;
const HALFWORD_BITS: u32 = BYTE_BITS * HALFWORD_BYTES;

/// One bank: `0x090`–`0x09E` and the byte past it: 16 bytes, 32 digits, four words.
const BANK_BYTES: u32 = WAVE_LAST - WAVE_FIRST + HALFWORD_BYTES;
const BANK_WORDS: usize = BANK_BYTES as usize / WORD_BYTES as usize;
/// Both banks, back to back (bank 0's four words, then bank 1's).
const BANKS: usize = 2;
const WAVE_WORDS: usize = BANKS * BANK_WORDS;

const _: () = assert!(BANK_BYTES == 16, "a Wave RAM bank is 16 bytes");

/// In the word's little-endian layout:
/// - `CARRY` is the digit that rotates out and is fed back: the high digit of the first byte
///   (`0x0000_00F0`).
/// - `LOW_DIGITS` / `HIGH_DIGITS` pick the low digit of each byte, and the high digit of the
///   upper three (`0x0F0F_0F0F` / `0xF0F0_F000`).
/// - `HIGH_DIGITS_DOWN` drops each of those high digits to the low digit of the byte below;
///   `CARRY_UP` raises a digit carried from the word below to the low digit of the top byte
const CARRY_BIT: u32 = DIGIT_BITS;
const CARRY: u32 = 0xF << CARRY_BIT;
const LOW_DIGITS: u32 = 0x0F0F_0F0F;
const HIGH_DIGITS: u32 = 0xF0F0_F000;
/// The low digit of the top byte: bits 24–27.
const TOP_DIGIT_BIT: u32 = (WORD_BYTES - 1) * BYTE_BITS;
const HIGH_DIGITS_DOWN: u32 = BYTE_BITS + DIGIT_BITS;
const CARRY_UP: u32 = TOP_DIGIT_BIT - CARRY_BIT;

/// What `SOUND3CNT_L` and `SOUNDCNT_X` say about Wave RAM. Built by `apu.rs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaveMode {
    /// `SOUNDCNT_X` bit 7. Off: the CPU reaches bank 1 and nothing rotates.
    pub enabled: bool,
    /// `SOUND3CNT_L` bit 5: two banks / 64 digits rather than one / 32.
    pub two_banks: bool,
    /// `SOUND3CNT_L` bit 6: the bank that plays (and that playback starts on).
    pub play_bank: usize,
}

/// The two banks, physically rotated by playback.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct WaveRam {
    /// Bank 0's four words then bank 1's four.
    words: [u32; WAVE_WORDS],
}

impl Default for WaveRam {
    fn default() -> WaveRam {
        WaveRam { words: [0; WAVE_WORDS] }
    }
}

impl WaveRam {
    /// The bank the CPU's window reaches: the played bank's opposite, or bank 1 while sound is
    /// off.
    fn accessed_bank(mode: WaveMode) -> usize {
        if mode.enabled { BANKS - 1 - mode.play_bank } else { BANKS - 1 }
    }

    /// The 32-bit word, and the 16-bit lane within it, that window `offset` (`0x090`–`0x09E`)
    /// names.
    fn lane(offset: u32) -> (usize, u32) {
        let relative = offset - WAVE_FIRST;
        let word = (relative / WORD_BYTES) as usize;
        let half = (relative % WORD_BYTES) / HALFWORD_BYTES;
        (word, half * HALFWORD_BITS)
    }

    /// The halfword at `offset`, from the accessed bank. 
    pub fn read(&self, offset: u32, mode: WaveMode) -> u16 {
        let (word, shift) = Self::lane(offset);
        let at = Self::accessed_bank(mode) * BANK_WORDS + word;
        bits(self.words[at], shift + HALFWORD_BITS - 1, shift) as u16
    }

    /// Write the halfword at `offset`, in the accessed bank, the bytes `mask` selects.
    pub fn write(&mut self, offset: u32, value: u16, mask: ByteMask, mode: WaveMode) {
        let (word, shift) = Self::lane(offset);
        let at = Self::accessed_bank(mode) * BANK_WORDS + word;
        let lane = bits(self.words[at], shift + HALFWORD_BITS - 1, shift) as u16;
        let merged = mask.merge(lane, value) as u32;
        self.words[at] = merge_bits(self.words[at], merged << shift, (u16::MAX as u32) << shift);
    }

    /// Output the next 4-bit digit, rotating the played range one digit: one bank its own four
    /// words, two banks all eight. 
    #[allow(dead_code)]
    pub fn next_digit(&mut self, mode: WaveMode) -> u8 {
        let (first, count) = if mode.two_banks { (0, WAVE_WORDS) } else { (mode.play_bank * BANK_WORDS, BANK_WORDS) };
        let mut carry = self.words[first] & CARRY;
        for at in (first..first + count).rev() {
            (self.words[at], carry) = step(self.words[at], carry);
        }
        (carry >> DIGIT_BITS) as u8
    }

    /// The level this step: the digit at the wave channel's volume (`gain` from
    /// `level::wave_gain`).
    #[allow(dead_code)]
    pub fn level(&mut self, mode: WaveMode, gain: Gain) -> Level {
        wave_level(self.next_digit(mode), gain)
    }
}

/// One word of the played register, one digit on: `carry` comes from the word below and the
/// digit rotated out of this word is returned.
///
/// The word's eight digits (0 = the low digit of byte 0) become `[3, 0, 5, 2, 7, 4, carry, 6]`.
fn step(word: u32, carry: u32) -> (u32, u32) {
    let rotated = ((word & LOW_DIGITS) << DIGIT_BITS) | ((word & HIGH_DIGITS) >> HIGH_DIGITS_DOWN) | (carry << CARRY_UP);
    (rotated, word & CARRY)
}

#[cfg(test)]
mod tests;
