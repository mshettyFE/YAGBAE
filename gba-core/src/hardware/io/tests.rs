//! IO dispatch through the real bus path: routing to `Interrupts`, `WaitStates`, `Dma` and `Timers`, byte /
//! halfword / word conversion, and the open-bus decoder.

use crate::bus::Access::{NonSeq, Seq};
use crate::bus::Bus;
use crate::hardware::Hardware;
use crate::hardware::interrupts::Interrupt;

const IO: u32 = 0x0400_0000;
const IE: u32 = IO + 0x200;
const IF: u32 = IO + 0x202;
const WAITCNT: u32 = IO + 0x204;
const IME: u32 = IO + 0x208;
const DISPSTAT_ADDR: u32 = IO + 0x004;

fn read16(hw: &mut Hardware, addr: u32) -> u16 {
    hw.read16(addr, NonSeq).value
}

#[test]
fn interrupt_registers_route_to_interrupts() {
    let mut hw = Hardware::default();
    hw.write16(IE, Interrupt::VBlank.bit() | Interrupt::Timer0.bit(), NonSeq);
    hw.write16(IME, 1, NonSeq);
    assert_eq!(read16(&mut hw, IE), Interrupt::VBlank.bit() | Interrupt::Timer0.bit());
    assert_eq!(read16(&mut hw, IME), 1);
    assert!(!hw.irq_line(), "nothing requested yet");
    hw.state.interrupts.request(Interrupt::VBlank);
    assert_eq!(read16(&mut hw, IF), Interrupt::VBlank.bit());
    assert!(hw.irq_line());
}

/// Games commonly acknowledge with a halfword write of the bit they handled.
#[test]
fn writing_if_acknowledges() {
    let mut hw = Hardware::default();
    hw.state.interrupts.request(Interrupt::VBlank);
    hw.state.interrupts.request(Interrupt::HBlank);
    hw.write16(IF, Interrupt::VBlank.bit(), NonSeq);
    assert_eq!(read16(&mut hw, IF), Interrupt::HBlank.bit());
}

/// A word at 0x200 covers IE (low half) and IF (high half): one store sets IE and acknowledges
/// IF, each through its own register's rules.
#[test]
fn a_word_access_is_two_halfword_registers() {
    let mut hw = Hardware::default();
    hw.state.interrupts.request(Interrupt::Dma0);
    hw.state.interrupts.request(Interrupt::Keypad);
    hw.write32(IE, (Interrupt::Dma0.bit() as u32) << 16 | Interrupt::Keypad.bit() as u32, NonSeq);
    assert_eq!(read16(&mut hw, IE), Interrupt::Keypad.bit());
    assert_eq!(read16(&mut hw, IF), Interrupt::Keypad.bit(), "Dma0 acknowledged, Keypad still pending");
    assert_eq!(hw.read32(IE, NonSeq).value, (Interrupt::Keypad.bit() as u32) << 16 | Interrupt::Keypad.bit() as u32);
}

/// A byte write to IF's high byte acknowledges only high-byte bits, even though the halfword
/// it lands in also holds the low byte.
#[test]
fn byte_writes_reach_registers_with_a_mask() {
    let mut hw = Hardware::default();
    hw.state.interrupts.request(Interrupt::VBlank); // bit 0, low byte
    hw.state.interrupts.request(Interrupt::Dma0); // bit 8, high byte
    hw.write8(IF + 1, 0xFF, NonSeq);
    assert_eq!(read16(&mut hw, IF), Interrupt::VBlank.bit());
    // And byte reads take one byte of the register.
    hw.write16(IE, 0x1234, NonSeq);
    assert_eq!([hw.read8(IE, NonSeq).value, hw.read8(IE + 1, NonSeq).value], [0x34, 0x12]);
}

#[test]
fn waitcnt_routes_to_wait_states_and_changes_rom_timing() {
    let mut hw = Hardware::default();
    hw.insert(vec![0; 0x100]);
    assert_eq!(hw.read16(0x0800_0002, Seq).cycles, 3, "reset: window 0 sequential = 2 wait states");
    hw.write16(WAITCNT, 0x4317, NonSeq);
    assert_eq!(read16(&mut hw, WAITCNT), 0x4317);
    assert_eq!(hw.read16(0x0800_0002, Seq).cycles, 2, "3/1 setting: 1 wait state");
    assert_eq!(hw.read16(0x0800_0002, NonSeq).cycles, 4);
}

