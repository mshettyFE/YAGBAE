//! Interrupt storage: which interrupts have been requested (`IF`), which are enabled (`IE`),
//! the master switch (`IME`), and the CPU's IRQ line derived from them.
//!
//! Devices call `request`; they never touch the CPU. `IF` is a latch: a request stays set until
//! software acknowledges it.  See `design/interrupts.md`.
//!
//! Values from GBATEK ("Interrupt Control").

use super::io::ByteMask;
use crate::state::InterruptState;

/// IO offsets of the interrupt registers.
pub const IE: u32 = 0x200;
pub const IF: u32 = 0x202;
pub const IME: u32 = 0x208;

/// An interrupt source. The discriminant is its bit in `IE` / `IF`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interrupt {
    VBlank = 0,
    HBlank = 1,
    VCount = 2,
    Timer0 = 3,
    Timer1 = 4,
    Timer2 = 5,
    Timer3 = 6,
    Serial = 7,
    Dma0 = 8,
    Dma1 = 9,
    Dma2 = 10,
    Dma3 = 11,
    Keypad = 12,
    GamePak = 13,
}

impl Interrupt {
    /// Every source, in bit order.
    pub const ALL: [Interrupt; 14] = [
        Interrupt::VBlank,
        Interrupt::HBlank,
        Interrupt::VCount,
        Interrupt::Timer0,
        Interrupt::Timer1,
        Interrupt::Timer2,
        Interrupt::Timer3,
        Interrupt::Serial,
        Interrupt::Dma0,
        Interrupt::Dma1,
        Interrupt::Dma2,
        Interrupt::Dma3,
        Interrupt::Keypad,
        Interrupt::GamePak,
    ];

    /// This source's bit in `IE` / `IF`.
    pub const fn bit(self) -> u16 {
        1 << self as u16
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Interrupts {
    /// `IE`. Bits 14-15 are stored as written; whether hardware keeps them is unverified.
    enable: u16,
    /// `IF`. Only `request` sets bits, so it only ever holds valid ones.
    flags: u16,
    /// `IME` bit 0.
    master: bool,
}

impl Interrupts {
    /// The registers as they are now, for snapshots.
    pub fn state(&self) -> InterruptState {
        InterruptState {
            enable: self.enable,
            requested: self.flags,
            master_enable: self.master,
            pending: Interrupt::ALL.into_iter().filter(|irq| self.enable & self.flags & irq.bit() != 0).collect(),
        }
    }

    /// Latch a request. Requesting one that's already pending changes nothing: the handler
    /// runs once.
    pub fn request(&mut self, irq: Interrupt) {
        self.flags |= irq.bit();
    }

    /// Whether an enabled interrupt has been requested, ignoring `IME`. What wakes the CPU from
    /// halt.
    pub fn pending(&self) -> bool {
        self.enable & self.flags != 0
    }

    /// The CPU's IRQ input. The CPU applies its own CPSR I bit on top.
    pub fn irq_line(&self) -> bool {
        self.master && self.pending()
    }

    /// Read the register at IO `offset` (`IE`, `IF` or `IME`).
    pub fn read(&self, offset: u32) -> u16 {
        match offset {
            IE => self.enable,
            IF => self.flags,
            IME => self.master as u16,
            _ => unreachable!("no interrupt register at IO offset {offset:#x}"),
        }
    }

    /// Write the register at IO `offset`. `mask` selects the bytes being written, so a byte
    /// write leaves the other byte alone.
    pub fn write(&mut self, offset: u32, value: u16, mask: ByteMask) {
        let mask = mask.bits();
        let written = value & mask;
        match offset {
            IE => self.enable = (self.enable & !mask) | written,
            // Acknowledge: clear the bits written as 1.
            IF => self.flags &= !written,
            IME => {
                if mask & 1 != 0 {
                    self.master = written & 1 != 0;
                }
            }
            _ => unreachable!("no interrupt register at IO offset {offset:#x}"),
        }
    }
}

#[cfg(test)]
mod tests;
