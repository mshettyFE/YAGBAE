//! The access path: routing, mirroring, alignment, per-region write quirks, timing.

use super::*;
use crate::bus::Access::{NonSeq, Seq};

fn read32(hw: &mut Hardware, addr: u32) -> u32 {
    hw.read32(addr, NonSeq).value
}

/// No ROM, and SRAM as the backup.
fn with_sram() -> Hardware {
    let mut hw = Hardware::default();
    hw.insert(Cartridge::default().with_backup_type(cartridge::BackupType::Sram));
    hw
}

/// Every writable RAM keeps what's written to it, at its first and last word and through a
/// mirror.
#[test]
fn ram_regions_round_trip_and_mirror() {
    // (start, period)
    let cases = [(0x0200_0000, 256 * KB), (0x0300_0000, 32 * KB), (0x0500_0000, KB), (0x0700_0000, KB)];
    let mut hw = Hardware::default();
    for (start, period) in cases {
        hw.write32(start, 0x1122_3344, NonSeq);
        hw.write32(start + period - 4, 0x5566_7788, NonSeq);
        assert_eq!(read32(&mut hw, start), 0x1122_3344, "{start:#x}");
        assert_eq!(read32(&mut hw, start + period - 4), 0x5566_7788, "{start:#x} last word");
        assert_eq!(read32(&mut hw, start + 3 * period), 0x1122_3344, "{start:#x} mirror");
    }
}

#[test]
fn little_endian_and_misaligned_accesses_are_forced_down() {
    let mut hw = Hardware::default();
    hw.write32(0x0300_0010, 0xAABB_CCDD, NonSeq);
    assert_eq!(hw.read8(0x0300_0010, NonSeq).value, 0xDD);
    assert_eq!(hw.read16(0x0300_0012, NonSeq).value, 0xAABB);
    assert_eq!(hw.read16(0x0300_0013, NonSeq).value, 0xAABB);
    assert_eq!(read32(&mut hw, 0x0300_0013), 0xAABB_CCDD);
    hw.write16(0x0300_0011, 0x1234, NonSeq);
    assert_eq!(read32(&mut hw, 0x0300_0010), 0xAABB_1234);
}

#[test]
fn vram_folds_its_last_32k_onto_the_32k_before() {
    let mut hw = Hardware::default();
    hw.write32(0x0601_0000, 0xCAFE_F00D, NonSeq);
    assert_eq!(read32(&mut hw, 0x0601_8000), 0xCAFE_F00D, "0x18000 mirrors 0x10000");
    assert_eq!(read32(&mut hw, 0x0603_8000), 0xCAFE_F00D, "and again one 128 KB period up");
    hw.write32(0x0601_FFFC, 0x1234_5678, NonSeq);
    assert_eq!(read32(&mut hw, 0x0601_7FFC), 0x1234_5678);
}

/// In the bitmap modes (3–5) the frames take OBJ VRAM's first 16 KB: background VRAM runs to
/// 0x14000, so a byte write up to there is doubled like background VRAM's, and only past it
/// ignored.
#[test]
fn byte_writes_to_vram_in_a_bitmap_mode() {
    let mut hw = Hardware::default();
    hw.write16(0x0400_0000, 3, NonSeq); // DISPCNT: mode 3
    hw.write8(0x0601_0000, 0xCD, NonSeq);
    assert_eq!(read32(&mut hw, 0x0601_0000), 0x0000_CDCD, "frame 1's end: background");
    hw.write8(0x0601_4000, 0xEF, NonSeq);
    assert_eq!(read32(&mut hw, 0x0601_4000), 0, "objects: ignored");
}

#[test]
fn byte_writes_to_video_memory() {
    let mut hw = Hardware::default();
    // Palette RAM and background VRAM: the byte lands in both halves of its halfword.
    hw.write8(0x0500_0003, 0xAB, NonSeq);
    assert_eq!(read32(&mut hw, 0x0500_0000), 0xABAB_0000);
    hw.write8(0x0600_0000, 0xCD, NonSeq);
    assert_eq!(read32(&mut hw, 0x0600_0000), 0x0000_CDCD);
    // Object VRAM and OAM: ignored.
    hw.write8(0x0601_0000, 0xEF, NonSeq);
    assert_eq!(read32(&mut hw, 0x0601_0000), 0);
    hw.write8(0x0700_0000, 0xEF, NonSeq);
    assert_eq!(read32(&mut hw, 0x0700_0000), 0);
    // Halfword writes are unaffected.
    hw.write16(0x0700_0002, 0x1234, NonSeq);
    assert_eq!(read32(&mut hw, 0x0700_0000), 0x1234_0000);
}

