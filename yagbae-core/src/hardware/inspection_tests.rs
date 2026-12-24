//! `peek` and `poke`: the same values as the bus, without its side effects.

use super::*;
use crate::bus::Access::NonSeq;
use crate::hardware::interrupts::Interrupt;

const DISPSTAT: u32 = 0x0400_0004;
const IF: u32 = 0x0400_0202;
const HBLANK_FLAG: u16 = 1 << 1;

/// A machine with something distinctive in every region, written through the bus.
fn filled() -> Hardware {
    let mut hw = Hardware::default();
    hw.load_bios(&[0x11, 0x22, 0x33, 0x44]);
    hw.insert(Cartridge::new(vec![0x55, 0x66, 0x77, 0x88]).with_backup_type(cartridge::BackupType::Sram));
    for (addr, value) in
        [(0x0200_0010, 0xAABB_CCDD), (0x0300_0020, 0x1234_5678), (0x0500_0000, 0x7FFF_001F), (0x0600_0100, 0xCAFE_F00D), (0x0700_0008, 0x0102_0304)]
    {
        hw.write32(addr, value, NonSeq);
    }
    hw.write8(0x0E00_0003, 0x5A, NonSeq);
    hw.write16(0x0400_0200, 0x2001, NonSeq); // IE
    hw
}

/// Every kind of region, at every size, misaligned included: `peek` sees what the bus reads.
#[test]
fn peek_reads_what_the_bus_reads() {
    let addrs = [
        0x0000_0000,
        0x0000_0002,
        0x0200_0011,
        0x0300_0023,
        0x0400_0200,
        0x0400_0004,
        0x0500_0001,
        0x0600_0102,
        0x0700_0009,
        0x0800_0000,
        0x0800_1000,
        0x0A00_0002,
        0x0E00_0003,
        0x0E00_0000,
        0x0100_0000,
        0xFFFF_FFFF,
    ];
    let mut hw = filled();
    hw.fetch32(0x0000_0000, NonSeq); // running the BIOS: peek ignores BIOS protection, the bus doesn't
    for addr in addrs {
        let peeked = (hw.peek::<u8>(addr), hw.peek::<u16>(addr), hw.peek::<u32>(addr));
        let read = (hw.read8(addr, NonSeq).value, hw.read16(addr, NonSeq).value, hw.read32(addr, NonSeq).value);
        assert_eq!(peeked, read, "{addr:#010x}");
    }
}

/// No time passes and no events run: the HBlank flag stays as the last sync point left it,
/// where a real read would first run the due `HBlankStart`.
#[test]
fn peek_charges_no_time_and_runs_no_events() {
    let mut hw = Hardware::default();
    hw.internal_cycles(1000); // past dot 960, but no sync point yet
    let now = hw.now();
    assert_eq!(hw.peek::<u16>(DISPSTAT) & HBLANK_FLAG, 0, "the due event hasn't run");
    assert_eq!(hw.now(), now, "no cycles charged");
    assert_eq!(hw.read16(DISPSTAT, NonSeq).value & HBLANK_FLAG, HBLANK_FLAG, "a real read syncs first");
}

/// Reading a register through `peek` changes nothing: `IF` stays pending.
#[test]
fn peek_leaves_registers_alone() {
    let mut hw = Hardware::default();
    hw.state.interrupts.request(Interrupt::VBlank);
    for _ in 0..3 {
        assert_eq!(hw.peek::<u16>(IF), Interrupt::VBlank.bit());
    }
}

#[test]
fn poke_writes_ram_without_charging_time() {
    let mut hw = Hardware::default();
    let now = hw.now();
    hw.poke::<u32>(0x0300_0040, 0xDEAD_BEEF);
    hw.poke::<u8>(0x0200_0001, 0x42);
    assert_eq!(hw.now(), now);
    assert_eq!(hw.read32(0x0300_0040, NonSeq).value, 0xDEAD_BEEF);
    assert_eq!(hw.read8(0x0200_0001, NonSeq).value, 0x42);
}

/// Unlike the bus, `poke` can patch BIOS and ROM (within the loaded ROM).
#[test]
fn poke_patches_bios_and_rom() {
    let mut hw = filled();
    hw.poke::<u32>(0x0000_0000, 0xE1A0_0000);
    hw.poke::<u16>(0x0800_0002, 0xBEEF);
    assert_eq!(hw.peek::<u32>(0x0000_0000), 0xE1A0_0000);
    assert_eq!(hw.peek::<u32>(0x0800_0000), 0xBEEF_6655);
    hw.poke::<u32>(0x0800_1000, 0xFFFF_FFFF); // past the 4-byte ROM: ignored
    assert_eq!(hw.peek::<u16>(0x0800_1000), 0x0800, "still the address-derived value");
}

/// Poking an IO register is writing it: the register reacts as usual (`IF` acknowledges).
#[test]
fn poke_to_a_register_is_a_write() {
    let mut hw = Hardware::default();
    hw.state.interrupts.request(Interrupt::VBlank);
    hw.poke::<u16>(IF, Interrupt::VBlank.bit());
    assert_eq!(hw.peek::<u16>(IF), 0);
}
