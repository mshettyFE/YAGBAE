//! What a bus access costs, in cycles, and `WAITCNT`, the register that configures part of it.
//!
//! Each access to a device takes 1 cycle plus that device's wait states. A word access to a
//! halfword-wide device is two accesses: the first with the access type the CPU asked for, the
//! second always sequential.
//!
//! | Device                                   | Wait states                                 |
//! |------------------------------------------|---------------------------------------------|
//! | BIOS, IWRAM, IO, palette RAM, VRAM, OAM  | 0                                           |
//! | EWRAM                                    | 2                                           |
//! | GamePak ROM (three windows)              | `WAITCNT`, non-sequential / sequential      |
//! | GamePak save memory                      | `WAITCNT`                                   |
//!
//! A sequential ROM access that starts a new 128 KB block is charged as non-sequential: the
//! cartridge's address counter doesn't carry across that boundary.
//!
//! `WAITCNT` (IO offset `0x204`):
//!
//! | Bits  | Semantic                       | Values (wait states)  |
//! |-------|--------------------------------|-----------------------|
//! | 0–1   | save memory                    | 4, 3, 2, 8            |
//! | 2–3   | ROM window 0, non-sequential   | 4, 3, 2, 8            |
//! | 4     | ROM window 0, sequential       | 2, 1                  |
//! | 5–6   | ROM window 1, non-sequential   | 4, 3, 2, 8            |
//! | 7     | ROM window 1, sequential       | 4, 1                  |
//! | 8–9   | ROM window 2, non-sequential   | 4, 3, 2, 8            |
//! | 10    | ROM window 2, sequential       | 8, 1                  |
//! | 11–12 | PHI terminal output            | (not timing)          |
//! | 13    | unused                         |                       |
//! | 14    | GamePak prefetch buffer enable | (not modelled yet)    |
//! | 15    | GamePak type (read-only)       | 0 for a GBA cartridge |
//!
//! Not modelled yet: the GamePak prefetch buffer, and the extra cycle palette RAM/VRAM/OAM
//! accesses cost while the PPU is using them.
//!
//! Values from GBATEK ("GBA Memory Map", "WAITCNT"). See `design/waitcnt.md`.

use super::io::ByteMask;
use super::memory_map::{Mapping, RomWindow, Target};
use crate::bus::{Access, Size};
use crate::field::Field;
use crate::state::{RomWaits, WaitState};

/// IO offset of `WAITCNT`.
pub const WAITCNT: u32 = 0x204;

/// Bit 15: the GamePak type (read-only).
const GAMEPAK_TYPE: Field<u16> = Field::bit(15);

/// Bits a write can change: all but the GamePak type. Bit 13 is unused and stored as written;
/// whether hardware keeps it is unverified.
const WRITABLE: u16 = !GAMEPAK_TYPE.mask();

/// Bit 14: the GamePak prefetch buffer enable (stored, not modelled yet).
const PREFETCH_ENABLE: Field<u16> = Field::bit(14);

/// Wait states for the 2-bit non-sequential fields.
const NON_SEQUENTIAL: [u32; 4] = [4, 3, 2, 8];

/// Bits 0–1: the save memory's wait states (a non-sequential field).
const SRAM: Field<u16> = Field::new(0, 2);

/// The access-cost configuration: the `WAITCNT` register as written. Kept raw (not decoded)
/// because games read it back to modify it, so bits that don't affect timing must survive;
/// the fields an access needs are read out of it as it's priced.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WaitStates {
    register: u16,
}

impl WaitStates {
    /// `WAITCNT`'s value.
    pub fn read(&self) -> u16 {
        self.register
    }

    /// Write `WAITCNT`'s bytes selected by `mask`.
    pub fn write(&mut self, value: u16, mask: ByteMask) {
        self.register = mask.merge_writable(self.register, value, WRITABLE);
    }

    /// `WAITCNT` and the wait states it sets, for snapshots.
    pub fn state(&self) -> WaitState {
        let rom = |window| RomWaits { non_sequential: self.rom(window, Access::NonSeq), sequential: self.rom(window, Access::Seq) };
        WaitState {
            waitcnt: self.register,
            rom: [rom(RomWindow::Ws0), rom(RomWindow::Ws1), rom(RomWindow::Ws2)],
            save: self.wait_states(Target::Save, Access::NonSeq),
            prefetch: PREFETCH_ENABLE.flag(self.register),
        }
    }

    /// Cycles for an access of `size` at `addr`, which lies in `mapping`. `access` is what the
    /// CPU asked for; the second half of a split word access is always sequential.
    pub fn cost(&self, mapping: &Mapping, addr: u32, size: Size, access: Access) -> u32 {
        // The first access is non-sequential if the CPU said so, or if it starts a new 128 KB
        // block of ROM.
        let first = match (mapping.target, access) {
            (Target::Rom { .. }, Access::Seq) if addr & 0x1_FFFF == 0 => Access::NonSeq,
            _ => access,
        };
        let one = |access| 1 + self.wait_states(mapping.target, access);
        match mapping.accesses(size) {
            1 => one(first),
            2 => one(first) + one(Access::Seq),
            n => unreachable!("{n} accesses"),
        }
    }

    /// Wait states for one access to `target`.
    fn wait_states(&self, target: Target, access: Access) -> u32 {
        match target {
            Target::Bios | Target::Iwram | Target::Io | Target::Palette | Target::Vram | Target::Oam => 0,
            Target::Ewram => 2,
            Target::Rom { window } => self.rom(window, access),
            Target::Save => NON_SEQUENTIAL[SRAM.get(self.register) as usize],
        }
    }

    /// Wait states for a ROM access through `window`.
    fn rom(&self, window: RomWindow, access: Access) -> u32 {
        // (non-sequential field, sequential bit, sequential wait states if it's 0)
        let (non_seq, seq, seq_slow) = match window {
            RomWindow::Ws0 => (Field::new(2, 2), Field::bit(4), 2),
            RomWindow::Ws1 => (Field::new(5, 2), Field::bit(7), 4),
            RomWindow::Ws2 => (Field::new(8, 2), Field::bit(10), 8),
        };
        match access {
            Access::NonSeq => NON_SEQUENTIAL[non_seq.get(self.register) as usize],
            Access::Seq => {
                if seq.flag(self.register) {
                    1
                } else {
                    seq_slow
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
