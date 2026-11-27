//! A tiny crippled assembler for building test programs, on top of `encode_arm`/`encode_thumb`.
//!
//! Helpers are named after the mnemonics and fill in the common defaults (condition AL,
//! S clear, unused registers R0), so a test program reads like assembly:
//!
//! ```ignore
//! bus.load_arm(0, &[
//!     mov(R0, imm(1)),       // MOV R0, #1
//!     add(R1, R1, imm(2)),   // ADD R1, R1, #2
//!     adds(R2, R0, reg(R1)), // ADDS R2, R0, R1
//!     b(branch_offset(0xC, 0)), // B back to the start (offsets are relative to this + 8)
//! ]);
//! ```
//!
//! For anything not covered, write the `ArmInstruction`/`ThumbInstruction` literal and encode
//! it, or add a helper here. Keep it to what tests actually use.
//!
//! Every helper should be checked against `arm-none-eabi-as` in a unit test.

#![allow(dead_code)] // helpers are added ahead of the tests that use them

use super::decoder::{encode_arm, encode_thumb};
use super::instruction::*;
use super::registers::Reg;

// ---------------------------------------------------------------------------------------------
// ARM operands
// ---------------------------------------------------------------------------------------------

/// An immediate operand. Panics if `value` isn't an 8-bit value rotated right by an even
/// amount. Picks the smallest rotation, as assemblers do.
pub fn imm(value: u32) -> ShifterOperand {
    for rotate in 0..16u32 {
        let unrotated = value.rotate_left(2 * rotate);
        if unrotated <= 0xFF {
            return ShifterOperand::Immediate(RotatedImmediate { value: unrotated as u8, rotate: rotate as u8 });
        }
    }
    panic!("{value:#x} is not encodable as an ARM immediate");
}

/// A plain register operand (`Rm`, i.e. `Rm, LSL #0`).
pub fn reg(rm: Reg) -> ShifterOperand {
    shifted(rm, ShiftType::Lsl, 0)
}

/// `Rm, <shift> #amount`. Amount 32 (for LSR/ASR) is written as 0, as encoded.
pub fn shifted(rm: Reg, shift: ShiftType, amount: u8) -> ShifterOperand {
    let amount = if amount == 32 && matches!(shift, ShiftType::Lsr | ShiftType::Asr) { 0 } else { amount };
    assert!(amount < 32, "shift amount {amount} out of range");
    ShifterOperand::Register { rm, shift, amount: ShiftAmount::Immediate(amount) }
}

pub fn lsl(rm: Reg, amount: u8) -> ShifterOperand {
    shifted(rm, ShiftType::Lsl, amount)
}
pub fn lsr(rm: Reg, amount: u8) -> ShifterOperand {
    shifted(rm, ShiftType::Lsr, amount)
}
pub fn asr(rm: Reg, amount: u8) -> ShifterOperand {
    shifted(rm, ShiftType::Asr, amount)
}
pub fn ror(rm: Reg, amount: u8) -> ShifterOperand {
    shifted(rm, ShiftType::Ror, amount)
}

/// `Rm, <shift> Rs`: shift by the bottom byte of a register.
pub fn shifted_by(rm: Reg, shift: ShiftType, rs: Reg) -> ShifterOperand {
    ShifterOperand::Register { rm, shift, amount: ShiftAmount::Register(rs) }
}

// ---------------------------------------------------------------------------------------------
// ARM instructions
// ---------------------------------------------------------------------------------------------

/// Change the condition of an encoded ARM instruction: `cond(mov(R0, imm(1)), Condition::Ne)`.
pub fn cond(opcode: u32, condition: Condition) -> u32 {
    (opcode & 0x0FFF_FFFF) | ((condition as u32) << 28)
}

/// Any data-processing instruction, condition AL.
pub fn data_processing(op: AluOp, set_flags: bool, rd: Reg, rn: Reg, operand2: ShifterOperand) -> u32 {
    encode_arm(ArmInstruction::DataProcessing { cond: Condition::Al, op, set_flags, rn, rd, operand2 })
}

