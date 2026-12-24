//! Executing ARM branches: B, BL, BX.
//!
//! - B: PC = PC + offset, where PC reads as this instruction + 8.
//! - BL: as B, after setting LR to the next instruction (PC - 4).
//! - BX Rm: bit 0 of Rm selects the state (1 = THUMB), PC = Rm with bit 0 cleared. The T bit
//!   changes before the refill, so the refill fetches in the new state.
//!
//! All three flush the pipeline: with `step`'s own fetch that is 2S + 1N.

use super::CPU;
use super::instruction::{Branch, BranchExchange};
use super::registers::Reg;
use crate::bus::Bus;

impl CPU {
    pub(super) fn execute_branch<B: Bus>(&mut self, bus: &mut B, instruction: Branch) {
        let Branch { link, offset } = instruction;
        let pc = self.read_reg(Reg::PC);
        if link {
            self.write_reg(Reg::LR, pc.wrapping_sub(4));
        }
        self.write_reg(Reg::PC, pc.wrapping_add_signed(offset));
        self.flush_pipeline(bus);
    }

    pub(super) fn execute_branch_exchange<B: Bus>(&mut self, bus: &mut B, instruction: BranchExchange) {
        let BranchExchange { rm } = instruction;
        let target = self.read_reg(rm);
        let mut psr = self.status_register();
        psr.thumb = target & 1 != 0;
        self.set_status_register(psr);
        self.write_reg(Reg::PC, target & !1);
        self.flush_pipeline(bus);
    }
}

#[cfg(test)]
mod tests;
