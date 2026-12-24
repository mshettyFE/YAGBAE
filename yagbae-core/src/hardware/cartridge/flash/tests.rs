use super::*;

const KB64: usize = 64 * 1024;

/// `[5555] = AA`, `[2AAA] = 55`, then `command` at `address`. Returns whether that last
/// write changed the contents.
fn command_at(flash: &mut Flash, address: u32, command: u8) -> bool {
    flash.write(0x5555, 0xAA);
    flash.write(0x2AAA, 0x55);
    flash.write(address, command)
}

/// A command at `5555`.
fn command(flash: &mut Flash, command: u8) -> bool {
    command_at(flash, 0x5555, command)
}

/// The write-byte command, then `value` at `offset`. Returns whether the contents changed.
fn write_byte(flash: &mut Flash, offset: u32, value: u8) -> bool {
    command(flash, 0xA0);
    flash.write(offset, value)
}

fn select_bank(flash: &mut Flash, bank: u8) {
    command(flash, 0xB0);
    flash.write(0x0000, bank);
}

#[test]
fn a_new_chip_is_erased() {
    assert_eq!(Flash::new(FlashSize::K64, &[]).contents(), &[0xFF; KB64][..]);
    assert_eq!(Flash::new(FlashSize::K128, &[]).contents(), &[0xFF; 2 * KB64][..]);
}

/// "dev=[E000001h], man=[E000000h]", until ID mode is left.
#[test]
fn id_mode_shows_the_chip() {
    // (size, manufacturer, device): Panasonic 1B32h, Sanyo 1362h.
    for (size, manufacturer, device) in [(FlashSize::K64, 0x32, 0x1B), (FlashSize::K128, 0x62, 0x13)] {
        let mut flash = Flash::new(size, &[0x11, 0x22, 0x33]);
        command(&mut flash, 0x90);
        assert_eq!([flash.read(0), flash.read(1), flash.read(2)], [manufacturer, device, 0x33], "{size:?}");
        command(&mut flash, 0xF0);
        assert_eq!([flash.read(0), flash.read(1)], [0x11, 0x22], "{size:?}: left");
    }
}

#[test]
fn a_byte_written() {
    let mut flash = Flash::new(FlashSize::K64, &[]);
    assert!(write_byte(&mut flash, 0x1234, 0x5A));
    assert_eq!(flash.read(0x1234), 0x5A);
    assert_eq!(flash.contents()[0x1234], 0x5A);
}

/// Writing can only clear bits.
#[test]
fn a_write_to_an_unerased_byte_ands() {
    let mut save = vec![0xFF; KB64];
    save[0x10] = 0xF0;
    let mut flash = Flash::new(FlashSize::K64, &save);
    write_byte(&mut flash, 0x10, 0x3C);
    assert_eq!(flash.read(0x10), 0x30);
}

/// Sector n is `n000`–`nFFF`, and only it.
#[test]
fn a_sector_erase() {
    let mut flash = Flash::new(FlashSize::K64, &[0; KB64]);
    command(&mut flash, 0x80);
    assert!(command_at(&mut flash, 0x3000, 0x30));
    let read = [0x2FFF, 0x3000, 0x3FFF, 0x4000].map(|offset| flash.read(offset));
    assert_eq!(read, [0x00, 0xFF, 0xFF, 0x00]);
}

#[test]
fn a_chip_erase_clears_every_bank() {
    let mut flash = Flash::new(FlashSize::K128, &[0; 2 * KB64]);
    command(&mut flash, 0x80);
    assert!(command(&mut flash, 0x10));
    assert_eq!(flash.contents(), &[0xFF; 2 * KB64][..]);
}

/// 128 KB: the area shows the selected 64 KB bank, for reads and writes.
#[test]
fn banks() {
    let mut save = vec![0xFF; 2 * KB64];
    save[KB64 + 0x20] = 0x77;
    let mut flash = Flash::new(FlashSize::K128, &save);
    assert_eq!(flash.read(0x20), 0xFF, "bank 0 at first");
    select_bank(&mut flash, 1);
    assert_eq!(flash.read(0x20), 0x77);
    write_byte(&mut flash, 0x21, 0x12);
    select_bank(&mut flash, 0);
    assert_eq!(flash.read(0x21), 0xFF);
    assert_eq!(flash.contents()[KB64 + 0x21], 0x12, "bank 1 follows bank 0 in the save");
}

#[test]
fn only_writes_and_erases_change_the_contents() {
    let mut flash = Flash::new(FlashSize::K128, &[]);
    assert!(!command(&mut flash, 0x90), "ID mode");
    select_bank(&mut flash, 1);
    assert!(write_byte(&mut flash, 0, 0));
}