#[test]
fn bios_and_rom_are_read_only() {
    let mut hw = Hardware::default();
    hw.load_bios(&[0x11, 0x22, 0x33, 0x44]);
    hw.insert(vec![0x55, 0x66, 0x77, 0x88]);
    hw.write32(0x0000_0000, 0, NonSeq);
    hw.write32(0x0800_0000, 0, NonSeq);
    hw.fetch32(0x0000_0000, NonSeq); // running the BIOS, so it can be read (see `bios_protection`)
    assert_eq!(read32(&mut hw, 0x0000_0000), 0x4433_2211);
    assert_eq!(read32(&mut hw, 0x0800_0000), 0x8877_6655);
}

#[test]
fn every_rom_window_sees_the_same_rom() {
    let mut hw = Hardware::default();
    hw.insert(vec![0x55, 0x66, 0x77, 0x88]);
    for window in [0x0800_0000, 0x0A00_0000, 0x0C00_0000] {
        assert_eq!(read32(&mut hw, window), 0x8877_6655, "{window:#x}");
    }
}

/// Past the end of the ROM, each halfword reads as its offset / 2.
#[test]
fn reads_past_the_rom_return_the_address() {
    let mut hw = Hardware::default();
    hw.insert(vec![0; 0x100]);
    assert_eq!(hw.read16(0x0800_0100, NonSeq).value, 0x0080);
    assert_eq!(read32(&mut hw, 0x0800_0200), 0x0101_0100);
    assert_eq!(hw.read8(0x0800_0201, NonSeq).value, 0x01, "high byte of the halfword 0x0100");
    // Only the low 16 bits of offset / 2 appear.
    assert_eq!(hw.read16(0x0802_0004, NonSeq).value, 0x0002);
}

#[test]
fn save_memory_is_8_bit() {
    let mut hw = with_sram();
    hw.write8(0x0E00_0001, 0x5A, NonSeq);
    assert_eq!(hw.read8(0x0E00_0001, NonSeq).value, 0x5A);
    assert_eq!(hw.read16(0x0E00_0001, NonSeq).value, 0x5A5A, "the byte repeated");
    assert_eq!(read32(&mut hw, 0x0E00_0001), 0x5A5A_5A5A);
    assert_eq!(read32(&mut hw, 0x0E01_0001), 0x5A5A_5A5A, "64 KB mirror");
}

/// A wider write to save memory stores only the byte lane its address selects. *Verify*.
#[test]
fn a_wide_write_to_save_memory_stores_the_addressed_lane() {
    let mut hw = with_sram();
    hw.write32(0x0E00_0002, 0x4433_2211, NonSeq);
    assert_eq!(hw.read8(0x0E00_0002, NonSeq).value, 0x33, "lane 2 of the word");
    assert_eq!(hw.read8(0x0E00_0000, NonSeq).value, 0xFF, "nothing else written: still new");
}

/// Flash through the bus, as games use it (byte accesses, through the 64 KB mirror too): its ID,
/// then a byte written.
#[test]
fn flash_through_the_bus() {
    const FLASH: u32 = 0x0E00_0000;
    const MIRROR: u32 = 0x0E01_0000;
    let mut hw = Hardware::default();
    hw.insert(Cartridge::default().with_backup_type(cartridge::BackupType::Flash64K));
    let command = |hw: &mut Hardware, base: u32, command: u8| {
        hw.write8(base + 0x5555, 0xAA, NonSeq);
        hw.write8(base + 0x2AAA, 0x55, NonSeq);
        hw.write8(base + 0x5555, command, NonSeq);
    };
    command(&mut hw, FLASH, 0x90);
    assert_eq!([hw.read8(FLASH, NonSeq).value, hw.read8(FLASH + 1, NonSeq).value], [0x32, 0x1B], "Panasonic");
    command(&mut hw, MIRROR, 0xF0);
    command(&mut hw, MIRROR, 0xA0);
    hw.write8(FLASH + 0x0100, 0x5A, NonSeq);
    assert_eq!(hw.read8(FLASH + 0x0100, NonSeq).value, 0x5A);
    assert_eq!(hw.save().map(|save| save[0x0100]), Some(0x5A));
    assert!(hw.take_save_changed());
}

/// The timeline's backup entries, from the game's bus accesses (not pokes).
mod backup_timeline {
    use super::*;
    use crate::trace::{BackupCommand as C, TimelineCapacity, TimelineKind};

    fn traced(cartridge: Cartridge) -> Hardware {
        let mut hw = Hardware::default();
        hw.insert(cartridge);
        hw.enable_timeline(TimelineCapacity::all(64));
        hw
    }

    fn backups(hw: &Hardware) -> Vec<C> {
        hw.timeline().iter().filter_map(|entry| if let TimelineKind::Backup(command) = entry.kind { Some(command) } else { None }).collect()
    }

    /// `[5555] = AA`, `[2AAA] = 55`, then `command` at `address`.
    fn flash_command(hw: &mut Hardware, address: u32, command: u8) {
        hw.write8(0x0E00_5555, 0xAA, NonSeq);
        hw.write8(0x0E00_2AAA, 0x55, NonSeq);
        hw.write8(0x0E00_0000 + address, command, NonSeq);
    }

