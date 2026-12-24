//! Save states: the mutable machine (`MachineState`) to bytes and back.
//!
//! The whole file is a single CBOR item — a `StateFile` holding the magic, format version, the
//! ROM and BIOS identity, and the machine. The ROM and BIOS aren't in it; they're supplied
//! again on load and checked against the item, so a state never runs under a different game or
//! BIOS.

use std::fmt;

use crate::Frame;
use crate::gba::{Gba, MachineState};
use crate::{SCREEN_HEIGHT, SCREEN_WIDTH};

/// The whole file: one CBOR item.
#[derive(serde::Serialize, serde::Deserialize)]
struct StateFile {
    /// `GBAR`: tells a state from something else that happens to decode.
    magic: [u8; 4],
    /// The format version, bumped only for a change the additive rules can't absorb.
    version: u16,
    /// CRC-32 of the ROM (an input, supplied again on load).
    rom_crc: u32,
    /// What the BIOS is (`none` / `built-in` / `dump`), and the CRC-32 of its bytes.
    bios_kind: u8,
    bios_crc: u32,
    /// A small preview of the picture, for a slot grid. Always present.
    thumbnail: Thumbnail,
    /// The mutable machine.
    machine: MachineState,
}

/// The thumbnail's size: the 240×160 picture at half, nearest-neighbour.
const THUMBNAIL_WIDTH: usize = SCREEN_WIDTH / 2;
const THUMBNAIL_HEIGHT: usize = SCREEN_HEIGHT / 2;

/// A small preview of the picture, stored in a save state (`StateFile::thumbnail`) for a slot
/// grid. BGR555, `THUMBNAIL_WIDTH` × `THUMBNAIL_HEIGHT`, as little-endian `u16` pairs.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Thumbnail {
    #[serde(with = "serde_bytes")]
    pixels: Vec<u8>,
}

impl Thumbnail {
    /// `frame` downscaled to the thumbnail size (every other pixel).
    pub fn of(frame: &Frame) -> Thumbnail {
        let source = frame.pixels();
        let mut pixels = Vec::with_capacity(THUMBNAIL_WIDTH * THUMBNAIL_HEIGHT * 2);
        for y in 0..THUMBNAIL_HEIGHT {
            for x in 0..THUMBNAIL_WIDTH {
                let pixel = source[(2 * y) * SCREEN_WIDTH + (2 * x)];
                pixels.extend_from_slice(&pixel.to_le_bytes());
            }
        }
        Thumbnail { pixels }
    }

    /// The preview in a state's bytes, if it has one: a state saved without a preview, or bytes
    /// that aren't a state, give `None`. For a slot grid, without loading the machine.
    pub fn from_state(bytes: &[u8]) -> Option<Thumbnail> {
        #[derive(serde::Deserialize)]
        struct Preview {
            magic: [u8; 4],
            thumbnail: Thumbnail,
        }
        let preview: Preview = ciborium::from_reader(std::io::Cursor::new(bytes)).ok()?;
        (preview.magic == MAGIC).then_some(preview.thumbnail)
    }

    pub fn width(&self) -> usize {
        THUMBNAIL_WIDTH
    }

    pub fn height(&self) -> usize {
        THUMBNAIL_HEIGHT
    }

    /// The BGR555 pixels, row-major, one `u16` each.
    pub fn pixels(&self) -> impl Iterator<Item = u16> + '_ {
        self.pixels.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
    }
}

/// `StateFile::magic`.
const MAGIC: [u8; 4] = *b"GBAR";
/// `StateFile::version`. 2: the thumbnail is mandatory (a 1 state has none and is refused).
const VERSION: u16 = 2;
/// The whole file is rejected before decoding past this, so a corrupt or hostile state can't
/// drive an unbounded allocation.
const MAX_STATE_BYTES: usize = 8 * 1024 * 1024;

/// What a BIOS image is, so a state can tell "none" from a real one.
const BIOS_NONE: u8 = 0;
const BIOS_BUILT_IN: u8 = 1;
const BIOS_DUMP: u8 = 2;

