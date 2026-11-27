//! What a bus access costs, in cycles.
//!
//! Each access to a device takes 1 cycle plus that device's wait states. A word access to a
//! halfword-wide device is two accesses: the first with the access type the CPU asked for, the
//! second always sequential.
//!
//! | Device                                   | Wait states                                 |
//! |------------------------------------------|---------------------------------------------|
//! | BIOS, IWRAM, IO, palette RAM, VRAM, OAM  | 0                                           |
//! | EWRAM                                    | 2                                           |
//! | GamePak ROM (three windows)              | configurable, non-sequential / sequential   |
//! | GamePak save memory                      | configurable                                |
//!
//! A sequential ROM access that starts a new 128 KB block is charged as non-sequential: the
//! cartridge's address counter doesn't carry across that boundary.
//!
//! Not modelled yet: the GamePak prefetch buffer, and the extra cycle palette RAM/VRAM/OAM
//! accesses cost while the PPU is using them.
//!
//! Values from GBATEK ("GBA Memory Map", "WAITCNT").

use super::memory_map::{Mapping, Target};
use crate::bus::{Access, Size};

/// Wait states for the configurable regions, indexed by `RomWindow`.
///
/// Reset values until `WAITCNT` (`0x0400_0204`) exists; then its write handler decodes the
/// register into this, once per write. The register's layout, for when that happens:
///
/// | Bits  | Field                          | Values (wait states) |
/// |-------|--------------------------------|----------------------|
/// | 0–1   | save memory                    | 4, 3, 2, 8           |
/// | 2–3   | ROM window 0, non-sequential   | 4, 3, 2, 8           |
/// | 4     | ROM window 0, sequential       | 2, 1                 |
/// | 5–6   | ROM window 1, non-sequential   | 4, 3, 2, 8           |
/// | 7     | ROM window 1, sequential       | 4, 1                 |
/// | 8–9   | ROM window 2, non-sequential   | 4, 3, 2, 8           |
/// | 10    | ROM window 2, sequential       | 8, 1                 |
/// | 11–12 | PHI terminal output            | (not timing)         |
/// | 14    | GamePak prefetch buffer enable | (not modelled yet)   |
/// | 15    | GamePak type (read-only)       |                      |
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaitStates {
    pub rom_non_seq: [u32; 3],
    pub rom_seq: [u32; 3],
    pub save: u32,
}

/// `WAITCNT` = 0.
impl Default for WaitStates {
    fn default() -> WaitStates {
        WaitStates { rom_non_seq: [4, 4, 4], rom_seq: [2, 4, 8], save: 4 }
    }
}

/// Cycles for an access of `size` at `addr`, which lies in `mapping`. `access` is what the CPU
/// asked for; the second half of a split word access is always sequential.
pub fn waitstates(mapping: &Mapping, addr: u32, size: Size, access: Access, waits: &WaitStates) -> u32 {
    // The first access is non-sequential if the CPU said so, or if it starts a new 128 KB
    // block of ROM.
    let first = match (mapping.target, access) {
        (Target::Rom { .. }, Access::Seq) if addr & 0x1_FFFF == 0 => Access::NonSeq,
        _ => access,
    };
    let one = |access| 1 + wait_states(mapping.target, access, waits);
    match mapping.accesses(size) {
        1 => one(first),
        2 => one(first) + one(Access::Seq),
        n => unreachable!("{n} accesses"),
    }
}

/// Wait states for one access to `target`.
fn wait_states(target: Target, access: Access, waits: &WaitStates) -> u32 {
    match target {
        Target::Bios | Target::Iwram | Target::Io | Target::Palette | Target::Vram | Target::Oam => 0,
        Target::Ewram => 2,
        Target::Rom { window } => match access {
            Access::NonSeq => waits.rom_non_seq[window as usize],
            Access::Seq => waits.rom_seq[window as usize],
        },
        Target::Save => waits.save,
    }
}

#[cfg(test)]
mod tests;
