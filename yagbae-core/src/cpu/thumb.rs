//! Executing THUMB instructions.
//!
//! Most formats are a re-encoding of an ARM instruction.
//!
//! Formats with their own code, because they have no exact ARM equivalent:
//! - 6, 12: PC-relative load / ADD Rd, PC: PC with bit 1 cleared, plus the offset.
//! - 13: ADD SP, #±imm.
//! - 16, 18: conditional and unconditional branches.
//! - 17: SWI (LR = this instruction + 2).
//! - 19: BL, as two separately executed halves.

use super::decoder::decode_thumb;
use super::exception::Exception;
use super::instruction::{
    AluOp, BlockTransfer, BranchExchange, DataProcessing, HalfwordKind, HalfwordOffset, HalfwordTransfer,
    Indexing, Multiply, RotatedImmediate, ShiftAmount, ShiftType, ShifterOperand, SingleTransfer,
    ThumbAddSubOperand, ThumbAluOp, ThumbHiRegisterOp, ThumbImmediateOp, ThumbInstruction, ThumbSignedOp,
    TransferOffset,
};

use super::registers::Reg;
use super::CPU;
use crate::bus::{Access, Bus};

/// An 8-bit immediate as a shifter operand (no rotation).
fn imm(value: u8) -> ShifterOperand {
    ShifterOperand::Immediate(RotatedImmediate { value, rotate: 0 })
}

/// A plain register as a shifter operand.
fn reg(rm: Reg) -> ShifterOperand {
    ShifterOperand::Register { rm, shift: ShiftType::Lsl, amount: ShiftAmount::Immediate(0) }
}

fn reg_list(registers: u8, extra: Option<Reg>) -> u16 {
    registers as u16 | extra.map_or(0, |r| 1 << r as u16)
}