    /// An SRAM write, through the mirror, at its offset in the chip; a poke isn't recorded.
    #[test]
    fn sram_writes() {
        let mut hw = traced(Cartridge::default().with_backup_type(cartridge::BackupType::Sram));
        hw.write8(0x0E00_8005, 0x77, NonSeq);
        hw.poke(0x0E00_0001, 0x12u8);
        assert_eq!(backups(&hw), [C::SramWrite { offset: 0x0005, value: 0x77 }]);
    }

    /// No backup detected: the game's writes go nowhere, and say so. The wider write's byte is
    /// its addressed lane.
    #[test]
    fn writes_with_no_chip() {
        let mut hw = traced(Cartridge::default());
        hw.write16(0x0E00_0002, 0xAABB, NonSeq);
        assert_eq!(backups(&hw), [C::NoChip { offset: 0x0002, value: 0xBB }]);
    }

    /// A Flash session: ID mode on and off, a write, a second write ANDed into the first (not
    /// erased), a sector erase, the bank, and a write in bank 1 at its offset in the chip. The
    /// unlock writes aren't entries.
    #[test]
    fn flash_commands() {
        let mut hw = traced(Cartridge::default().with_backup_type(cartridge::BackupType::Flash128K));
        flash_command(&mut hw, 0x5555, 0x90);
        flash_command(&mut hw, 0x5555, 0xF0);
        flash_command(&mut hw, 0x5555, 0xA0);
        hw.write8(0x0E00_0010, 0x3C, NonSeq);
        flash_command(&mut hw, 0x5555, 0xA0);
        hw.write8(0x0E00_0010, 0xC3, NonSeq);
        flash_command(&mut hw, 0x5555, 0x80);
        flash_command(&mut hw, 0x3000, 0x30);
        flash_command(&mut hw, 0x5555, 0xB0);
        hw.write8(0x0E00_0000, 1, NonSeq);
        flash_command(&mut hw, 0x5555, 0xA0);
        hw.write8(0x0E00_0020, 0x11, NonSeq);
        assert_eq!(
            backups(&hw),
            [
                C::FlashIdMode { on: true },
                C::FlashIdMode { on: false },
                C::FlashWrite { offset: 0x10, value: 0x3C, stored: 0x3C },
                C::FlashWrite { offset: 0x10, value: 0xC3, stored: 0x00 },
                C::FlashEraseSector { offset: 0x3000 },
                C::FlashBank { bank: 1 },
                C::FlashWrite { offset: 0x1_0020, value: 0x11, stored: 0x11 },
            ]
        );
    }

    #[cfg(not(feature = "strict"))]
    #[test]
    fn a_stray_flash_write() {
        let mut hw = traced(Cartridge::default().with_backup_type(cartridge::BackupType::Flash64K));
        hw.write8(0x0E00_0010, 0x00, NonSeq);
        assert_eq!(backups(&hw), [C::FlashUnexpected { offset: 0x10, value: 0x00 }]);
    }
}

/// BIOS read protection: data reads of the BIOS work only while the CPU runs it; otherwise they
/// return the last word fetched from it (GBATEK "BIOS Memory").
mod bios_protection {
    use super::*;

    const BIOS: [u8; 16] = [0x11, 0x11, 0x22, 0x22, 0x33, 0x33, 0x44, 0x44, 0x55, 0x55, 0x66, 0x66, 0x77, 0x77, 0x88, 0x88];

    fn bios() -> Hardware {
        let mut hw = Hardware::default();
        hw.load_bios(&BIOS);
        hw
    }

    #[test]
    fn readable_while_running_the_bios() {
        let mut hw = bios();
        hw.fetch32(0x0000_0000, NonSeq);
        assert_eq!(hw.read32(0x0000_000C, NonSeq).value, 0x8888_7777);
        assert_eq!(hw.read8(0x0000_0009, NonSeq).value, 0x55);
    }

    /// Outside, every read gets the last BIOS fetch (its lanes, for narrow reads), at the
    /// usual cost.
    #[test]
    fn outside_reads_get_the_last_bios_fetch() {
        let mut hw = bios();
        hw.fetch32(0x0000_0004, NonSeq);
        hw.fetch32(0x0300_0000, NonSeq); // left the BIOS
        let read = hw.read32(0x0000_000C, NonSeq);
        assert_eq!((read.value, read.cycles), (0x4444_3333, 1));
        assert_eq!(hw.read16(0x0000_0002, NonSeq).value, 0x4444, "the high half's lanes");
        assert_eq!(hw.read8(0x0000_0008, NonSeq).value, 0x33);
    }

    /// The BIOS bus is 32 bits: a THUMB fetch latches the word around it.
    #[test]
    fn a_thumb_fetch_latches_the_word_around_it() {
        let mut hw = bios();
        hw.fetch16(0x0000_0006, NonSeq);
        hw.fetch16(0x0800_0000, NonSeq);
        assert_eq!(hw.read32(0x0000_0000, NonSeq).value, 0x4444_3333);
    }