/// The usual startup idiom: read WAITCNT, OR in bits, write it back.
#[test]
fn waitcnt_read_modify_write_by_byte() {
    let mut hw = Hardware::default();
    hw.write16(WAITCNT, 0x4000, NonSeq); // prefetch enable
    let low = hw.read8(WAITCNT, NonSeq).value;
    hw.write8(WAITCNT, low | 0x17, NonSeq);
    assert_eq!(read16(&mut hw, WAITCNT), 0x4017, "the high byte survives a low-byte write");
}

/// The DMA block routes to `Dma`: only the control registers read back; `SAD` is write-only,
/// so a read of it is open bus. Reaching every channel's registers.
#[test]
fn dma_registers_route_to_dma() {
    let mut hw = Hardware::default();
    hw.insert(vec![0xAA, 0xBB, 0xCC, 0xDD]); // the lines carry 0xDDCC_BBAA after a fetch
    for n in 0..crate::hardware::dma::CHANNELS as u32 {
        let channel = IO + 0x0B0 + 12 * n;
        hw.write32(channel, 0x0300_0000, NonSeq); // SAD: write-only
        hw.write32(channel + 8, 0x0400_0010, NonSeq); // CNT_L = 0x10, CNT_H = 0x0400 (word units)
        hw.fetch32(0x0800_0000, NonSeq); // the lines carry the fetched word, not the stores
        assert_eq!(hw.read32(channel, NonSeq).value, 0xDDCC_BBAA, "DMA{n} SAD is write-only: open bus");
        assert_eq!(hw.read32(channel + 8, NonSeq).value, 0x0400_0000, "DMA{n} CNT_L, CNT_H");
    }
}

/// The timer block routes to `Timers`, on every timer. Writing all 1s to `CNT_H` reads back
/// as only the bits that exist (`0x00C7`, start included), which plain storage wouldn't do.
#[test]
fn timer_registers_route_to_timers() {
    let mut hw = Hardware::default();
    for n in 0..crate::hardware::timers::TIMERS as u32 {
        let timer = IO + 0x100 + 4 * n;
        let reload = 0x1000 + n;
        hw.write32(timer, 0xFFFF_0000 | reload, NonSeq);
        assert_eq!(hw.read32(timer, NonSeq).value, 0x00C7_0000 | reload, "timer {n}: control bits, then the counter");
    }
}

/// A write's new value: the masked bytes from the write, the rest kept; with a writable mask,
/// read-only bits are kept whatever the byte mask.
#[test]
fn byte_masks_merge_writes() {
    use crate::hardware::io::ByteMask;
    assert_eq!([ByteMask::Low, ByteMask::High, ByteMask::Both].map(|m| m.merge(0x1234, 0xABCD)), [0x12CD, 0xAB34, 0xABCD]);
    assert_eq!(ByteMask::Both.merge_writable(0x1234, 0xABCD, 0x0FF0), 0x1BC4);
    assert_eq!(ByteMask::High.merge_writable(0x1234, 0xABCD, 0x0FF0), 0x1B34);
}

/// A 32-bit word no device drives reads open bus: before any fetch that's zero, and writes to
/// it change nothing (`design/bus.md`, "IO is a decoder, not a float").
#[test]
fn an_unowned_word_reads_open_bus() {
    let mut hw = Hardware::default();
    let unowned = IO + 0x058; // the gap between the PPU's registers and the APU's
    hw.write32(unowned, 0xAABB_CCDD, NonSeq);
    assert_eq!(hw.read32(unowned, NonSeq).value, 0, "nothing drives it; the lines are zero");
    // A fetch drives the lines; the unowned word now reads them, lane by lane.
    hw.insert(vec![0x11, 0x22, 0x33, 0x44]);
    hw.fetch32(0x0800_0000, NonSeq);
    assert_eq!(read16(&mut hw, unowned), 0x2211);
    assert_eq!(hw.read8(unowned + 3, NonSeq).value, 0x44);
}

/// IME's register is bit 0 only and the halfword after it (0x20A) is unused: the word answers
/// (IME is readable), so the unused half reads 0 whatever was written.
#[test]
fn a_word_with_one_readable_half_answers_and_zeros_the_other() {
    let mut hw = Hardware::default();
    hw.write32(IME, 0x1234_FFFF, NonSeq);
    assert_eq!(read16(&mut hw, IME), 1, "bit 0 only");
    assert_eq!(read16(&mut hw, IME + 2), 0, "the unused half reads 0");
}

/// The IO decoder, per 32-bit word.
mod decoder {
    use super::*;