pub fn mov(rd: Reg, operand2: ShifterOperand) -> u32 {
    data_processing(AluOp::Mov, false, rd, Reg::R0, operand2)
}
pub fn movs(rd: Reg, operand2: ShifterOperand) -> u32 {
    data_processing(AluOp::Mov, true, rd, Reg::R0, operand2)
}
pub fn mvn(rd: Reg, operand2: ShifterOperand) -> u32 {
    data_processing(AluOp::Mvn, false, rd, Reg::R0, operand2)
}
pub fn add(rd: Reg, rn: Reg, operand2: ShifterOperand) -> u32 {
    data_processing(AluOp::Add, false, rd, rn, operand2)
}
pub fn adds(rd: Reg, rn: Reg, operand2: ShifterOperand) -> u32 {
    data_processing(AluOp::Add, true, rd, rn, operand2)
}
pub fn sub(rd: Reg, rn: Reg, operand2: ShifterOperand) -> u32 {
    data_processing(AluOp::Sub, false, rd, rn, operand2)
}
pub fn subs(rd: Reg, rn: Reg, operand2: ShifterOperand) -> u32 {
    data_processing(AluOp::Sub, true, rd, rn, operand2)
}
pub fn rsb(rd: Reg, rn: Reg, operand2: ShifterOperand) -> u32 {
    data_processing(AluOp::Rsb, false, rd, rn, operand2)
}
pub fn and(rd: Reg, rn: Reg, operand2: ShifterOperand) -> u32 {
    data_processing(AluOp::And, false, rd, rn, operand2)
}
pub fn orr(rd: Reg, rn: Reg, operand2: ShifterOperand) -> u32 {
    data_processing(AluOp::Orr, false, rd, rn, operand2)
}
pub fn eor(rd: Reg, rn: Reg, operand2: ShifterOperand) -> u32 {
    data_processing(AluOp::Eor, false, rd, rn, operand2)
}
/// Compares always set flags (without S they would be MRS/MSR encodings).
pub fn cmp(rn: Reg, operand2: ShifterOperand) -> u32 {
    data_processing(AluOp::Cmp, true, Reg::R0, rn, operand2)
}

/// `MOV R0, R0`, the conventional ARM no-op.
pub fn nop() -> u32 {
    mov(Reg::R0, reg(Reg::R0))
}

/// `LDR`/`STR` with an immediate offset, pre-indexed, no writeback: `[rn, #offset]`.
fn transfer(load: bool, rd: Reg, rn: Reg, offset: i32) -> u32 {
    assert!(offset.unsigned_abs() < 4096, "offset {offset} doesn't fit 12 bits");
    encode_arm(ArmInstruction::SingleTransfer {
        cond: Condition::Al,
        load,
        byte: false,
        indexing: Indexing { pre_index: true, up: offset >= 0, writeback: false },
        rn,
        rd,
        offset: TransferOffset::Immediate(offset.unsigned_abs() as u16),
    })
}
pub fn ldr(rd: Reg, rn: Reg, offset: i32) -> u32 {
    transfer(true, rd, rn, offset)
}
pub fn str(rd: Reg, rn: Reg, offset: i32) -> u32 {
    transfer(false, rd, rn, offset)
}

/// `B` with a byte offset relative to the pipelined PC (this instruction + 8).
pub fn b(offset: i32) -> u32 {
    encode_arm(ArmInstruction::Branch { cond: Condition::Al, link: false, offset })
}
/// `BL` with a byte offset relative to the pipelined PC (this instruction + 8).
pub fn bl(offset: i32) -> u32 {
    encode_arm(ArmInstruction::Branch { cond: Condition::Al, link: true, offset })
}
/// `B .`: a branch to itself, for ending test programs. Once reached, every further step
/// stays here, so tests can run a generous number of steps.
pub fn halt() -> u32 {
    b(-8)
}
/// The `B` offset for a branch at address `from` to address `to`.
pub fn branch_offset(from: u32, to: u32) -> i32 {
    to.wrapping_sub(from.wrapping_add(8)) as i32
}
pub fn bx(rm: Reg) -> u32 {
    encode_arm(ArmInstruction::BranchExchange { cond: Condition::Al, rm })
}
pub fn swi(comment: u32) -> u32 {
    encode_arm(ArmInstruction::Swi { cond: Condition::Al, comment })
}

// ---------------------------------------------------------------------------------------------
// THUMB instructions (prefixed `t_`)
// ---------------------------------------------------------------------------------------------