impl CPU {
    pub(super) fn execute_thumb<B: Bus>(&mut self, bus: &mut B, opcode: u16) {
        use ThumbInstruction as T;
        // The address of this instruction: R15 is the next fetch, this + 4.
        let this_instruction = self.pc().wrapping_sub(4);

        match decode_thumb(opcode) {
            T::MoveShifted { op, amount, rs, rd } => {
                let operand2 = ShifterOperand::Register { rm: rs, shift: op, amount: ShiftAmount::Immediate(amount) };
                self.execute_data_processing(bus, DataProcessing { op: AluOp::Mov, set_flags: true, rn: Reg::R0, rd, operand2 });
            }
            T::AddSubtract { subtract, operand, rs, rd } => {
                let operand2 = match operand {
                    ThumbAddSubOperand::Register(rn) => reg(rn),
                    ThumbAddSubOperand::Immediate(n) => imm(n),
                };
                let op = if subtract { AluOp::Sub } else { AluOp::Add };
                self.execute_data_processing(bus, DataProcessing { op, set_flags: true, rn: rs, rd, operand2 });
            }
            T::Immediate { op, rd, imm: n } => {
                let (op, rn, rd) = match op {
                    ThumbImmediateOp::Mov => (AluOp::Mov, Reg::R0, rd),
                    ThumbImmediateOp::Cmp => (AluOp::Cmp, rd, Reg::R0),
                    ThumbImmediateOp::Add => (AluOp::Add, rd, rd),
                    ThumbImmediateOp::Sub => (AluOp::Sub, rd, rd),
                };
                self.execute_data_processing(bus, DataProcessing { op, set_flags: true, rn, rd, operand2: imm(n) });
            }
            T::Alu { op, rs, rd } => self.execute_thumb_alu(bus, op, rs, rd),
            T::HiRegister { op, rs, rd } => {
                // ADD and MOV leave the flags alone; CMP sets them.
                let instruction = match op {
                    ThumbHiRegisterOp::Add => DataProcessing { op: AluOp::Add, set_flags: false, rn: rd, rd, operand2: reg(rs) },
                    ThumbHiRegisterOp::Cmp => DataProcessing { op: AluOp::Cmp, set_flags: true, rn: rd, rd: Reg::R0, operand2: reg(rs) },
                    ThumbHiRegisterOp::Mov => DataProcessing { op: AluOp::Mov, set_flags: false, rn: Reg::R0, rd, operand2: reg(rs) },
                    ThumbHiRegisterOp::Bx => return self.execute_branch_exchange(bus, BranchExchange { rm: rs }),
                };
                self.execute_data_processing(bus, instruction);
            }
            T::PcRelativeLoad { rd, offset } => {
                let addr = (self.pc() & !2).wrapping_add(offset as u32);
                let value = bus.read32(addr, Access::NonSeq).value;
                self.finish_load(bus, Reg::PC, None, rd, value);
            }
            T::LoadStoreRegister { load, byte, ro, rb, rd } => {
                let offset = TransferOffset::Register { rm: ro, shift: ShiftType::Lsl, amount: 0 };
                let indexing = Indexing::offset(true);
                self.execute_single_transfer(bus, SingleTransfer { load, byte, indexing, rn: rb, rd, offset });
            }
            T::LoadStoreSigned { op, ro, rb, rd } => {
                let (load, kind) = match op {
                    ThumbSignedOp::StoreHalfword => (false, HalfwordKind::UnsignedHalfword),
                    ThumbSignedOp::LoadSignedByte => (true, HalfwordKind::SignedByte),
                    ThumbSignedOp::LoadHalfword => (true, HalfwordKind::UnsignedHalfword),
                    ThumbSignedOp::LoadSignedHalfword => (true, HalfwordKind::SignedHalfword),
                };
                let (indexing, offset) = (Indexing::offset(true), HalfwordOffset::Register(ro));
                self.execute_halfword_transfer(bus, HalfwordTransfer { load, kind, indexing, rn: rb, rd, offset });
            }
            T::LoadStoreImmediate { load, byte, offset, rb, rd } => {
                let (indexing, offset) = (Indexing::offset(true), TransferOffset::Immediate(offset as u16));
                self.execute_single_transfer(bus, SingleTransfer { load, byte, indexing, rn: rb, rd, offset });
            }
            T::LoadStoreHalfword { load, offset, rb, rd } => {
                let kind = HalfwordKind::UnsignedHalfword;
                let (indexing, offset) = (Indexing::offset(true), HalfwordOffset::Immediate(offset));
                self.execute_halfword_transfer(bus, HalfwordTransfer { load, kind, indexing, rn: rb, rd, offset });
            }
            T::SpRelative { load, rd, offset } => {
                let (indexing, offset) = (Indexing::offset(true), TransferOffset::Immediate(offset));
                self.execute_single_transfer(bus, SingleTransfer { load, byte: false, indexing, rn: Reg::SP, rd, offset });
            }
            T::LoadAddress { from_sp, rd, offset } => {
                let base = if from_sp { self.read_reg(Reg::SP) } else { self.pc() & !2 };
                self.write_reg(rd, base.wrapping_add(offset as u32));
            }
            T::AdjustSp { offset } => {
                let sp = self.read_reg(Reg::SP);
                self.write_reg(Reg::SP, sp.wrapping_add_signed(offset as i32));
            }
            T::PushPop { pop, include_lr_pc, registers } => {
                let instruction = if pop {
                    // POP = LDMIA SP!, {Rlist, PC?}
                    let registers = reg_list(registers, include_lr_pc.then_some(Reg::PC));
                    BlockTransfer { load: true, pre_index: false, up: true, psr_or_user: false, writeback: true, rn: Reg::SP, registers }
                } else {
                    // PUSH = STMDB SP!, {Rlist, LR?}
                    let registers = reg_list(registers, include_lr_pc.then_some(Reg::LR));
                    BlockTransfer { load: false, pre_index: true, up: false, psr_or_user: false, writeback: true, rn: Reg::SP, registers }
                };
                self.execute_block_transfer(bus, instruction);
            }
            T::MultipleTransfer { load, rb, registers } => {
                let registers = reg_list(registers, None);
                // LDMIA/STMIA Rb!, {Rlist}
                let instruction = BlockTransfer { load, pre_index: false, up: true, psr_or_user: false, writeback: true, rn: rb, registers };
                self.execute_block_transfer(bus, instruction);
            }
            T::ConditionalBranch { cond, offset } => {
                if self.status_register().flags.satisfies(cond) {
                    self.thumb_branch(bus, offset as i32);
                }
            }
            T::Branch { offset } => self.thumb_branch(bus, offset as i32),
            T::LongBranchLink { second_half: false, offset } => {
                // First half: LR = PC + the high part of the offset.
                self.write_reg(Reg::LR, self.pc().wrapping_add_signed(offset));
            }
            T::LongBranchLink { second_half: true, offset } => {
                // Second half: jump to LR + the low part; LR = the next instruction, bit 0 set.
                let target = self.read_reg(Reg::LR).wrapping_add_signed(offset);
                self.write_reg(Reg::LR, this_instruction.wrapping_add(2) | 1);
                self.write_reg(Reg::PC, target);
                self.flush_pipeline(bus);
            }
            T::Swi { .. } => self.take_exception(bus, Exception::Swi, this_instruction),
            T::Undefined { .. } => self.take_exception(bus, Exception::Undefined, this_instruction),
        }
    }

