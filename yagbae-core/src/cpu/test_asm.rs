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
    encode_arm(ArmInstruction::DataProcessing(Condition::Al, DataProcessing { op, set_flags, rn, rd, operand2 }))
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

/// Any LDR/STR/LDRB/STRB, e.g. `single_transfer(true, false, R0, R1, offset, Indexing::post_indexed(true))`.
pub fn single_transfer(load: bool, byte: bool, rd: Reg, rn: Reg, offset: TransferOffset, indexing: Indexing) -> u32 {
    encode_arm(ArmInstruction::SingleTransfer(Condition::Al, SingleTransfer { load, byte, indexing, rn, rd, offset }))
}

/// A register offset `Rm, <shift> #amount` for LDR/STR.
pub fn reg_offset(rm: Reg, shift: ShiftType, amount: u8) -> TransferOffset {
    TransferOffset::Register { rm, shift, amount }
}

/// `[rn, #offset]` with a signed byte offset.
fn transfer_imm(load: bool, byte: bool, rd: Reg, rn: Reg, offset: i32) -> u32 {
    assert!(offset.unsigned_abs() < 4096, "offset {offset} doesn't fit 12 bits");
    let imm = TransferOffset::Immediate(offset.unsigned_abs() as u16);
    single_transfer(load, byte, rd, rn, imm, Indexing::offset(offset >= 0))
}
pub fn ldr(rd: Reg, rn: Reg, offset: i32) -> u32 {
    transfer_imm(true, false, rd, rn, offset)
}
pub fn str(rd: Reg, rn: Reg, offset: i32) -> u32 {
    transfer_imm(false, false, rd, rn, offset)
}
pub fn ldrb(rd: Reg, rn: Reg, offset: i32) -> u32 {
    transfer_imm(true, true, rd, rn, offset)
}
pub fn strb(rd: Reg, rn: Reg, offset: i32) -> u32 {
    transfer_imm(false, true, rd, rn, offset)
}

/// Any LDRH/STRH/LDRSB/LDRSH.
pub fn halfword_transfer(load: bool, kind: HalfwordKind, rd: Reg, rn: Reg, offset: HalfwordOffset, indexing: Indexing) -> u32 {
    encode_arm(ArmInstruction::HalfwordTransfer(Condition::Al, HalfwordTransfer { load, kind, indexing, rn, rd, offset }))
}

/// `[rn, #offset]` with a signed byte offset (8 bits).
fn halfword_imm(load: bool, kind: HalfwordKind, rd: Reg, rn: Reg, offset: i32) -> u32 {
    assert!(offset.unsigned_abs() < 256, "offset {offset} doesn't fit 8 bits");
    let imm = HalfwordOffset::Immediate(offset.unsigned_abs() as u8);
    halfword_transfer(load, kind, rd, rn, imm, Indexing::offset(offset >= 0))
}
pub fn ldrh(rd: Reg, rn: Reg, offset: i32) -> u32 {
    halfword_imm(true, HalfwordKind::UnsignedHalfword, rd, rn, offset)
}
pub fn strh(rd: Reg, rn: Reg, offset: i32) -> u32 {
    halfword_imm(false, HalfwordKind::UnsignedHalfword, rd, rn, offset)
}
pub fn ldrsb(rd: Reg, rn: Reg, offset: i32) -> u32 {
    halfword_imm(true, HalfwordKind::SignedByte, rd, rn, offset)
}
pub fn ldrsh(rd: Reg, rn: Reg, offset: i32) -> u32 {
    halfword_imm(true, HalfwordKind::SignedHalfword, rd, rn, offset)
}

/// A register list as LDM/STM encode it: bit n set = Rn in the list.
pub fn reg_list(registers: &[Reg]) -> u16 {
    registers.iter().fold(0, |list, &r| list | (1 << r as u16))
}