/// `MOVS Rd, #imm8` (format 3; always sets flags).
pub fn t_mov(rd: Reg, imm: u8) -> u16 {
    encode_thumb(ThumbInstruction::Immediate { op: ThumbImmediateOp::Mov, rd, imm })
}
/// `ADDS Rd, #imm8` (format 3).
pub fn t_add(rd: Reg, imm: u8) -> u16 {
    encode_thumb(ThumbInstruction::Immediate { op: ThumbImmediateOp::Add, rd, imm })
}
/// `B` with a byte offset relative to PC (this instruction + 4).
pub fn t_b(offset: i16) -> u16 {
    encode_thumb(ThumbInstruction::Branch { offset })
}
pub fn t_bx(rm: Reg) -> u16 {
    encode_thumb(ThumbInstruction::HiRegister { op: ThumbHiRegisterOp::Bx, rs: rm, rd: Reg::R0 })
}
/// `MOV R8, R8`, the conventional THUMB no-op.
pub fn t_nop() -> u16 {
    encode_thumb(ThumbInstruction::HiRegister { op: ThumbHiRegisterOp::Mov, rs: Reg::R8, rd: Reg::R8 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use Reg::*;

    /// Expected opcodes are `arm-none-eabi-as -mcpu=arm7tdmi` output for the assembly shown.
    #[test]
    fn arm_helpers_match_the_assembler() {
        let cases: [(u32, u32, &str); 22] = [
            (mov(R0, imm(1)), 0xE3A0_0001, "mov r0, #1"),
            (movs(R3, lsl(R4, 2)), 0xE1B0_3104, "movs r3, r4, lsl #2"),
            (mvn(R1, imm(0)), 0xE3E0_1000, "mvn r1, #0"),
            (add(R1, R1, imm(2)), 0xE281_1002, "add r1, r1, #2"),
            (adds(R2, R0, reg(R1)), 0xE090_2001, "adds r2, r0, r1"),
            (sub(SP, SP, imm(0x100)), 0xE24D_DC01, "sub sp, sp, #0x100"),
            (subs(R5, R5, imm(1)), 0xE255_5001, "subs r5, r5, #1"),
            (rsb(R0, R1, reg(R2)), 0xE061_0002, "rsb r0, r1, r2"),
            (cmp(R0, imm(0xFF00_0000)), 0xE350_04FF, "cmp r0, #0xFF000000"),
            (and(R6, R7, lsr(R8, 3)), 0xE007_61A8, "and r6, r7, r8, lsr #3"),
            (orr(R9, R10, shifted_by(R11, ShiftType::Asr, R12)), 0xE18A_9C5B, "orr r9, r10, r11, asr r12"),
            (eor(R0, R1, ror(R2, 31)), 0xE021_0FE2, "eor r0, r1, r2, ror #31"),
            (nop(), 0xE1A0_0000, "mov r0, r0"),
            (ldr(R0, R1, 4), 0xE591_0004, "ldr r0, [r1, #4]"),
            (ldr(R2, R3, -8), 0xE513_2008, "ldr r2, [r3, #-8]"),
            (str(R4, SP, 0), 0xE58D_4000, "str r4, [sp, #0]"),
            (b(branch_offset(0x3C, 0)), 0xEAFF_FFEF, "b 0 (from 0x3c)"),
            (bl(branch_offset(0x40, 0)), 0xEBFF_FFEE, "bl 0 (from 0x40)"),
            (bx(LR), 0xE12F_FF1E, "bx lr"),
            (halt(), 0xEAFF_FFFE, "b . (branch to itself)"),
            (swi(0x06_0000), 0xEF06_0000, "swi 0x060000"),
            (cond(mov(R0, imm(1)), Condition::Ne), 0x13A0_0001, "movne r0, #1"),
        ];
        for (got, expected, asm) in cases {
            assert_eq!(got, expected, "{asm}: got {got:#010x}, assembler gives {expected:#010x}");
        }
    }

    #[test]
    fn thumb_helpers_match_the_assembler() {
        let cases: [(u16, u16, &str); 5] = [
            (t_mov(R0, 1), 0x2001, "movs r0, #1"),
            (t_add(R1, 255), 0x31FF, "adds r1, #255"),
            (t_b(-4), 0xE7FE, "b . (branch to itself)"),
            (t_nop(), 0x46C0, "mov r8, r8"),
            (t_bx(R0), 0x4700, "bx r0"),
        ];
        for (got, expected, asm) in cases {
            assert_eq!(got, expected, "{asm}: got {got:#06x}, assembler gives {expected:#06x}");
        }
    }

    #[test]
    #[should_panic(expected = "not encodable")]
    fn imm_rejects_unencodable_values() {
        imm(0x101);
    }
}