    /// A wholly write-only word (the PPU's scroll, 0x010) doesn't answer.
    #[test]
    fn a_wholly_write_only_word_is_open_bus() {
        let mut hw = Hardware::default();
        hw.write32(IO + 0x010, 0x1234_5678, NonSeq);
        hw.insert(vec![0xAA, 0xBB, 0xCC, 0xDD]);
        hw.fetch32(0x0800_0000, NonSeq);
        assert_eq!(hw.read32(IO + 0x010, NonSeq).value, 0xDDCC_BBAA, "the fetched opcode");
    }

    /// The DMA count word (0x0B8): `CNT_L` is write-only but `CNT_H` is readable, so the word
    /// answers and `CNT_L` reads 0 rather than the lines.
    #[test]
    fn a_readable_half_makes_the_word_answer_and_the_other_read_zero() {
        let mut hw = Hardware::default();
        hw.insert(vec![0x11, 0x22, 0x33, 0x44]);
        hw.fetch32(0x0800_0000, NonSeq); // the lines carry 0x44332211
        assert_eq!(read16(&mut hw, IO + 0x0B8), 0, "CNT_L is write-only");
        assert_eq!(read16(&mut hw, IO + 0x0BA), 0, "CNT_H's reset value");
    }

    /// `MOSAIC` (0x04C) beside unused (0x04E): the word has no readable half, so it reads open
    /// bus (`bus.md`; GBATEK contradicts itself here, so this is the chosen policy).
    #[test]
    fn the_mosaic_word_is_open_bus() {
        let mut hw = Hardware::default();
        hw.insert(vec![0x11, 0x22, 0x33, 0x44]);
        hw.fetch32(0x0800_0000, NonSeq);
        assert_eq!(read16(&mut hw, IO + 0x04C), 0x2211);
        assert_eq!(read16(&mut hw, IO + 0x04E), 0x4433);
    }

    /// `peek` (the debugger) follows the same rule.
    #[test]
    fn peek_sees_the_same_decoder() {
        let mut hw = Hardware::default();
        hw.insert(vec![0x11, 0x22, 0x33, 0x44]);
        hw.fetch32(0x0800_0000, NonSeq);
        assert_eq!(hw.peek::<u32>(IO + 0x010), 0x4433_2211, "write-only word: open bus");
        assert_eq!(hw.peek::<u16>(IO + 0x0B8), 0, "write-only half of a readable word");
    }
}

/// IO registers are on a 32-bit bus with no wait states, including through the dispatch.
#[test]
fn io_accesses_cost_one_cycle() {
    let mut hw = Hardware::default();
    assert_eq!(hw.read16(IE, NonSeq).cycles, 1);
    assert_eq!(hw.write32(IE, 0, NonSeq).cycles, 1);
}

mod timeline {
    use super::*;
    use crate::bus::Size;
    use crate::trace::{IoAccess, IoDirection, TimelineCapacity, TimelineKind};

    /// The IO entries recorded, as `(time, access)`.
    fn io_entries(hw: &Hardware) -> Vec<(u64, IoAccess)> {
        hw.timeline()
            .iter()
            .filter_map(|e| match e.kind {
                TimelineKind::Io(access) => Some((e.time, access)),
                _ => None,
            })
            .collect()
    }

    /// One entry per access the program made, at its size, with the value read or written.
    #[test]
    fn records_each_bus_access_to_io() {
        let mut hw = Hardware::default();
        hw.enable_timeline(TimelineCapacity::all(100));
        hw.write32(IE, 0x0001_2001, NonSeq); // IE and IF in one word: one entry
        let start = hw.now();
        let value = read16(&mut hw, IE);
        hw.write8(IME, 1, NonSeq);
        assert_eq!(
            io_entries(&hw),
            [
                (0, IoAccess { direction: IoDirection::Write, offset: 0x200, size: Size::Word, value: 0x0001_2001 }),
                (start, IoAccess { direction: IoDirection::Read, offset: 0x200, size: Size::Half, value: value as u32 }),
                (start + 1, IoAccess { direction: IoDirection::Write, offset: 0x208, size: Size::Byte, value: 1 }),
            ]
        );
    }

    /// Only the IO block, and only real bus accesses: RAM traffic and debugger peeks/pokes
    /// aren't the program's IO history.
    #[test]
    fn ignores_memory_and_debugger_access() {
        let mut hw = Hardware::default();
        hw.enable_timeline(TimelineCapacity::all(100));
        hw.write32(0x0300_0000, 1, NonSeq);
        hw.read32(0x0800_0000, NonSeq);
        hw.peek::<u16>(DISPSTAT_ADDR);
        hw.poke::<u16>(IE, 0x0001);
        assert!(io_entries(&hw).is_empty());
    }