#[test]
fn a_save_is_padded_or_cut() {
    assert_eq!(Flash::new(FlashSize::K64, &[1, 2]).contents()[..3], [1, 2, 0xFF]);
    assert_eq!(Flash::new(FlashSize::K64, &[7; 2 * KB64]).contents(), &[7; KB64][..]);
}

/// Macronix's "force end of write/erase command": alone, `[5555] = F0` is no error.
#[test]
fn a_lone_terminate_is_accepted() {
    let mut flash = Flash::new(FlashSize::K64, &[]);
    flash.write(0x5555, 0xAA);
    flash.write(0x5555, 0xF0);
    flash.write(0x5555, 0xF0);
    assert!(write_byte(&mut flash, 0, 0x42), "and the next command works");
}

/// One `unexpected_writes` case: a label, a chip size, and its writes.
type WriteCase = (&'static str, FlashSize, Vec<(u32, u8)>);

/// Writes whose last no command expects, on a chip of the given size.
fn unexpected_writes() -> [WriteCase; 6] {
    let unlock = |command: u8| vec![(0x5555, 0xAA), (0x2AAA, 0x55), (0x5555, command)];
    [
        ("data, as if SRAM", FlashSize::K64, vec![(0x10, 0x00)]),
        ("a broken unlock", FlashSize::K64, vec![(0x5555, 0xAA), (0x2AAB, 0x55)]),
        ("an unknown command", FlashSize::K64, unlock(0x42)),
        ("a misaligned sector", FlashSize::K64, [unlock(0x80), vec![(0x5555, 0xAA), (0x2AAA, 0x55), (0x0010, 0x30)]].concat()),
        ("bank 1 on 64 KB", FlashSize::K64, [unlock(0xB0), vec![(0x0000, 0x01)]].concat()),
        ("a bank number not at 0", FlashSize::K128, [unlock(0xB0), vec![(0x0001, 0x01)]].concat()),
    ]
}

/// Ignored, and the chip waits for a new command.
#[cfg(not(feature = "strict"))]
#[test]
fn an_unexpected_write_is_ignored() {
    for (name, size, writes) in unexpected_writes() {
        let mut flash = Flash::new(size, &[]);
        for (offset, value) in writes {
            assert!(!flash.write(offset, value), "{name}");
        }
        assert_eq!(flash.bank, 0, "{name}");
        assert!(flash.contents().iter().all(|&byte| byte == 0xFF), "{name}");
        assert!(write_byte(&mut flash, 0x20, 0x00), "{name}: the next command works");
        assert_eq!(flash.contents()[0x20], 0x00, "{name}: in bank 0");
    }
}

#[cfg(feature = "strict")]
#[test]
fn an_unexpected_write_is_a_strict_violation() {
    for (name, size, writes) in unexpected_writes() {
        let (last, before) = writes.split_last().unwrap();
        let mut flash = Flash::new(size, &[]);
        for &(offset, value) in before {
            flash.write(offset, value);
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| flash.write(last.0, last.1)));
        assert!(result.is_err(), "{name}");
    }
}

/// The snapshot follows a command step by step.
#[test]
fn the_state_shows_each_step() {
    let mut flash = Flash::new(FlashSize::K128, &[]);
    let steps = [
        ((0x5555, 0xAA), FlashStep::Unlocking { erase: false }),
        ((0x2AAA, 0x55), FlashStep::Unlocked { erase: false }),
        ((0x5555, 0x80), FlashStep::Erasing),
        ((0x5555, 0xAA), FlashStep::Unlocking { erase: true }),
        ((0x2AAA, 0x55), FlashStep::Unlocked { erase: true }),
        ((0x1000, 0x30), FlashStep::Ready),
        ((0x5555, 0xAA), FlashStep::Unlocking { erase: false }),
        ((0x2AAA, 0x55), FlashStep::Unlocked { erase: false }),
        ((0x5555, 0xA0), FlashStep::WritingByte),
        ((0x0000, 0x00), FlashStep::Ready),
        ((0x5555, 0xAA), FlashStep::Unlocking { erase: false }),
        ((0x2AAA, 0x55), FlashStep::Unlocked { erase: false }),
        ((0x5555, 0xB0), FlashStep::SelectingBank),
    ];
    for ((offset, value), step) in steps {
        flash.write(offset, value);
        assert_eq!(flash.state().step, step, "after {value:#04x} at {offset:#06x}");
    }
}

#[test]
fn the_state_shows_id_mode_the_bank_and_the_chip() {
    let mut flash = Flash::new(FlashSize::K128, &[]);
    let state = flash.state();
    assert_eq!((state.id_mode, state.bank, state.id), (false, 0, 0x1362));
    command(&mut flash, 0x90);
    select_bank(&mut flash, 1);
    let state = flash.state();
    assert_eq!((state.id_mode, state.bank), (true, 1));
}
