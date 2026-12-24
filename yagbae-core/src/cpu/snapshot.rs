//! The CPU's snapshot (`state::CpuState`): the register file reassembled as plain data.

use super::CPU;
use super::psr::Psr;
use super::registers::{Mode, Reg, RegisterAccess};
use crate::bus::Bus;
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

    /// Write the CPU state back, as `Gba::set_cpu_registers`.
    /// R15 is the pipelined r15 (the next *fetch* address, not the next instruction). Writing
    /// R15 or switching the THUMB state refills the pipeline, so the next `step` runs where
    /// the values say; the banked registers and SPSRs are left alone.
    pub fn write_state<B: Bus>(&mut self, bus: &mut B, registers: [u32; 16], cpsr: u32) {
        let old = self.status_register();
        let mode = old.mode;
        let new = Psr::from_bits(cpsr, mode);
        let pc_changed = registers[15] != self.pc();
        let refetch = pc_changed || new.thumb != old.thumb;

        for (index, register) in registers.iter().enumerate().take(15) {
            self.registers.write(Reg::from_index(index as u32), mode, *register);
        }
        self.set_status_register(new);

        if refetch {
            // `registers[15]` is the pipelined r15; the instruction to run is one pipeline
            // ahead of it. Point PC there, then refill (which puts PC back where it began).
            let size = self.instruction_size();
            self.set_pc(registers[15].wrapping_sub(2 * size));
            self.flush_pipeline(bus);
        } else {
            self.set_pc(registers[15]);
        }
    }
}

#[cfg(test)]
mod tests;
