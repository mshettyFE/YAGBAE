//! The affine (rotation / scaling) mapping from screen pixels to background pixels, for BG2
//! and BG3. Values from GBATEK ("LCD I/O BG Rotation/Scaling").
//!
//! Per line, a background has an origin, the internal reference point, 
//! and a step per pixel, `PA` / `PC`. Screen pixel `x` of the line shows background
//! pixel `(origin x + PA·x, origin y + PC·x)`. All of it fixed point, 8 fractional bits.
//!
//! Pure arithmetic on plain values: the registers are read elsewhere.

/// Fractional bits in every affine value: 1.0 is `1 << 8`.
pub const FRACTION_BITS: u32 = 8;
/// Bits in a reference point (`BGnX`, `BGnY`): 8 fractional, 19 integer, 1 sign.
pub const REFERENCE_BITS: u32 = 28;

/// A parameter register (`PA`–`PD`) as a number: 16-bit two's complement, 8.8.
pub fn parameter(register: u16) -> i32 {
    register as i16 as i32
}

/// A reference point register pair as a number: 28-bit two's complement, 20.8. `low` is
/// `BGnX_L` (bits 0–15), `high` is `BGnX_H` (bits 16–27; anything above is ignored).
pub fn reference_point(low: u16, high: u16) -> i32 {
    let value = (high as u32) << u16::BITS | low as u32;
    let unused = u32::BITS - REFERENCE_BITS;
    // Shift the sign bit (27) to the top, then back down arithmetically to extend it.
    ((value << unused) as i32) >> unused
}

/// One line of an affine background: where its first pixel samples, and the step per pixel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AffineLine {
    /// The internal reference point: x and y, 8 fractional bits.
    pub origin: (i32, i32),
    /// `PA` and `PC`: the step in x and y per screen pixel, 8 fractional bits.
    pub step: (i32, i32),
}

impl AffineLine {
    /// The background pixel screen pixel `x` shows: whole pixels, rounded down (-0.5 is pixel -1).
    /// May lie outside the background; the caller decides what
    /// that means (transparent in the bitmap modes).
    pub fn at(&self, x: usize) -> (i32, i32) {
        let x = x as i32;
        let (origin_x, origin_y) = self.origin;
        let (step_x, step_y) = self.step;
        ((origin_x + step_x * x) >> FRACTION_BITS, (origin_y + step_y * x) >> FRACTION_BITS)
    }
}

#[cfg(test)]
mod tests;
