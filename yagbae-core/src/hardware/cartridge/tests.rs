use super::*;

/// A 512-byte ROM of zeros with `id` at `offset`.
fn rom_with(id: &[u8], offset: usize) -> Vec<u8> {
    let mut rom = vec![0; 512];
    rom[offset..][..id.len()].copy_from_slice(id);
    rom
}

fn sram() -> Cartridge {
    Cartridge::default().with_backup_type(BackupType::Sram)
}

mod detection {
    use super::*;

    #[test]
    fn each_id_string_names_its_chip() {
        let cases = [
            (&b"EEPROM_V124"[..], BackupType::Eeprom),
            (b"SRAM_V113", BackupType::Sram),
            // Fire Emblem's ID: a distinct library variant that is also SRAM.
            (b"SRAM_F_V103", BackupType::Sram),
            (b"FLASH_V126", BackupType::Flash64K),
            (b"FLASH512_V131", BackupType::Flash64K),
            (b"FLASH1M_V103", BackupType::Flash128K),
        ];
        for (id, kind) in cases {
            assert_eq!(Cartridge::new(rom_with(id, 0x100)).backup_type(), kind, "{}", id.escape_ascii());
        }
    }

    #[test]
    fn sram_f_is_sram() {
        // A distinct library variant (Fire Emblem's `SRAM_F_V103`), still the 32 KB SRAM chip.
        let cartridge = Cartridge::new(rom_with(b"SRAM_F_V103", 0x100));
        assert_eq!(cartridge.backup_type(), BackupType::Sram);
        assert_eq!(cartridge.save().unwrap().len(), 32 * KB as usize);
    }

    #[test]
    fn only_at_a_word_aligned_offset() {
        assert_eq!(Cartridge::new(rom_with(b"SRAM_V113", 0x102)).backup_type(), BackupType::None);
    }

    #[test]
    fn at_the_very_end() {
        assert_eq!(Cartridge::new(rom_with(b"SRAM_V", 512 - 8)).backup_type(), BackupType::Sram);
    }

    #[test]
    fn no_id_is_no_backup() {
        let cartridge = Cartridge::new(vec![0; 512]);
        assert_eq!(cartridge.backup_type(), BackupType::None);
        assert_eq!(cartridge.save(), None);
    }

    #[test]
    fn the_host_overrides_it() {
        let cartridge = Cartridge::new(rom_with(b"SRAM_V113", 0x100)).with_backup_type(BackupType::None);
        assert_eq!(cartridge.backup_type(), BackupType::None);
        assert_eq!(cartridge.save(), None);
    }
}

mod sram {
    use super::*;

    /// New SRAM reads `FF` (jsmolka's `save/sram.asm`, "uninitialized memory").
    #[test]
    fn is_32_kb_and_starts_ff() {
        assert_eq!(sram().save(), Some(&[0xFF; 32 * 1024][..]));
    }

    #[test]
    fn the_64_kb_area_sees_it_twice() {
        let mut cartridge = sram();
        cartridge.store_backup(0x8005, 0x77u8);
        assert_eq!(cartridge.load_backup::<u8>(0x0005), 0x77, "written through the mirror");
        cartridge.store_backup(0x0006, 0x88u8);
        assert_eq!(cartridge.load_backup::<u8>(0x8006), 0x88, "read through the mirror");
    }

    #[test]
    fn a_short_save_is_padded() {
        let cartridge = sram().with_save(&[1, 2, 3]);
        assert_eq!(cartridge.load_backup::<u8>(1), 2);
        let save = cartridge.save().unwrap();
        assert_eq!((save.len(), &save[..4]), (32 * 1024, &[1, 2, 3, 0xFF][..]));
    }

    #[test]
    fn a_long_save_is_cut() {
        let mut file = vec![0xAB; 32 * 1024];
        file.extend([0xCD; 32 * 1024]);
        assert_eq!(sram().with_save(&file).save(), Some(&[0xAB; 32 * 1024][..]));
    }

    #[test]
    fn a_write_changes_the_save_once() {
        let mut cartridge = sram();
        assert!(!cartridge.take_save_changed(), "nothing yet");
        let _: u8 = cartridge.load_backup(0);
        assert!(!cartridge.take_save_changed(), "a read isn't a change");
        cartridge.store_backup(0, 0x12u8);
        assert!(cartridge.take_save_changed());
        assert!(!cartridge.take_save_changed(), "already reported");
        assert_eq!(cartridge.save().unwrap()[0], 0x12);
    }
}

