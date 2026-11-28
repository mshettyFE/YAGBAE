//! Bit manipulation shared by the CPU and the hardware. See `design/bit.md`.
//!
//! Bit ranges are written the way the ARM manual writes them: `bits(op, 19, 16)` is an ARM
//! opcode's Rn, high bit first, both ends inclusive.

use std::ops::{BitAnd, BitOr, Not};

use crate::bus::{Size, Width};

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

// overly verbose comment b/c *lane* terminology is kind of uncommon and confusing.
/// The byte, halfword or word that a read of width `N` at `addr` gets out
/// of `value` of width `C`.
///
/// A 32-bit value is four bytes, stored little-endian: byte 0 is bits 0–7, byte 1 is bits
/// 8–15, and so on. The common terminology for this address offset is a *lane*.
///
/// addr & 3 gives the lane number for a byte, addr &2 for a halfword, and just addr for a word.
///
/// To read lane `n`, shift the value right by `8 * n` bits, then keeps as many bytes as `N` has:
///
/// ```text
///   let value: u32 = 0x1234_5678;
///
///   lane::<u8, _>(value, 1)    >> 8   = 0x0012_3456   keep 1 byte    0x56
///   lane::<u16, _>(value, 2)   >> 16  = 0x0000_1234   keep 2 bytes   0x1234
///   lane::<u16, _>(value, 3)   aligned down to 2, as above           0x1234
///   lane::<u32, _>(value, 1)   aligned down to 0: the whole word     0x1234_5678
///
///   let half: u16 = 0xABCD;
///
///   lane::<u8, _>(half, 3)     3 & 1 = 1 inside a halfword: >> 8     0xAB
/// ```
///
/// The `_` is `value`'s own type (`C`), which Rust infers from the argument.
///
/// `value` is a `C`, so it can be narrower than a word (a halfword register, say). Only the
/// address bits inside it count: for a halfword, `addr & 1` picks the byte. Pass the full
/// address; `lane` does the masking.
pub(crate) fn lane<N: Width, C: Width>(value: C, addr: u32) -> N {
    debug_assert!(N::SIZE <= C::SIZE, "a {:?} lane of a {:?}", N::SIZE, C::SIZE);
    let lane = align(addr & (C::SIZE.bytes() - 1), N::SIZE);
    N::from_u32(value.to_u32() >> (u8::BITS * lane))
}

/// `addr` forced down to a multiple of `size`. The GBA's bus does this to
/// every misaligned access.
pub(crate) const fn align(addr: u32, size: Size) -> u32 {
    addr & !(size.bytes() - 1)
}

/// The positions of `mask`'s one bits, lowest first: `one_positions(0b1010_0001)` yields
/// 0, 5, 7.
/// For register lists (bit n set = Rn listed) and other masks where each bit stands for
/// something. Visits only the set bits, not all 32.
pub(crate) fn one_positions(mask: u32) -> impl Iterator<Item = u32> {
    let mut rest = mask;
    std::iter::from_fn(move || {
        if rest == 0 {
            return None;
        }
        let n = rest.trailing_zeros();
        rest &= rest - 1; // clear the lowest set bit
        Some(n)
    })
}

#[cfg(test)]
mod tests;
