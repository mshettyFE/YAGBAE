//! The ring, the shared sequence counter, the merged view, and the text form.

use super::*;
use crate::state::PpuEvent;

const HBLANK_START: Event = Event::Ppu(PpuEvent::HBlankStart);
const LINE_END: Event = Event::Ppu(PpuEvent::LineEnd);

#[test]
fn ring_keeps_the_newest_entries_oldest_first() {
    let mut ring = Ring::new(3);
    for n in 1..=5 {
        ring.record(n);
    }
    assert_eq!(ring.iter().copied().collect::<Vec<_>>(), [3, 4, 5], "the two oldest dropped");
}

#[test]
#[should_panic(expected = "at least one entry")]
fn ring_needs_room() {
    let _: Ring<u8> = Ring::new(0);
}

/// The counter is shared: recording into two rings of different kinds interleaves their
/// sequence numbers in the order the recordings happened. (A stand-in second ring, since the
/// timeline only has events so far.)
#[test]
fn sequence_numbers_are_shared_across_rings() {
    let mut next_seq = 0;
    let mut events = Ring::new(10);
    let mut other = Ring::new(10);
    record(&mut next_seq, &mut events, 5, HBLANK_START);
    record(&mut next_seq, &mut other, 5, 'a'); // same cycle: the order comes from the counter
    record(&mut next_seq, &mut events, 9, LINE_END);
    fn seqs<K>(ring: &Ring<Record<K>>) -> Vec<u64> {
        ring.iter().map(|r| r.seq).collect()
    }
    assert_eq!(seqs(&events), [0, 2]);
    assert_eq!(seqs(&other), [1]);
}

/// The merged view is in recording order, numbered by the shared counter.
#[test]
fn merged_view_in_order() {
    let mut timeline = Timeline::new(TimelineCapacity::all(10));
    timeline.event(960, HBLANK_START);
    timeline.event(1232, LINE_END);
    let merged = timeline.merged();
    let summary: Vec<(u64, u64, TimelineKind)> = merged.iter().map(|e| (e.seq, e.time, e.kind)).collect();
    assert_eq!(summary, [(0, 960, TimelineKind::Event(HBLANK_START)), (1, 1232, TimelineKind::Event(LINE_END))]);
}

/// Dropping old entries doesn't renumber: sequence numbers keep counting.
#[test]
fn a_full_ring_keeps_counting() {
    let mut timeline = Timeline::new(TimelineCapacity::all(2));
    for time in 0..5 {
        timeline.event(time, LINE_END);
    }
    let seqs: Vec<u64> = timeline.merged().iter().map(|e| e.seq).collect();
    assert_eq!(seqs, [3, 4]);
}

#[test]
fn entries_print_one_per_line() {
    let entry = TimelineEntry { seq: 7, time: 1232, kind: TimelineKind::Event(LINE_END) };
    assert_eq!(entry.to_string(), "        1232  event Ppu(LineEnd)");
}

fn io(direction: IoDirection, offset: u32, size: Size, value: u32) -> IoAccess {
    IoAccess { direction, offset, size, value }
}

/// Events and IO accesses, in separate rings, come back interleaved in the order they were
/// recorded, including within one cycle.
#[test]
fn merged_view_interleaves_the_rings() {
    let mut timeline = Timeline::new(TimelineCapacity::all(10));
    timeline.io(950, io(IoDirection::Write, 0x004, Size::Half, 0x0010));
    timeline.event(960, HBLANK_START);
    timeline.io(960, io(IoDirection::Read, 0x004, Size::Half, 0x0012)); // same cycle as the event
    timeline.event(1232, LINE_END);
    let kinds: Vec<TimelineKind> = timeline.merged().iter().map(|e| e.kind).collect();
    assert_eq!(
        kinds,
        [
            TimelineKind::Io(io(IoDirection::Write, 0x004, Size::Half, 0x0010)),
            TimelineKind::Event(HBLANK_START),
            TimelineKind::Io(io(IoDirection::Read, 0x004, Size::Half, 0x0012)),
            TimelineKind::Event(LINE_END),
        ]
    );
}

/// Each kind has its own ring: a flood of IO doesn't push out events.
#[test]
fn a_flood_of_io_keeps_the_events() {
    let mut timeline = Timeline::new(TimelineCapacity::all(4));
    timeline.event(960, HBLANK_START);
    for time in 961..1000 {
        timeline.io(time, io(IoDirection::Read, 0x004, Size::Half, 0));
    }
    let merged = timeline.merged();
    assert_eq!(merged.first().map(|e| e.kind), Some(TimelineKind::Event(HBLANK_START)), "the event survived");
    assert_eq!(merged.len(), 1 + 4, "the event plus the IO ring's last four");
}