    /// Before any BIOS fetch (power-on without one), the latch is zero; a skip-BIOS start sets
    /// what the real BIOS leaves.
    #[test]
    fn the_latch_starts_as_the_boot_leaves_it() {
        let mut hw = bios();
        assert_eq!(hw.read32(0x0000_0000, NonSeq).value, 0);
        hw.skip_bios();
        assert_eq!(hw.read32(0x0000_0000, NonSeq).value, super::bus_latch::BIOS_LATCH_AFTER_BOOT);
    }

    /// Data reads in the BIOS don't change the *BIOS* latch, only fetches do (they do drive the
    /// open-bus lines); and a debugger's peek sees the real BIOS wherever the CPU is.
    #[test]
    fn only_fetches_latch_and_peek_is_unprotected() {
        let mut hw = bios();
        hw.fetch32(0x0000_0000, NonSeq);
        hw.read32(0x0000_000C, NonSeq);
        hw.fetch32(0x0300_0000, NonSeq);
        assert_eq!(hw.read32(0x0000_0008, NonSeq).value, 0x2222_1111);
        assert_eq!(hw.peek::<u32>(0x0000_0008), 0x6666_5555);
    }
}

/// Open bus: unmapped reads return the last fetched opcode, as the bus latched it.
mod open_bus {
    use super::*;

    const UNMAPPED: [u32; 5] = [0x0000_4000, 0x0100_0000, 0x0400_0400, 0x1000_0000, 0xFFFF_FFFC];
    const UNMAPPED_ADDR: u32 = 0x0100_0000;

    #[test]
    fn reads_zero_before_any_fetch_and_ignores_writes() {
        let mut hw = Hardware::default();
        for addr in UNMAPPED {
            hw.write32(addr, 0xFFFF_FFFF, NonSeq);
            let read = hw.read32(addr, NonSeq);
            assert_eq!((read.value, read.cycles), (0, 1), "{addr:#010x}");
        }
    }

    /// ARM: the fetched word, whatever the region.
    #[test]
    fn an_arm_fetch_latches_the_word() {
        let mut hw = Hardware::default();
        hw.write32(0x0200_0000, 0x1234_5678, NonSeq);
        hw.fetch32(0x0200_0000, NonSeq);
        for addr in UNMAPPED {
            assert_eq!(hw.read32(addr, NonSeq).value, 0x1234_5678, "{addr:#010x}");
        }
    }

    /// Narrower reads take the byte lanes their address selects.
    #[test]
    fn narrow_reads_take_their_lanes() {
        let mut hw = Hardware::default();
        hw.write32(0x0300_0000, 0x1234_5678, NonSeq);
        hw.fetch32(0x0300_0000, NonSeq);
        let base = UNMAPPED_ADDR;
        assert_eq!([0, 1, 2, 3].map(|i| hw.read8(base + i, NonSeq).value), [0x78, 0x56, 0x34, 0x12]);
        assert_eq!([0, 1, 2, 3].map(|i| hw.read16(base + i, NonSeq).value), [0x5678, 0x5678, 0x1234, 0x1234], "forced down to halfword alignment");
    }

    /// THUMB on a 16-bit bus (EWRAM, palette, VRAM, cartridge): the halfword on both halves.
    #[test]
    fn a_thumb_fetch_on_a_16_bit_bus_repeats_the_halfword() {
        let mut hw = Hardware::default();
        hw.insert(vec![0x11, 0x11, 0x22, 0x22]);
        hw.write32(0x0200_0000, 0x4444_3333, NonSeq);
        hw.write32(0x0500_0000, 0x6666_5555, NonSeq);
        hw.write32(0x0600_0000, 0x8888_7777, NonSeq);
        for (addr, latched) in [(0x0800_0002, 0x2222_2222), (0x0200_0000, 0x3333_3333), (0x0500_0002, 0x6666_6666), (0x0600_0000, 0x7777_7777)] {
            hw.fetch16(addr, NonSeq);
            assert_eq!(hw.read32(UNMAPPED_ADDR, NonSeq).value, latched, "after fetching at {addr:#010x}");
        }
    }

    /// THUMB on BIOS and OAM (32-bit): the whole word around the halfword.
    #[test]
    fn a_thumb_fetch_from_bios_or_oam_latches_the_word_around_it() {
        let mut hw = Hardware::default();
        hw.load_bios(&[0x11, 0x11, 0x22, 0x22]);
        hw.write32(0x0700_0000, 0x4444_3333, NonSeq);
        for (addr, latched) in [(0x0000_0000, 0x2222_1111), (0x0000_0002, 0x2222_1111), (0x0700_0000, 0x4444_3333), (0x0700_0002, 0x4444_3333)] {
            hw.fetch16(addr, NonSeq);
            assert_eq!(hw.read32(UNMAPPED_ADDR, NonSeq).value, latched, "after fetching at {addr:#010x}");
        }
    }

