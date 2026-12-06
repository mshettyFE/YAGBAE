//! Flash (64 KB, 128 KB): read like memory, written by commands. GBATEK "GBA Cart Backup Flash
//! ROM".
//!
//! Every command starts with the unlock sequence, `[5555] = AA`, `[2AAA] = 55`, then a
//! command byte at `5555`. Erases are unlocked twice. Each command completes at once: games
//! poll until the byte reads as expected, which it already does.

use super::super::KB;
use super::super::unpredictable;

/// One 64 KB bank: what the `0x0E` area shows.
const BANK_SIZE: usize = 64 * KB as usize;
const SECTOR_SIZE: usize = 4 * KB as usize;
/// Erased bytes, and a new chip, read `FF`.
const ERASED: u8 = 0xFF;

/// The unlock sequence's writes, and where command bytes go.
const UNLOCK_1: (u32, u8) = (0x5555, 0xAA);
const UNLOCK_2: (u32, u8) = (0x2AAA, 0x55);
const COMMAND_ADDRESS: u32 = 0x5555;
/// The command bytes.
const ENTER_ID_MODE: u8 = 0x90;
/// Leaves ID mode after an unlock; alone, Macronix's "force end of write/erase command".
const TERMINATE: u8 = 0xF0;
const ERASE: u8 = 0x80;
const ERASE_CHIP: u8 = 0x10;
const ERASE_SECTOR: u8 = 0x30;
const WRITE_BYTE: u8 = 0xA0;
const SELECT_BANK: u8 = 0xB0;
/// Where the bank number goes after `SELECT_BANK`.
const BANK_ADDRESS: u32 = 0;
/// Where ID mode shows the manufacturer and device codes.
const MANUFACTURER_ADDRESS: u32 = 0;
const DEVICE_ADDRESS: u32 = 1;

/// The chip's size, and so which chip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlashSize {
    K64,
    K128,
}

impl FlashSize {
    fn banks(self) -> usize {
        match self {
            FlashSize::K64 => 1,
            FlashSize::K128 => 2,
        }
    }

    /// The chip's ID, device code high, manufacturer low: Panasonic (64 KB), Sanyo (128 KB).
    /// GBATEK lists others and doesn't say which games expect: *verify*.
    fn id(self) -> u16 {
        match self {
            FlashSize::K64 => 0x1B32,
            FlashSize::K128 => 0x1362,
        }
    }
}

/// Where the chip is in a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// Reads and writes as data; waiting for an unlock.
    Ready,
    /// `AA` written: waiting for `55`. `erase`: the second unlock of an erase.
    Unlocking { erase: bool },
    /// Unlocked: waiting for the command byte.
    Unlocked { erase: bool },
    /// `ERASE` written: waiting for the second unlock.
    Erasing,
    /// `WRITE_BYTE` written: the next write is the data.
    WritingByte,
    /// `SELECT_BANK` written: the next write, at 0, is the bank.
    SelectingBank,
}

#[derive(Clone)]
pub struct Flash {
    size: FlashSize,
    /// Every bank, in order: the save file.
    bytes: Box<[u8]>,
    state: State,
    /// Reads at 0 and 1 show the chip's ID.
    id_mode: bool,
    /// The 64 KB bank the area shows (128 KB only).
    bank: usize,
}

impl Flash {
    /// A chip of `size` holding `save`, padded or cut to its size.
    pub fn new(size: FlashSize, save: &[u8]) -> Flash {
        let mut bytes = vec![ERASED; size.banks() * BANK_SIZE];
        let kept = save.len().min(bytes.len());
        bytes[..kept].copy_from_slice(&save[..kept]);
        Flash { size, bytes: bytes.into_boxed_slice(), state: State::Ready, id_mode: false, bank: 0 }
    }

    /// The contents, as a save file.
    pub fn contents(&self) -> &[u8] {
        &self.bytes
    }

    /// The byte at `offset` in the 64 KB area. In ID mode, 0 and 1 show the ID (the rest the
    /// data, *verify*).
    pub fn read(&self, offset: u32) -> u8 {
        let [device, manufacturer] = self.size.id().to_be_bytes();
        match offset {
            MANUFACTURER_ADDRESS if self.id_mode => manufacturer,
            DEVICE_ADDRESS if self.id_mode => device,
            _ => self.bytes[self.index(offset)],
        }
    }

    /// A write of `value` at `offset`: the next step of a command. Returns whether the
    /// contents changed.
    pub fn write(&mut self, offset: u32, value: u8) -> bool {
        let mut changed = false;
        self.state = match (self.state, offset, value) {
            (State::WritingByte, _, _) => {
                // It can only clear bits, which is why sectors are erased first (*verify*).
                let index = self.index(offset);
                self.bytes[index] &= value;
                changed = true;
                State::Ready
            }
            (State::SelectingBank, BANK_ADDRESS, bank) if (bank as usize) < self.size.banks() => {
                self.bank = bank as usize;
                State::Ready
            }
            (State::Ready, address, byte) if (address, byte) == UNLOCK_1 => State::Unlocking { erase: false },
            (State::Erasing, address, byte) if (address, byte) == UNLOCK_1 => State::Unlocking { erase: true },
            (State::Unlocking { erase }, address, byte) if (address, byte) == UNLOCK_2 => State::Unlocked { erase },
            (State::Unlocked { erase: false }, COMMAND_ADDRESS, command) => match command {
                ENTER_ID_MODE => {
                    self.id_mode = true;
                    State::Ready
                }
                TERMINATE => {
                    self.id_mode = false;
                    State::Ready
                }
                ERASE => State::Erasing,
                WRITE_BYTE => State::WritingByte,
                SELECT_BANK => State::SelectingBank,
                _ => self.unexpected(offset, value),
            },
            (State::Unlocked { erase: true }, COMMAND_ADDRESS, ERASE_CHIP) => {
                self.bytes.fill(ERASED);
                changed = true;
                State::Ready
            }
            (State::Unlocked { erase: true }, sector, ERASE_SECTOR) if sector as usize % SECTOR_SIZE == 0 => {
                let start = self.index(sector);
                self.bytes[start..][..SECTOR_SIZE].fill(ERASED);
                changed = true;
                State::Ready
            }
            (_, COMMAND_ADDRESS, TERMINATE) => State::Ready,
            _ => self.unexpected(offset, value),
        };
        changed
    }

    /// A write no command expects: the command is dropped.
    fn unexpected(&self, offset: u32, value: u8) -> State {
        unpredictable::flash_unexpected_write(offset, value);
        State::Ready
    }

    /// Where `offset` in the area is in `bytes`: in the selected bank.
    fn index(&self, offset: u32) -> usize {
        self.bank * BANK_SIZE + offset as usize
    }
}

#[cfg(test)]
mod tests;
