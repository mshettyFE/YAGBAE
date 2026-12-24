//! Wave RAM's window (which bank the CPU reaches) and the played-range rotation.

use super::*;
use crate::hardware::io::ByteMask;

/// One bank, bank 0 playing: the window reaches bank 1.
const PLAY0: WaveMode = WaveMode { enabled: true, two_banks: false, play_bank: 0 };

/// Fill bank `bank`'s four words through the window (which reaches the bank that isn't playing).
fn fill(ram: &mut WaveRam, bank: usize, seed: u16) {
    let mode = WaveMode { play_bank: 1 - bank, ..PLAY0 };
    for i in 0..BANK_WORDS as u32 {
        ram.write(WAVE_FIRST + i * 4, seed.wrapping_add(i as u16), ByteMask::Both, mode);
        ram.write(WAVE_FIRST + i * 4 + 2, seed.wrapping_add(0x1111 + i as u16), ByteMask::Both, mode);
    }
}

/// The window reaches the bank the played bank doesn't select, and back.
#[test]
fn the_window_reaches_the_opposite_bank() {
    let mut ram = WaveRam::default();
    let play1 = WaveMode { play_bank: 1, ..PLAY0 };
    ram.write(WAVE_FIRST, 0x1111, ByteMask::Both, PLAY0); // window -> bank 1
    assert_eq!(ram.read(WAVE_FIRST, play1), 0, "bank 0 is untouched");
    ram.write(WAVE_FIRST, 0x2222, ByteMask::Both, play1); // window -> bank 0
    assert_eq!(ram.read(WAVE_FIRST, PLAY0), 0x1111);
    assert_eq!(ram.read(WAVE_FIRST, play1), 0x2222);
}

/// While the master enable is clear the CPU reaches bank 1, whatever the select says: disabling
/// clears `SOUND3CNT_L` (bit 6 → 0), so the select points at bank 0 and the CPU sees bank 1.
#[test]
fn the_window_reaches_bank_1_while_sound_is_off() {
    let off = WaveMode { enabled: false, two_banks: false, play_bank: 0 };
    let mut ram = WaveRam::default();
    ram.write(WAVE_FIRST, 0xABCD, ByteMask::Both, off); // off -> bank 1
    assert_eq!(ram.read(WAVE_FIRST, PLAY0), 0xABCD, "enabled with play_bank 0 reaches bank 1 too");
}

/// A read/write reaches a halfword lane of the accessed bank; a byte write touches one byte.
#[test]
fn halfwords_and_bytes_land_in_the_window() {
    let mut ram = WaveRam::default();
    ram.write(WAVE_FIRST, 0x1234, ByteMask::Both, PLAY0);
    ram.write(WAVE_FIRST + 2, 0x5678, ByteMask::Both, PLAY0);
    assert_eq!(ram.read(WAVE_FIRST, PLAY0), 0x1234);
    assert_eq!(ram.read(WAVE_FIRST + 2, PLAY0), 0x5678);
    ram.write(WAVE_FIRST, 0x00FF, ByteMask::Low, PLAY0);
    assert_eq!(ram.read(WAVE_FIRST, PLAY0), 0x12FF);
    ram.write(WAVE_FIRST, 0xAB00, ByteMask::High, PLAY0);
    assert_eq!(ram.read(WAVE_FIRST, PLAY0), 0xABFF);
}

/// One bank is 32 digits: a full turn returns it to where it started, a partial turn moves it.
#[test]
fn one_bank_rotates_a_full_circle() {
    let mut ram = WaveRam::default();
    fill(&mut ram, 0, 0x0123);
    let before = ram.words;

    let play = WaveMode { play_bank: 0, ..PLAY0 };
    for _ in 0..32 {
        let _ = ram.next_digit(play);
    }
    assert_eq!(ram.words, before, "32 digits return bank 0");

    for _ in 0..8 {
        let _ = ram.next_digit(play);
    }
    assert_ne!(ram.words, before, "an eighth of a turn moved bank 0");
}

/// Two banks are 64 digits, rotated as one register.
#[test]
fn two_banks_rotate_a_full_circle() {
    let mut ram = WaveRam::default();
    fill(&mut ram, 0, 0x0123);
    fill(&mut ram, 1, 0x89AB);
    let before = ram.words;

    let play = WaveMode { enabled: true, two_banks: true, play_bank: 0 };
    for _ in 0..64 {
        let _ = ram.next_digit(play);
    }
    assert_eq!(ram.words, before, "64 digits return both banks");
}

/// In one-bank mode, rotating the played bank leaves the other bank alone.
#[test]
fn one_bank_rotation_leaves_the_other_bank_alone() {
    let mut ram = WaveRam::default();
    fill(&mut ram, 0, 0x0123);
    fill(&mut ram, 1, 0x89AB);
    let bank0 = ram.words[0];
    let bank1 = ram.words[BANK_WORDS..].to_vec();

    let play = WaveMode { play_bank: 0, ..PLAY0 };
    for _ in 0..8 {
        let _ = ram.next_digit(play);
    }
    assert_ne!(ram.words[0], bank0, "bank 0 rotated");
    assert_eq!(&ram.words[BANK_WORDS..], bank1.as_slice(), "bank 1 untouched");
}
