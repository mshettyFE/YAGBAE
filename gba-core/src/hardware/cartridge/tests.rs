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

    /// Flash and EEPROM aren't emulated yet: no save, so a host won't overwrite a save file.
    #[test]
    fn chips_not_emulated_yet_have_no_save() {
        for kind in [BackupType::Flash64K, BackupType::Flash128K, BackupType::Eeprom512, BackupType::Eeprom8K, BackupType::Eeprom] {
            assert_eq!(Cartridge::default().with_backup_type(kind).with_save(&[1]).save(), None, "{kind:?}");
        }
    }
}
