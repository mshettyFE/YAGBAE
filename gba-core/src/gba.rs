//! The whole console: the CPU, the hardware it drives, and the loop that runs them.
//!
//! Each iteration picks which bus master runs next, lets it do one unit of work, then runs due
//! events (a sync point). DMA would take priority over the CPU, which is stopped while a
//! transfer runs; until DMA exists, the CPU always runs.

use crate::cpu::{CPU, Reg};
use crate::hardware::Hardware;

pub struct Gba {
    cpu: CPU,
    hardware: Hardware,
}

impl Gba {
    /// A console with `rom` inserted, started without a BIOS: as if the BIOS had just jumped to
    /// the cartridge.
    pub fn new(rom: Vec<u8>) -> Gba {
        let mut hardware = Hardware::default();
        hardware.load_rom(rom);
        let mut cpu = CPU::default();
        cpu.skip_bios(&mut hardware);
        Gba { cpu, hardware }
    }

    /// One unit of work for whichever bus master runs next, then the events that came due.
    pub fn step(&mut self) {
        // TODO with DMA: if a channel is active, `self.hardware.dma_step()` instead.
        let irq = self.hardware.irq_line();
        self.cpu.step(&mut self.hardware, irq);
        self.hardware.run_due_events();
    }

    /// Run until the PPU finishes a frame (enters VBlank).
    pub fn run_frame(&mut self) {
        loop {
            self.step();
            if self.hardware.take_frame_done() {
                return;
            }
        }
    }

    /// A register in the CPU's current mode, for tests. TODO: a debugger gets a designed
    /// snapshot API, not this.
    pub(crate) fn register(&self, reg: Reg) -> u32 {
        self.cpu.register(reg)
    }

    /// Cycles since power-on.
    pub fn cycles(&self) -> u64 {
        self.hardware.now()
    }
}

#[cfg(test)]
mod rom_tests;
#[cfg(test)]
mod tests;