mod no_backup {
    use super::*;

    #[test]
    fn reads_ff_and_ignores_writes() {
        let mut cartridge = Cartridge::default();
        cartridge.store_backup(0, 0x12u8);
        assert_eq!(cartridge.load_backup::<u16>(0), 0xFFFF);
        assert!(!cartridge.take_save_changed());
    }

    /// Each type's save file size: `None` without a backup, or for EEPROM of unknown size.
    #[test]
    fn every_backup_types_save_size() {
        let cases = [
            (BackupType::None, None),
            (BackupType::Sram, Some(32 * 1024)),
            (BackupType::Flash64K, Some(64 * 1024)),
            (BackupType::Flash128K, Some(128 * 1024)),
            (BackupType::Eeprom512, Some(512)),
            (BackupType::Eeprom8K, Some(8 * 1024)),
            (BackupType::Eeprom, None),
        ];
        for (kind, size) in cases {
            assert_eq!(Cartridge::default().with_backup_type(kind).save().map(<[u8]>::len), size, "{kind:?}");
        }
    }
}

/// Where EEPROM is: the third ROM window's upper half, or its last 256 bytes past a 16 MB ROM.
mod eeprom {
    use super::*;

    const MB: u32 = 1024 * 1024;

    /// A read at `offset` in `window`, as the bus makes it.
    fn read(cartridge: &mut Cartridge, window: RomWindow, offset: u32) -> u16 {
        let value = cartridge.load_rom(window, offset, 0);
        cartridge.after_read(window, offset);
        value
    }

    /// (window, offset, whether it's EEPROM), for a ROM of `rom_size` zeros. EEPROM shows 1
    /// (ready); otherwise the ROM, or past it the floating value, offset / 2.
    fn check(rom_size: usize, cases: &[(RomWindow, u32, bool)]) {
        let mut cartridge = Cartridge::new(vec![0; rom_size]).with_backup_type(BackupType::Eeprom);
        for &(window, offset, eeprom) in cases {
            let expected = match eeprom {
                true => 1,
                false if (offset as usize) < rom_size => 0,
                false => (offset / 2) as u16,
            };
            assert_eq!(read(&mut cartridge, window, offset), expected, "{window:?} {offset:#x}, {rom_size:#x}-byte ROM");
        }
    }

    #[test]
    fn with_a_rom_up_to_16_mb_the_upper_half_of_the_third_window() {
        check(
            MB as usize,
            &[
                (RomWindow::Ws2, 16 * MB, true),
                (RomWindow::Ws2, 32 * MB - 2, true),
                (RomWindow::Ws2, 16 * MB - 2, false),
                (RomWindow::Ws0, 16 * MB, false),
                (RomWindow::Ws1, 16 * MB, false),
            ],
        );
        check(16 * MB as usize, &[(RomWindow::Ws2, 16 * MB - 2, false), (RomWindow::Ws2, 16 * MB, true)]);
    }

    #[test]
    fn with_a_larger_rom_only_its_last_256_bytes() {
        check(16 * MB as usize + 4, &[(RomWindow::Ws2, 32 * MB - 256, true), (RomWindow::Ws2, 32 * MB - 258, false), (RomWindow::Ws2, 16 * MB + 4, false)]);
    }

    #[test]
    fn a_write_command_changes_the_save() {
        let mut cartridge = Cartridge::default().with_backup_type(BackupType::Eeprom512);
        let command = [[1, 0].as_slice(), &[0; 6], &[0; 64], &[0]].concat(); // zeros to block 0
        for bit in command {
            cartridge.store_rom(RomWindow::Ws2, 16 * MB, bit as u16, 0);
        }
        assert!(!cartridge.take_save_changed(), "not run yet");
        read(&mut cartridge, RomWindow::Ws2, 16 * MB);
        assert!(cartridge.take_save_changed());
        assert_eq!(cartridge.save().unwrap()[..9], [0, 0, 0, 0, 0, 0, 0, 0, 0xFF]);
    }

    #[test]
    fn no_save_until_its_size_is_known() {
        assert_eq!(Cartridge::default().with_backup_type(BackupType::Eeprom).with_save(&[1]).save(), None);
        assert_eq!(Cartridge::default().with_backup_type(BackupType::Eeprom8K).save().map(<[u8]>::len), Some(8192));
    }

