//! The Game Pak: its ROM, and the backup chip a game saves to: SRAM, Flash or EEPROM.

pub(crate) mod eeprom;
pub(crate) mod flash;
mod gpio;
mod rtc;

use super::{KB, MB, load, store};
use super::memory_map::RomWindow;
use crate::state::{BackupState, ChipState};
use crate::trace::BackupCommand;
use serde::{Deserialize, Serialize};
use eeprom::{AddressWidth, Eeprom};
use flash::{Flash, FlashSize};
use gpio::Gpio;
use rtc::Rtc;
pub use rtc::{DateTime, RtcSettings};
#[cfg(test)]
pub(super) use eeprom::BUSY_CYCLES;
use crate::bits::{bits, lane, repeat_byte};
use crate::bus::{Size, Width};

const MAX_ROM_SIZE: u32 = 32 * MB;
/// "SRAM 32 Kbytes (256Kbit)". The 64 KB area sees it twice (*verify*).
const SRAM_SIZE: usize = 32 * KB as usize;
/// What a new SRAM, and the padding of a short save file, holds: jsmolka's `save/sram.asm`
/// expects "uninitialized memory" to read `FF`.
const SRAM_FRESH: u8 = 0xFF;
/// What the backup area reads with no chip to answer. *Verify*.
const NO_BACKUP: u8 = 0xFF;
/// Where EEPROM starts in the third ROM window (`0x0C00_0000`): its upper half
/// (`0x0D00_0000`) with a ROM of 16 MB or less, only the last 256 bytes with a larger one.
const EEPROM_START_SMALL_ROM: u32 = 16 * MB;
const EEPROM_START_LARGE_ROM: u32 = 32 * MB - 256;

