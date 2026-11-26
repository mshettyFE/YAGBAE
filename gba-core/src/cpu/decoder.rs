//! Instruction decoding helpers: bit extraction, pattern matching and field decoding.
//!
//! All helpers take the opcode as `u32`. THUMB opcodes (`u16`) are passed as `op as u32`;
//!
//! Bit ranges are written the way the ARM manual writes them: `bits(op, 19, 16)` is Rn,
//! high bit first, both ends inclusive.
//!
//! Useful fact for decoding and for testing a decoder exhaustively: bits 27–20 plus bits 7–4
//! (12 bits) fully determine an ARM instruction's class, and bits 15–6 (10 bits) fully
//! determine a THUMB instruction's format.

use super::registers::Reg;

/// Whether bit `n` (0 = least significant) is set.
#[inline]
pub const fn bit(op: u32, n: u32) -> bool {
    debug_assert!(n < 32);
    (op >> n) & 1 != 0
}

/// Bits `hi` down to `lo` (inclusive), shifted down to bit 0.
///
/// `bits(0b1101_0000, 7, 4) == 0b1101`
#[inline]
pub const fn bits(op: u32, hi: u32, lo: u32) -> u32 {
    debug_assert!(hi < 32 && lo <= hi);
    let width = hi - lo + 1;
    let mask = if width == 32 { u32::MAX } else { (1 << width) - 1 };
    (op >> lo) & mask
}

/// Whether the bits selected by `mask` equal `pattern`. 
///
/// For example ARM `BX` is `matches(op, 0x0FFF_FFF0, 0x012F_FF10)`.
#[inline]
pub const fn matches(op: u32, mask: u32, pattern: u32) -> bool {
    debug_assert!(pattern & !mask == 0, "pattern has bits outside the mask");
    op & mask == pattern
}

/// Sign-extend the low `width` bits of `value` to a full `i32`.
///
/// Branch offsets and some immediates are stored as narrow two's-complement fields,
/// e.g. the ARM `B`/`BL` offset is 24 bits: `sign_extend(bits(op, 23, 0), 24)`.
#[inline]
pub const fn sign_extend(value: u32, width: u32) -> i32 {
    debug_assert!(width >= 1 && width <= 32);
    let shift = 32 - width;
    ((value << shift) as i32) >> shift
}

/// A 4-bit register field whose lowest bit is `lo` (ARM: Rn at 16, Rd at 12, Rs at 8, Rm at 0).
#[inline]
pub const fn reg(op: u32, lo: u32) -> Reg {
    Reg::from_index(bits(op, lo + 3, lo))
}

/// A 3-bit register field whose lowest bit is `lo` (THUMB "low" registers, R0–R7).
#[inline]
pub const fn low_reg(op: u32, lo: u32) -> Reg {
    Reg::from_index(bits(op, lo + 2, lo))
}

/// The ARM condition field, bits 31–28.
#[inline]
pub const fn condition(op: u32) -> u32 {
    bits(op, 31, 28)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bit_and_bits() {
        assert!(bit(0b1000, 3));
        assert!(!bit(0b1000, 2));
        assert!(bit(0x8000_0000, 31));
        assert_eq!(bits(0b1101_0000, 7, 4), 0b1101);
        assert_eq!(bits(0xDEAD_BEEF, 31, 0), 0xDEAD_BEEF);
        assert_eq!(bits(0xDEAD_BEEF, 31, 28), 0xD);
        assert_eq!(bits(0xDEAD_BEEF, 0, 0), 1);
    }

    #[test]
    fn matches_bx() {
        // BX R3, condition AL
        assert!(matches(0xE12F_FF13, 0x0FFF_FFF0, 0x012F_FF10));
        // MOV R0, R1 is not BX
        assert!(!matches(0xE1A0_0001, 0x0FFF_FFF0, 0x012F_FF10));
    }

    #[test]
    fn sign_extension() {
        assert_eq!(sign_extend(0x00_0001, 24), 1);
        assert_eq!(sign_extend(0xFF_FFFF, 24), -1);
        assert_eq!(sign_extend(0x80_0000, 24), -0x80_0000);
        assert_eq!(sign_extend(0b0111, 4), 7);
        assert_eq!(sign_extend(0b1000, 4), -8);
        assert_eq!(sign_extend(0xFFFF_FFFF, 32), -1);
    }

    #[test]
    fn register_fields() {
        // ADD R1, R2, R3 (cond AL): Rn = R2 at bits 19–16, Rd = R1 at 15–12, Rm = R3 at 3–0
        let op = 0xE082_1003;
        assert_eq!(reg(op, 16), Reg::R2);
        assert_eq!(reg(op, 12), Reg::R1);
        assert_eq!(reg(op, 0), Reg::R3);
        assert_eq!(condition(op), 0b1110);
        // THUMB ADD R0, R1, R2 (format 2: 0001100 Rn Rs Rd): Rd bits 2–0, Rs 5–3, Rn 8–6
        let t = 0b0001_1000_1000_1000u32;
        assert_eq!(low_reg(t, 0), Reg::R0);
        assert_eq!(low_reg(t, 3), Reg::R1);
        assert_eq!(low_reg(t, 6), Reg::R2);
    }
}
