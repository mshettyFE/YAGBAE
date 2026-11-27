//! The CPU's snapshot (`state::CpuState`): the only place that knows both the internal register
//! file and the public snapshot types.

use super::CPU;
use super::registers::{Mode, Reg, RegisterAccess};
use crate::state::{Banks, CpuState, Pipeline, Spsrs, StatusRegister};

impl CPU {
    /// The CPU as it is now, as plain public data.
    pub fn state(&self) -> CpuState {
        let regs = &self.registers;
        // R8-R14 as `mode` sees them.
        let high = |mode: Mode| std::array::from_fn(|i| regs.read(Reg::from_index(8 + i as u32), mode));
        let sp_lr = |mode: Mode| [regs.read(Reg::SP, mode), regs.read(Reg::LR, mode)];
        let spsr = |mode: Mode| StatusRegister::from_raw(regs.spsr(mode));
        CpuState {
            registers: std::array::from_fn(|r| self.read_reg(Reg::from_index(r as u32))),
            cpsr: StatusRegister::from_raw(regs.cpsr()),
            spsrs: Spsrs {
                fiq: spsr(Mode::FIQ),
                irq: spsr(Mode::IRQ),
                supervisor: spsr(Mode::SVC),
                abort: spsr(Mode::ABT),
                undefined: spsr(Mode::UND),
            },
            banks: Banks {
                user: high(Mode::USR),
                fiq: high(Mode::FIQ),
                irq: sp_lr(Mode::IRQ),
                supervisor: sp_lr(Mode::SVC),
                abort: sp_lr(Mode::ABT),
                undefined: sp_lr(Mode::UND),
            },
            pipeline: Pipeline { next_instruction: self.next_instruction_address(), opcodes: self.pipeline },
        }
    }
}

#[cfg(test)]
mod tests;
