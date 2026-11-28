//! Bit manipulation shared by the CPU and the hardware. See `design/bit.md`.
//!
//! Bit ranges are written the way the ARM manual writes them: `bits(op, 19, 16)` is an ARM
//! opcode's Rn, high bit first, both ends inclusive.

use std::ops::{BitAnd, BitOr, Not};

/// `value` written over `old` in the 1 bits of `bits`, `old` kept in the rest: read, mask,
/// modify, write back. What every partial register write comes down to: byte writes to IO
/// registers (`ByteMask`), halves of the DMA address registers, `msr`'s PSR fields.
pub(crate) fn merge_bits<T>(old: T, value: T, bits: T) -> T
where
    T: Copy + BitAnd<Output = T> + BitOr<Output = T> + Not<Output = T>,
{
    (old & !bits) | (value & bits)
}

/// Whether bit `n` (0 = least significant) is set.
#[inline]
pub(crate) const fn bit(value: u32, n: u32) -> bool {
    debug_assert!(n < 32);
    (value >> n) & 1 != 0
}

/// Bits `hi` down to `lo` (inclusive), shifted down to bit 0.
///
/// `bits(0b1101_0000, 7, 4) == 0b1101`
#[inline]
pub(crate) const fn bits(value: u32, hi: u32, lo: u32) -> u32 {
    debug_assert!(hi < 32 && lo <= hi);
    let width = hi - lo + 1;
    let mask = if width == 32 { u32::MAX } else { (1 << width) - 1 };
    (value >> lo) & mask
}

/// Sign-extend the low `width` bits of `value` to a full `i32`.
///
/// Branch offsets and some immediates are stored as narrow two's-complement fields,
/// e.g. the ARM `B`/`BL` offset is 24 bits: `sign_extend(bits(op, 23, 0), 24)`.
#[inline]
pub(crate) const fn sign_extend(value: u32, width: u32) -> i32 {
    debug_assert!(width >= 1 && width <= 32);
    let shift = 32 - width;
    ((value << shift) as i32) >> shift
}

/// A bit field: `width` bits starting at bit `lo`, of an opcode or a register. Names a field
/// once (`const START_TIMING: Field = Field::new(12, 2)`) instead of repeating its bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Field {
    lo: u32,
    width: u32,
}

impl Field {
    pub(crate) const fn new(lo: u32, width: u32) -> Field {
        assert!(width >= 1 && lo + width <= 32);
        Field { lo, width }
    }

    /// A single-bit field.
    pub(crate) const fn bit(n: u32) -> Field {
        Field::new(n, 1)
    }

    /// The field's value, shifted down to bit 0.
    #[inline]
    pub(crate) const fn get(self, value: u32) -> u32 {
        bits(value, self.lo + self.width - 1, self.lo)
    }

    /// A single-bit field's value as a `bool`.
    #[inline]
    pub(crate) const fn flag(self, value: u32) -> bool {
        debug_assert!(self.width == 1);
        bit(value, self.lo)
    }

    /// `value` moved into the field's position, ready to be OR-ed into an opcode or register.
    #[inline]
    pub(crate) const fn put(self, value: u32) -> u32 {
        debug_assert!(self.width == 32 || value < (1 << self.width), "value does not fit the field");
        value << self.lo
    }

    /// `put` for a single-bit field.
    #[inline]
    pub(crate) const fn put_flag(self, set: bool) -> u32 {
        debug_assert!(self.width == 1);
        (set as u32) << self.lo
    }
}

/// `byte` in every byte of a word (`0xAB` -> `0xABAB_ABAB`); truncate for a halfword. What an
/// 8-bit bus shows on a wider read, or what a 16-bit bus does with a byte write.
pub(crate) const fn repeat_byte(byte: u8) -> u32 {
    byte as u32 * 0x0101_0101
}

/// `half` in both halves of a word (`0x1234` -> `0x1234_1234`): what a 16-bit bus carries on
/// both halves.
pub(crate) const fn repeat_half(half: u16) -> u32 {
    half as u32 * 0x0001_0001
}

#[cfg(test)]
mod tests;