/// Any LDM/STM. `pre_index`/`up` are the P/U bits (see `ldmia` etc. for the named forms),
/// `psr_or_user` is the `^` suffix.
pub fn block_transfer(load: bool, pre_index: bool, up: bool, psr_or_user: bool, writeback: bool, rn: Reg, registers: &[Reg]) -> u32 {
    encode_arm(ArmInstruction::BlockTransfer(Condition::Al, BlockTransfer { load, pre_index, up, psr_or_user, writeback, rn, registers: reg_list(registers) }))
}
pub fn ldmia(rn: Reg, writeback: bool, registers: &[Reg]) -> u32 {
    block_transfer(true, false, true, false, writeback, rn, registers)
}
pub fn ldmib(rn: Reg, writeback: bool, registers: &[Reg]) -> u32 {
    block_transfer(true, true, true, false, writeback, rn, registers)
}
pub fn ldmda(rn: Reg, writeback: bool, registers: &[Reg]) -> u32 {
    block_transfer(true, false, false, false, writeback, rn, registers)
}
pub fn ldmdb(rn: Reg, writeback: bool, registers: &[Reg]) -> u32 {
    block_transfer(true, true, false, false, writeback, rn, registers)
}
pub fn stmia(rn: Reg, writeback: bool, registers: &[Reg]) -> u32 {
    block_transfer(false, false, true, false, writeback, rn, registers)
}
pub fn stmib(rn: Reg, writeback: bool, registers: &[Reg]) -> u32 {
    block_transfer(false, true, true, false, writeback, rn, registers)
}
pub fn stmda(rn: Reg, writeback: bool, registers: &[Reg]) -> u32 {
    block_transfer(false, false, false, false, writeback, rn, registers)
}
pub fn stmdb(rn: Reg, writeback: bool, registers: &[Reg]) -> u32 {
    block_transfer(false, true, false, false, writeback, rn, registers)
}
/// `PUSH {...}` = `STMDB SP!, {...}`
pub fn push(registers: &[Reg]) -> u32 {
    stmdb(Reg::SP, true, registers)
}
/// `POP {...}` = `LDMIA SP!, {...}`
pub fn pop(registers: &[Reg]) -> u32 {
    ldmia(Reg::SP, true, registers)
}

/// Set the S bit (bit 20) of an encoded data-processing or multiply instruction:
/// `with_s(mul(R0, R1, R2))` is `MULS R0, R1, R2`.
pub fn with_s(opcode: u32) -> u32 {
    opcode | (1 << 20)
}

/// `MUL Rd, Rm, Rs`
pub fn mul(rd: Reg, rm: Reg, rs: Reg) -> u32 {
    encode_arm(ArmInstruction::Multiply(Condition::Al, Multiply { accumulate: false, set_flags: false, rd, rn: Reg::R0, rs, rm }))
}
/// `MLA Rd, Rm, Rs, Rn`
pub fn mla(rd: Reg, rm: Reg, rs: Reg, rn: Reg) -> u32 {
    encode_arm(ArmInstruction::Multiply(Condition::Al, Multiply { accumulate: true, set_flags: false, rd, rn, rs, rm }))
}
fn multiply_long(signed: bool, accumulate: bool, rd_lo: Reg, rd_hi: Reg, rm: Reg, rs: Reg) -> u32 {
    encode_arm(ArmInstruction::MultiplyLong(Condition::Al, MultiplyLong { signed, accumulate, set_flags: false, rd_hi, rd_lo, rs, rm }))
}
/// `UMULL RdLo, RdHi, Rm, Rs`
pub fn umull(rd_lo: Reg, rd_hi: Reg, rm: Reg, rs: Reg) -> u32 {
    multiply_long(false, false, rd_lo, rd_hi, rm, rs)
}
/// `SMULL RdLo, RdHi, Rm, Rs`
pub fn smull(rd_lo: Reg, rd_hi: Reg, rm: Reg, rs: Reg) -> u32 {
    multiply_long(true, false, rd_lo, rd_hi, rm, rs)
}
/// `UMLAL RdLo, RdHi, Rm, Rs`
pub fn umlal(rd_lo: Reg, rd_hi: Reg, rm: Reg, rs: Reg) -> u32 {
    multiply_long(false, true, rd_lo, rd_hi, rm, rs)
}
/// `SMLAL RdLo, RdHi, Rm, Rs`
pub fn smlal(rd_lo: Reg, rd_hi: Reg, rm: Reg, rs: Reg) -> u32 {
    multiply_long(true, true, rd_lo, rd_hi, rm, rs)
}

/// MSR field mask bits: f = flags (bits 31–24), s, x, c = control (bits 7–0).
pub const FIELD_F: u8 = 0b1000;
pub const FIELD_S: u8 = 0b0100;
pub const FIELD_X: u8 = 0b0010;
pub const FIELD_C: u8 = 0b0001;

