//! Executing ARM block transfers: LDM and STM.
//!
//! Registers are transferred in ascending order, lowest register at the lowest address. With
//! n registers (P = pre_index, U = up):
//!
//! | mode | P U | first address | Rn after writeback |
//! |------|-----|---------------|--------------------|
//! | IA   | 0 1 | Rn            | Rn + 4n            |
//! | IB   | 1 1 | Rn + 4        | Rn + 4n            |
//! | DA   | 0 0 | Rn - 4n + 4   | Rn - 4n            |
//! | DB   | 1 0 | Rn - 4n       | Rn - 4n            |
//!
//! ARM7TDMI behavior that isn't obvious:
//! - Empty list: transfers R15 only, but Rn moves by 0x40, as if all 16 registers were listed.
//! - STM with Rn in the list and writeback: the first register stored is stored before the
//!   writeback, later ones after it. So Rn stores its old value only if it's the lowest
//!   register in the list.
//! - LDM with Rn in the list and writeback: the loaded value wins.
//! - STM of PC stores this instruction + 12 (ARM) / + 6 (THUMB). LDM into PC branches (no THUMB switch on ARMv4).
//! - `^` (S bit) with PC in an LDM: CPSR = SPSR, before the refill. Otherwise `^` transfers the
//!   User-mode registers instead of the current mode's.
//!
//! Timing: the first access is non-sequential, the rest sequential; LDM adds an internal
//! cycle. The next fetch is non-sequential.

use super::CPU;
use super::instruction::BlockTransfer;
use super::psr::Psr;
use super::registers::{Mode, Reg, RegisterAccess};
use crate::bits::one_positions;
use crate::bus::{Access, Bus};

impl CPU {
    pub(super) fn execute_block_transfer<B: Bus>(&mut self, bus: &mut B, instruction: BlockTransfer) {
        let BlockTransfer { load, pre_index, up, psr_or_user, writeback, rn, registers } = instruction;
        // Empty list: R15 only, but addressed as if 16 registers.
        let (list, count) = if registers == 0 { (1 << 15, 16) } else { (registers, registers.count_ones()) };
        let base = self.read_reg(rn);
        let size = 4 * count;
        let (start, final_base) = match (pre_index, up) {
            (false, true) => (base, base.wrapping_add(size)),
            (true, true) => (base.wrapping_add(4), base.wrapping_add(size)),
            (false, false) => (base.wrapping_sub(size).wrapping_add(4), base.wrapping_sub(size)),
            (true, false) => (base.wrapping_sub(size), base.wrapping_sub(size)),
        };

        let pc_in_list = list & (1 << 15) != 0;
        let restore_cpsr = psr_or_user && load && pc_in_list;
        let bank = if psr_or_user && !restore_cpsr { Mode::User } else { self.mode() };
        let in_list = one_positions(list as u32).map(Reg::from_index);

        let mut addr = start;
        let mut access = Access::NonSeq;
        if load {
            // Write back first, so a loaded Rn overwrites it.
            if writeback {
                self.write_back_base(rn, final_base);
            }
            for reg in in_list {
                let value = bus.read32(addr, access).value;
                self.registers.write(reg, bank, value);
                addr = addr.wrapping_add(4);
                access = Access::Seq;
            }
            bus.internal_cycles(1);
            self.next_fetch = Access::NonSeq;
            if pc_in_list {
                if restore_cpsr {
                    let mode = self.mode();
                    let spsr = self.registers.spsr(mode);
                    self.set_status_register(Psr::from_bits(spsr, mode));
                }
                self.flush_pipeline(bus);
            }
        } else {
            for (i, reg) in in_list.enumerate() {
                let mut value = self.registers.read(reg, bank);
                if reg == Reg::PC {
                    // One instruction further than PC reads: this instruction + 12 in ARM, + 6
                    // in THUMB.
                    value = value.wrapping_add(self.instruction_size());
                }
                bus.write32(addr, value, access);
                // Writeback happens after the first store, so later registers (including a
                // later Rn) see the new base.
                if i == 0 && writeback {
                    self.write_back_base(rn, final_base);
                }
                addr = addr.wrapping_add(4);
                access = Access::Seq;
            }
            self.next_fetch = Access::NonSeq;
        }
    }
}

#[cfg(test)]
mod tests;