    #[test]
    fn the_save_area_has_no_chip() {
        let cartridge = Cartridge::default().with_backup_type(BackupType::Eeprom512);
        assert_eq!(cartridge.load_backup::<u8>(0), 0xFF);
    }
}

/// The backup's snapshot: the type, the save file's size, and the chip.
mod state {
    use super::*;
    use crate::state::{AddressWidth, ChipState};

    #[test]
    fn each_type() {
        let state = |kind| Cartridge::default().with_backup_type(kind).state(0);
        assert_eq!((state(BackupType::None).size, state(BackupType::None).chip), (None, ChipState::None));
        assert_eq!((state(BackupType::Sram).size, state(BackupType::Sram).chip), (Some(32 * 1024), ChipState::Sram));
        assert!(matches!(state(BackupType::Flash128K).chip, ChipState::Flash(flash) if flash.id == 0x1362));
        assert!(matches!(state(BackupType::Eeprom8K).chip, ChipState::Eeprom(eeprom) if eeprom.width == Some(AddressWidth::Fourteen)));
        assert_eq!(state(BackupType::Eeprom).kind, BackupType::Eeprom);
    }

    /// EEPROM's busy, as of the time asked about.
    #[test]
    fn eeprom_busy_as_of_now() {
        const EEPROM: u32 = 16 * 1024 * 1024;
        let mut cartridge = Cartridge::default().with_backup_type(BackupType::Eeprom512);
        for bit in [[1, 0].as_slice(), &[0; 6], &[0; 64], &[0]].concat() {
            cartridge.store_rom(RomWindow::Ws2, EEPROM, bit as u16, 0);
        }
        cartridge.load_rom::<u16>(RomWindow::Ws2, EEPROM, 0);
        cartridge.after_read(RomWindow::Ws2, EEPROM);
        let busy = |now| matches!(cartridge.state(now).chip, ChipState::Eeprom(eeprom) if eeprom.busy);
        assert_eq!([busy(BUSY_CYCLES - 1), busy(BUSY_CYCLES)], [true, false]);
    }

    /// It shows `save_changed` without clearing it.
    #[test]
    fn save_changed_is_left_for_the_host() {
        let mut cartridge = sram();
        cartridge.store_backup(0, 1u8);
        assert!(cartridge.state(0).save_changed);
        assert!(cartridge.state(0).save_changed, "still");
        assert!(cartridge.take_save_changed());
        assert!(!cartridge.state(0).save_changed);
    }

    /// A loaded state's chip yields to the console's type; its contents travel only when the
    /// types agree (the stale-detection case, and each direction).
    #[test]
    fn keep_console_backup() {
        let console = sram();

        // The state has no chip (recorded before the SRAM_F_V detection fix): the console's
        // fresh SRAM takes its place.
        let mut state = Save::default();
        state.keep_console_backup(&console.save);
        assert_eq!(state.kind, BackupType::Sram);
        assert_eq!(state.contents().map(<[u8]>::len), Some(32 * 1024), "a fresh SRAM, not no chip");

        // The same type: the state's chip and its contents are kept.
        let mut loaded = Save::new(BackupType::Sram, &[1, 2, 3], None);
        loaded.keep_console_backup(&console.save);
        assert_eq!(loaded.contents().map(|bytes| &bytes[..3]), Some(&[1, 2, 3][..]), "contents survive");

        // The other direction: a console with no chip keeps none, whatever the state held.
        let none = Cartridge::default();
        let mut loaded = Save::new(BackupType::Sram, &[1, 2, 3], None);
        loaded.keep_console_backup(&none.save);
        assert_eq!(loaded.kind, BackupType::None);
        assert_eq!(loaded.contents(), None);
    }