/// `MRS Rd, CPSR/SPSR`
pub fn mrs(rd: Reg, psr: PsrKind) -> u32 {
    encode_arm(ArmInstruction::Mrs(Condition::Al, Mrs { psr, rd }))
}
/// `MSR CPSR/SPSR_<fields>, Rm`, e.g. `msr(PsrKind::Cpsr, FIELD_F | FIELD_C, R2)`.
pub fn msr(psr: PsrKind, field_mask: u8, rm: Reg) -> u32 {
    encode_arm(ArmInstruction::Msr(Condition::Al, Msr { psr, field_mask, operand: MsrOperand::Register(rm) }))
}
/// `MSR CPSR/SPSR_<fields>, #value`. Panics if `value` isn't an encodable immediate.
pub fn msr_imm(psr: PsrKind, field_mask: u8, value: u32) -> u32 {
    let ShifterOperand::Immediate(imm) = imm(value) else { unreachable!() };
    encode_arm(ArmInstruction::Msr(Condition::Al, Msr { psr, field_mask, operand: MsrOperand::Immediate(imm) }))
}

/// `SWP Rd, Rm, [Rn]`
pub fn swp(rd: Reg, rm: Reg, rn: Reg) -> u32 {
    encode_arm(ArmInstruction::Swap(Condition::Al, Swap { byte: false, rn, rd, rm }))
}
/// `SWPB Rd, Rm, [Rn]`
pub fn swpb(rd: Reg, rm: Reg, rn: Reg) -> u32 {
    encode_arm(ArmInstruction::Swap(Condition::Al, Swap { byte: true, rn, rd, rm }))
}

