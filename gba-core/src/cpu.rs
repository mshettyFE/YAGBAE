mod decoder;
mod exception;
mod instruction;
mod psr;
mod registers;
#[cfg(test)]
mod test_asm;
mod unpredictable;

use crate::bus::{Bus, Access};
use exception::Exception;
use psr::Psr;
use registers::{Mode, Reg, RegisterAccess, RegisterFile};

#[derive(Default, Debug)]
pub struct CPU {
    registers: RegisterFile,
    pipeline: [u32; 2],
    next_fetch: Access // need to calculate this on the fly in step   
}

impl CPU {
    /// Execute exactly one instruction, or take a pending interrupt instead.
    ///
    /// Interrupts are only taken at instruction boundaries, as on hardware. Time advances
    /// inside the instruction through `bus` (each access and each internal cycle), so devices
    /// see accurate time even mid-instruction; scheduler events run between calls to `step`.
    ///
    /// `irq` is the state of the nIRQ line (true = asserted)
    pub fn step<B: Bus>(&mut self, bus: &mut B, irq: bool) {
        let _ = (bus, irq);
        todo!("take IRQ if pending and unmasked, else fetch/decode/execute one instruction")
    }

    /// Enter an exception: the ARM7TDMI's mechanical entry sequence.
    ///
    /// `instruction_addr` is the address `Exception::link_offset` is relative to: the
    /// undefined/SWI instruction, the aborted instruction, or (for IRQ/FIQ) the next
    /// instruction that would have run. Ignored for Reset.
    ///
    /// No registers are pushed: the handler saves what it uses itself. Flushing the pipeline before
    /// the exception/refilling the instruction pipeline after the PC write is up to the caller.
    fn enter_exception(&mut self, exception: Exception, instruction_addr: u32) {
        let old = self.status_register();
        let mode = exception.mode();

        // Save the CPSR into the target mode's SPSR.
        self.registers.set_spsr(mode, old.to_bits());

        // Return address into the target mode's LR. Uses the state (ARM/THUMB) the
        // exception was taken from, so this must also happen before the CPSR changes.
        if let Some(offset) = exception.link_offset(old.thumb) {
            self.registers.write(Reg::LR, mode, instruction_addr.wrapping_add(offset));
        }

        // Switch mode, mask IRQs (and FIQs for Reset/FIQ), and enter ARM state.
        let mut new = old;
        new.mode = mode;
        new.irq_disabled = true;
        new.fiq_disabled |= exception.masks_fiq_on_entry();
        new.thumb = false;
        self.set_status_register(new);

        // Jump to the vector.
        self.registers.write(Reg::PC, mode, exception.vector());
    }

    /// Discard the two prefetched instructions and refill the pipeline from the current PC.
    ///
    /// Call after every write to PC: branches, `BX`, data processing with Rd = PC, `LDM` with
    /// PC, exception entry and exception return. For an exception return, restore CPSR from
    /// SPSR first, so the refill fetches in the restored state (ARM or THUMB).
    ///
    /// The refill is two fetches, 1N + 2S cycles together with the first fetch of the next
    /// step: one non-sequential fetch at PC, one sequential at PC + 4 (ARM) or PC + 2 (THUMB).
    /// Afterwards PC reads as the fetch address: current instruction + 8 (ARM) or + 4 (THUMB).
    fn flush_pipeline<B: Bus>(&mut self, bus: &mut B) {
        let _ = bus;
        todo!("discard prefetched opcodes; refill with an N fetch then an S fetch in the current state")
    }

    /// The CPSR, decoded.
    fn status_register(&self) -> Psr {
        // Model::default OK, bc I expect the mode bits to always be well defined
        Psr::from_bits(self.registers.cpsr(), Mode::default())
    }

    /// Replace the CPSR. This is also how the mode changes.
    fn set_status_register(&mut self, psr: Psr) {
        self.registers.set_cpsr(psr.to_bits());
    }

    /// The current mode: which register bank to pass to `registers.read`/`write`.
    fn mode(&self) -> Mode {
        self.status_register().mode
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// IRQ taken from User mode in THUMB state: checks all four entry steps, and that the
    /// state the exception was taken from (THUMB) decides the link offset.
    #[test]
    fn irq_entry_from_user_thumb() {
        let mut cpu = CPU::default();
        let mut psr = cpu.status_register();
        psr.mode = Mode::USR;
        psr.thumb = true;
        psr.irq_disabled = false;
        psr.fiq_disabled = false;
        psr.z = true;
        cpu.set_status_register(psr);
        let cpsr_before = cpu.registers.cpsr();

        // Next instruction that would have run.
        cpu.enter_exception(Exception::Irq, 0x0800_0102);

        let after = cpu.status_register();
        assert_eq!(after.mode, Mode::IRQ);
        assert!(after.irq_disabled, "IRQs masked");
        assert!(!after.fiq_disabled, "FIQ mask unchanged");
        assert!(!after.thumb, "handler runs in ARM state");
        assert!(after.z, "flags preserved");

        assert_eq!(cpu.registers.spsr(Mode::IRQ), cpsr_before, "SPSR_irq = old CPSR");
        assert_eq!(cpu.registers.read(Reg::LR, Mode::IRQ), 0x0800_0106, "LR_irq = next + 4");
        assert_eq!(cpu.registers.read(Reg::LR, Mode::USR), 0, "User LR untouched");
        assert_eq!(cpu.registers.read(Reg::PC, Mode::IRQ), 0x18, "PC = IRQ vector");
    }
}
