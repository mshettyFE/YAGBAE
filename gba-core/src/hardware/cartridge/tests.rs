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
            (b"FLASH_V126", BackupType::Flash64K),
            (b"FLASH512_V131", BackupType::Flash64K),
            (b"FLASH1M_V103", BackupType::Flash128K),
        ];
        for (id, kind) in cases {
            assert_eq!(Cartridge::new(rom_with(id, 0x100)).backup_type(), kind, "{}", id.escape_ascii());
        }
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

    #[test]
    fn is_32_kb_and_starts_cleared() {
        assert_eq!(sram().save(), Some(&[0; 32 * 1024][..]));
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
        assert_eq!((save.len(), &save[..4]), (32 * 1024, &[1, 2, 3, 0][..]));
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
        check(MB as usize, &[
            (RomWindow::Ws2, 16 * MB, true),
            (RomWindow::Ws2, 32 * MB - 2, true),
            (RomWindow::Ws2, 16 * MB - 2, false),
            (RomWindow::Ws0, 16 * MB, false),
            (RomWindow::Ws1, 16 * MB, false),
        ]);
        check(16 * MB as usize, &[(RomWindow::Ws2, 16 * MB - 2, false), (RomWindow::Ws2, 16 * MB, true)]);
    }

    #[test]
    fn with_a_larger_rom_only_its_last_256_bytes() {
        check(16 * MB as usize + 4, &[
            (RomWindow::Ws2, 32 * MB - 256, true),
            (RomWindow::Ws2, 32 * MB - 258, false),
            (RomWindow::Ws2, 16 * MB + 4, false),
        ]);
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
