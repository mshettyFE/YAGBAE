mod exception;
mod psr;
mod registers;
mod unpredictable;

use crate::bus::Bus;
use psr::Psr;
use registers::{Mode, RegisterAccess, RegisterFile};

#[derive(Default, Debug)]
pub struct CPU {
    registers: RegisterFile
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
