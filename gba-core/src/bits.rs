//! Bit manipulation shared by the CPU and the hardware.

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

#[cfg(test)]
mod tests;