    /// A same-family size mismatch keeps the larger chip, seeded with the state's bytes, so a
    /// save is never truncated (the conservative overallocation).
    #[test]
    fn keep_console_backup_overallocates_the_chip() {
        // A 128 KB state into a 64 KB console: the larger chip and both banks survive.
        let mut marked = vec![0xFF; 128 * 1024];
        marked[0] = 0x11;
        marked[64 * 1024] = 0x22;
        let console = Cartridge::default().with_backup_type(BackupType::Flash64K);
        let mut state = Save::new(BackupType::Flash128K, &marked, None);
        state.keep_console_backup(&console.save);
        assert_eq!(state.kind, BackupType::Flash128K, "overallocated to the larger chip");
        let contents = state.contents().unwrap();
        assert_eq!(contents.len(), 128 * 1024);
        assert_eq!((contents[0], contents[64 * 1024]), (0x11, 0x22), "both banks travel");

        // A 64 KB state into a 128 KB console: the lower bank travels, the rest is erased.
        let mut marked = vec![0xFF; 64 * 1024];
        marked[0] = 0x33;
        let console = Cartridge::default().with_backup_type(BackupType::Flash128K);
        let mut state = Save::new(BackupType::Flash64K, &marked, None);
        state.keep_console_backup(&console.save);
        assert_eq!(state.kind, BackupType::Flash128K);
        let contents = state.contents().unwrap();
        assert_eq!(contents.len(), 128 * 1024);
        assert_eq!(contents[0], 0x33, "the lower bank travels");
    }

    /// EEPROM: the 8 KB storage always travels; the width is the console's when it named one,
    /// else the state's.
    #[test]
    fn keep_console_backup_reconciles_the_eeprom_width() {
        // The console's explicit width wins; the 8 KB storage holds the state's bytes.
        let console = Cartridge::default().with_backup_type(BackupType::Eeprom8K);
        let mut state = Save::new(BackupType::Eeprom512, &[0xAB; 512], None);
        state.keep_console_backup(&console.save);
        assert_eq!(state.kind, BackupType::Eeprom8K);
        assert_eq!(state.contents().unwrap().len(), 8 * 1024);
        assert_eq!(state.contents().unwrap()[0], 0xAB);

        // The console leaves the width to be inferred: the state's known width is kept.
        let console = Cartridge::default().with_backup_type(BackupType::Eeprom);
        let mut state = Save::new(BackupType::Eeprom8K, &[0xCD; 8 * 1024], None);
        state.keep_console_backup(&console.save);
        assert_eq!(state.kind, BackupType::Eeprom8K, "the known width is kept");
        assert_eq!(state.contents().unwrap()[0], 0xCD);
    }

    /// The clock's presence is the console's; its time travels only when both have one.
    #[test]
    fn keep_console_backup_reconciles_the_clock() {
        let start = DateTime { year: 2026, month: 1, day: 1, hour: 0, minute: 0, second: 0 };
        let clock = || Some(Gpio::new(Rtc::new(start, RtcSettings::default())));

        // A console without a clock drops the state's.
        let console = sram();
        let mut state = Save::new(BackupType::None, &[], clock());
        state.keep_console_backup(&console.save);
        assert!(state.gpio.is_none(), "the console has no clock");

        // A console with a clock keeps the state's.
        let mut console = sram();
        console.save.gpio = clock();
        let mut state = Save::new(BackupType::None, &[], clock());
        state.keep_console_backup(&console.save);
        assert!(state.gpio.is_some(), "the state's clock travels");

        // A state with no clock keeps the console's.
        let mut state = Save::default();
        state.keep_console_backup(&console.save);
        assert!(state.gpio.is_some(), "the console's clock stays");
    }
}

/// The GPIO port at ROM `C4`–`C9`, with the RTC behind it, on carts the host says have one.
mod rtc {
    use super::*;

    const START: DateTime = DateTime { year: 2024, month: 2, day: 29, hour: 13, minute: 45, second: 30 };

    /// A 256-byte ROM of `AB`s with an RTC.
    fn with_rtc() -> Cartridge {
        Cartridge::new(vec![0xAB; 256]).with_rtc(START, RtcSettings::default())
    }

    #[test]
    fn only_when_the_host_says() {
        let mut plain = Cartridge::new(vec![0xAB; 256]);
        plain.store_rom(RomWindow::Ws0, 0xC8, 1u16, 0);
        assert_eq!(plain.load_rom::<u16>(RomWindow::Ws0, 0xC8, 0), 0xABAB, "no port: ROM");
        assert_eq!(plain.rtc_settings(), None);
        assert_eq!(with_rtc().rtc_settings(), Some(RtcSettings::default()));
    }

