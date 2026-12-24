//! The GBA's memory map: which address ranges are wired to which device.
//!
//! Each entry's range is filled by repeating the device every `period` bytes (mirroring):
//! address `addr` reaches the device at offset `(addr - start) % period`. Addresses not covered
//! by any entry are unmapped (open bus).
//!
//! Values from GBATEK ("GBA Memory Map").

use super::{KB, MB};
use crate::bus::Size;

/// The three address windows GamePak ROM is seen through (`0x08`, `0x0A`, `0x0C`), each with
/// its own `WAITCNT` wait-state settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RomWindow {
    Ws0,
    Ws1,
    Ws2,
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
    Rom { window: RomWindow },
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
    /// Width of the data bus to the device. Decides access costs: a word access to a
    /// halfword-wide device takes two accesses; a byte-wide device only ever moves a byte.
    pub bus_width: Size,
    pub target: Target,
}

impl Mapping {
    /// Whether `addr` falls in this entry's range (`start` inclusive, `end` exclusive).
    pub const fn contains(&self, addr: u32) -> bool {
        self.start <= addr && addr < self.end
    }

    /// The device offset `addr` reaches, with mirroring applied. `addr` must be in range.
    pub const fn offset(&self, addr: u32) -> u32 {
        debug_assert!(self.contains(addr));
        // Every period is a power of two (`entries_are_well_formed`), so mirroring is a mask
        // rather than a division
        debug_assert!(self.period.is_power_of_two());
        (addr - self.start) & (self.period - 1)
    }

    /// How many bus accesses an access of `size` takes on this device's bus. A word access to
    /// a halfword-wide device is split into two halfword accesses. A byte-wide device takes one
    /// access whatever the size.
    pub const fn accesses(&self, size: Size) -> u32 {
        match (self.bus_width, size) {
            (Size::Half, Size::Word) => 2,
            _ => 1,
        }
    }
}

/// The GBA memory map, in address order. Gaps are unmapped.
pub const GBA_MEMORY_MAP: &[Mapping] = &[
    Mapping { name: "BIOS", start: 0x0000_0000, end: 0x0000_4000, period: 16 * KB, bus_width: Size::Word, target: Target::Bios },
    Mapping { name: "EWRAM", start: 0x0200_0000, end: 0x0300_0000, period: 256 * KB, bus_width: Size::Half, target: Target::Ewram },
    Mapping { name: "IWRAM", start: 0x0300_0000, end: 0x0400_0000, period: 32 * KB, bus_width: Size::Word, target: Target::Iwram },
    // Only 0x000..0x400 holds registers (plus one mirrored at 0x800, handled by the IO
    // dispatcher); the rest of the block is unused.
    Mapping { name: "IO", start: 0x0400_0000, end: 0x0400_0400, period: KB, bus_width: Size::Word, target: Target::Io },
    Mapping { name: "Palette", start: 0x0500_0000, end: 0x0600_0000, period: KB, bus_width: Size::Half, target: Target::Palette },
    Mapping { name: "VRAM", start: 0x0600_0000, end: 0x0700_0000, period: 128 * KB, bus_width: Size::Half, target: Target::Vram },
    Mapping { name: "OAM", start: 0x0700_0000, end: 0x0800_0000, period: KB, bus_width: Size::Word, target: Target::Oam },
    Mapping {
        name: "ROM (wait state 0)",
        start: 0x0800_0000,
        end: 0x0A00_0000,
        period: 32 * MB,
        bus_width: Size::Half,
        target: Target::Rom { window: RomWindow::Ws0 },
    },
    Mapping {
        name: "ROM (wait state 1)",
        start: 0x0A00_0000,
        end: 0x0C00_0000,
        period: 32 * MB,
        bus_width: Size::Half,
        target: Target::Rom { window: RomWindow::Ws1 },
    },
    Mapping {
        name: "ROM (wait state 2)",
        start: 0x0C00_0000,
        end: 0x0E00_0000,
        period: 32 * MB,
        bus_width: Size::Half,
        target: Target::Rom { window: RomWindow::Ws2 },
    },
    Mapping { name: "Save", start: 0x0E00_0000, end: 0x1000_0000, period: 64 * KB, bus_width: Size::Byte, target: Target::Save },
];