    /// Format 4: Rd := Rd <op> Rs, flags always set.
    fn execute_thumb_alu<B: Bus>(&mut self, bus: &mut B, op: ThumbAluOp, rs: Reg, rd: Reg) {
        use ThumbAluOp::*;
        let shift = |shift| ShifterOperand::Register { rm: rd, shift, amount: ShiftAmount::Register(rs) };
        let (op, rn, rd, operand2) = match op {
            And => (AluOp::And, rd, rd, reg(rs)),
            Eor => (AluOp::Eor, rd, rd, reg(rs)),
            Lsl => (AluOp::Mov, Reg::R0, rd, shift(ShiftType::Lsl)),
            Lsr => (AluOp::Mov, Reg::R0, rd, shift(ShiftType::Lsr)),
            Asr => (AluOp::Mov, Reg::R0, rd, shift(ShiftType::Asr)),
            Ror => (AluOp::Mov, Reg::R0, rd, shift(ShiftType::Ror)),
            Adc => (AluOp::Adc, rd, rd, reg(rs)),
            Sbc => (AluOp::Sbc, rd, rd, reg(rs)),
            Tst => (AluOp::Tst, rd, Reg::R0, reg(rs)),
            Neg => (AluOp::Rsb, rs, rd, imm(0)),
            Cmp => (AluOp::Cmp, rd, Reg::R0, reg(rs)),
            Cmn => (AluOp::Cmn, rd, Reg::R0, reg(rs)),
            Orr => (AluOp::Orr, rd, rd, reg(rs)),
            Mul => {
                // MUL Rd, Rs: Rd := Rs * Rd, i.e. ARM MULS Rd, Rs, Rd (Rm = Rs, Rs = Rd).
                let instruction = Multiply { accumulate: false, set_flags: true, rd, rn: Reg::R0, rs: rd, rm: rs };
                return self.execute_multiply(bus, instruction);
            }
            Bic => (AluOp::Bic, rd, rd, reg(rs)),
            Mvn => (AluOp::Mvn, Reg::R0, rd, reg(rs)),
        };
        self.execute_data_processing(bus, DataProcessing { op, set_flags: true, rn, rd, operand2 });
    }

    /// B / B<cond>: PC = PC + offset, where PC reads as this instruction + 4.
    fn thumb_branch<B: Bus>(&mut self, bus: &mut B, offset: i32) {
        let target = self.pc().wrapping_add_signed(offset);
        self.write_reg(Reg::PC, target);
        self.flush_pipeline(bus);
    }
}

#[cfg(test)]
mod tests;
