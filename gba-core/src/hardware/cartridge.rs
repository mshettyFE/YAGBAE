//! The Game Pak: its ROM, and the backup chip a game saves to.
//!
//! So far the backup is always SRAM, plain memory. Flash and EEPROM, which are driven by
//! commands, come later.

use super::{KB, MB, load, store};
use crate::bits::{bits, lane, repeat_byte};
use crate::bus::{Size, Width};

const MAX_ROM_SIZE: u32 = 32 * MB;
/// The whole backup area (`0x0E00_0000–0x0E00_FFFF`), which the memory map mirrors.
const SRAM_SIZE: u32 = 64 * KB;

#[derive(Clone)]
pub(crate) struct Cartridge {
    rom: Box<[u8]>,
    sram: Box<[u8]>,
}

/// No ROM.
impl Default for Cartridge {
    fn default() -> Cartridge {
        Cartridge::new(Vec::new())
    }
}

impl Cartridge {
    /// A cartridge holding `rom`, its SRAM cleared. Panics if the ROM is larger than 32 MB.
    pub fn new(rom: Vec<u8>) -> Cartridge {
        assert!(rom.len() <= MAX_ROM_SIZE as usize, "ROM is {} bytes; at most {MAX_ROM_SIZE}", rom.len());
        Cartridge { rom: rom.into_boxed_slice(), sram: vec![0; SRAM_SIZE as usize].into_boxed_slice() }
    }

    /// The ROM at aligned `offset`, or past the end of a smaller ROM, the value the cartridge
    /// bus floats to: each halfword reads as its own offset / 2.
    pub fn load_rom<T: Width>(&self, offset: u32) -> T {
        if self.rom_holds::<T>(offset) {
            return load(&self.rom, offset);
        }
        let half = |offset: u32| bits(offset, 16, 1);
        match T::SIZE {
            Size::Word => T::from_u32(half(offset) | half(offset + 2) << 16),
            Size::Half | Size::Byte => lane(half(offset) as u16, offset),
        }
    }

    /// Patch the ROM at aligned `offset` (not something the bus can do). Past its end, nothing.
    pub fn poke_rom<T: Width>(&mut self, offset: u32, data: T) {
        if self.rom_holds::<T>(offset) {
            store(&mut self.rom, offset, data);
        }
    }

    /// SRAM at `offset`, unaligned. 8-bit bus: wider reads see the byte repeated.
    pub fn load_backup<T: Width>(&self, offset: u32) -> T {
        T::from_u32(repeat_byte(self.sram[offset as usize]))
    }

    /// SRAM at `offset`, unaligned. 8-bit bus: wider writes store the byte lane the address
    /// selects. Unverified.
    pub fn store_backup<T: Width>(&mut self, offset: u32, data: T) {
        self.sram[offset as usize] = lane(data, offset);
    }

    /// Whether the ROM has a whole `T` at `offset`.
    fn rom_holds<T: Width>(&self, offset: u32) -> bool {
        (offset + T::SIZE.bytes()) as usize <= self.rom.len()
    }
}
