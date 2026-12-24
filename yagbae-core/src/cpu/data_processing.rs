//! Executing ARM data-processing instructions (AND ... MVN).

use super::alu::alu;
use super::instruction::{DataProcessing, ShiftAmount, ShifterOperand};
use super::psr::Psr;
use super::registers::{Reg, RegisterAccess};
use super::shifter::{rotated_immediate, shift_by_immediate, shift_by_register};
use super::unpredictable;
use super::CPU;
use crate::bus::Bus;

impl CPU {
    pub(super) fn execute_data_processing<B: Bus>(&mut self, bus: &mut B, instruction: DataProcessing) {
        let DataProcessing { op, set_flags, rn, rd, operand2 } = instruction;
        let psr = self.status_register();
        let shift_by_reg = matches!(operand2, ShifterOperand::Register { amount: ShiftAmount::Register(_), .. });
        if shift_by_reg {
            bus.internal_cycles(1);
        }

        // The shifter operand: value and carry-out.
        let carry_in = psr.flags.c;
        let operand = match operand2 {
            ShifterOperand::Immediate(imm) => rotated_immediate(imm, carry_in),
            ShifterOperand::Register { rm, shift, amount } => {
                let value = self.read_operand(rm, shift_by_reg);
                match amount {
                    ShiftAmount::Immediate(n) => shift_by_immediate(shift, value, n, carry_in),
                    ShiftAmount::Register(rs) => {
                        let amount = self.read_operand(rs, shift_by_reg) as u8; // bottom byte
                        shift_by_register(shift, value, amount, carry_in)
                    }
                }
            }
        };
        let a = self.read_operand(rn, shift_by_reg);
        let (result, flags) = alu(op, a, operand.value, operand.carry, psr.flags);

        if set_flags {
            if rd == Reg::PC {
                // CPSR = the current mode's SPSR, flags included. For an operation that writes
                // Rd this is the exception return, and the PC write and pipeline refill below
                // then happen in the restored state. A compare writes nothing, so there is no
                // refill: the old TEQP behavior, which the ARM7TDMI keeps (gba-tests ARM 234,
                // 235).
                if !op.writes_result() {
                    unpredictable::compare_with_pc_destination();
                }
                let spsr = self.registers.spsr(psr.mode);
                self.set_status_register(Psr::from_bits(spsr, psr.mode));
            } else {
                let mut new = psr;
                new.flags = flags;
                self.set_status_register(new);
            }
        }

        if op.writes_result() {
            self.write_reg(rd, result);
            if rd == Reg::PC {
                self.flush_pipeline(bus);
            }
        }
    }

    /// A register as an operand: PC reads as + 8 (R15 already holds that), or + 12 when the
    /// operand is read a cycle late because of a register-specified shift.
    fn read_operand(&self, reg: Reg, late: bool) -> u32 {
        let value = self.read_reg(reg);
        if reg == Reg::PC && late { value.wrapping_add(4) } else { value }
    }
}

#[cfg(test)]
mod tests;
