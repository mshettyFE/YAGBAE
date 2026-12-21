//! IO register dispatch: routes accesses to the IO block to the device owning each register.
//!
//! Registers are 16-bit, so everything goes through `io_read16` / `io_write16`. A word access is
//! two halfword accesses (low, then high). A byte write is a halfword write with a byte mask
//! rather than a read-modify-write, because some registers react to the write itself (`IF`
//! acknowledges the bits written as 1), so writing back the untouched byte would be wrong.
//! Offsets no device owns are unused. See `design/io_dispatch.md`.
//!
//! A read answers per 32-bit word: if no half of the word is readable the block doesn't respond
//! and the read is open bus; within a word that responds, an unreadable half reads 0
//! (`design/bus.md`, "IO is a decoder, not a float").
//!
//! Reading is pure (`&self`): every device's `read` is, so the same path serves the bus and a
//! debugger's `peek`. Running due events first (the IO sync point) is the bus path's job, in
//! `Hardware::read` / `write`.

use super::apu::{self, APU_FIRST, APU_LAST};
use super::dma::{self, DMA_FIRST, DMA_LAST};
use super::interrupts::{IE, IF, IME};
use super::keypad::{KEYCNT, KEYINPUT};
use super::ppu::{self, LCD_FIRST, LCD_LAST};
use super::serial::{JOY_FIRST, JOY_LAST, JOYCNT, RCNT, SIO_FIRST, SIO_LAST};
use super::system_control::SYSTEM_CONTROL;
use super::timers::{TIMERS_FIRST, TIMERS_LAST};
use super::waitstates::WAITCNT;
use super::{Hardware, Size, Width};
use crate::bits::{align, lane, merge_bits};

/// Which bytes of a 16-bit register a write touches. Every register's `write` takes one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ByteMask {
    Low,
    High,
    Both,
}

impl ByteMask {
    /// The mask as bits: 1s over the bytes being written.
    pub(crate) const fn bits(self) -> u16 {
        match self {
            ByteMask::Low => 0x00FF,
            ByteMask::High => 0xFF00,
            ByteMask::Both => 0xFFFF,
        }
    }

    /// A register's new value after this write: `value` over `old` in the bytes the mask
    /// selects, `old` in the rest.
    pub(crate) fn merge(self, old: u16, value: u16) -> u16 {
        self.merge_writable(old, value, 0xFFFF)
    }

    /// As `merge`, for a register where only the `writable` bits can change: the rest keep
    /// `old`, whatever the mask.
    pub(crate) fn merge_writable(self, old: u16, value: u16, writable: u16) -> u16 {
        merge_bits(old, value, self.bits() & writable)
    }
}

/// Which device owns an IO register.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Owner {
    Ppu,
    Dma,
    Timers,
    Apu,
    SystemControl,
    Keypad,
    Serial,
    Interrupts,
    WaitStates,
}

/// The device owning the halfword register at `offset`, or `None` if no device implements it
/// (it's then unused).
fn owner(offset: u32) -> Option<Owner> {
    match offset {
        LCD_FIRST..=LCD_LAST => Some(Owner::Ppu),
        DMA_FIRST..=DMA_LAST => Some(Owner::Dma),
        TIMERS_FIRST..=TIMERS_LAST => Some(Owner::Timers),
        APU_FIRST..=APU_LAST => Some(Owner::Apu),
        SYSTEM_CONTROL => Some(Owner::SystemControl),
        KEYINPUT | KEYCNT => Some(Owner::Keypad),
        SIO_FIRST..=SIO_LAST | RCNT | JOYCNT | JOY_FIRST..=JOY_LAST => Some(Owner::Serial),
        IE | IF | IME => Some(Owner::Interrupts),
        WAITCNT => Some(Owner::WaitStates),
        _ => None,
    }
}

/// Whether a device implements the halfword register at `offset`.
pub(super) fn implemented(offset: u32) -> bool {
    owner(align(offset, Size::Half)).is_some()
}

