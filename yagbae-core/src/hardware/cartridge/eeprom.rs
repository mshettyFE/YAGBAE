//! The serial EEPROM (512 bytes or 8 KB): one bit per access, on bit 0 of the data bus.
//! GBATEK "GBA Cart Backup EEPROM".
//!
//! The game writes a command a bit at a time, then reads. A read request is `1 1`, the
//! address (MSB first), `0`; the reads that follow return 4 bits to ignore, then the block's
//! 64 bits. A write is `1 0`, the address, 64 data bits, `0`; reads then return 0 while the
//! chip is busy, 1 once it's ready.
//!
//! The chip doesn't say its address width (6 bits for 512 bytes, 14 for 8 KB). A command's
//! length does: 9 or 73 bits with 6, 17 or 81 with 14. So a command runs at the first read
//! after it's written, when its length is known; every command is followed by a read (the
//! data, or polling for ready). The first command fixes the width.

use std::collections::VecDeque;

use super::super::KB;
use super::super::unpredictable;
use crate::state::EepromState;
use crate::trace::BackupCommand;

/// Reads return 0 for "ca. 108368 clock cycles (ca. 6.5ms)" after a write.
pub const BUSY_CYCLES: u64 = 108_368;
/// The chip reads and writes 64-bit blocks.
const BLOCK_BYTES: usize = 8;
const BLOCK_BITS: usize = BLOCK_BYTES * u8::BITS as usize;
/// The bits a read shows before the data, and their value (*verify*).
const IGNORED_BITS: usize = 4;
const IGNORED_BIT: bool = false;
/// The bits around a command's address: `1`, read (1) or write (0), and after it all, `0`.
const START_BITS: usize = 2;
const STOP_BITS: usize = 1;
/// What a new chip, and the padding of a short save file, holds. *Verify*.
const FRESH: u8 = 0xFF;
/// The larger chip's size: the storage, whichever width the game turns out to use.
const MAX_SIZE: usize = 8 * KB as usize;

/// The address width, and so the chip's size.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddressWidth {
    /// 512 bytes: 64 blocks.
    Six,
    /// 8 KB: 1024 blocks ("only the lower 10 bits are used").
    Fourteen,
}

impl AddressWidth {
    fn bits(self) -> usize {
        match self {
            AddressWidth::Six => 6,
            AddressWidth::Fourteen => 14,
        }
    }

    /// The chip's size in bytes, and the length of its save file.
    pub fn size(self) -> usize {
        match self {
            AddressWidth::Six => 512,
            AddressWidth::Fourteen => 8 * KB as usize,
        }
    }

    fn blocks(self) -> usize {
        self.size() / BLOCK_BYTES
    }

    fn read_request_bits(self) -> usize {
        START_BITS + self.bits() + STOP_BITS
    }

    fn write_request_bits(self) -> usize {
        START_BITS + self.bits() + BLOCK_BITS + STOP_BITS
    }
}

/// A complete command, decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    Read {
        width: AddressWidth,
        block: usize,
    },
    Write {
        width: AddressWidth,
        block: usize,
        data: [u8; BLOCK_BYTES],
    },
    /// A length no command has, the wrong start bits, or the other width than the first
    /// command's.
    Invalid,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct Eeprom {
    /// Always 8 KB; a 512-byte chip uses the start.
    #[serde(with = "crate::save::byte_slice")]
    bytes: Box<[u8]>,
    /// Unknown until the first command, unless the host said.
    width: Option<AddressWidth>,
    /// The bits written since the last read: a command being sent.
    input: Vec<bool>,
    /// When the last of them was written: a write command's busy period starts there.
    last_input_at: u64,
    /// A read command's bits, still to be read out.
    output: VecDeque<bool>,
    /// The end of the busy period after the last write.
    ready_at: u64,
    /// The command the last read ran, for the timeline (`take_command`): a transient, not
    /// machine state.
    #[serde(skip)]
    command: Option<BackupCommand>,
}

impl Eeprom {
    /// A chip of `width` (`None`: to be inferred) holding `save`, padded (and, through
    /// `contents`, cut) to its size.
    pub fn new(width: Option<AddressWidth>, save: &[u8]) -> Eeprom {
        let mut bytes = vec![FRESH; MAX_SIZE];
        let kept = save.len().min(MAX_SIZE);
        bytes[..kept].copy_from_slice(&save[..kept]);
        Eeprom { bytes: bytes.into_boxed_slice(), width, input: Vec::new(), last_input_at: 0, output: VecDeque::new(), ready_at: 0, command: None }
    }