/// The backup chip a cartridge has. Serialized in lowercase: `"none"`, `"sram"`, `"flash64k"`,
/// `"flash128k"`, `"eeprom512"`, `"eeprom8k"`, `"eeprom"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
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
    Flash(Flash),
    Eeprom(Eeprom),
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
            BackupType::Flash64K => Backup::Flash(Flash::new(FlashSize::K64, save)),
            BackupType::Flash128K => Backup::Flash(Flash::new(FlashSize::K128, save)),
            BackupType::Eeprom512 => Backup::Eeprom(Eeprom::new(Some(AddressWidth::Six), save)),
            BackupType::Eeprom8K => Backup::Eeprom(Eeprom::new(Some(AddressWidth::Fourteen), save)),
            BackupType::Eeprom => Backup::Eeprom(Eeprom::new(None, save)),
            BackupType::None => Backup::None,
        }
    }

    /// What the chip holds, as a save file, or `None` without one.
    fn contents(&self) -> Option<&[u8]> {
        match self {
            Backup::None => None,
            Backup::Sram(sram) => Some(sram),
            Backup::Flash(flash) => Some(flash.contents()),
            Backup::Eeprom(eeprom) => eeprom.contents(),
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
    /// The GPIO port, with the RTC behind it, on carts that have one (the host says).
    gpio: Option<Gpio>,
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
        Cartridge { rom: rom.into_boxed_slice(), kind, backup: Backup::new(kind, &[]), gpio: None, save_changed: false }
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

    /// With a real-time clock (behind a GPIO port): reading `start` at power-on, plus what a game
    /// set on it last time (`Gba::rtc_settings`; `RtcSettings::default()` for a new clock). Nothing
    /// in the ROM says a cart has one: the host knows (Boktai, Pokémon...). Panics if `start`
    /// isn't a valid date and time from 2000 to 2099.
    pub fn with_rtc(mut self, start: DateTime, settings: RtcSettings) -> Cartridge {
        self.gpio = Some(Gpio::new(Rtc::new(start, settings)));
        self
    }

    pub fn backup_type(&self) -> BackupType {
        self.kind
    }

    /// The backup's snapshot (see `state`). `now` says whether EEPROM is busy.
    pub(super) fn state(&self, now: u64) -> BackupState {
        BackupState {
            kind: self.kind,
            size: self.save().map(<[u8]>::len),
            save_changed: self.save_changed,
            chip: match &self.backup {
                Backup::None => ChipState::None,
                Backup::Sram(_) => ChipState::Sram,
                Backup::Flash(flash) => ChipState::Flash(flash.state()),
                Backup::Eeprom(eeprom) => ChipState::Eeprom(eeprom.state(now)),
            },
        }
    }

    /// The backup's contents, as a save file, or `None` without one (or EEPROM before its
    /// size is known).
    pub(super) fn save(&self) -> Option<&[u8]> {
        self.backup.contents()
    }

    /// What a game has set on the RTC, to keep for next time, or `None` without one.
    pub(super) fn rtc_settings(&self) -> Option<RtcSettings> {
        self.gpio.as_ref().map(|gpio| gpio.rtc().settings())
    }

    /// Whether the backup (or the RTC's settings) changed since the last call.
    pub(super) fn take_save_changed(&mut self) -> bool {
        std::mem::take(&mut self.save_changed)
    }

    /// What a read at aligned `offset` in ROM window `window` shows: EEPROM's data line (bit
    /// 0; the rest 0, *verify*) where it's mapped, otherwise the ROM, or past the end of a
    /// smaller ROM, the value the cartridge bus floats to: each halfword reads as its own
    /// offset / 2. Pure.
    pub(super) fn load_rom<T: Width>(&self, window: RomWindow, offset: u32, now: u64) -> T {
        if let Some(eeprom) = self.eeprom_at(window, offset) {
            return T::from_u32(eeprom.data_bit(now) as u32);
        }
        if let Some(gpio) = &self.gpio
            && (offset..offset + T::SIZE.bytes()).any(|byte| gpio.read_byte(byte).is_some())
        {
            let byte = |offset| gpio.read_byte(offset).unwrap_or_else(|| self.rom_value(offset));
            return T::from_u32((offset..offset + T::SIZE.bytes()).rev().fold(0, |value, offset| value << 8 | u32::from(byte(offset))));
        }
        self.rom_value(offset)
    }

    /// The ROM at aligned `offset`, or past its end, the floating value.
    fn rom_value<T: Width>(&self, offset: u32) -> T {
        if self.rom_holds::<T>(offset) {
            return load(&self.rom, offset);
        }
        let half = |offset: u32| bits(offset, 16, 1);
        match T::SIZE {
            Size::Word => T::from_u32(half(offset) | half(offset + 2) << 16),
            Size::Half | Size::Byte => lane(half(offset) as u16, offset),
        }
    }

    /// A read at `offset` in `window` happened (not a peek): EEPROM moves on to its next bit.
    /// Returns the command that read ran, if any (for the timeline).
    pub(super) fn after_read(&mut self, window: RomWindow, offset: u32) -> Option<BackupCommand> {
        let eeprom = self.eeprom_at_mut(window, offset)?;
        let changed = eeprom.after_read();
        let command = eeprom.take_command();
        self.save_changed |= changed;
        command
    }

    /// A write at `offset` in `window`: the GPIO port's registers take it, or EEPROM takes bit
    /// 0 as its next command bit. The ROM can't be written.
    pub(super) fn store_rom<T: Width>(&mut self, window: RomWindow, offset: u32, data: T, now: u64) {
        if let Some(gpio) = &mut self.gpio
            && Gpio::covers(offset)
        {
            let halves = match T::SIZE {
                Size::Byte => return Gpio::write_byte(offset),
                Size::Half => 1,
                Size::Word => 2,
            };
            for half in 0..halves {
                let value = (data.to_u32() >> (half * u16::BITS)) as u16;
                self.save_changed |= gpio.write(offset + half * 2, value, now);
            }
            return;
        }
        if let Some(eeprom) = self.eeprom_at_mut(window, offset) {
            eeprom.write_bit(data.to_u32() & 1 != 0, now);
        }
    }

    /// The EEPROM, if this cartridge has one and `offset` in `window` reaches it.
    fn eeprom_at(&self, window: RomWindow, offset: u32) -> Option<&Eeprom> {
        match &self.backup {
            Backup::Eeprom(eeprom) if self.reaches_eeprom(window, offset) => Some(eeprom),
            _ => None,
        }
    }

    fn eeprom_at_mut(&mut self, window: RomWindow, offset: u32) -> Option<&mut Eeprom> {
        let reaches = self.reaches_eeprom(window, offset);
        match &mut self.backup {
            Backup::Eeprom(eeprom) if reaches => Some(eeprom),
            _ => None,
        }
    }

    /// Whether `offset` in `window` is where EEPROM would be.
    fn reaches_eeprom(&self, window: RomWindow, offset: u32) -> bool {
        let start = if self.rom.len() <= EEPROM_START_SMALL_ROM as usize { EEPROM_START_SMALL_ROM } else { EEPROM_START_LARGE_ROM };
        window == RomWindow::Ws2 && offset >= start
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
            Backup::None | Backup::Eeprom(_) => NO_BACKUP,
            Backup::Sram(sram) => sram[offset as usize % SRAM_SIZE],
            Backup::Flash(flash) => flash.read(offset),
        };
        T::from_u32(repeat_byte(byte))
    }

    /// The backup area at `offset`, unaligned. 8-bit bus: wider writes store the byte lane the
    /// address selects. Unverified.
    /// Returns what the write did, for the timeline: a command, or nothing to take it.
    pub(super) fn store_backup<T: Width>(&mut self, offset: u32, data: T) -> Option<BackupCommand> {
        let value = lane(data, offset);
        match &mut self.backup {
            Backup::Sram(sram) => {
                let offset = offset as usize % SRAM_SIZE;
                sram[offset] = value;
                self.save_changed = true;
                Some(BackupCommand::SramWrite { offset: offset as u32, value })
            }
            Backup::Flash(flash) => {
                self.save_changed |= flash.write(offset, value);
                flash.take_command()
            }
            // EEPROM is in the ROM area, not here.
            Backup::None | Backup::Eeprom(_) => Some(BackupCommand::NoChip { offset, value }),
        }
    }

    /// Whether the ROM has a whole `T` at `offset`.
    fn rom_holds<T: Width>(&self, offset: u32) -> bool {
        (offset + T::SIZE.bytes()) as usize <= self.rom.len()
    }
}

#[cfg(test)]
mod tests;