    /// Write-only, reads show the ROM; once readable, the port, in every window. Wider reads
    /// mix the port's bytes with the ROM's next to it.
    #[test]
    fn the_port_over_the_rom() {
        let mut cartridge = with_rtc();
        cartridge.store_rom(RomWindow::Ws0, 0xC6, 0b0101u16, 0);
        assert_eq!(cartridge.load_rom::<u16>(RomWindow::Ws0, 0xC6, 0), 0xABAB, "write-only");
        cartridge.store_rom(RomWindow::Ws2, 0xC8, 1u16, 0);
        for window in [RomWindow::Ws0, RomWindow::Ws1, RomWindow::Ws2] {
            assert_eq!(cartridge.load_rom::<u32>(window, 0xC4, 0), 0x0005_0000, "{window:?}: data, direction");
            assert_eq!(cartridge.load_rom::<u32>(window, 0xC8, 0), 0xABAB_0001, "{window:?}: control, then ROM");
            assert_eq!(cartridge.load_rom::<u8>(window, 0xC6, 0), 0x05, "{window:?}");
            assert_eq!(cartridge.load_rom::<u32>(window, 0xC0, 0), 0xABAB_ABAB, "{window:?}: next to it");
        }
    }

    /// A word write is both halfwords: data and direction.
    #[test]
    fn a_word_write_sets_two_registers() {
        let mut cartridge = with_rtc();
        cartridge.store_rom(RomWindow::Ws0, 0xC8, 1u16, 0);
        cartridge.store_rom(RomWindow::Ws0, 0xC4, 0x0005_0005u32, 0);
        assert_eq!(cartridge.load_rom::<u32>(RomWindow::Ws0, 0xC4, 0), 0x0005_0005);
    }

    #[cfg(not(feature = "strict"))]
    #[test]
    fn byte_writes_are_ignored() {
        let mut cartridge = with_rtc();
        cartridge.store_rom(RomWindow::Ws0, 0xC8, 1u8, 0);
        assert_eq!(cartridge.load_rom::<u16>(RomWindow::Ws0, 0xC8, 0), 0xABAB, "still write-only");
    }

    #[cfg(feature = "strict")]
    #[test]
    #[should_panic(expected = "byte write to the GPIO port")]
    fn a_byte_write_is_a_strict_violation() {
        with_rtc().store_rom(RomWindow::Ws0, 0xC8, 1u8, 0);
    }

    /// The game setting the clock is something new to save; reading it isn't.
    #[test]
    fn setting_the_clock_changes_the_save() {
        const SCK: u16 = 1;
        const SIO: u16 = 2;
        const CS: u16 = 4;
        let mut cartridge = with_rtc();
        let mut port = |offset: u32, value: u16| cartridge.store_rom(RomWindow::Ws0, offset, value, 0);
        port(0xC6, SCK | SIO | CS);
        port(0xC4, SCK);
        port(0xC4, SCK | CS);
        for byte in [0x46u8, 0x00] {
            // write the control register: 12-hour mode
            for bit in 0..8 {
                let sio = if byte >> bit & 1 != 0 { SIO } else { 0 };
                port(0xC4, CS | sio);
                port(0xC4, CS | SCK | sio);
            }
        }
        port(0xC4, SCK);
        assert!(cartridge.take_save_changed());
        assert_eq!(cartridge.rtc_settings().map(|settings| settings.control), Some(0x00));
    }
}

/// Each backup type by its lowercase name.
#[test]
fn backup_types_by_name() {
    use serde::Deserialize;
    use serde::de::IntoDeserializer;
    use serde::de::value::{Error, StrDeserializer};
    let names = [
        ("none", BackupType::None),
        ("sram", BackupType::Sram),
        ("flash64k", BackupType::Flash64K),
        ("flash128k", BackupType::Flash128K),
        ("eeprom512", BackupType::Eeprom512),
        ("eeprom8k", BackupType::Eeprom8K),
        ("eeprom", BackupType::Eeprom),
    ];
    for (name, kind) in names {
        let named: StrDeserializer<Error> = name.into_deserializer();
        assert_eq!(BackupType::deserialize(named), Ok(kind), "{name}");
    }
    let unknown: StrDeserializer<Error> = "flash".into_deserializer();
    assert!(BackupType::deserialize(unknown).is_err());
}

/// A ROM longer than the addressable 32 MB is truncated rather than panicking; the extra bytes
/// can't be read anyway.
#[test]
fn an_oversized_rom_is_truncated_not_a_panic() {
    let (rom, _) = Cartridge::new(vec![0xAB; MAX_ROM_SIZE as usize + 1]).into_parts();
    assert_eq!(rom.len(), MAX_ROM_SIZE as usize);
}
