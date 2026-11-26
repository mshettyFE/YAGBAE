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

use super::instruction::{ArmInstruction, ThumbInstruction};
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

// ---------------------------------------------------------------------------------------------
// Decode / encode
//
// - `decode(encode(instr)) == instr` must hold for every valid instruction value.
// - `encode(decode(op)) == op` holds only for canonical encodings. Several classes have bits
//   the hardware ignores ("should be zero/one" fields, e.g. Rn of MOV), and `encode` writes
//   the canonical value for those. `Undefined` keeps the raw opcode, so it always round-trips.
// ---------------------------------------------------------------------------------------------

/// Decode a 32-bit ARM opcode. Never fails: unrecognized encodings become
/// `ArmInstruction::Undefined`.
pub fn decode_arm(op: u32) -> ArmInstruction {
    let _ = op;
    todo!("ordered class checks, most specific first")
}

/// Encode an ARM instruction to its canonical 32-bit opcode.
pub fn encode_arm(instr: ArmInstruction) -> u32 {
    let _ = instr;
    todo!()
}

/// Decode a 16-bit THUMB opcode. Never fails: unrecognized encodings become
/// `ThumbInstruction::Undefined`.
pub fn decode_thumb(op: u16) -> ThumbInstruction {
    let _ = op;
    todo!("19 formats, identified by their top bits")
}

/// Encode a THUMB instruction to its canonical 16-bit opcode.
pub fn encode_thumb(instr: ThumbInstruction) -> u16 {
    let _ = instr;
    todo!()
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

    // -----------------------------------------------------------------------------------------
    // Brute-force round trips. For every opcode tested:
    //     decode(encode(decode(op))) == decode(op)
    // This holds for any opcode, including non-canonical ones with "don't care" bits set,
    // because those bits are already dropped by the first decode.
    // -----------------------------------------------------------------------------------------

    use crate::cpu::instruction::{ArmInstruction, ThumbInstruction};

    /// Deterministic xorshift32, so a failing opcode is reproducible.
    fn xorshift(state: &mut u32) -> u32 {
        *state ^= *state << 13;
        *state ^= *state >> 17;
        *state ^= *state << 5;
        *state
    }

    /// Whether `op` is in the ARM data-processing class rather than one of the classes that
    /// share its encoding space (bits 27–26 = 00).
    fn is_arm_data_processing(op: u32) -> bool {
        let immediate = bit(op, 25);
        let set_flags = bit(op, 20);
        let opcode = bits(op, 24, 21);
        let compare_opcode = (0b1000..=0b1011).contains(&opcode); // TST, TEQ, CMP, CMN
        bits(op, 27, 26) == 0b00
            // bits 7 and 4 both set with a register operand: multiply, swap, halfword transfer
            && !(!immediate && bit(op, 7) && bit(op, 4))
            // compare opcodes without S: MRS, MSR, BX
            && !(compare_opcode && !set_flags)
    }

    /// ARM class 1, data processing. Every combination of the class-determining bits
    /// (25–20 and 7–4) that is data processing, each with random values in all other bits
    /// (condition, registers, immediates, shift amounts).
    #[test]
    #[ignore = "decode_arm/encode_arm not implemented yet"]
    fn arm_data_processing_roundtrip() {
        let mut rng = 0xCAFE_F00D;
        let mut tested = 0;
        for class_bits in 0..(1u32 << 10) {
            let high = bits(class_bits, 9, 4); // -> bits 25–20
            let low = bits(class_bits, 3, 0); // -> bits 7–4
            for _ in 0..256 {
                let random = xorshift(&mut rng) & 0xF00F_FF0F; // keep bits 27–20 and 7–4 clear
                let op = random | (high << 20) | (low << 4);
                if !is_arm_data_processing(op) {
                    continue;
                }
                let instr = decode_arm(op);
                assert!(
                    matches!(instr, ArmInstruction::DataProcessing { .. }),
                    "{op:#010x} should be data processing, decoded as {instr:?}"
                );
                assert_eq!(decode_arm(encode_arm(instr)), instr, "{op:#010x} decoded as {instr:?}");
                tested += 1;
            }
        }
        assert!(tested > 100_000, "only {tested} opcodes tested");
    }

    /// THUMB format 1, move shifted register: all 6144 opcodes (bits 15–13 = 000, op != 11).
    /// The format has no "don't care" bits, so the encoding must also round-trip exactly.
    #[test]
    #[ignore = "decode_thumb/encode_thumb not implemented yet"]
    fn thumb_move_shifted_roundtrip_exhaustive() {
        for op in 0x0000..=0x17FFu16 {
            let instr = decode_thumb(op);
            assert!(
                matches!(instr, ThumbInstruction::MoveShifted { .. }),
                "{op:#06x} should be format 1, decoded as {instr:?}"
            );
            assert_eq!(decode_thumb(encode_thumb(instr)), instr, "{op:#06x} decoded as {instr:?}");
            assert_eq!(encode_thumb(instr), op, "{op:#06x} decoded as {instr:?}");
        }
    }
}