    /// THUMB on IWRAM: only the addressed half changes; the other keeps what was there.
    #[test]
    fn a_thumb_fetch_from_iwram_replaces_only_its_half() {
        let mut hw = Hardware::default();
        hw.write32(0x0200_0000, 0xAAAA_BBBB, NonSeq);
        hw.write32(0x0300_0000, 0x2222_1111, NonSeq);
        hw.fetch32(0x0200_0000, NonSeq); // latch: 0xAAAA_BBBB
        hw.fetch16(0x0300_0000, NonSeq);
        assert_eq!(hw.read32(UNMAPPED_ADDR, NonSeq).value, 0xAAAA_1111, "aligned: the low half");
        hw.fetch16(0x0300_0002, NonSeq);
        assert_eq!(hw.read32(UNMAPPED_ADDR, NonSeq).value, 0x2222_1111, "unaligned: the high half");
    }

    /// A mapped data read drives the lines too; writes and unmapped fetches don't, and neither
    /// does a read from open bus itself.
    #[test]
    fn data_reads_drive_the_lines_too() {
        let mut hw = Hardware::default();
        hw.write32(0x0300_0000, 0x1234_5678, NonSeq);
        hw.write32(0x0300_0004, 0x9ABC_DEF0, NonSeq);
        hw.fetch32(0x0300_0000, NonSeq);
        assert_eq!(hw.read32(UNMAPPED_ADDR, NonSeq).value, 0x1234_5678, "the fetch drove it");
        hw.read32(0x0300_0004, NonSeq);
        assert_eq!(hw.read32(UNMAPPED_ADDR, NonSeq).value, 0x9ABC_DEF0, "so did the data read");
        hw.write32(0x0300_0008, 0xFFFF_FFFF, NonSeq);
        hw.fetch16(UNMAPPED_ADDR, NonSeq);
        assert_eq!(hw.read32(UNMAPPED_ADDR, NonSeq).value, 0x9ABC_DEF0, "writes and unmapped fetches don't");
    }

    /// A word load drives all 32 lines; an IWRAM THUMB fetch after it drives only its addressed
    /// half, so the other half keeps the loaded word (GBATEK's `OldLO/OldHI = LSW/MSW(data)`),
    /// until a later fetch reaches that half.
    #[test]
    fn an_iwram_fetch_keeps_the_other_half_of_a_load() {
        let mut hw = Hardware::default();
        hw.write32(0x0300_0004, 0x9ABC_DEF0, NonSeq);
        hw.write32(0x0300_0010, 0x1111_2222, NonSeq);
        hw.read32(0x0300_0004, NonSeq); // the LDR: all 32 lines = 0x9ABC_DEF0
        hw.fetch16(0x0300_0010, NonSeq); // THUMB, low half only
        assert_eq!(hw.read32(UNMAPPED_ADDR, NonSeq).value, 0x9ABC_2222, "high half kept, low replaced");
        hw.fetch16(0x0300_0012, NonSeq); // now the high half
        assert_eq!(hw.read32(UNMAPPED_ADDR, NonSeq).value, 0x1111_2222, "both halves the fetched word");
    }

    /// A debugger's peek sees it too, without changing it.
    #[test]
    fn peek_reads_it() {
        let mut hw = Hardware::default();
        hw.write32(0x0300_0000, 0x1234_5678, NonSeq);
        hw.fetch32(0x0300_0000, NonSeq);
        assert_eq!(hw.peek::<u32>(UNMAPPED_ADDR), 0x1234_5678);
        assert_eq!(hw.peek::<u8>(UNMAPPED_ADDR + 3), 0x12);
    }
}

#[test]
fn accesses_cost_cycles_and_advance_time() {
    let mut hw = Hardware::default();
    assert_eq!(hw.read32(0x0300_0000, NonSeq).cycles, 1, "IWRAM");
    assert_eq!(hw.read32(0x0200_0000, NonSeq).cycles, 6, "EWRAM word: two 3-cycle accesses");
    assert_eq!(hw.write16(0x0200_0000, 0, Seq).cycles, 3);
    assert_eq!(hw.read16(0x0800_0002, Seq).cycles, 3, "ROM window 0 sequential, reset");
    hw.internal_cycles(2);
    assert_eq!(hw.state.scheduler.now, 1 + 6 + 3 + 3 + 2);
}

/// `Hardware`'s side of DMA: moving the units through the access path. What `Dma` decides
/// (stepping, counts, priority) is tested in `dma/tests.rs`.
mod dma {
    use super::*;

    /// DMA3's registers: `SAD`, then `DAD` (+4), `CNT_L` (+8), `CNT_H` (+10).
    const DMA3: u32 = 0x0400_00D4;
    const ENABLE: u16 = 1 << 15;
    const WORDS: u16 = 1 << 10;
    const FIXED_DESTINATION: u16 = 2 << 5;

