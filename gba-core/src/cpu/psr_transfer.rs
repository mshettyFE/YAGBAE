//! Executing MRS and MSR: moving status registers to and from general registers.
//!
//! - MRS Rd, CPSR/SPSR: the raw PSR value.
//! - MSR CPSR/SPSR_<fields>, Rm/#imm: writes the selected bytes (f = 31–24, s = 23–16,
//!   x = 15–8, c = 7–0).
//!     - In User mode only the CPSR's flags byte can be written; other bytes are ignored.
//!     - The T bit must not be changed by MSR (unpredictable; kept, see `unpredictable`).
//!     - Writing the CPSR's control byte can change the mode; banks switch immediately.
//!     - SPSR writes may change any byte. USR/SYS have no SPSR (see `unpredictable`).
//!
//! Neither instruction touches memory; both take just the fetch (1S).

use super::instruction::{Mrs, Msr, MsrOperand, PsrKind};
use super::psr::Psr;
use super::registers::{Mode, RegisterAccess};
use super::shifter::rotated_immediate;
use super::unpredictable;
use super::CPU;
use crate::bus::Bus;

/// The CPSR's T bit.
const T_BIT: u32 = 1 << 5;

impl CPU {
    pub(super) fn execute_mrs<B: Bus>(&mut self, bus: &mut B, instruction: Mrs) {
        let Mrs { psr, rd } = instruction;
        let value = match psr {
            PsrKind::Cpsr => self.registers.cpsr(),
            PsrKind::Spsr => self.registers.spsr(self.mode()),
        };
        self.write_results(bus, &[(rd, value)]);
    }

    pub(super) fn execute_msr(&mut self, instruction: Msr) {
        let Msr { psr, field_mask, operand } = instruction;
        let value = match operand {
            MsrOperand::Register(rm) => self.read_reg(rm),
            // The carry-out of the rotation is unused: MSR doesn't take flags from the shifter.
            MsrOperand::Immediate(imm) => rotated_immediate(imm, false).value,
        };
        let mode = self.mode();
        let mut mask = byte_mask(field_mask);

        match psr {
            PsrKind::Cpsr => {
                if mode == Mode::User {
                    mask &= 0xFF00_0000; // User mode can only write the flags
                }
                let old = self.registers.cpsr();
                let mut new = merge(old, value, mask);
                if (new ^ old) & T_BIT != 0 {
                    unpredictable::msr_changes_thumb_bit();
                    new = (new & !T_BIT) | (old & T_BIT);
                }
                self.set_status_register(Psr::from_bits(new, mode));
            }
            PsrKind::Spsr => {
                let old = self.registers.spsr(mode);
                self.registers.set_spsr(mode, merge(old, value, mask));
            }
        }
    }
}

/// The 4-bit field mask (f, s, x, c from high to low) as a mask over the PSR's bytes.
fn byte_mask(field_mask: u8) -> u32 {
    (0..4).filter(|&byte| field_mask & (1 << byte) != 0).map(|byte| 0xFF << (8 * byte)).fold(0, |a, b| a | b)
}

/// `old` with the bits selected by `mask` replaced from `value`.
fn merge(old: u32, value: u32, mask: u32) -> u32 {
    (old & !mask) | (value & mask)
}

#[cfg(test)]
mod tests;
