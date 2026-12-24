//! What the bus last carried: the held level of each data line, which some reads return in
//! place of real data. See `design/bus.md`, "Open bus" and "BIOS read protection".
//!
//! - **Open bus**: a read of unmapped memory returns the held lines, as they were last driven
//!   (GBATEK "Unpredictable Things", reading unused memory).
//! - **BIOS read protection**: a data read of the BIOS while the CPU isn't running it returns
//!   the last word fetched from the BIOS (GBATEK "BIOS Memory").
//!
//! Both are fed by the reads (fetches and data, CPU and DMA) `Hardware` routes here; the rules
//! for what an access drives are in `driven`.

use super::memory_map::{Mapping, Target};
use crate::bits::{lane, merge_bits, repeat_half};
use crate::bus::{Size, Width};

/// The BIOS latch as the real BIOS leaves it when it jumps to the cartridge.
/// If skipping the BIOS, this is the value on boot.
pub(super) const BIOS_LATCH_AFTER_BOOT: u32 = 0xE129_F000;

/// Zero at power-on.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct BusLatches {
    /// The held level of each of the 32 data lines.
    lines: u32,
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

    /// The value an access of `value` (at `addr` in `m`) drives onto the lines, and the mask of
    /// lines it drives. `word` gives the aligned word around `addr`, for the buses that carry
    /// it whole; it's only called for those. A closure, not a value, so other accesses skip the
    /// load: passing the word eagerly made the test ROMs run ~23% slower.
    ///
    /// A word access drives all 32 lines. A halfword access, by the device:
    /// - IWRAM (32-bit, byte-addressable): only the addressed half; the other holds.
    /// - BIOS and OAM (32-bit, word-granular): the whole aligned word.
    /// - 16-bit devices: the halfword on both halves (the bridge fans it out).
    fn driven<T: Width>(m: &Mapping, addr: u32, value: T, word: impl Fn() -> u32) -> (u32, u32) {
        let value = value.to_u32();
        match T::SIZE {
            Size::Word => (value, u32::MAX),
            Size::Half | Size::Byte => match m.target {
                Target::Iwram if addr & 2 == 0 => (value, 0x0000_FFFF),
                Target::Iwram => (value << 16, 0xFFFF_0000),
                _ if m.bus_width == Size::Word => (word(), u32::MAX),
                _ => (repeat_half(value as u16), u32::MAX),
            },
        }
    }

    /// The latches after an access returned `value` of size `T` from `m` at `addr`: it drives
    /// the lines `driven` says. Used for every data read (the CPU's and DMA's); a fetch uses
    /// `after_fetch`, which also feeds the BIOS latch.
    #[must_use]
    pub(super) fn after_read<T: Width>(self, m: &Mapping, addr: u32, value: T, word: impl Fn() -> u32) -> BusLatches {
        let (driven, lines) = Self::driven(m, addr, value, word);
        BusLatches { lines: merge_bits(self.lines, driven, lines), ..self }
    }

    /// The latches after the CPU fetched `opcode` at `addr`, in `m`. A fetch is a read (the
    /// `after_read` drive), and a BIOS fetch also feeds the BIOS latch with its aligned word.
    ///
    /// The CPU fetches at the start of each instruction, before its data accesses, so a data
    /// read of open bus sees `[$+8]` (ARM) or `[$+4]` (THUMB) as GBATEK says.
    ///
    /// BIOS: the CPU is in the BIOS when its last fetch was, and a BIOS fetch latches the
    /// aligned word it's in.
    #[must_use]
    pub fn after_fetch<T: Width>(mut self, m: &Mapping, addr: u32, opcode: T, word: impl Fn() -> u32) -> BusLatches {
        let in_bios = m.target == Target::Bios;
        let (driven, lines) = Self::driven(m, addr, opcode, &word);
        self.lines = merge_bits(self.lines, driven, lines);
        self.in_bios = in_bios;
        if in_bios {
            self.bios = word();
        }
        self
    }

    /// Whether the CPU is running BIOS code (its latest fetch was from the BIOS): what the
    /// BIOS read protection checks, and what lets a write change `DISPCNT`'s CGB bit.
    pub fn in_bios(&self) -> bool {
        self.in_bios
    }

    /// What a read of unmapped memory at `addr` returns.
    pub fn open_bus<T: Width>(&self, addr: u32) -> T {
        lane(self.lines, addr)
    }

    /// What a data read of the BIOS at `addr` returns, given the `value` stored there
    pub fn bios_read<T: Width>(&self, addr: u32, value: T) -> T {
        if self.in_bios { value } else { lane(self.bios, addr) }
    }
}