/// `B` with a byte offset relative to the pipelined PC (this instruction + 8).
pub fn b(offset: i32) -> u32 {
    encode_arm(ArmInstruction::Branch(Condition::Al, Branch { link: false, offset }))
}
/// `BL` with a byte offset relative to the pipelined PC (this instruction + 8).
pub fn bl(offset: i32) -> u32 {
    encode_arm(ArmInstruction::Branch(Condition::Al, Branch { link: true, offset }))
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
    encode_arm(ArmInstruction::BranchExchange(Condition::Al, BranchExchange { rm }))
}
pub fn swi(comment: u32) -> u32 {
    encode_arm(ArmInstruction::Swi(Condition::Al, Swi { comment }))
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

/// The THUMB branch offset for a branch at `from` to `to` (relative to `from` + 4).
pub fn t_branch_offset(from: u32, to: u32) -> i32 {
    to.wrapping_sub(from.wrapping_add(4)) as i32
}
/// `B<cond>` with a byte offset relative to this instruction + 4.
pub fn t_bcond(cond: Condition, offset: i32) -> u16 {
    encode_thumb(ThumbInstruction::ConditionalBranch { cond, offset: offset as i16 })
}
/// `BL` as its two halves, with a byte offset relative to the first half + 4.
pub fn t_bl(offset: i32) -> [u16; 2] {
    [
        encode_thumb(ThumbInstruction::LongBranchLink { second_half: false, offset: (offset >> 12) << 12 }),
        encode_thumb(ThumbInstruction::LongBranchLink { second_half: true, offset: offset & 0xFFE }),
    ]
}
/// `LDR Rd, [PC, #offset]`
pub fn t_ldr_pc(rd: Reg, offset: u16) -> u16 {
    encode_thumb(ThumbInstruction::PcRelativeLoad { rd, offset })
}
/// `ADD Rd, PC, #offset`
pub fn t_add_pc(rd: Reg, offset: u16) -> u16 {
    encode_thumb(ThumbInstruction::LoadAddress { from_sp: false, rd, offset })
}
/// `ADD Rd, SP, #offset`
pub fn t_add_sp(rd: Reg, offset: u16) -> u16 {
    encode_thumb(ThumbInstruction::LoadAddress { from_sp: true, rd, offset })
}
/// `SWI #comment`
pub fn t_swi(comment: u8) -> u16 {
    encode_thumb(ThumbInstruction::Swi { comment })
}
/// `PUSH {registers, LR?}` (`registers` from R0–R7)
pub fn t_push(registers: &[Reg], lr: bool) -> u16 {
    encode_thumb(ThumbInstruction::PushPop { pop: false, include_lr_pc: lr, registers: reg_list(registers) as u8 })
}
/// `POP {registers, PC?}` (`registers` from R0–R7)
pub fn t_pop(registers: &[Reg], pc: bool) -> u16 {
    encode_thumb(ThumbInstruction::PushPop { pop: true, include_lr_pc: pc, registers: reg_list(registers) as u8 })
}
/// `ADD Rd, Rs` with high registers (format 5).
pub fn t_add_hi(rd: Reg, rs: Reg) -> u16 {
    encode_thumb(ThumbInstruction::HiRegister { op: ThumbHiRegisterOp::Add, rs, rd })
}
/// `MOV Rd, Rs` with high registers (format 5).
pub fn t_mov_hi(rd: Reg, rs: Reg) -> u16 {
    encode_thumb(ThumbInstruction::HiRegister { op: ThumbHiRegisterOp::Mov, rs, rd })
}

#[cfg(test)]
mod tests {
    use super::*;
    use Reg::*;

    /// MRS/MSR helpers. Expected opcodes from `arm-none-eabi-as -mcpu=arm7tdmi`.
    #[test]
    fn psr_transfer_helpers_match_the_assembler() {
        use PsrKind::*;
        let cases: [(u32, u32, &str); 7] = [
            (mrs(R0, Cpsr), 0xE10F_0000, "mrs r0, cpsr"),
            (mrs(R1, Spsr), 0xE14F_1000, "mrs r1, spsr"),
            (msr(Cpsr, FIELD_F | FIELD_C, R2), 0xE129_F002, "msr cpsr_fc, r2"),
            (msr(Spsr, FIELD_F, R3), 0xE168_F003, "msr spsr_f, r3"),
            (msr_imm(Cpsr, FIELD_F, 0xF000_0000), 0xE328_F20F, "msr cpsr_f, #0xF0000000"),
            (msr_imm(Cpsr, FIELD_C, 0x1F), 0xE321_F01F, "msr cpsr_c, #0x1F"),
            (msr(Spsr, FIELD_F | FIELD_S | FIELD_X | FIELD_C, R4), 0xE16F_F004, "msr spsr_fsxc, r4"),
        ];
        for (got, expected, asm) in cases {
            assert_eq!(got, expected, "{asm}: got {got:#010x}, assembler gives {expected:#010x}");
        }
    }

    /// Multiply helpers. Expected opcodes from `arm-none-eabi-as -mcpu=arm7tdmi`.
    #[test]
    fn multiply_helpers_match_the_assembler() {
        let cases: [(u32, u32, &str); 7] = [
            (mul(R0, R1, R2), 0xE000_0291, "mul r0, r1, r2"),
            (mla(R3, R4, R5, R6), 0xE023_6594, "mla r3, r4, r5, r6"),
            (with_s(mul(R0, R1, R2)), 0xE010_0291, "muls r0, r1, r2"),
            (umull(R0, R1, R2, R3), 0xE081_0392, "umull r0, r1, r2, r3"),
            (smull(R4, R5, R6, R7), 0xE0C5_4796, "smull r4, r5, r6, r7"),
            (umlal(R0, R1, R2, R3), 0xE0A1_0392, "umlal r0, r1, r2, r3"),
            (with_s(smlal(R4, R5, R6, R7)), 0xE0F5_4796, "smlals r4, r5, r6, r7"),
        ];
        for (got, expected, asm) in cases {
            assert_eq!(got, expected, "{asm}: got {got:#010x}, assembler gives {expected:#010x}");
        }
    }

    /// Block transfer helpers. Expected opcodes from `arm-none-eabi-as -mcpu=arm7tdmi`.
    #[test]
    fn block_transfer_helpers_match_the_assembler() {
        let cases: [(u32, u32, &str); 8] = [
            (ldmia(R0, false, &[R1, R2]), 0xE890_0006, "ldmia r0, {r1, r2}"),
            (stmdb(SP, true, &[R4, R5, R6, LR]), 0xE92D_4070, "stmdb sp!, {r4-r6, lr}"),
            (ldmib(R3, true, &[R0]), 0xE9B3_0001, "ldmib r3!, {r0}"),
            (stmda(R1, false, &[R2, R3]), 0xE801_000C, "stmda r1, {r2, r3}"),
            (block_transfer(true, false, true, true, true, SP, &[R0, PC]), 0xE8FD_8001, "ldmia sp!, {r0, pc}^"),
            (block_transfer(false, false, true, true, false, R0, &[R1]), 0xE8C0_0002, "stmia r0, {r1}^"),
            (push(&[R0, R1]), 0xE92D_0003, "push {r0, r1}"),
            (pop(&[R2, PC]), 0xE8BD_8004, "pop {r2, pc}"),
        ];
        for (got, expected, asm) in cases {
            assert_eq!(got, expected, "{asm}: got {got:#010x}, assembler gives {expected:#010x}");
        }
    }

    /// Load/store helpers. Expected opcodes from `arm-none-eabi-as -mcpu=arm7tdmi`.
    #[test]
    fn transfer_helpers_match_the_assembler() {
        let cases: [(u32, u32, &str); 13] = [
            (ldrb(R0, R1, 4), 0xE5D1_0004, "ldrb r0, [r1, #4]"),
            (strb(R2, R3, -1), 0xE543_2001, "strb r2, [r3, #-1]"),
            (single_transfer(true, false, R4, R5, TransferOffset::Immediate(8), Indexing::post_indexed(true)), 0xE495_4008, "ldr r4, [r5], #8"),
            (single_transfer(false, false, R6, R7, TransferOffset::Immediate(4), Indexing::pre_indexed(false)), 0xE527_6004, "str r6, [r7, #-4]!"),
            (single_transfer(true, false, R0, R1, reg_offset(R2, ShiftType::Lsl, 2), Indexing::offset(true)), 0xE791_0102, "ldr r0, [r1, r2, lsl #2]"),
            (single_transfer(false, false, R3, R4, reg_offset(R5, ShiftType::Lsl, 0), Indexing::post_indexed(false)), 0xE604_3005, "str r3, [r4], -r5"),
            (ldrh(R0, R1, 6), 0xE1D1_00B6, "ldrh r0, [r1, #6]"),
            (strh(R2, R3, -2), 0xE143_20B2, "strh r2, [r3, #-2]"),
            (ldrsb(R4, R5, 1), 0xE1D5_40D1, "ldrsb r4, [r5, #1]"),
            (
                halfword_transfer(true, HalfwordKind::SignedHalfword, R6, R7, HalfwordOffset::Register(R0), Indexing::offset(true)),
                0xE197_60F0,
                "ldrsh r6, [r7, r0]",
            ),
            (
                halfword_transfer(true, HalfwordKind::UnsignedHalfword, R1, R2, HalfwordOffset::Immediate(2), Indexing::post_indexed(true)),
                0xE0D2_10B2,
                "ldrh r1, [r2], #2",
            ),
            (swp(R0, R1, R2), 0xE102_0091, "swp r0, r1, [r2]"),
            (swpb(R3, R4, R5), 0xE145_3094, "swpb r3, r4, [r5]"),
        ];
        for (got, expected, asm) in cases {
            assert_eq!(got, expected, "{asm}: got {got:#010x}, assembler gives {expected:#010x}");
        }
    }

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

    /// More THUMB helpers, from the same assembler (`.syntax unified`).
    #[test]
    fn thumb_control_helpers_match_the_assembler() {
        let bl = t_bl(t_branch_offset(0x0A, 0x21C));
        let cases: [(u16, u16, &str); 13] = [
            (t_ldr_pc(R0, 4), 0x4801, "ldr r0, [pc, #4]"),
            (t_add_pc(R1, 8), 0xA102, "add r1, pc, #8"),
            (t_add_sp(R2, 12), 0xAA03, "add r2, sp, #12"),
            (t_bcond(Condition::Eq, t_branch_offset(0x06, 0x00)), 0xD0FB, "beq 0 (from 0x6)"),
            (t_bcond(Condition::Ne, t_branch_offset(0x08, 0x1A)), 0xD107, "bne 0x1a (from 0x8)"),
            (bl[0], 0xF000, "bl 0x21c (from 0xa), first half"),
            (bl[1], 0xF907, "bl 0x21c (from 0xa), second half"),
            (t_swi(5), 0xDF05, "swi 5"),
            (t_push(&[R0], true), 0xB501, "push {r0, lr}"),
            (t_pop(&[R1], true), 0xBD02, "pop {r1, pc}"),
            (t_add_hi(PC, R0), 0x4487, "add pc, r0"),
            (t_mov_hi(PC, LR), 0x46F7, "mov pc, lr"),
            (t_bx(R1), 0x4708, "bx r1"),
        ];
        for (got, expected, asm) in cases {
            assert_eq!(got, expected, "{asm}: got {got:#06x}, assembler gives {expected:#06x}");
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