    /// A read runs due events first, so the timeline shows the event, then the read that saw
    /// its effect.
    #[test]
    fn events_before_the_read_that_syncs_them() {
        let mut hw = Hardware::default();
        hw.enable_timeline(TimelineCapacity::all(100));
        hw.internal_cycles(1000); // HBlankStart (dot 960) due, not yet run
        let flags = read16(&mut hw, DISPSTAT_ADDR);
        let kinds: Vec<TimelineKind> = hw.timeline().iter().map(|e| e.kind).collect();
        assert!(matches!(kinds.as_slice(), [TimelineKind::Event(_), TimelineKind::Io(_)]), "{kinds:?}");
        assert_eq!(flags & 0b10, 0b10, "and the read saw HBlank");
    }
}

mod profile {
    use super::*;
    use crate::bus::Size;
    use crate::profile::{AccessKey, AccessKind};

    const UNOWNED: u32 = IO + 0x058; // the gap before the APU: no device yet

    fn key(address: u32, size: Size, kind: AccessKind) -> AccessKey {
        AccessKey { address, size, kind }
    }

    /// Off by default: nothing is counted until profiling is switched on.
    #[test]
    fn off_by_default() {
        let mut hw = Hardware::default();
        read16(&mut hw, DISPSTAT_ADDR);
        assert!(hw.profile().is_empty());
    }

    /// Every access counts, under its aligned address, size and kind, whatever the address is:
    /// RAM, IO and unmapped alike. A misaligned access counts at the address it reached.
    #[test]
    fn counts_every_access_by_address_size_and_kind() {
        let mut hw = Hardware::default();
        hw.enable_profile();
        hw.write32(0x0300_0010, 1, NonSeq);
        hw.read32(0x0300_0013, NonSeq); // forced down to 0x0300_0010
        read16(&mut hw, DISPSTAT_ADDR);
        hw.read8(0x0100_0000, NonSeq); // unmapped
        hw.fetch32(0x0800_0000, NonSeq);
        assert_eq!(
            hw.profile().entries,
            [
                (key(0x0100_0000, Size::Byte, AccessKind::Read), 1),
                (key(0x0300_0010, Size::Word, AccessKind::Read), 1),
                (key(0x0300_0010, Size::Word, AccessKind::Write), 1),
                (key(0x0400_0004, Size::Half, AccessKind::Read), 1),
                (key(0x0800_0000, Size::Word, AccessKind::Fetch), 1),
            ]
        );
    }

    /// The missing-hardware view classifies each address with the memory map: unmapped memory,
    /// and IO accesses touching an unimplemented register. A word covering an implemented and
    /// an unimplemented register (IME at 0x208, nothing at 0x20A) is kept.
    #[test]
    fn missing_hardware_classifies_addresses() {
        let mut hw = Hardware::default();
        hw.enable_profile();
        read16(&mut hw, DISPSTAT_ADDR); // implemented
        hw.write16(IME, 1, NonSeq); // implemented
        hw.write32(IME, 0x0001_0001, NonSeq); // IME plus unimplemented 0x20A
        hw.write16(UNOWNED, 1, NonSeq); // unimplemented
        hw.read16(0x0100_0000, NonSeq); // unmapped
        hw.write32(0x0300_0000, 1, NonSeq); // RAM
        let missing: Vec<AccessKey> = hw.missing_hardware().entries.into_iter().map(|(key, _)| key).collect();
        assert_eq!(
            missing,
            [key(0x0100_0000, Size::Half, AccessKind::Read), key(UNOWNED, Size::Half, AccessKind::Write), key(IME, Size::Word, AccessKind::Write)]
        );
    }

    /// Debugger peeks and pokes aren't the program's: never counted. Disabling frees the counts;
    /// enabling again starts from empty.
    #[test]
    fn ignores_the_debugger_and_toggles() {
        let mut hw = Hardware::default();
        hw.enable_profile();
        hw.peek::<u16>(UNOWNED);
        hw.poke::<u16>(UNOWNED, 1);
        assert!(hw.profile().is_empty());
        hw.write16(UNOWNED, 1, NonSeq);
        assert_eq!(hw.profile().total(), 1);
        hw.disable_profile();
        assert!(hw.profile().is_empty());
        hw.write16(UNOWNED, 1, NonSeq);
        hw.enable_profile();
        assert!(hw.profile().is_empty(), "nothing counted while off");
    }
}
