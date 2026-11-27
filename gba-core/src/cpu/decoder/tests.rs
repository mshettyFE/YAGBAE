//! Tests for the decoder/encoder: bit helpers and round trips.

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

/// Every THUMB opcode. Each must survive decode -> encode -> decode unchanged, and
/// re-encode to exactly the original opcode, except the few with two encodings of the
/// same instruction (listed below).
#[test]
fn thumb_roundtrip_exhaustive() {
    let mut not_exact = Vec::new();
    for op in 0..=u16::MAX {
        let instr = decode_thumb(op);
        let reencoded = encode_thumb(instr);
        assert_eq!(decode_thumb(reencoded), instr, "{op:#06x} decoded as {instr:?}");
        if reencoded != op {
            not_exact.push(op);
        }
    }
    // ADD SP, #-0 (S = 1, imm7 = 0) is the same instruction as ADD SP, #0.
    assert_eq!(not_exact, [0xB080], "opcodes that don't re-encode exactly");
}

/// Every ARM class: all 4096 combinations of the class-determining bits (27–20 and 7–4),
/// each with random values in all other bits. Should-be-zero/one bits are dropped by
/// decode, so only decode -> encode -> decode is required to be unchanged.
#[test]
fn arm_roundtrip_every_class() {
    let mut rng = 0x1234_5678;
    for class_bits in 0..(1u32 << 12) {
        for _ in 0..64 {
            let random = xorshift(&mut rng) & 0xF00F_FF0F;
            let op = random | (bits(class_bits, 11, 4) << 20) | (bits(class_bits, 3, 0) << 4);
            let instr = decode_arm(op);
            assert_eq!(decode_arm(encode_arm(instr)), instr, "{op:#010x} decoded as {instr:?}");
        }
    }
}