#[test]
fn io_entries_print_address_and_value_at_their_size() {
    let entry = |kind| TimelineEntry { seq: 0, time: 5000, kind: TimelineKind::Io(kind) }.to_string();
    assert_eq!(entry(io(IoDirection::Read, 0x004, Size::Half, 0x12)), "        5000  io read  0x04000004 = 0x0012");
    assert_eq!(entry(io(IoDirection::Write, 0x200, Size::Word, 0x0001_2001)), "        5000  io write 0x04000200 = 0x00012001");
    assert_eq!(entry(io(IoDirection::Write, 0x301, Size::Byte, 0x80)), "        5000  io write 0x04000301 = 0x80");
}

/// Each ring is sized on its own.
#[test]
fn capacities_are_per_ring() {
    let mut timeline = Timeline::new(TimelineCapacity { events: 1, io: 3, steps: 2, dma: 1, input: 1, backup: 1 });
    for time in 0..5 {
        timeline.event(time, LINE_END);
        timeline.io(time, io(IoDirection::Read, 0x006, Size::Half, time as u32));
    }
    let merged = timeline.merged();
    let events = merged.iter().filter(|e| matches!(e.kind, TimelineKind::Event(_))).count();
    assert_eq!((events, merged.len() - events), (1, 3));
}

/// CPU steps print the state, address and raw opcode, then the disassembly (padded so the CPSR
/// column lines up), then the CPSR decoded.
#[test]
fn cpu_steps_print_state_address_opcode_and_disassembly() {
    let entry = |step| TimelineEntry { seq: 0, time: 64, kind: TimelineKind::Cpu(step) }.to_string();
    let arm = CpuStep { kind: StepKind::Instruction, address: 0x0800_0000, opcode: 0xE3A0_0001, cpsr: 0x1F };
    let thumb = CpuStep { kind: StepKind::Instruction, address: 0x0800_0102, opcode: 0x2001, cpsr: 0x3F };
    let irq = CpuStep { kind: StepKind::Interrupt, ..arm };
    assert_eq!(entry(arm), format!("          64  cpu arm   0x08000000  e3a00001  {:<40} cpsr nzcv ift sys", "mov r0, #1"));
    assert_eq!(entry(thumb), format!("          64  cpu thumb 0x08000102      2001  {:<40} cpsr nzcv ifT sys", "movs r0, #1"));
    assert!(entry(irq).ends_with("cpsr nzcv ift sys  IRQ taken instead"), "{}", entry(irq));
    let garbage = CpuStep { cpsr: 0x0000_0005, ..arm }; // mode bits aren't a mode
    assert!(entry(garbage).ends_with("cpsr 00000005"), "raw when it can't be decoded: {}", entry(garbage));
}

/// DMA units print the channel, the unit size, and where from and to.
#[test]
fn dma_steps_print_channel_size_and_addresses() {
    let step = DmaStep { channel: 3, source: 0x0300_0000, destination: 0x0600_0000, size: Size::Word };
    let entry = TimelineEntry { seq: 0, time: 64, kind: TimelineKind::Dma(step) }.to_string();
    assert_eq!(entry, "          64  dma3 word 0x03000000 -> 0x06000000");
    let half = TimelineEntry { seq: 0, time: 64, kind: TimelineKind::Dma(DmaStep { size: Size::Half, ..step }) }.to_string();
    assert_eq!(half, "          64  dma3 half 0x03000000 -> 0x06000000");
}

/// Input changes print the keys held from then on, in bit order, or `-`.
#[test]
fn input_changes_print_the_keys_held() {
    use crate::state::Button;
    let entry = |held: Keys| TimelineEntry { seq: 0, time: 64, kind: TimelineKind::Input(held) }.to_string();
    assert_eq!(entry([Button::Start, Button::A].into_iter().collect()), "          64  input held A+Start");
    assert_eq!(entry(Keys::default()), "          64  input held -");
}

