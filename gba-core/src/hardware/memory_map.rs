//! The GBA's memory map: which address ranges are wired to which device.
//!
//! Each entry's range is filled by repeating the device every `period` bytes (mirroring):
//! address `addr` reaches the device at offset `(addr - start) % period`. Addresses not covered
//! by any entry are unmapped (open bus).
//!
//! Values from GBATEK ("GBA Memory Map").

/// Width of the data bus to a device. Decides access costs: a 32-bit access to a 16-bit
/// device takes two accesses, and an 8-bit device only ever sees 8 bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BusWidth {
    Bits8,
    Bits16,
    Bits32,
}

/// What an address range is wired to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// System ROM, 16 KB, read-only.
    Bios,
    /// On-board work RAM, 256 KB.
    Ewram,
    /// On-chip work RAM, 32 KB.
    Iwram,
    /// IO registers. Routed by offset to the device that owns each register.
    Io,
    /// Palette RAM, 1 KB. Byte writes are written to both bytes of the halfword.
    Palette,
    /// Video RAM, 96 KB. Byte writes duplicate as for palette RAM (in background VRAM).
    /// Repeats every 128 KB with the last 32 KB mirroring the 32 KB before it, so the VRAM
    /// handler folds offsets 0x18000..0x20000 down onto 0x10000..0x18000.
    Vram,
    /// Object attribute memory, 1 KB. Byte writes are ignored.
    Oam,
    /// GamePak ROM, up to 32 MB, read-only, seen through three windows with separately
    /// configurable wait states (`WAITCNT`). Not mirrored: reads past the end of a smaller ROM
    /// return a value derived from the address, which the ROM handler produces.
    Rom { wait_state: u8 },
    /// GamePak save memory (SRAM / Flash), on an 8-bit bus.
    Save,
}

/// One entry of the memory map: an address range wired to a device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mapping {
    /// For the debugger and error messages.
    pub name: &'static str,
    pub start: u32,
    /// Exclusive.
    pub end: u32,
    /// The device repeats every `period` bytes across the range (mirroring). Equal to
    /// `end - start` when the device isn't mirrored.
    pub period: u32,
    pub bus_width: BusWidth,
    pub target: Target,
}

const KB: u32 = 1024;
const MB: u32 = 1024 * KB;

/// The GBA memory map, in address order. Gaps are unmapped.
pub const GBA_MEMORY_MAP: &[Mapping] = &[
    Mapping { name: "BIOS", start: 0x0000_0000, end: 0x0000_4000, period: 16 * KB, bus_width: BusWidth::Bits32, target: Target::Bios },
    Mapping { name: "EWRAM", start: 0x0200_0000, end: 0x0300_0000, period: 256 * KB, bus_width: BusWidth::Bits16, target: Target::Ewram },
    Mapping { name: "IWRAM", start: 0x0300_0000, end: 0x0400_0000, period: 32 * KB, bus_width: BusWidth::Bits32, target: Target::Iwram },
    // Only 0x000..0x400 holds registers (plus one mirrored at 0x800, handled by the IO
    // dispatcher); the rest of the block is unused.
    Mapping { name: "IO", start: 0x0400_0000, end: 0x0400_0400, period: KB, bus_width: BusWidth::Bits32, target: Target::Io },
    Mapping { name: "Palette", start: 0x0500_0000, end: 0x0600_0000, period: KB, bus_width: BusWidth::Bits16, target: Target::Palette },
    Mapping { name: "VRAM", start: 0x0600_0000, end: 0x0700_0000, period: 128 * KB, bus_width: BusWidth::Bits16, target: Target::Vram },
    Mapping { name: "OAM", start: 0x0700_0000, end: 0x0800_0000, period: KB, bus_width: BusWidth::Bits32, target: Target::Oam },
    Mapping { name: "ROM (wait state 0)", start: 0x0800_0000, end: 0x0A00_0000, period: 32 * MB, bus_width: BusWidth::Bits16, target: Target::Rom { wait_state: 0 } },
    Mapping { name: "ROM (wait state 1)", start: 0x0A00_0000, end: 0x0C00_0000, period: 32 * MB, bus_width: BusWidth::Bits16, target: Target::Rom { wait_state: 1 } },
    Mapping { name: "ROM (wait state 2)", start: 0x0C00_0000, end: 0x0E00_0000, period: 32 * MB, bus_width: BusWidth::Bits16, target: Target::Rom { wait_state: 2 } },
    Mapping { name: "Save", start: 0x0E00_0000, end: 0x1000_0000, period: 64 * KB, bus_width: BusWidth::Bits8, target: Target::Save },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_are_in_order_and_dont_overlap() {
        for pair in GBA_MEMORY_MAP.windows(2) {
            assert!(pair[0].end <= pair[1].start, "{} overlaps or comes after {}", pair[0].name, pair[1].name);
        }
    }

    #[test]
    fn entries_are_well_formed() {
        for m in GBA_MEMORY_MAP {
            assert!(m.start < m.end, "{}: empty range", m.name);
            assert!(m.period.is_power_of_two(), "{}: period must be a power of two", m.name);
            assert_eq!((m.end - m.start) % m.period, 0, "{}: range must hold a whole number of periods", m.name);
            assert_eq!(m.start % m.period, 0, "{}: start must be aligned to the period", m.name);
        }
    }

    /// Each region lives in its own 16 MB block (top address byte), except ROM, whose three
    /// windows take two blocks each. That's what lets decode start from `addr >> 24`.
    #[test]
    fn regions_stay_within_their_top_byte_blocks() {
        for m in GBA_MEMORY_MAP {
            let blocks = if matches!(m.target, Target::Rom { .. } | Target::Save) { 2 } else { 1 };
            let first_block = m.start >> 24;
            let last_block = (m.end - 1) >> 24;
            assert!(last_block - first_block < blocks, "{} spans blocks {first_block:#x}..={last_block:#x}", m.name);
        }
    }
}