    /// Write DMA3's registers and enable it, started immediately, with `control` (enable bit
    /// added). `poke` writes IO registers as the bus would, so this enables the channel.
    fn start_dma3(hw: &mut Hardware, from: u32, to: u32, count: u16, control: u16) {
        hw.poke(DMA3, from);
        hw.poke(DMA3 + 4, to);
        hw.poke(DMA3 + 8, count);
        hw.poke(DMA3 + 10, control | ENABLE);
    }

    /// Run DMA units until no channel is active, each unit's cost in cycles.
    fn run_dma(hw: &mut Hardware) -> Vec<u64> {
        let mut costs = Vec::new();
        while hw.dma_active() {
            let before = hw.now();
            hw.dma_step();
            costs.push(hw.now() - before);
        }
        costs
    }

    #[test]
    fn an_immediate_dma_copies_memory() {
        let mut hw = Hardware::default();
        let words: [u32; 3] = [0x1111_1111, 0x2222_2222, 0x3333_3333];
        for (i, word) in words.iter().enumerate() {
            hw.poke(0x0300_0000 + 4 * i as u32, *word);
        }
        start_dma3(&mut hw, 0x0300_0000, 0x0200_0100, 3, WORDS);
        assert!(hw.dma_active(), "immediate: active as soon as enabled");
        assert_eq!(run_dma(&mut hw).len(), 3, "one step per unit");
        let copied: Vec<u32> = (0..4).map(|i| hw.peek(0x0200_0100 + 4 * i)).collect();
        assert_eq!(copied, [0x1111_1111, 0x2222_2222, 0x3333_3333, 0], "exactly the count");
        assert_eq!(hw.peek::<u16>(DMA3 + 10), WORDS, "enable cleared at the end");
    }

    /// GBATEK's `2N + 2(n-1)S + 2I`, unit by unit: the first unit pays the startup (2
    /// internal cycles, charged up front) and non-sequential accesses, the rest sequential ones.
    /// ROM shows the difference (window 0 halfword: 5 non-sequential, 3 sequential); IWRAM is 1
    /// either way.
    #[test]
    fn units_cost_startup_then_non_sequential_then_sequential() {
        let mut hw = Hardware::default();
        start_dma3(&mut hw, 0x0800_0000, 0x0300_0000, 3, 0);
        assert_eq!(run_dma(&mut hw), [2 + 5 + 1, 3 + 1, 3 + 1]);
    }

    /// Both ends in the cartridge (ROM to SRAM): 4 internal cycles instead of 2.
    #[test]
    fn gamepak_to_gamepak_starts_with_4_internal_cycles() {
        const SRAM: u32 = 0x0E00_0000;
        let sram_write = Hardware::default().write16(SRAM, 0, NonSeq).cycles as u64;
        let mut hw = Hardware::default();
        start_dma3(&mut hw, 0x0800_0000, SRAM, 1, 0);
        assert_eq!(run_dma(&mut hw), [4 + 5 + sram_write]);
    }

    /// The bus was used by DMA in between, so the CPU's next access is non-sequential even if
    /// the CPU asks for sequential; only that one.
    #[test]
    fn the_cpus_next_access_after_dma_is_non_sequential() {
        let mut hw = Hardware::default();
        start_dma3(&mut hw, 0x0300_0000, 0x0300_0100, 1, 0);
        run_dma(&mut hw);
        assert_eq!(hw.read16(0x0800_0010, Seq).cycles, 5, "charged non-sequential");
        assert_eq!(hw.read16(0x0800_0012, Seq).cycles, 3, "then as asked");
    }

    /// A DMA read of the BIOS from outside it gets the BIOS latch, like the CPU's, and doesn't
    /// drive the lines (`bus.md`, "BIOS read protection").
    #[test]
    fn a_dma_read_of_the_bios_gets_the_latch() {
        let mut hw = Hardware::default();
        hw.load_bios(&[0x11, 0x22, 0x33, 0x44]);
        hw.fetch32(0x0000_0000, NonSeq); // in the BIOS: latch 0x4433_2211
        hw.fetch32(0x0800_0000, NonSeq); // elsewhere now
        start_dma3(&mut hw, 0x0000_0000, 0x0300_0000, 1, WORDS);
        run_dma(&mut hw);
        assert_eq!(hw.peek::<u32>(0x0300_0000), 0x4433_2211, "the last BIOS word fetched");
    }

    /// What a unit moved is what the bus carries until something drives it again, so a later
    /// unit reading open bus sees it (`bus.md`, "Open bus").
    #[test]
    fn a_units_moved_value_becomes_open_bus() {
        let mut hw = Hardware::default();
        hw.poke(0x0300_0000, 0x1234_5678_u32);
        start_dma3(&mut hw, 0x0300_0000, 0x0100_0000, 1, WORDS);
        run_dma(&mut hw);
        assert_eq!(hw.read32(0x0100_0000, NonSeq).value, 0x1234_5678, "the value the unit drove");
    }

