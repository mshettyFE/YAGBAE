//! Interrupt storage: which interrupts have been requested (`IF`), which are enabled (`IE`),
//! the master switch (`IME`), and the CPU's IRQ line derived from them.
//!
//! Devices call `request`; they never touch the CPU. `IF` is a latch: a request stays set until
//! software acknowledges it.  See `design/interrupts.md`.
//!
//! Values from GBATEK ("Interrupt Control").

use super::io::ByteMask;
use crate::bits::one_positions;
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

/// A set of interrupt sources, in `IE` / `IF`'s layout: bit n set = source n in the set. What
/// those registers are: the enabled sources, the requested ones, and their intersection, the
/// pending ones.
///
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InterruptSet(u16);

impl InterruptSet {
    /// From a raw register value.
    pub const fn from_bits(bits: u16) -> InterruptSet {
        InterruptSet(bits)
    }

    /// The raw register value.
    pub const fn bits(self) -> u16 {
        self.0
    }

    pub fn insert(&mut self, irq: Interrupt) {
        self.0 |= irq.bit();
    }

    /// Remove every source in `other` and update your own set. 
    /// What acknowledging (writing 1s to `IF`) does.
    pub fn remove_all(&mut self, other: InterruptSet) {
        self.0 &= !other.0;
    }

    pub const fn contains(self, irq: Interrupt) -> bool {
        self.0 & irq.bit() != 0
    }

    pub const fn intersection(self, other: InterruptSet) -> InterruptSet {
        InterruptSet(self.0 & other.0)
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The sources in the set, in bit order. Bits with no source (14–15) are skipped.
    pub fn iter(self) -> impl Iterator<Item = Interrupt> {
        one_positions(self.0 as u32).filter_map(|n| Interrupt::ALL.get(n as usize).copied())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Interrupts {
    /// `IE`. Bits 14-15 are stored as written; whether hardware keeps them is unverified.
    enable: InterruptSet,
    /// `IF`. Only `request` sets bits, so it only ever holds valid ones.
    flags: InterruptSet,
    /// `IME` bit 0.
    master: bool,
}

impl Interrupts {
    /// The registers as they are now, for snapshots.
    pub fn state(&self) -> InterruptState {
        InterruptState {
            enable: self.enable.bits(),
            requested: self.flags.bits(),
            master_enable: self.master,
            pending: self.enable.intersection(self.flags).iter().collect(),
        }
    }

    /// Latch a request. Requesting one that's already pending changes nothing: the handler
    /// runs once.
    pub fn request(&mut self, irq: Interrupt) {
        self.flags.insert(irq);
    }

    /// Whether an enabled interrupt has been requested, ignoring `IME`. What wakes the CPU from
    /// halt.
    pub fn pending(&self) -> bool {
        !self.enable.intersection(self.flags).is_empty()
    }

    /// The CPU's IRQ input. The CPU applies its own CPSR I bit on top.
    pub fn irq_line(&self) -> bool {
        self.master && self.pending()
    }

    /// Read the register at IO `offset` (`IE`, `IF` or `IME`).
    pub fn read(&self, offset: u32) -> u16 {
        match offset {
            IE => self.enable.bits(),
            IF => self.flags.bits(),
            IME => self.master as u16,
            _ => unreachable!("no interrupt register at IO offset {offset:#x}"),
        }
    }

    /// Write the register at IO `offset`. `mask` selects the bytes being written, so a byte
    /// write leaves the other byte alone.
    pub fn write(&mut self, offset: u32, value: u16, mask: ByteMask) {
        let written = value & mask.bits();
        match offset {
            IE => self.enable = InterruptSet::from_bits(mask.merge(self.enable.bits(), value)),
            // Acknowledge: clear the sources written as 1.
            IF => self.flags.remove_all(InterruptSet::from_bits(written)),
            IME => {
                if mask.bits() & 1 != 0 {
                    self.master = written & 1 != 0;
                }
            }
            _ => unreachable!("no interrupt register at IO offset {offset:#x}"),
        }
    }
}

#[cfg(test)]
mod tests;