/// For each top address byte (`addr >> 24`), the index of the entry living in that 16 MB
/// block, if any. Built at compile time from the map, so the two can't disagree.
const BY_TOP_BYTE: [Option<usize>; 256] = {
    let mut table = [None; 256];
    let mut i = 0;
    while i < GBA_MEMORY_MAP.len() {
        let m = &GBA_MEMORY_MAP[i];
        let mut block = m.start >> 24;
        while block <= (m.end - 1) >> 24 {
            table[block as usize] = Some(i);
            block += 1;
        }
        i += 1;
    }
    table
};

/// The entry `addr` falls in, or `None` if it's unmapped.
/// One table lookup plus a range check
pub fn decode(addr: u32) -> Option<&'static Mapping> {
    let index = match BY_TOP_BYTE[(addr >> 24) as usize] {
        Some(index) => index,
        None => return None, // nothing lives in this 16 MB block
    };
    let m = &GBA_MEMORY_MAP[index];
    m.contains(addr).then_some(m)
}

/// The entry named `name`, for tests that want a specific region. Panics if there isn't one.
#[cfg(test)]
pub(super) fn mapping(name: &str) -> &'static Mapping {
    GBA_MEMORY_MAP.iter().find(|m| m.name == name).unwrap_or_else(|| panic!("no mapping {name}"))
}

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

    #[test]
    fn contains_is_start_inclusive_end_exclusive() {
        let bios = mapping("BIOS");
        assert!(bios.contains(0x0000_0000));
        assert!(bios.contains(0x0000_3FFF));
        assert!(!bios.contains(0x0000_4000), "BIOS ends at 16 KB; the rest of the block is unmapped");
        let save = mapping("Save");
        assert!(save.contains(0x0FFF_FFFF), "the last mapped byte");
        assert!(!save.contains(0x1000_0000));
    }

    #[test]
    fn offsets_apply_mirroring() {
        let cases = [
            ("EWRAM", 0x0200_1234, 0x1234),
            ("EWRAM", 0x0204_1234, 0x1234),  // one 256 KB mirror up
            ("IWRAM", 0x03FF_FFFC, 0x7FFC),  // last word of the block: last word of IWRAM
            ("Palette", 0x0500_0400, 0x000), // 1 KB mirror
            ("VRAM", 0x0602_0004, 0x0004),   // 128 KB mirror
            ("VRAM", 0x0601_8000, 0x1_8000), // the fold to 0x10000 is the VRAM handler's job
            ("OAM", 0x07FF_FFFF, 0x3FF),
            ("ROM (wait state 1)", 0x0A00_1234, 0x1234), // each window starts at ROM offset 0
            ("Save", 0x0E01_0005, 0x0005),               // 64 KB mirror
            ("IO", 0x0400_0130, 0x130),
        ];
        for (name, addr, offset) in cases {
            assert_eq!(mapping(name).offset(addr), offset, "{name} at {addr:#010x}");
        }
    }

    /// The table lookup agrees with a plain search of the map, at every block's edges and
    /// middle, and just past each entry's end.
    #[test]
    fn decode_agrees_with_a_linear_search() {
        let search = |addr: u32| GBA_MEMORY_MAP.iter().find(|m| m.contains(addr));
        let mut addrs: Vec<u32> = (0..=255u32).flat_map(|b| [b << 24, (b << 24) | 0x80_0000, (b << 24) | 0xFF_FFFF]).collect();
        addrs.extend(GBA_MEMORY_MAP.iter().flat_map(|m| [m.end - 1, m.end]));
        for addr in addrs {
            assert_eq!(decode(addr), search(addr), "{addr:#010x}");
        }
    }

    #[test]
    fn accesses_depend_on_bus_width() {
        // (region, accesses for a byte, halfword and word access)
        let cases = [("IWRAM", [1, 1, 1]), ("EWRAM", [1, 1, 2]), ("ROM (wait state 0)", [1, 1, 2]), ("Save", [1, 1, 1])];
        for (name, expected) in cases {
            let m = mapping(name);
            assert_eq!([m.accesses(Size::Byte), m.accesses(Size::Half), m.accesses(Size::Word)], expected, "{name}");
        }
    }
}
