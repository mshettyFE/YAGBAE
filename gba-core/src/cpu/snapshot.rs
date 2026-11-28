//! The CPU's snapshot (`state::CpuState`): the register file reassembled as plain data.

use super::CPU;
use super::registers::{Mode, Reg, RegisterAccess};
use crate::state::{Banks, CpuState, Pipeline, Spsrs};

impl CPU {
    /// The CPU as it is now, as plain public data.
    pub fn state(&self) -> CpuState {
        let regs = &self.registers;
        // R8-R14 as `mode` sees them.
        let high = |mode: Mode| std::array::from_fn(|i| regs.read(Reg::from_index(8 + i as u32), mode));
        let sp_lr = |mode: Mode| [regs.read(Reg::SP, mode), regs.read(Reg::LR, mode)];
        let spsr = |mode: Mode| regs.spsr(mode);
        CpuState {
            registers: std::array::from_fn(|r| self.read_reg(Reg::from_index(r as u32))),
            cpsr: self.status_register(),
            spsrs: Spsrs {
                fiq: spsr(Mode::Fiq),
                irq: spsr(Mode::Irq),
                supervisor: spsr(Mode::Supervisor),
                abort: spsr(Mode::Abort),
                undefined: spsr(Mode::Undefined),
            },
            banks: Banks {
                user: high(Mode::User),
                fiq: high(Mode::Fiq),
                irq: sp_lr(Mode::Irq),
                supervisor: sp_lr(Mode::Supervisor),
                abort: sp_lr(Mode::Abort),
                undefined: sp_lr(Mode::Undefined),
            },
            pipeline: Pipeline { next_instruction: self.next_instruction_address(), opcodes: self.pipeline },
        }
    }
}

#[cfg(test)]
mod tests;