/// Why `load_state` refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateError {
    /// Wrong magic, or the CBOR item doesn't decode.
    NotAState,
    /// A format version this build doesn't read.
    Version { found: u16, expected: u16 },
    /// Another ROM than this console has.
    WrongRom,
    /// Another BIOS (or none) than this console has.
    WrongBios,
    /// Bytes after the CBOR item.
    Trailing,
    /// The file is past `MAX_STATE_BYTES`.
    TooLarge,
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StateError::NotAState => write!(f, "not a save state"),
            StateError::Version { found, expected } => write!(f, "save state format {found}, this build reads {expected}"),
            StateError::WrongRom => write!(f, "the save state is for another ROM"),
            StateError::WrongBios => write!(f, "the save state is for another BIOS"),
            StateError::Trailing => write!(f, "trailing bytes after the save state"),
            StateError::TooLarge => write!(f, "the save state is too large"),
        }
    }
}

impl std::error::Error for StateError {}

/// The standard reflected CRC-32 (polynomial `0xEDB88320`, init and final `0xFFFFFFFF`).
/// Identifies ROM, BIOS, save and machine states in `replay`; an identity check, not security.
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in bytes {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// What `bios` is: none (all zeros), the built-in, or a dump.
fn bios_kind(bios: &[u8]) -> u8 {
    if bios.iter().all(|&byte| byte == 0) {
        BIOS_NONE
    } else if bios == crate::BUILT_IN_BIOS {
        BIOS_BUILT_IN
    } else {
        BIOS_DUMP
    }
}

/// The `StateFile`, as bytes: `thumbnail` is a preview of the picture.
pub(crate) fn save(gba: &Gba, thumbnail: Thumbnail) -> Vec<u8> {
    let file = StateFile {
        magic: MAGIC,
        version: VERSION,
        rom_crc: crc32(gba.rom()),
        bios_kind: bios_kind(gba.bios()),
        bios_crc: crc32(gba.bios()),
        thumbnail,
        machine: gba.machine(),
    };
    let mut out = Vec::new();
    ciborium::into_writer(&file, &mut out).expect("serialising a state into a Vec can't fail");
    out
}

/// `bytes` into `gba`, or why not. Stage, verify, swap: nothing on `gba` changes until the whole
/// item has decoded and every check has passed.
pub(crate) fn load(gba: &mut Gba, bytes: &[u8]) -> Result<(), StateError> {
    if bytes.len() > MAX_STATE_BYTES {
        return Err(StateError::TooLarge);
    }
    let mut cursor = std::io::Cursor::new(bytes);
    let file: StateFile = ciborium::from_reader(&mut cursor).map_err(|_| StateError::NotAState)?;
    if cursor.position() as usize != bytes.len() {
        return Err(StateError::Trailing);
    }
    if file.magic != MAGIC {
        return Err(StateError::NotAState);
    }
    if file.version != VERSION {
        return Err(StateError::Version { found: file.version, expected: VERSION });
    }
    if file.rom_crc != crc32(gba.rom()) {
        return Err(StateError::WrongRom);
    }
    let bios = gba.bios();
    if file.bios_kind != bios_kind(bios) || file.bios_crc != crc32(bios) {
        return Err(StateError::WrongBios);
    }
    gba.restore(file.machine);
    Ok(())
}

/// Serde helpers for the state's shaped data (CBOR byte strings, and arrays too long for
/// serde's own `[T; N]` impl).
pub(crate) mod byte_slice {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(value: &Box<[u8]>, serializer: S) -> Result<S::Ok, S::Error> {
        serde_bytes::Bytes::new(value).serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Box<[u8]>, D::Error> {
        let bytes = serde_bytes::ByteBuf::deserialize(deserializer)?;
        Ok(bytes.into_vec().into_boxed_slice())
    }
}

pub(crate) mod boxed_array {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer, T: Serialize, const N: usize>(value: &Box<[T; N]>, serializer: S) -> Result<S::Ok, S::Error> {
        value.as_slice().serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>, T: Deserialize<'de>, const N: usize>(deserializer: D) -> Result<Box<[T; N]>, D::Error> {
        let items: Vec<T> = Vec::deserialize(deserializer)?;
        let array: [T; N] = items.try_into().map_err(|_| <D::Error as serde::de::Error>::custom("expected an array of the right length"))?;
        Ok(Box::new(array))
    }
}

/// As `boxed_array`, for an inline array past serde's own `[T; N]` lengths.
pub(crate) mod array {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer, T: Serialize, const N: usize>(value: &[T; N], serializer: S) -> Result<S::Ok, S::Error> {
        value.as_slice().serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>, T: Deserialize<'de>, const N: usize>(deserializer: D) -> Result<[T; N], D::Error> {
        let items: Vec<T> = Vec::deserialize(deserializer)?;
        items.try_into().map_err(|_| <D::Error as serde::de::Error>::custom("expected an array of the right length"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BUILT_IN_BIOS, BackupType, Cartridge};

    const ROM: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/roms/thumb.gba"));

    /// Everything observable about the machine, for comparing before and after.
    fn observe(gba: &Gba) -> impl PartialEq + std::fmt::Debug + use<> {
        (gba.cpu_state(), gba.ppu_state(), gba.interrupt_state(), gba.wait_state(), gba.scheduler_state(), gba.dma_state(), gba.cycles())
    }

    /// A state's CBOR item, to mutate in tests.
    fn decode(bytes: &[u8]) -> StateFile {
        ciborium::from_reader(bytes).expect("a state decodes")
    }

    fn encode(file: &StateFile) -> Vec<u8> {
        let mut bytes = Vec::new();
        ciborium::into_writer(file, &mut bytes).expect("a file encodes");
        bytes
    }

    /// A state carries a downscaled picture of the frame, readable without loading the machine.
    #[test]
    fn a_preview_round_trips_in_a_state() {
        let mut gba = Gba::with_bios(ROM.to_vec(), BUILT_IN_BIOS);
        for _ in 0..2 {
            gba.run_frame();
        }
        let bytes = gba.save_state();
        let thumbnail = Thumbnail::from_state(&bytes).expect("the state has a preview");
        assert_eq!((thumbnail.width(), thumbnail.height()), (SCREEN_WIDTH / 2, SCREEN_HEIGHT / 2));
        assert_eq!(thumbnail.pixels().count(), (SCREEN_WIDTH / 2) * (SCREEN_HEIGHT / 2));

        // The preview is metadata: the machine still loads.
        let mut loaded = Gba::with_bios(ROM.to_vec(), BUILT_IN_BIOS);
        loaded.load_state(&bytes).unwrap();
    }

    /// `save_state(load_state(bytes)) == bytes`, and the machine is the one that was saved.
    #[test]
    fn byte_round_trip() {
        let mut gba = Gba::new(ROM.to_vec());
        gba.run(50_000);
        let bytes = gba.save_state();
        let mut loaded = Gba::new(ROM.to_vec());
        loaded.load_state(&bytes).expect("a state from the same ROM and BIOS loads");
        assert_eq!(loaded.save_state(), bytes, "deterministic and symmetric");
        assert_eq!(observe(&loaded), observe(&gba));
    }

    /// The clone-free `Gba::machine_bytes` is byte-identical to `MachineState::to_bytes`.
    #[test]
    fn machine_bytes_matches_the_cloned_machine() {
        let mut gba = Gba::new(ROM.to_vec());
        gba.run(50_000);
        assert_eq!(gba.machine_bytes(), gba.machine().to_bytes(), "same fields, same order, same bytes");
    }

    /// The ROM isn't machine state: a marker only it holds never reaches the bytes.
    #[test]
    fn the_state_carries_no_rom() {
        let marker: [u8; 8] = [0xDE, 0xAD, 0xBE, 0xEF, 0x12, 0x34, 0x56, 0x78];
        let mut rom = vec![0u8; 0x1_0000];
        rom[0x100..0x108].copy_from_slice(&marker);
        let bytes = Gba::new(rom).save_state();
        assert!(!bytes.windows(marker.len()).any(|window| window == marker), "the ROM is not in the state");
    }

    /// Every refusal leaves the console exactly as it was.
    #[test]
    fn a_broken_state_is_refused_and_changes_nothing() {
        let mut gba = Gba::new(ROM.to_vec());
        gba.run(10_000);
        let good = gba.save_state();
        let before = observe(&gba);

        let mut file = decode(&good);
        file.magic = *b"XXXX";
        assert_eq!(gba.load_state(&encode(&file)), Err(StateError::NotAState), "wrong magic");

        let mut file = decode(&good);
        file.version = VERSION + 1;
        assert_eq!(gba.load_state(&encode(&file)), Err(StateError::Version { found: VERSION + 1, expected: VERSION }), "another version");

        assert_eq!(gba.load_state(&good[..good.len() - 1]), Err(StateError::NotAState), "truncated");

        let mut bad = good.clone();
        bad.push(0);
        assert_eq!(gba.load_state(&bad), Err(StateError::Trailing), "trailing bytes");

        assert_eq!(gba.load_state(&vec![0u8; 9 * 1024 * 1024]), Err(StateError::TooLarge), "oversized");

        assert_eq!(observe(&gba), before, "every refusal left the console untouched");
    }

    /// A state from another game or BIOS is refused.
    #[test]
    fn another_rom_or_bios_is_refused() {
        let state = Gba::new(ROM.to_vec()).save_state();
        assert_eq!(Gba::new(vec![0u8; 0x1_0000]).load_state(&state), Err(StateError::WrongRom));

        let state = Gba::with_bios(ROM.to_vec(), BUILT_IN_BIOS).save_state();
        assert_eq!(Gba::new(ROM.to_vec()).load_state(&state), Err(StateError::WrongBios));
    }

    /// The backup type is the ROM's (or the host's), not the state's: a state made when
    /// detection got it wrong (here, forced to no chip) must not take a working console's chip
    /// away, or a later save is silently lost.
    #[test]
    fn a_states_backup_type_does_not_replace_the_roms() {
        let mut rom = vec![0u8; 0x200];
        rom[0x100..0x10c].copy_from_slice(b"SRAM_V113\0\0\0");
        // A state recorded by a console told (wrongly) the cart has no backup.
        let no_chip = Gba::new(Cartridge::new(rom.clone()).with_backup_type(BackupType::None)).save_state();
        // A console that detects the SRAM, as it should.
        let mut console = Gba::new(rom);
        assert_eq!(console.save().map(<[u8]>::len), Some(32 * 1024), "detected");
        console.load_state(&no_chip).expect("the same ROM");
        assert_eq!(console.backup_state().kind, BackupType::Sram, "the console keeps its detected chip");
        assert_eq!(console.save().map(<[u8]>::len), Some(32 * 1024), "and can still save");
    }

    /// A loaded state's chip is overallocated to the console's larger size, not cut.
    #[test]
    fn a_state_chip_is_overallocated_to_the_console_size() {
        let rom = vec![0u8; 0x200]; // no ID string: the host overrides the type
        let mut marked = vec![0xFF; 64 * 1024];
        marked[0] = 0x5A;
        let small = Gba::new(Cartridge::new(rom.clone()).with_backup_type(BackupType::Flash64K).with_save(&marked)).save_state();
        let mut console = Gba::new(Cartridge::new(rom).with_backup_type(BackupType::Flash128K));
        assert_eq!(console.save().map(<[u8]>::len), Some(128 * 1024));

        console.load_state(&small).expect("the same ROM");
        assert_eq!(console.backup_state().kind, BackupType::Flash128K, "the larger chip is kept");
        let save = console.save().unwrap();
        assert_eq!(save.len(), 128 * 1024);
        assert_eq!(save[0], 0x5A, "the contents travel");
    }
}