/// Each backup entry's line: what happened to the save, in words.
#[test]
fn backup_entries_print() {
    use BackupCommand as C;
    let cases = [
        (C::NoChip { offset: 0x123, value: 0x5A }, "no chip: write 0x5a at 0x00123 ignored"),
        (C::SramWrite { offset: 0x7FFF, value: 0x01 }, "sram write 0x07fff = 0x01"),
        (C::FlashIdMode { on: true }, "flash id mode on"),
        (C::FlashWrite { offset: 0x1_0010, value: 0x5A, stored: 0x5A }, "flash write 0x10010 = 0x5a"),
        (C::FlashWrite { offset: 0x10, value: 0x3C, stored: 0x30 }, "flash write 0x00010 = 0x3c, stored 0x30 (not erased first)"),
        (C::FlashEraseSector { offset: 0x3000 }, "flash erase sector 0x03000"),
        (C::FlashEraseChip, "flash erase chip"),
        (C::FlashBank { bank: 1 }, "flash bank 1"),
        (C::FlashUnexpected { offset: 0x10, value: 0x00 }, "flash: write 0x00 at 0x0010 no command expects, ignored"),
        (C::EepromRead { block: 2 }, "eeprom read block 0x002"),
        (C::EepromWrite { block: 0x3FF }, "eeprom write block 0x3ff"),
        (C::EepromInvalid { bits: 10 }, "eeprom: 10 bits that aren't a command, ignored"),
    ];
    for (command, text) in cases {
        let entry = TimelineEntry { seq: 0, time: 5000, kind: TimelineKind::Backup(command) };
        assert_eq!(entry.to_string(), format!("        5000  backup {text}"));
    }
}

/// Only what changes the chip's contents changes the save.
#[test]
fn which_backup_commands_change_the_save() {
    use BackupCommand as C;
    let changes = [
        C::SramWrite { offset: 0, value: 0 },
        C::FlashWrite { offset: 0, value: 0, stored: 0 },
        C::FlashEraseSector { offset: 0 },
        C::FlashEraseChip,
        C::EepromWrite { block: 0 },
    ];
    let leaves = [
        C::NoChip { offset: 0, value: 0 },
        C::FlashIdMode { on: true },
        C::FlashBank { bank: 1 },
        C::FlashUnexpected { offset: 0, value: 0 },
        C::EepromRead { block: 0 },
        C::EepromInvalid { bits: 3 },
    ];
    assert!(changes.iter().all(|command| command.changes_save()));
    assert!(leaves.iter().all(|command| !command.changes_save()));
}

/// Each ring has a distinct name, in `ALL`'s order.
#[test]
fn ring_names_are_distinct() {
    let names: Vec<&str> = TimelineRing::ALL.iter().map(|ring| ring.name()).collect();
    assert_eq!(names, ["events", "io", "steps", "dma", "input", "backup"]);
}

/// The capacity is per ring: `all` sets every ring; `set` changes one; `default` is the core's.
#[test]
fn capacity_is_per_ring() {
    let mut capacity = TimelineCapacity::all(7);
    for ring in TimelineRing::ALL {
        assert_eq!(capacity.get(ring), 7);
    }
    capacity.set(TimelineRing::Backup, 9);
    assert_eq!((capacity.get(TimelineRing::Backup), capacity.get(TimelineRing::Events)), (9, 7));
    assert_eq!(TimelineCapacity::default().get(TimelineRing::Backup), 262_144);
}

/// The dump is the merged view, oldest first by the shared counter, under a header naming each
/// ring's coverage (the cycle its oldest entry reaches back to).
#[test]
fn dump_is_ordered_and_marks_coverage() {
    let capacity = TimelineCapacity { events: 1, io: 3, steps: 1, dma: 1, input: 1, backup: 1 };
    let mut timeline = Timeline::new(capacity);
    timeline.event(10, HBLANK_START); // dropped: the event ring holds one
    timeline.io(20, io(IoDirection::Write, 0x004, Size::Half, 0x0010)); // seq 1
    timeline.event(30, LINE_END); // seq 2
    timeline.io(40, io(IoDirection::Read, 0x004, Size::Half, 0x0012)); // seq 3
    let lines: Vec<String> = timeline.dump().lines().map(str::to_string).collect();
    assert_eq!(lines[0], "# timeline: 3 entries, cycles 20..40");
    assert_eq!(lines[1], "# coverage: events from 30, io from 20");
    assert!(lines[2].ends_with("io write 0x04000004 = 0x0010"), "{}", lines[2]);
    assert!(lines[3].ends_with("event Ppu(LineEnd)"), "{}", lines[3]);
    assert!(lines[4].ends_with("io read  0x04000004 = 0x0012"), "{}", lines[4]);
}

#[test]
fn dump_of_an_empty_timeline_is_a_line() {
    assert_eq!(Timeline::new(TimelineCapacity::all(4)).dump(), "# timeline: empty\n");
}

/// The input ring is one of the kinds merged: the keys the host held are in the dump.
#[test]
fn dump_includes_the_input_ring() {
    use crate::state::Button;
    let mut timeline = Timeline::new(TimelineCapacity::all(4));
    timeline.input(64, [Button::A].into_iter().collect());
    let dump = timeline.dump();
    assert!(dump.contains("# coverage: input from 64"), "{dump}");
    assert!(dump.contains("input held A"), "{dump}");
}