    /// DMA's writes take the same path as the CPU's, IO dispatch included: a DMA into `IE`
    /// reaches the interrupt controller.
    #[test]
    fn a_dma_into_io_goes_through_the_dispatch() {
        let mut hw = Hardware::default();
        hw.poke(0x0300_0000, 0x0001_u16);
        start_dma3(&mut hw, 0x0300_0000, 0x0400_0200, 1, 0);
        run_dma(&mut hw);
        assert_eq!(hw.interrupt_state().enable, 0x0001);
    }

    /// DMA3 copying 0 over its own `CNT_H`, with 3 units to go: the write lands (the
    /// channel's disabled) and the channel stops after that unit. Unknown on hardware, so
    /// `strict` flags it.
    #[cfg(not(feature = "strict"))]
    #[test]
    fn a_dma_that_disables_itself_stops_after_that_unit() {
        let mut hw = Hardware::default();
        start_dma3(&mut hw, 0x0300_0000, DMA3 + 10, 3, FIXED_DESTINATION);
        assert_eq!(run_dma(&mut hw).len(), 1);
        assert_eq!(hw.peek::<u16>(DMA3 + 10), 0);
    }

    #[cfg(feature = "strict")]
    #[test]
    #[should_panic(expected = "DMA3 writing the DMA registers at 0x040000de")]
    fn a_dma_writing_the_dma_registers_is_flagged_under_strict() {
        let mut hw = Hardware::default();
        start_dma3(&mut hw, 0x0300_0000, DMA3 + 10, 3, FIXED_DESTINATION);
        hw.dma_step();
    }

    /// The scheduler equivalence check with DMA running: a repeating HBlank DMA copying
    /// `VCOUNT` into memory, run in both timing modes with the same sync points (a DMA unit
    /// runs as soon as a sync point finds a channel active, as the loop does). The timelines
    /// match: the PPU's events, and DMA's `VCOUNT` reads with their times and values.
    #[test]
    fn both_timing_modes_agree_with_an_hblank_dma_running() {
        const FRAME: u64 = 1232 * 228;
        let run = |timing| {
            let mut hw = Hardware::new(timing);
            hw.enable_timeline(TimelineCapacity::all(1 << 16));
            hw.poke(DMA3, 0x0400_0006_u32); // VCOUNT
            hw.poke(DMA3 + 4, 0x0200_0000_u32);
            hw.poke(DMA3 + 8, 1_u16);
            hw.poke(DMA3 + 10, ENABLE | (2 << 12) | (1 << 9) | (2 << 7)); // HBlank, repeat, fixed source
            while hw.now() < 2 * FRAME {
                hw.internal_cycles(100);
                hw.run_due_events();
                while hw.dma_active() {
                    hw.dma_step();
                    hw.run_due_events();
                }
            }
            let copied: Vec<u16> = (0..320).map(|i| hw.peek(0x0200_0000 + 2 * i)).collect();
            (hw.timeline(), copied)
        };
        let ((scheduling, copied), (polling, _)) = (run(Timing::Scheduling), run(Timing::Polling));
        let first_difference = scheduling.iter().zip(&polling).position(|(a, b)| a != b);
        assert_eq!(first_difference, None, "first differing entry");
        assert_eq!(scheduling.len(), polling.len());
        let visible: Vec<u16> = (0..160).collect();
        assert_eq!(copied, [visible.clone(), visible].concat(), "the DMA ran on every visible line");
    }

    /// A unit is recorded in the timeline before its accesses, like a CPU step: here its read
    /// of `VCOUNT`. (Pokes aren't recorded, so setting up the channel adds nothing.)
    #[test]
    fn a_unit_is_recorded_before_its_accesses() {
        use crate::trace::TimelineKind;
        let mut hw = Hardware::default();
        hw.enable_timeline(TimelineCapacity::all(10));
        start_dma3(&mut hw, 0x0400_0006, 0x0300_0000, 1, 0);
        hw.dma_step();
        let kinds: Vec<TimelineKind> = hw.timeline().iter().map(|e| e.kind).collect();
        assert!(matches!(kinds.as_slice(), [TimelineKind::Dma(_), TimelineKind::Io(_)]), "{kinds:?}");
    }

