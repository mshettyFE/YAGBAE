//! What the bus last carried: the values some reads return in place of real data. See
//! `design/bus.md`, "Open bus" and "BIOS read protection".
//!
//! - **Open bus**: a read of unmapped memory returns the last opcode the CPU fetched, as the
//!   bus carried it (GBATEK "Unpredictable Things", reading unused memory).
//! - **BIOS read protection**: a data read of the BIOS while the CPU isn't running it returns
//!   the last word fetched from the BIOS (GBATEK "BIOS Memory").
//!
//! Both are fed by CPU fetches, and later by DMA. `Hardware` decides when an
//! access is a fetch or a protected read; the rules for what's latched are here.

use super::memory_map::{Mapping, Target};
use crate::bits::{lane, repeat_half};
use crate::bus::{Size, Width};

/// The BIOS latch as the real BIOS leaves it when it jumps to the cartridge.
/// If skipping the BIOS, this is the value on boot.
pub(super) const BIOS_LATCH_AFTER_BOOT: u32 = 0xE129_F000;

/// Zero at power-on.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct BusLatches {
    /// The last opcode the CPU fetched, as the bus latched it.
    open_bus: u32,
    /// Whether the CPU's latest fetch is from the BIOS.
    in_bios: bool,
    /// The last word fetched from the BIOS.
    bios: u32,
}

impl BusLatches {
    /// Start as the BIOS leaves things when it jumps to the cartridge (with `CPU::skip_bios`).
    pub fn skip_bios(&mut self) {
        self.bios = BIOS_LATCH_AFTER_BOOT;
    }

    /// The latches after the CPU fetched `opcode` at `addr`, in `m`. `word` gives the aligned
    /// word around `addr`, for the buses that carry it whole; it's only called for those. A
    /// closure, not a value, so other fetches skip the load: passing the word eagerly made the
    /// test ROMs run ~23% slower.
    ///
    /// Open bus: an ARM fetch latches the word. A THUMB fetch latches a halfword, and the
    /// latch's other half depends on the bus.
    ///
    /// The CPU fetches at the start of each instruction, before its data accesses, so a data
    /// read of open bus sees `[$+8]` (ARM) or `[$+4]` (THUMB) as GBATEK says.
    ///
    /// BIOS: the CPU is in the BIOS when its last fetch was, and a BIOS fetch latches the
    /// aligned word it's in.
    #[must_use]
    pub fn after_fetch<T: Width>(self, m: &Mapping, addr: u32, opcode: T, word: impl Fn() -> u32) -> BusLatches {
        let in_bios = m.target == Target::Bios;
        let opcode = opcode.to_u32();
        let open_bus = match T::SIZE {
            Size::Word => opcode,
            Size::Half | Size::Byte => match m.target {
                Target::Iwram if addr & 2 == 0 => (self.open_bus & 0xFFFF_0000) | opcode,
                Target::Iwram => (self.open_bus & 0x0000_FFFF) | opcode << 16,
                _ if m.bus_width == Size::Word => word(),
                _ => repeat_half(opcode as u16),
            },
        };
        BusLatches { open_bus, in_bios, bios: if in_bios { word() } else { self.bios } }
    }

    /// Whether the CPU is running BIOS code (its latest fetch was from the BIOS): what the
    /// BIOS read protection checks, and what lets a write change `DISPCNT`'s CGB bit.
    pub fn in_bios(&self) -> bool {
        self.in_bios
    }

    /// What a read of unmapped memory at `addr` returns.
    pub fn open_bus<T: Width>(&self, addr: u32) -> T {
        lane(self.open_bus, addr)
    }

    /// What a data read of the BIOS at `addr` returns, given the `value` stored there
    pub fn bios_read<T: Width>(&self, addr: u32, value: T) -> T {
        if self.in_bios { value } else { lane(self.bios, addr) }
    }
}
