//! The Game Pak: its ROM, and the backup chip a game saves to.
//!
//! Only SRAM is emulated so far. Flash and EEPROM are detected, but act as no backup until
//! they're done.

use super::{KB, MB, load, store};
use crate::bits::{bits, lane, repeat_byte};
use crate::bus::{Size, Width};

const MAX_ROM_SIZE: u32 = 32 * MB;
/// "SRAM 32 Kbytes (256Kbit)". The 64 KB area sees it twice (*verify*).
const SRAM_SIZE: usize = 32 * KB as usize;
/// What a new SRAM, and the padding of a short save file, holds. *Verify*.
const SRAM_FRESH: u8 = 0;
/// What the backup area reads with no chip to answer. *Verify*.
const NO_BACKUP: u8 = 0xFF;

/// The backup chip a cartridge has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackupType {
    None,
    /// 32 KB.
    Sram,
    Flash64K,
    Flash128K,
    /// 512 bytes.
    Eeprom512,
    /// 8 KB.
    Eeprom8K,
    /// EEPROM, its size to be inferred from how the game uses it.
    Eeprom,
}

/// The ID strings Nintendo's save library leaves in the ROM (the library version follows),
/// and the chip each means.
const BACKUP_IDS: [(&[u8], BackupType); 5] = [
    (b"EEPROM_V", BackupType::Eeprom),
    (b"SRAM_V", BackupType::Sram),
    (b"FLASH_V", BackupType::Flash64K),
    (b"FLASH512_V", BackupType::Flash64K),
    (b"FLASH1M_V", BackupType::Flash128K),
];

impl BackupType {
    /// The first ID string in `rom` at a word-aligned offset ("must be located at a
    /// word-aligned memory location"), or `None` if it has none.
    pub fn detect(rom: &[u8]) -> BackupType {
        (0..rom.len())
            .step_by(size_of::<u32>())
            .find_map(|offset| BACKUP_IDS.iter().find(|(id, _)| rom[offset..].starts_with(id)))
            .map_or(BackupType::None, |&(_, kind)| kind)
    }
}

/// The backup chip, as emulated.
#[derive(Clone)]
enum Backup {
    None,
    Sram(Box<[u8]>),
}

impl Backup {
    /// A `kind` chip holding `save`, padded or cut to its size.
    fn new(kind: BackupType, save: &[u8]) -> Backup {
        match kind {
            BackupType::Sram => {
                let mut sram = vec![SRAM_FRESH; SRAM_SIZE];
                let kept = save.len().min(SRAM_SIZE);
                sram[..kept].copy_from_slice(&save[..kept]);
                Backup::Sram(sram.into_boxed_slice())
            }
            // Not emulated yet.
            _ => Backup::None,
        }
    }

    /// What the chip holds, as a save file, or `None` without one.
    fn contents(&self) -> Option<&[u8]> {
        match self {
            Backup::None => None,
            Backup::Sram(sram) => Some(sram),
        }
    }
}

/// A cartridge: what a `Gba` is made from. A ROM alone converts into one, so `Gba::new(rom)`
/// works: its backup type detected, and its backup empty.
#[derive(Clone)]
pub struct Cartridge {
    rom: Box<[u8]>,
    kind: BackupType,
    backup: Backup,
    /// The backup was written since the host last asked (`take_save_changed`).
    save_changed: bool,
}

impl From<Vec<u8>> for Cartridge {
    fn from(rom: Vec<u8>) -> Cartridge {
        Cartridge::new(rom)
    }
}

/// No ROM.
impl Default for Cartridge {
    fn default() -> Cartridge {
        Cartridge::new(Vec::new())
    }
}

impl Cartridge {
    /// A cartridge holding `rom`, with the backup type its ID string says and an empty backup.
    /// Panics if the ROM is larger than 32 MB.
    pub fn new(rom: Vec<u8>) -> Cartridge {
        assert!(rom.len() <= MAX_ROM_SIZE as usize, "ROM is {} bytes; at most {MAX_ROM_SIZE}", rom.len());
        let kind = BackupType::detect(&rom);
        Cartridge { rom: rom.into_boxed_slice(), kind, backup: Backup::new(kind, &[]), save_changed: false }
    }

    /// With an empty `kind` backup, whatever the ROM says. Give the save after.
    pub fn with_backup_type(mut self, kind: BackupType) -> Cartridge {
        self.backup = Backup::new(kind, &[]);
        self.kind = kind;
        self
    }

    /// With a save file's contents in the backup, padded or cut to its size.
    pub fn with_save(mut self, save: &[u8]) -> Cartridge {
        self.backup = Backup::new(self.kind, save);
        self
    }

    pub fn backup_type(&self) -> BackupType {
        self.kind
    }

    /// The backup's contents, as a save file, or `None` without one (or one not emulated yet).
    pub(super) fn save(&self) -> Option<&[u8]> {
        self.backup.contents()
    }

    /// Whether the backup was written since the last call.
    pub(super) fn take_save_changed(&mut self) -> bool {
        std::mem::take(&mut self.save_changed)
    }

    /// The ROM at aligned `offset`, or past the end of a smaller ROM, the value the cartridge
    /// bus floats to: each halfword reads as its own offset / 2.
    pub(super) fn load_rom<T: Width>(&self, offset: u32) -> T {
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
    pub(super) fn poke_rom<T: Width>(&mut self, offset: u32, data: T) {
        if self.rom_holds::<T>(offset) {
            store(&mut self.rom, offset, data);
        }
    }

    /// The backup area at `offset`, unaligned. 8-bit bus: wider reads see the byte repeated.
    pub(super) fn load_backup<T: Width>(&self, offset: u32) -> T {
        let byte = match &self.backup {
            Backup::None => NO_BACKUP,
            Backup::Sram(sram) => sram[offset as usize % SRAM_SIZE],
        };
        T::from_u32(repeat_byte(byte))
    }

    /// The backup area at `offset`, unaligned. 8-bit bus: wider writes store the byte lane the
    /// address selects. Unverified.
    pub(super) fn store_backup<T: Width>(&mut self, offset: u32, data: T) {
        if let Backup::Sram(sram) = &mut self.backup {
            sram[offset as usize % SRAM_SIZE] = lane(data, offset);
            self.save_changed = true;
        }
    }

    /// Whether the ROM has a whole `T` at `offset`.
    fn rom_holds<T: Width>(&self, offset: u32) -> bool {
        (offset + T::SIZE.bytes()) as usize <= self.rom.len()
    }
}

#[cfg(test)]
mod tests;