    /// EEPROM's commands in the timeline, each when it runs (at the first read after its
    /// bits): a write of block 5, then a read request for it.
    #[test]
    fn eeprom_commands_in_the_timeline() {
        use crate::trace::{BackupCommand as C, TimelineCapacity, TimelineKind};
        const EEPROM: u32 = 0x0D00_0000;
        const COMMAND: u32 = 0x0200_0000;
        let bits = |value: u64, count: usize| (0..count).rev().map(move |bit| (value >> bit & 1) as u16);
        let mut hw = Hardware::default();
        hw.insert(Cartridge::default().with_backup_type(cartridge::BackupType::Eeprom));
        hw.enable_timeline(TimelineCapacity::all(1024));
        let send = |hw: &mut Hardware, command: Vec<u16>| {
            for (i, &bit) in command.iter().enumerate() {
                hw.poke(COMMAND + 2 * i as u32, bit);
            }
            start_dma3(hw, COMMAND, EEPROM, command.len() as u16, 0);
            run_dma(hw);
            hw.read16(EEPROM, NonSeq);
        };
        send(&mut hw, [vec![1, 0], bits(5, 6).collect(), bits(0, 64).collect(), vec![0]].concat());
        send(&mut hw, [vec![1, 1], bits(5, 6).collect(), vec![0]].concat());
        for _ in 0..4 {
            hw.read16(EEPROM, NonSeq); // reading the block out runs no command
        }
        let backups: Vec<C> = hw.timeline().iter().filter_map(|e| if let TimelineKind::Backup(c) = e.kind { Some(c) } else { None }).collect();
        assert_eq!(backups, [C::EepromWrite { block: 5 }, C::EepromRead { block: 5 }]);
    }

    /// Bits that aren't an EEPROM command show up, with their count, at the read that drops them.
    #[cfg(not(feature = "strict"))]
    #[test]
    fn eeprom_bits_that_arent_a_command_in_the_timeline() {
        use crate::trace::{BackupCommand as C, TimelineCapacity, TimelineKind};
        const EEPROM: u32 = 0x0D00_0000;
        let mut hw = Hardware::default();
        hw.insert(Cartridge::default().with_backup_type(cartridge::BackupType::Eeprom));
        hw.enable_timeline(TimelineCapacity::all(64));
        for _ in 0..10 {
            hw.write16(EEPROM, 1, NonSeq);
        }
        hw.read16(EEPROM, NonSeq);
        let backups: Vec<C> = hw.timeline().iter().filter_map(|e| if let TimelineKind::Backup(c) = e.kind { Some(c) } else { None }).collect();
        assert_eq!(backups, [C::EepromInvalid { bits: 10 }]);
    }

    /// EEPROM as games use it, through DMA 3 in halfwords, one bit each: a write of block 2,
    /// polling until it's done, then a read request and the 68 bits back. `peek` takes no bit.
    #[test]
    fn eeprom_through_dma3() {
        const EEPROM: u32 = 0x0D00_0000;
        const COMMAND: u32 = 0x0200_0000;
        const READ_BACK: u32 = 0x0200_1000;
        const DATA: u64 = 0x0123_4567_89AB_CDEF;
        let bits = |value: u64, count: usize| (0..count).rev().map(move |bit| (value >> bit & 1) as u16);
        let mut hw = Hardware::default();
        hw.insert(Cartridge::default().with_backup_type(cartridge::BackupType::Eeprom));
        let send = |hw: &mut Hardware, command: Vec<u16>| {
            for (i, &bit) in command.iter().enumerate() {
                hw.poke(COMMAND + 2 * i as u32, bit);
            }
            start_dma3(hw, COMMAND, EEPROM, command.len() as u16, 0);
            run_dma(hw);
        };

        send(&mut hw, [vec![1, 0], bits(2, 6).collect(), bits(DATA, 64).collect(), vec![0]].concat());
        assert_eq!(hw.read16(EEPROM, NonSeq).value, 0, "busy");
        hw.advance(cartridge::BUSY_CYCLES as u32);
        assert_eq!(hw.read16(EEPROM, NonSeq).value, 1, "ready");

        send(&mut hw, [vec![1, 1], bits(2, 6).collect(), vec![0]].concat());
        assert_eq!([hw.peek::<u16>(EEPROM), hw.peek::<u16>(EEPROM)], [0, 0], "a bit to ignore, twice");
        start_dma3(&mut hw, EEPROM, READ_BACK, 68, 0);
        run_dma(&mut hw);
        let read: Vec<u16> = (0..68).map(|i| hw.peek(READ_BACK + 2 * i)).collect();
        assert_eq!(read, [vec![0; 4], bits(DATA, 64).collect()].concat());
        assert_eq!(hw.save().map(|save| &save[16..24]), Some(&DATA.to_be_bytes()[..]), "block 2, 512-byte chip");
    }
}

/// A BIOS longer than the addressable 16 KB is truncated rather than panicking; a shorter one
/// zeroes the rest (so a reload can't leave a stale tail).
#[test]
fn a_bios_is_truncated_to_16_kb_not_a_panic() {
    let mut hw = Hardware::default();
    hw.load_bios(&vec![0x11; BIOS_SIZE as usize + 1]);
    assert!(hw.bios.iter().all(|&byte| byte == 0x11), "the first 16 KB is kept, the extra dropped");

    hw.load_bios(&[0x22, 0x33]);
    assert_eq!((hw.bios[0], hw.bios[1]), (0x22, 0x33));
    assert!(hw.bios[2..].iter().all(|&byte| byte == 0), "the rest is zeroed");
}
