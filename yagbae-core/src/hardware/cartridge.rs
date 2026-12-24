//! The Game Pak: its ROM, and the backup chip a game saves to: SRAM, Flash or EEPROM.

pub(crate) mod eeprom;
pub(crate) mod flash;
mod gpio;
mod rtc;

use super::memory_map::RomWindow;
use super::{KB, MB, load, store};
use crate::bits::{bits, lane, repeat_byte};
use crate::bus::{Size, Width};
use crate::state::{BackupState, ChipState};
use crate::trace::BackupCommand;
#[cfg(test)]
pub(super) use eeprom::BUSY_CYCLES;
use eeprom::{AddressWidth, Eeprom};
use flash::{Flash, FlashSize};
use gpio::Gpio;
use rtc::Rtc;
pub use rtc::{DateTime, RtcSettings};
use serde::{Deserialize, Serialize};

/// The most a Game Pak can hold: 32 MB, the span of the bus's ROM windows. A longer host image is
/// truncated (see [`Cartridge::new`]) rather than panicking — the extra bytes are unaddressable.
pub const MAX_ROM_SIZE: u32 = 32 * MB;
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
const BACKUP_IDS: [(&[u8], BackupType); 6] = [
    (b"EEPROM_V", BackupType::Eeprom),
    (b"SRAM_V", BackupType::Sram),
    // `SRAM_F_V` is a separate library variant, not `SRAM_V` with an extra letter: Fire Emblem
    // and others ship it, and it is SRAM too (GBATEK's ID table omits it).
    (b"SRAM_F_V", BackupType::Sram),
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
#[derive(serde::Serialize, serde::Deserialize, Clone)]
enum Backup {
    None,
    Sram(#[serde(with = "crate::save::byte_slice")] Box<[u8]>),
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

/// The cartridge's mutable half: everything a save state keeps of the Game Pak. The ROM and
/// the host's `save_changed` flag live beside it (in `Hardware`), so they don't travel.
#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub(crate) struct Save {
    kind: BackupType,
    backup: Backup,
    /// The GPIO port, with the RTC behind it, on carts that have one (the host says).
    gpio: Option<Gpio>,
}

impl Default for Save {
    fn default() -> Save {
        Save::new(BackupType::None, &[], None)
    }
}

impl Save {
    fn new(kind: BackupType, save: &[u8], gpio: Option<Gpio>) -> Save {
        Save { kind, backup: Backup::new(kind, save), gpio }
    }

    /// The backup's contents, as a save file, or `None` without one (or EEPROM before its
    /// size is known).
    pub(super) fn contents(&self) -> Option<&[u8]> {
        self.backup.contents()
    }

    /// Adopt `console`'s backup over this (loaded) state's. The type is the ROM's (or the
    /// host's), not the state's: a state recorded before a detection fix, or under another
    /// override, must not resurrect its old chip. A same-family size mismatch keeps the larger
    /// chip (**overallocated**), seeded with the state's contents, so no save is truncated; a
    /// different family, or a state with no chip, gives a fresh one of the console's type. The
    /// clock's presence is the console's too; its time and control travel only when both have
    /// one.
    pub(super) fn keep_console_backup(&mut self, console: &Save) {
        let state = std::mem::replace(&mut self.backup, Backup::None);
        self.backup = match (&console.backup, state) {
            (Backup::Sram(_), Backup::Sram(sram)) => Backup::Sram(sram),
            (Backup::Flash(console_flash), Backup::Flash(state_flash)) => reconcile_flash(console_flash, state_flash),
            (Backup::Eeprom(console_eeprom), Backup::Eeprom(state_eeprom)) => reconcile_eeprom(console_eeprom, state_eeprom),
            (_, _) => Backup::new(console.kind, &[]),
        };
        self.kind = backup_kind(&self.backup);

        // The clock is the console's to have or not. A state's clock replaces it only when the
        // console has one too; the console's own (from its `.clock`) is kept otherwise.
        self.gpio = match &console.gpio {
            None => None,
            Some(_) => self.gpio.take().or_else(|| console.gpio.clone()),
        };
    }

    /// What a game has set on the RTC, to keep for next time, or `None` without one.
    pub(super) fn rtc_settings(&self) -> Option<RtcSettings> {
        self.gpio.as_ref().map(|gpio| gpio.rtc().settings())
    }

    /// The clock's time now, to keep for the next run, or `None` without an RTC.
    pub(super) fn rtc_now(&self, now: u64) -> Option<DateTime> {
        self.gpio.as_ref().map(|gpio| gpio.rtc().now(now))
    }

    /// The backup's snapshot (see `state`). `now` says whether EEPROM is busy.
    pub(super) fn state(&self, now: u64, save_changed: bool) -> BackupState {
        BackupState {
            kind: self.kind,
            size: self.contents().map(<[u8]>::len),
            save_changed,
            chip: match &self.backup {
                Backup::None => ChipState::None,
                Backup::Sram(_) => ChipState::Sram,
                Backup::Flash(flash) => ChipState::Flash(flash.state()),
                Backup::Eeprom(eeprom) => ChipState::Eeprom(eeprom.state(now)),
            },
        }
    }

    /// What a read at aligned `offset` in ROM window `window` shows: EEPROM's data line (bit
    /// 0; the rest 0, *verify*) where it's mapped, otherwise `rom`, or past its end, the value
    /// the cartridge bus floats to: each halfword reads as its own offset / 2. Pure.
    pub(super) fn load_rom<T: Width>(&self, rom: &[u8], window: RomWindow, offset: u32, now: u64) -> T {
        if let Some(eeprom) = self.eeprom_at(rom.len(), window, offset) {
            return T::from_u32(eeprom.data_bit(now) as u32);
        }
        if let Some(gpio) = &self.gpio
            && (offset..offset + T::SIZE.bytes()).any(|byte| gpio.read_byte(byte).is_some())
        {
            let byte = |offset| gpio.read_byte(offset).unwrap_or_else(|| rom_value::<u8>(rom, offset));
            return T::from_u32((offset..offset + T::SIZE.bytes()).rev().fold(0, |value, offset| value << 8 | u32::from(byte(offset))));
        }
        rom_value(rom, offset)
    }

    /// A read at `offset` in `window` happened (not a peek): EEPROM moves on to its next bit.
    /// Returns the command that read ran, if any (for the timeline), and sets `save_changed`.
    pub(super) fn after_read(&mut self, rom_len: usize, window: RomWindow, offset: u32, save_changed: &mut bool) -> Option<BackupCommand> {
        let eeprom = self.eeprom_at_mut(rom_len, window, offset)?;
        let changed = eeprom.after_read();
        let command = eeprom.take_command();
        *save_changed |= changed;
        command
    }

    /// A write at `offset` in `window`: the GPIO port's registers take it, or EEPROM takes bit
    /// 0 as its next command bit. The ROM can't be written.
    pub(super) fn store_rom<T: Width>(&mut self, rom_len: usize, window: RomWindow, offset: u32, data: T, now: u64, save_changed: &mut bool) {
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
                *save_changed |= gpio.write(offset + half * 2, value, now);
            }
            return;
        }
        if let Some(eeprom) = self.eeprom_at_mut(rom_len, window, offset) {
            eeprom.write_bit(data.to_u32() & 1 != 0, now);
        }
    }

    /// The EEPROM, if this cartridge has one and `offset` in `window` reaches it.
    fn eeprom_at(&self, rom_len: usize, window: RomWindow, offset: u32) -> Option<&Eeprom> {
        match &self.backup {
            Backup::Eeprom(eeprom) if reaches_eeprom(rom_len, window, offset) => Some(eeprom),
            _ => None,
        }
    }

    fn eeprom_at_mut(&mut self, rom_len: usize, window: RomWindow, offset: u32) -> Option<&mut Eeprom> {
        let reaches = reaches_eeprom(rom_len, window, offset);
        match &mut self.backup {
            Backup::Eeprom(eeprom) if reaches => Some(eeprom),
            _ => None,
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
    /// Returns what the write did, for the timeline: a command, or nothing to take it. Sets
    /// `save_changed`.
    pub(super) fn store_backup<T: Width>(&mut self, offset: u32, data: T, save_changed: &mut bool) -> Option<BackupCommand> {
        let value = lane(data, offset);
        match &mut self.backup {
            Backup::Sram(sram) => {
                let offset = offset as usize % SRAM_SIZE;
                sram[offset] = value;
                *save_changed = true;
                Some(BackupCommand::SramWrite { offset: offset as u32, value })
            }
            Backup::Flash(flash) => {
                *save_changed |= flash.write(offset, value);
                flash.take_command()
            }
            // EEPROM is in the ROM area, not here.
            Backup::None | Backup::Eeprom(_) => Some(BackupCommand::NoChip { offset, value }),
        }
    }
}

/// A loaded Flash chip against the console's: keep the larger size, seeded with the state's
/// bytes, so a 128 KB chip's upper bank is never cut. The same size keeps the chip's command
/// state.
fn reconcile_flash(console: &Flash, state: Flash) -> Backup {
    let larger = FlashSize::K128;
    let size = if console.size() == larger || state.size() == larger { larger } else { FlashSize::K64 };
    Backup::Flash(if state.size() == size { state } else { Flash::new(size, state.contents()) })
}

/// A loaded EEPROM against the console's. The storage is always 8 KB, so the state's contents
/// always travel whatever the width; the width is the console's when it named one, else the
/// state's (or still unknown, to be inferred). The same width keeps the chip's queues.
fn reconcile_eeprom(console: &Eeprom, state: Eeprom) -> Backup {
    let width = console.width().or_else(|| state.width());
    Backup::Eeprom(if state.width() == width { state } else { Eeprom::new(width, state.contents().unwrap_or(&[])) })
}

/// The backup type a chip's variant and size name (its size concrete).
fn backup_kind(backup: &Backup) -> BackupType {
    match backup {
        Backup::None => BackupType::None,
        Backup::Sram(_) => BackupType::Sram,
        Backup::Flash(flash) => match flash.size() {
            FlashSize::K64 => BackupType::Flash64K,
            FlashSize::K128 => BackupType::Flash128K,
        },
        Backup::Eeprom(eeprom) => match eeprom.width() {
            Some(AddressWidth::Six) => BackupType::Eeprom512,
            Some(AddressWidth::Fourteen) => BackupType::Eeprom8K,
            None => BackupType::Eeprom,
        },
    }
}

/// Whether a ROM of `rom_len` bytes reaches the EEPROM at `offset` in `window`.
fn reaches_eeprom(rom_len: usize, window: RomWindow, offset: u32) -> bool {
    let start = if rom_len <= EEPROM_START_SMALL_ROM as usize { EEPROM_START_SMALL_ROM } else { EEPROM_START_LARGE_ROM };
    window == RomWindow::Ws2 && offset >= start
}

/// The ROM at aligned `offset`, or past its end, the floating value.
fn rom_value<T: Width>(rom: &[u8], offset: u32) -> T {
    if rom_holds::<T>(rom, offset) {
        return load(rom, offset);
    }
    let half = |offset: u32| bits(offset, 16, 1);
    match T::SIZE {
        Size::Word => T::from_u32(half(offset) | half(offset + 2) << 16),
        Size::Half | Size::Byte => lane(half(offset) as u16, offset),
    }
}

/// Whether the ROM has a whole `T` at `offset`.
fn rom_holds<T: Width>(rom: &[u8], offset: u32) -> bool {
    (offset + T::SIZE.bytes()) as usize <= rom.len()
}

/// Patch the ROM at aligned `offset` (not something the bus can do). Past its end, nothing.
pub(super) fn poke_rom<T: Width>(rom: &mut [u8], offset: u32, data: T) {
    if rom_holds::<T>(rom, offset) {
        store(rom, offset, data);
    }
}

/// A cartridge: what a `Gba` is made from. A ROM alone converts into one, so `Gba::new(rom)`
/// works: its backup type detected, and its backup empty. Its mutable half is `Save`; with the
/// ROM and the host's `save_changed` flag, that's what a console is built from.
#[derive(Clone)]
pub struct Cartridge {
    rom: Box<[u8]>,
    save: Save,
    /// The backup was written since the host last asked. Only the cartridge's own tests drive a
    /// live chip through `Cartridge`; the console keeps its own `save_changed` (see `Hardware`).
    #[cfg(test)]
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
    /// A `rom` longer than the addressable 32 MB (an overdump, or the wrong file) is truncated:
    /// the extra bytes can't be read, so this degrades rather than panicking.
    pub fn new(rom: Vec<u8>) -> Cartridge {
        let mut rom = rom;
        rom.truncate(MAX_ROM_SIZE as usize);
        let kind = BackupType::detect(&rom);
        Cartridge {
            rom: rom.into_boxed_slice(),
            save: Save::new(kind, &[], None),
            #[cfg(test)]
            save_changed: false,
        }
    }

    /// With an empty `kind` backup, whatever the ROM says. Give the save after.
    pub fn with_backup_type(mut self, kind: BackupType) -> Cartridge {
        self.save.backup = Backup::new(kind, &[]);
        self.save.kind = kind;
        self
    }

    /// With a save file's contents in the backup, padded or cut to its size.
    pub fn with_save(mut self, save: &[u8]) -> Cartridge {
        self.save.backup = Backup::new(self.save.kind, save);
        self
    }

    /// With a real-time clock (behind a GPIO port): reading `start` at power-on, plus what a game
    /// set on it last time (`Gba::rtc_settings`; `RtcSettings::default()` for a new clock). Nothing
    /// in the ROM says a cart has one: the host knows (Boktai, Pokémon...). Panics if `start`
    /// isn't a valid date and time from 2000 to 2099.
    pub fn with_rtc(mut self, start: DateTime, settings: RtcSettings) -> Cartridge {
        self.save.gpio = Some(Gpio::new(Rtc::new(start, settings)));
        self
    }

    pub fn backup_type(&self) -> BackupType {
        self.save.kind
    }

    /// Split into the ROM and the mutable half, for `Hardware` to hold separately.
    pub(super) fn into_parts(self) -> (Box<[u8]>, Save) {
        (self.rom, self.save)
    }
}

/// The chip-behaviour methods, used by this module's tests: a live cartridge with its own
/// `save_changed`. The console drives `Save` directly (see `Hardware`).
#[cfg(test)]
impl Cartridge {
    /// The backup's snapshot (see `state`). `now` says whether EEPROM is busy.
    pub(super) fn state(&self, now: u64) -> BackupState {
        self.save.state(now, self.save_changed)
    }

    /// The backup's contents, as a save file, or `None` without one (or EEPROM before its
    /// size is known).
    pub(super) fn save(&self) -> Option<&[u8]> {
        self.save.contents()
    }

    /// What a game has set on the RTC, to keep for next time, or `None` without one.
    pub(super) fn rtc_settings(&self) -> Option<RtcSettings> {
        self.save.rtc_settings()
    }

    /// Whether the backup (or the RTC's settings) changed since the last call.
    pub(super) fn take_save_changed(&mut self) -> bool {
        std::mem::take(&mut self.save_changed)
    }

    /// What a read at aligned `offset` in ROM window `window` shows (see `Save::load_rom`).
    pub(super) fn load_rom<T: Width>(&self, window: RomWindow, offset: u32, now: u64) -> T {
        self.save.load_rom(&self.rom, window, offset, now)
    }

    /// A read at `offset` in `window` happened (not a peek): EEPROM moves on to its next bit.
    /// Returns the command that read ran, if any (for the timeline).
    pub(super) fn after_read(&mut self, window: RomWindow, offset: u32) -> Option<BackupCommand> {
        self.save.after_read(self.rom.len(), window, offset, &mut self.save_changed)
    }

    /// A write at `offset` in `window`: the GPIO port's registers take it, or EEPROM takes bit
    /// 0 as its next command bit. The ROM can't be written.
    pub(super) fn store_rom<T: Width>(&mut self, window: RomWindow, offset: u32, data: T, now: u64) {
        self.save.store_rom(self.rom.len(), window, offset, data, now, &mut self.save_changed);
    }

    /// The backup area at `offset`, unaligned (see `Save::load_backup`).
    pub(super) fn load_backup<T: Width>(&self, offset: u32) -> T {
        self.save.load_backup(offset)
    }

    /// The backup area at `offset` (see `Save::store_backup`). Returns what the write did.
    pub(super) fn store_backup<T: Width>(&mut self, offset: u32, data: T) -> Option<BackupCommand> {
        self.save.store_backup(offset, data, &mut self.save_changed)
    }
}

#[cfg(test)]
mod tests;