/// Whether the halfword register at `offset` drives a read. A device answers with the registers
/// it has; write-only and unused halfwords don't drive, and neither does an offset no device
/// owns. `io_read` turns a word none of whose halves drive into open bus.
fn readable(offset: u32) -> bool {
    match owner(offset) {
        Some(Owner::Ppu) => ppu::readable(offset),
        Some(Owner::Dma) => dma::readable(offset),
        Some(Owner::Apu) => apu::readable(offset),
        Some(Owner::Timers | Owner::SystemControl | Owner::Keypad | Owner::Serial | Owner::Interrupts | Owner::WaitStates) => true,
        None => false,
    }
}

impl Hardware {
    /// Read the IO block at `offset`, which is aligned to `T`'s size. No side effects.
    ///
    /// A 32-bit word with no readable half doesn't answer: the read is open bus, as if unmapped
    /// (`design/bus.md`). Within a word that does answer, an unreadable half reads 0.
    pub(super) fn io_read<T: Width>(&self, offset: u32) -> T {
        let word = align(offset, Size::Word);
        if !readable(word) && !readable(word + 2) {
            return self.state.latches.open_bus(offset);
        }
        T::from_u32(match T::SIZE {
            Size::Byte => lane::<u8, _>(self.io_read16(align(offset, Size::Half)), offset) as u32,
            Size::Half => self.io_read16(offset) as u32,
            Size::Word => self.io_read16(offset) as u32 | (self.io_read16(offset + 2) as u32) << 16,
        })
    }

    /// Write the IO block at `offset`, which is aligned to `T`'s size.
    pub(super) fn io_write<T: Width>(&mut self, offset: u32, data: T) {
        let data = data.to_u32();
        match T::SIZE {
            Size::Byte => {
                // The byte goes in its lane; the mask says which lane is being written.
                let (value, mask) = if offset & 1 == 0 { (data, ByteMask::Low) } else { (data << 8, ByteMask::High) };
                self.io_write16(align(offset, Size::Half), value as u16, mask);
            }
            Size::Half => self.io_write16(offset, data as u16, ByteMask::Both),
            Size::Word => {
                self.io_write16(offset, data as u16, ByteMask::Both);
                self.io_write16(offset + 2, (data >> 16) as u16, ByteMask::Both);
            }
        }
    }

    fn io_read16(&self, offset: u32) -> u16 {
        match owner(offset) {
            Some(Owner::Ppu) => self.state.ppu.read(offset),
            Some(Owner::Dma) => self.state.dma.read(offset),
            Some(Owner::Timers) => self.state.timers.read(offset, self.state.scheduler.now),
            Some(Owner::Apu) => self.state.apu.read(offset),
            Some(Owner::SystemControl) => self.state.system_control.read(),
            Some(Owner::Keypad) => self.state.keypad.read(offset),
            Some(Owner::Serial) => self.state.serial.read(offset),
            Some(Owner::Interrupts) => self.state.interrupts.read(offset),
            Some(Owner::WaitStates) => self.state.wait_states.read(),
            // Unused: reads 0 inside a word that responds; `io_read` makes a wholly unreadable
            // word open bus.
            None => 0,
        }
    }

    fn io_write16(&mut self, offset: u32, value: u16, mask: ByteMask) {
        match owner(offset) {
            Some(Owner::Ppu) => self.state.ppu.write(offset, value, mask, self.state.latches.in_bios(), self.state.scheduler.now),
            Some(Owner::Dma) => self.state.dma.write(offset, value, mask),
            Some(Owner::Timers) => self.state.timers.write(offset, value, mask, &mut self.state.scheduler),
            Some(Owner::Apu) => self.state.apu.write(offset, value, mask, &mut self.state.scheduler),
            Some(Owner::SystemControl) => self.state.system_control.write(value, mask),
            Some(Owner::Keypad) => self.state.keypad.write(offset, value, mask, &mut self.state.interrupts),
            Some(Owner::Serial) => self.state.serial.write(offset, value, mask, &mut self.state.interrupts),
            Some(Owner::Interrupts) => self.state.interrupts.write(offset, value, mask),
            Some(Owner::WaitStates) => self.state.wait_states.write(value, mask),
            // Unused: the write goes nowhere.
            None => {}
        }
    }
}

#[cfg(test)]
mod tests;
