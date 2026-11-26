mod psr;
mod registers;
mod unpredictable;

use psr::Psr;
use registers::{Mode, RegisterAccess, RegisterFile};

#[derive(Default, Debug)]
struct CPU {
    registers: RegisterFile
}

impl CPU {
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