    pub fn state(&self, now: u64) -> EepromState {
        EepromState {
            width: self.width,
            input: self.input.clone(),
            output: self.output.iter().copied().collect(),
            ready_at: self.ready_at,
            busy: now < self.ready_at,
        }
    }

    /// The contents, as a save file, once the width is known.
    pub fn contents(&self) -> Option<&[u8]> {
        self.width.map(|width| &self.bytes[..width.size()])
    }

    /// The address width, once a command (or the host) fixed it.
    pub(super) fn width(&self) -> Option<AddressWidth> {
        self.width
    }

    /// What a read shows now. Pure (`peek` sees it too): a command waiting to run shows what
    /// running it would.
    pub fn data_bit(&self, now: u64) -> bool {
        match self.pending() {
            Some(Command::Read { .. }) => IGNORED_BIT,
            Some(Command::Write { .. }) => now >= self.last_input_at + BUSY_CYCLES,
            Some(Command::Invalid) | None => self.output.front().copied().unwrap_or(now >= self.ready_at),
        }
    }

    /// A write: `bit` is the next bit of a command. Anything left of a read is dropped
    /// (*verify*).
    pub fn write_bit(&mut self, bit: bool, now: u64) {
        self.output.clear();
        self.input.push(bit);
        self.last_input_at = now;
    }

    /// A read happened (not a peek): a command waiting runs, and the bit shown is used up.
    /// Returns whether the contents changed.
    pub fn after_read(&mut self) -> bool {
        let written = match self.pending() {
            Some(command) => self.run(command),
            None => false,
        };
        self.output.pop_front();
        written
    }

    /// The command the last read ran, if any (once: taking it clears it).
    pub fn take_command(&mut self) -> Option<BackupCommand> {
        self.command.take()
    }

    /// The command the bits written make, if any were written.
    fn pending(&self) -> Option<Command> {
        if self.input.is_empty() {
            return None;
        }
        Some(self.decode())
    }

    fn decode(&self) -> Command {
        let input = &self.input;
        let widths = [AddressWidth::Six, AddressWidth::Fourteen];
        let read = widths.into_iter().find(|width| width.read_request_bits() == input.len());
        let write = widths.into_iter().find(|width| width.write_request_bits() == input.len());
        let (width, reading) = match (read, write) {
            (Some(width), _) => (width, true),
            (_, Some(width)) => (width, false),
            _ => return Command::Invalid,
        };
        if self.width.is_some_and(|known| known != width) || !input[0] || input[1] != reading {
            return Command::Invalid;
        }
        let address = &input[START_BITS..][..width.bits()];
        let block = number(address) % width.blocks();
        if reading {
            return Command::Read { width, block };
        }
        let data_bits = &input[START_BITS + width.bits()..][..BLOCK_BITS];
        let mut data = [0; BLOCK_BYTES];
        for (byte, bits) in data.iter_mut().zip(data_bits.chunks(u8::BITS as usize)) {
            *byte = number(bits) as u8;
        }
        Command::Write { width, block, data }
    }

    /// Run `command`, and clear the input. Returns whether the contents changed.
    fn run(&mut self, command: Command) -> bool {
        let bits = self.input.len();
        self.input.clear();
        match command {
            Command::Read { width, block } => {
                self.command = Some(BackupCommand::EepromRead { block: block as u16 });
                self.width = Some(width);
                let data = &self.bytes[block * BLOCK_BYTES..][..BLOCK_BYTES];
                let data_bits = data.iter().flat_map(|byte| (0..u8::BITS).rev().map(move |bit| byte >> bit & 1 != 0));
                self.output = std::iter::repeat_n(IGNORED_BIT, IGNORED_BITS).chain(data_bits).collect();
                false
            }
            Command::Write { width, block, data } => {
                self.command = Some(BackupCommand::EepromWrite { block: block as u16 });
                self.width = Some(width);
                self.bytes[block * BLOCK_BYTES..][..BLOCK_BYTES].copy_from_slice(&data);
                self.ready_at = self.last_input_at + BUSY_CYCLES;
                true
            }
            Command::Invalid => {
                self.command = Some(BackupCommand::EepromInvalid { bits: bits as u16 });
                unpredictable::eeprom_invalid_command(bits);
                false
            }
        }
    }
}

/// `bits`, MSB first, as a number.
fn number(bits: &[bool]) -> usize {
    bits.iter().fold(0, |value, &bit| value << 1 | bit as usize)
}

#[cfg(test)]
mod tests;
