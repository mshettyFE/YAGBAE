//! The console: skip-BIOS start, running a ROM program, frame boundaries, and `run`'s stop
//! reasons (step limit, frame done, breakpoints, watchpoints).

use super::*;
use crate::cpu::CARTRIDGE_ENTRY;

const LINE: u64 = 1232;
const FRAME: u64 = LINE * 228;
const WIGGLE_ROOM: u64 = 20;

/// ARM opcodes, little-endian, as a ROM image.
fn rom(opcodes: &[u32]) -> Vec<u8> {
    opcodes.iter().flat_map(|op| op.to_le_bytes()).collect()
}

const MOV_R0_1: u32 = 0xE3A0_0001; // mov r0, #1
const ADD_R0_R0_1: u32 = 0xE280_0001; // add r0, r0, #1
const B_SELF: u32 = 0xEAFF_FFFE; // b .

#[test]
fn starts_at_the_cartridge_in_system_mode() {
    let gba = Gba::new(rom(&[B_SELF]));
    assert_eq!(gba.cpu_state().registers[13], 0x0300_7F00, "System mode's stack pointer");
    assert_eq!(gba.cpu_state().registers[15], CARTRIDGE_ENTRY + 8, "pipeline filled from the entry point");
}

/// The timeline dump is `None` until tracing is on, then the merged view, input included.
#[test]
fn timeline_dump_needs_tracing() {
    let mut gba = Gba::new(rom(&[B_SELF]));
    assert_eq!(gba.timeline_dump(), None, "off: nothing to dump");
    gba.enable_timeline(TimelineCapacity::all(8));
    gba.set_keys([crate::state::Button::A].into_iter().collect());
    gba.run(1);
    let dump = gba.timeline_dump().expect("tracing is on");
    assert!(dump.starts_with("# timeline:"), "{dump}");
    assert!(dump.contains("input from"), "{dump}");
}

/// Recording input is the mirror of replaying it: `start_recording` seeds the log with the keys
/// held now, and `set_keys` appends each change once (a repeat is dropped).
#[test]
fn recording_input_appends_each_change() {
    use crate::state::{Button, Keys};
    let mut gba = Gba::new(rom(&[B_SELF]));
    gba.start_recording();
    let a: Keys = [Button::A].into_iter().collect();
    let ab: Keys = [Button::A, Button::B].into_iter().collect();
    gba.set_keys(a);
    gba.set_keys(a); // a repeat: not a change
    gba.run(1);
    gba.set_keys(ab);
    gba.set_keys(ab); // repeat
    let log = gba.stop_recording().expect("recording");
    let changes: Vec<Keys> = log.changes().iter().map(|change| change.buttons).collect();
    assert_eq!(changes, [Keys::default(), a, ab], "seeded with the start, then each change once");
}

#[test]
fn runs_a_rom_program() {
    let mut gba = Gba::new(rom(&[MOV_R0_1, ADD_R0_R0_1, ADD_R0_R0_1, B_SELF]));
    assert_eq!(gba.run(3), Stop::StepLimit, "exactly the steps asked for");
    assert_eq!(gba.cpu_state().registers[0], 3);
    // Then it spins on the branch-to-self.
    gba.run(10);
    assert_eq!((gba.cpu_state().registers[0], gba.cpu_state().registers[15]), (3, CARTRIDGE_ENTRY + 0xC + 8));
}

/// The first frame ends when VBlank starts (line 160); after that, every frame is a whole
/// frame's worth of cycles (to within one instruction, the granularity of the loop).
#[test]
fn run_frame_stops_at_each_vblank() {
    let mut gba = Gba::new(rom(&[B_SELF]));
    gba.run_frame();
    let first = gba.cycles();
    assert!((160 * LINE..160 * LINE + WIGGLE_ROOM).contains(&first), "first frame ended at {first}");
    for frame in 1..=3 {
        gba.run_frame();
        let at = gba.cycles();
        assert!((160 * LINE + frame * FRAME..160 * LINE + frame * FRAME + WIGGLE_ROOM).contains(&at), "frame {frame} ended at {at}");
    }
}

/// The frame count (VBlank entries) advances once per frame, and the snapshot agrees.
#[test]
fn the_frame_count_advances_at_each_vblank() {
    let mut gba = Gba::new(rom(&[B_SELF]));
    assert_eq!(gba.frames(), 0);
    gba.run_frame();
    assert_eq!((gba.frames(), gba.ppu_state().frames), (1, 1));
    gba.run_frame();
    assert_eq!(gba.frames(), 2);
}

#[test]
fn run_stops_at_the_end_of_a_frame() {
    let mut gba = Gba::new(rom(&[B_SELF]));
    assert_eq!(gba.run(u64::MAX), Stop::FrameDone);
    assert!((160 * LINE..160 * LINE + WIGGLE_ROOM).contains(&gba.cycles()));
}

/// A breakpoint stops before its instruction runs; running again executes it and carries on.
#[test]
fn breakpoint_stops_before_its_instruction() {
    let mut gba = Gba::new(rom(&[MOV_R0_1, ADD_R0_R0_1, ADD_R0_R0_1, B_SELF]));
    gba.add_breakpoint(CARTRIDGE_ENTRY + 8); // the second add
    assert_eq!(gba.run(100), Stop::Breakpoint(CARTRIDGE_ENTRY + 8));
    assert_eq!(gba.cpu_state().registers[0], 2, "the mov and the first add ran, not the second add");
    assert_eq!(gba.run(1), Stop::StepLimit, "resuming runs the instruction it stopped at");
    assert_eq!(gba.cpu_state().registers[0], 3);
}

/// The debugger's register write (`G`/`P`): a register takes the value, and writing R15 refills
/// the pipeline, so the next `run` executes where the value points.
#[test]
fn set_cpu_registers_writes_registers_and_pc() {
    let mut gba = Gba::new(rom(&[MOV_R0_1, ADD_R0_R0_1, B_SELF]));
    let state = gba.cpu_state();
    let mut registers = state.registers;
    registers[0] = 0x1234_5678;
    registers[15] = CARTRIDGE_ENTRY + 4 + 8; // the pipelined r15 for the second instruction
    gba.set_cpu_registers(registers, state.cpsr.to_bits());

    assert_eq!(gba.cpu_state().registers[0], 0x1234_5678);
    assert_eq!(gba.cpu_state().pipeline.next_instruction, CARTRIDGE_ENTRY + 4, "PC points at the second instruction");
    gba.run(1);
    assert_eq!(gba.cpu_state().registers[0], 0x1234_5679, "the add ran, not the mov");
}

/// `run_until` stops with `Stop::Condition` on the step after which the predicate holds.
#[test]
fn run_until_stops_when_the_condition_holds() {
    let mut gba = Gba::new(rom(&[MOV_R0_1, ADD_R0_R0_1, ADD_R0_R0_1, B_SELF]));
    assert_eq!(gba.run_until(u64::MAX, |g| g.cpu_state().registers[0] == 3), Stop::Condition);
    assert_eq!(gba.cpu_state().registers[0], 3);
}

/// A predicate that never holds leaves `run_until` like `run`: a step limit.
#[test]
fn run_until_gives_up_at_the_step_limit() {
    let mut gba = Gba::new(rom(&[B_SELF]));
    assert_eq!(gba.run_until(5, |_| false), Stop::StepLimit);
}

/// A `vcount` condition: stop on the requested scanline, checked in the core's loop.
#[test]
fn run_until_stops_on_a_scanline() {
    let mut gba = Gba::new(rom(&[B_SELF]));
    assert_eq!(gba.run_until(u64::MAX, |g| g.ppu_state().line == 50), Stop::Condition);
    assert_eq!(gba.ppu_state().line, 50);
}

/// An `irq` condition: stop on the step that takes an enabled interrupt.
#[test]
fn run_until_stops_when_an_interrupt_is_taken() {
    let mut gba = Gba::new(rom(&[B_SELF]));
    gba.poke16(0x0400_0200, 1 << 3); // IE: timer 0
    gba.poke16(0x0400_0208, 1); // IME
    gba.poke16(0x0400_0100, 0xFF00); // TM0CNT_L: reload
    gba.poke16(0x0400_0102, 1 << 7 | 1 << 6); // TM0CNT_H: start, IRQ
    assert_eq!(gba.run_until(u64::MAX, |g| g.took_interrupt()), Stop::Condition);
    assert_eq!(gba.cpu_state().cpsr.mode, crate::state::Mode::Irq);
}

/// A load from unmapped memory gets the prefetched opcode: `[$+8]` in ARM; in THUMB from the
/// cartridge (a 16-bit bus), `[$+4]` on both halves. GBATEK, "Unpredictable Things".
#[test]
fn unmapped_loads_see_the_prefetched_opcode() {
    const MOV_R0_UNMAPPED: u32 = 0xE3A0_0401; // mov r0, #0x01000000
    const LDR_R1_R0: u32 = 0xE590_1000; // ldr r1, [r0]
    const MOV_R2_42: u32 = 0xE3A0_2042; // mov r2, #0x42: $+8 from the ldr
    let mut gba = Gba::new(rom(&[MOV_R0_UNMAPPED, LDR_R1_R0, B_SELF, MOV_R2_42]));
    gba.run(2);
    assert_eq!(gba.cpu_state().registers[1], MOV_R2_42, "ARM");

    let arm = rom(&[
        0xE28F_3001, // add r3, pc, #1: the THUMB code below, with the THUMB bit
        0xE12F_FF13, // bx r3
    ]);
    let thumb: [u16; 5] = [
        0x2001, // movs r0, #1
        0x0600, // lsls r0, r0, #24: 0x01000000
        0x6801, // ldr r1, [r0]
        0xE7FE, // b .
        0x2242, // movs r2, #0x42: $+4 from the ldr
    ];
    let mut gba = Gba::new([arm, thumb.iter().flat_map(|h| h.to_le_bytes()).collect()].concat());
    gba.run(5);
    assert_eq!(gba.cpu_state().registers[1], 0x2242_2242, "THUMB from the cartridge");
}

/// In a loop, the breakpoint is hit again every time round; removing it lets the loop run.
#[test]
fn breakpoint_in_a_loop_hits_every_iteration() {
    let mut gba = Gba::new(rom(&[MOV_R0_1, B_SELF]));
    gba.add_breakpoint(CARTRIDGE_ENTRY + 4);
    assert_eq!(gba.run(100), Stop::Breakpoint(CARTRIDGE_ENTRY + 4));
    assert_eq!(gba.run(100), Stop::Breakpoint(CARTRIDGE_ENTRY + 4), "one step round the loop, then stops again");
    gba.remove_breakpoint(CARTRIDGE_ENTRY + 4);
    assert_eq!(gba.run(100), Stop::StepLimit);
}

/// `run_frame` is for frontends: it runs through breakpoints to the frame's end.
#[test]
fn run_frame_runs_through_breakpoints() {
    let mut gba = Gba::new(rom(&[B_SELF]));
    gba.add_breakpoint(CARTRIDGE_ENTRY);
    gba.run_frame();
    assert!((160 * LINE..160 * LINE + 20).contains(&gba.cycles()));
}

/// Inspection through the console: a peek sees what the program stored and costs no time; a
/// poke changes what the program loads.
#[test]
fn peek_and_poke_through_the_console() {
    const MOV_R1_IWRAM: u32 = 0xE3A0_1403; // mov r1, #0x03000000
    const MOV_R0_0X42: u32 = 0xE3A0_0042; // mov r0, #0x42
    const STR_R0_R1: u32 = 0xE581_0000; // str r0, [r1]
    const LDR_R2_R1: u32 = 0xE591_2000; // ldr r2, [r1]
    let mut gba = Gba::new(rom(&[MOV_R1_IWRAM, MOV_R0_0X42, STR_R0_R1, LDR_R2_R1, B_SELF]));
    gba.run(3);
    let cycles = gba.cycles();
    assert_eq!(gba.peek32(0x0300_0000), 0x42, "the stored value");
    assert_eq!((gba.peek16(0x0300_0000), gba.peek8(0x0300_0001)), (0x42, 0));
    assert_eq!(gba.cycles(), cycles, "peeks cost no time");
    gba.poke32(0x0300_0000, 0x1234_5678);
    gba.run(1);
    assert_eq!(gba.cpu_state().registers[2], 0x1234_5678, "the load sees the poked value");
}

/// Every device snapshot is reachable from the console, and reflects the machine at power-on.
#[test]
fn device_snapshots_at_power_on() {
    use crate::state::{Event, PpuEvent};
    let gba = Gba::new(rom(&[B_SELF]));
    assert_eq!((gba.ppu_state().line, gba.ppu_state().vblank), (0, false));
    assert_eq!((gba.ppu_state().frames, gba.frames()), (0, 0));
    assert!(gba.interrupt_state().pending.is_empty());
    assert_eq!(gba.wait_state().waitcnt, 0);
    assert!(gba.timer_state().iter().all(|timer| !timer.running && timer.counter == 0));
    assert!(gba.dma_state().channels.iter().all(|c| !c.active && !c.enabled && c.internal.count == 0));
    let scheduler = gba.scheduler_state();
    assert_eq!(scheduler.pending.first(), Some(&(960, Event::Ppu(PpuEvent::HBlankStart))));
    assert_eq!(scheduler.now, gba.cycles());
}

mod timeline {
    use super::*;
    use crate::state::{Event, PpuEvent};
    use crate::trace::{TimelineCapacity, TimelineKind};

    /// The timeline's events as `(time, kind)`, leaving out sequence numbers and the other
    /// kinds.
    fn recorded(gba: &Gba) -> Vec<(u64, TimelineKind)> {
        gba.timeline().iter().filter(|e| matches!(e.kind, TimelineKind::Event(_))).map(|e| (e.time, e.kind)).collect()
    }

    fn ppu(time: u64, event: PpuEvent) -> (u64, TimelineKind) {
        (time, TimelineKind::Event(Event::Ppu(event)))
    }

    #[test]
    fn off_by_default() {
        let mut gba = Gba::new(rom(&[B_SELF]));
        gba.run_frame();
        assert!(gba.timeline().is_empty());
    }

    /// Recording starts when switched on, mid-run, and lists events at their due times.
    #[test]
    fn records_from_when_enabled() {
        let mut gba = Gba::new(rom(&[B_SELF]));
        gba.run_frame(); // up to line 160, unrecorded
        gba.enable_timeline(TimelineCapacity::all(100));
        while gba.cycles() < 162 * LINE {
            gba.run(1);
        }
        assert_eq!(
            recorded(&gba),
            [
                ppu(160 * LINE + 960, PpuEvent::HBlankStart),
                ppu(161 * LINE, PpuEvent::LineEnd),
                ppu(161 * LINE + 960, PpuEvent::HBlankStart),
                ppu(162 * LINE, PpuEvent::LineEnd),
            ]
        );
    }

    /// The capacity bounds memory: only the newest entries are kept.
    #[test]
    fn keeps_only_the_newest() {
        let mut gba = Gba::new(rom(&[B_SELF]));
        gba.enable_timeline(TimelineCapacity::all(3));
        gba.run_frame();
        let kept = recorded(&gba);
        assert_eq!(kept.len(), 3);
        assert_eq!(kept.last(), Some(&ppu(160 * LINE, PpuEvent::LineEnd)), "the event that ended the frame");
    }

    /// A program's register accesses show up as IO entries, interleaved with the events.
    #[test]
    fn records_the_programs_io_accesses() {
        use crate::state::Size;
        use crate::trace::{IoAccess, IoDirection};
        const MOV_R0_IO: u32 = 0xE3A0_0301; // mov r0, #0x04000000
        const LDRH_R1_DISPSTAT: u32 = 0xE1D0_10B4; // ldrh r1, [r0, #4]
        let mut gba = Gba::new(rom(&[MOV_R0_IO, LDRH_R1_DISPSTAT, B_SELF]));
        gba.enable_timeline(TimelineCapacity::all(100));
        gba.run(2);
        let io: Vec<IoAccess> = gba
            .timeline()
            .iter()
            .filter_map(|e| match e.kind {
                TimelineKind::Io(access) => Some(access),
                _ => None,
            })
            .collect();
        assert_eq!(io, [IoAccess { direction: IoDirection::Read, offset: 0x004, size: Size::Half, value: gba.cpu_state().registers[1] }]);
    }

    /// Each step is recorded before it runs, so the merged order is: the instruction, then the
    /// IO accesses it made.
    #[test]
    fn records_each_step_before_its_accesses() {
        use crate::trace::{CpuStep, StepKind};
        const MOV_R0_IO: u32 = 0xE3A0_0301; // mov r0, #0x04000000
        const LDRH_R1_DISPSTAT: u32 = 0xE1D0_10B4; // ldrh r1, [r0, #4]
        let mut gba = Gba::new(rom(&[MOV_R0_IO, LDRH_R1_DISPSTAT, B_SELF]));
        gba.enable_timeline(TimelineCapacity::all(100));
        gba.run(2);
        let summary: Vec<String> = gba
            .timeline()
            .iter()
            .map(|e| match e.kind {
                TimelineKind::Cpu(CpuStep { kind: StepKind::Instruction, address, opcode, .. }) => format!("cpu {address:#x} {opcode:08x}"),
                TimelineKind::Io(access) => format!("io {:#x}", access.offset),
                other => format!("{other:?}"),
            })
            .collect();
        assert_eq!(
            summary,
            [format!("cpu {CARTRIDGE_ENTRY:#x} {MOV_R0_IO:08x}"), format!("cpu {:#x} {LDRH_R1_DISPSTAT:08x}", CARTRIDGE_ENTRY + 4), "io 0x4".to_string(),]
        );
    }

    /// A step that takes an IRQ is recorded as such, at the instruction it didn't run.
    #[test]
    fn records_a_step_that_takes_an_irq() {
        use crate::trace::StepKind;
        let mut gba = Gba::new(rom(&[B_SELF]));
        gba.poke16(0x0400_0004, 1 << 3); // DISPSTAT: VBlank IRQ enabled
        gba.poke16(0x0400_0200, 1); // IE: VBlank
        gba.poke16(0x0400_0208, 1); // IME
        gba.enable_timeline(TimelineCapacity::all(100));
        gba.run_frame(); // ends on entering VBlank, which requests the IRQ
        gba.run(1); // the step that takes it
        let last = gba.timeline().iter().rev().find_map(|e| match e.kind {
            TimelineKind::Cpu(step) => Some(step),
            _ => None,
        });
        assert_eq!(last.map(|s| (s.kind, s.address)), Some((StepKind::Interrupt, CARTRIDGE_ENTRY)));
    }

    #[test]
    fn disabling_frees_it() {
        let mut gba = Gba::new(rom(&[B_SELF]));
        gba.enable_timeline(TimelineCapacity::all(100));
        gba.run_frame();
        assert!(!gba.timeline().is_empty());
        gba.disable_timeline();
        assert!(gba.timeline().is_empty());
        gba.run_frame();
        assert!(gba.timeline().is_empty(), "and records nothing more");
    }
}

mod clone {
    use super::*;
    use crate::trace::TimelineCapacity;

    /// A real program to fork: the THUMB test ROM (deterministic, and it touches IO, IWRAM, VRAM
    /// and the palette). Not `arm.gba`: it runs an unpredictable case on purpose, which `strict`
    /// rejects.
    const ROM: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/roms/thumb.gba"));

    /// Everything observable about a machine: CPU, every device, time, the timeline, and the
    /// memory the test ROM uses (IWRAM, palette, VRAM, OAM), read without side effects.
    fn observe(gba: &Gba) -> impl PartialEq + std::fmt::Debug {
        let memory = |start: u32, len: u32| -> Vec<u32> { (start..start + len).step_by(4).map(|addr| gba.peek32(addr)).collect() };
        (
            gba.cpu_state(),
            gba.ppu_state(),
            gba.interrupt_state(),
            gba.wait_state(),
            gba.scheduler_state(),
            gba.dma_state(),
            gba.cycles(),
            gba.timeline(),
            [memory(0x0300_0000, 0x8000), memory(0x0500_0000, 0x400), memory(0x0600_0000, 0x1_8000), memory(0x0700_0000, 0x400)],
        )
    }

    /// A clone is a fork: run the original and the clone the same way and they stay identical,
    /// down to every register, device, pending event, timeline entry and memory word.
    #[test]
    fn a_clone_runs_exactly_like_the_original() {
        let mut original = Gba::new(ROM.to_vec());
        original.enable_timeline(TimelineCapacity::all(256));
        original.run(50_000); // partway through the tests
        let mut fork = original.clone();
        assert!(observe(&fork) == observe(&original), "identical when cloned");
        for _ in 0..5 {
            original.run(40_000);
            fork.run(40_000);
            assert_eq!(observe(&fork), observe(&original));
        }
        assert!(original.cycles() > 0 && original.cpu_state().registers[15] != 0, "it really ran");
    }

    /// And the two are independent: changing or running one leaves the other as it was.
    #[test]
    fn a_clone_is_independent() {
        let mut original = Gba::new(ROM.to_vec());
        original.run(1_000);
        let mut fork = original.clone();
        let before = observe(&original);
        fork.poke32(0x0300_0000, 0xDEAD_BEEF);
        fork.add_breakpoint(0x0800_0000);
        fork.run(10_000);
        assert_eq!(observe(&original), before, "the original didn't move");
        assert_ne!(original.peek32(0x0300_0000), 0xDEAD_BEEF);
    }
}

/// `Gba::machine` / `Gba::restore`: the mutable machine as a value, the unit a save state is
/// built from (and the cheap snapshot for rewind).
mod machine {
    use super::*;

    const ROM: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/roms/thumb.gba"));

    /// Everything observable about the mutable machine: CPU, every device, time, and the memory
    /// the test ROM uses. Not the timeline (session state, which `restore` keeps) or the ROM.
    fn observe(gba: &Gba) -> impl PartialEq + std::fmt::Debug + use<> {
        let memory = |start: u32, len: u32| -> Vec<u32> { (start..start + len).step_by(4).map(|addr| gba.peek32(addr)).collect() };
        (
            gba.cpu_state(),
            gba.ppu_state(),
            gba.interrupt_state(),
            gba.wait_state(),
            gba.scheduler_state(),
            gba.dma_state(),
            gba.cycles(),
            [memory(0x0300_0000, 0x8000), memory(0x0500_0000, 0x400), memory(0x0600_0000, 0x1_8000), memory(0x0700_0000, 0x400)],
        )
    }

    /// A captured machine restores exactly: run forward, roll back, and every observable is as
    /// it was.
    #[test]
    fn restore_returns_the_machine_to_where_it_was() {
        let mut gba = Gba::new(ROM.to_vec());
        gba.run(50_000);
        let at_capture = observe(&gba);
        let snapshot = gba.machine();
        gba.run(40_000);
        assert_ne!(observe(&gba), at_capture, "it really moved");
        gba.restore(snapshot);
        assert_eq!(observe(&gba), at_capture, "restored exactly");
    }

    /// The machine carries no ROM, so restoring one into a console leaves that console's ROM
    /// alone — while the rest of the machine is the source's.
    #[test]
    fn restore_keeps_the_console_rom() {
        let mut source = Gba::new(ROM.to_vec());
        source.run(1_000);
        let machine = source.machine();
        let mut other = Gba::new(vec![0xAB; 0x1_0000]);
        other.restore(machine);
        assert_eq!(other.peek32(0x0800_0000), 0xABAB_ABAB, "its own ROM, untouched");
        assert_eq!(observe(&other), observe(&source), "the machine, restored");
    }
}

mod watchpoints {
    use super::*;
    use crate::profile::{AccessKey, AccessKind};
    use crate::state::Size;
    use crate::watch::{Master, WatchHit, WatchKind, Watchpoint};

    const IWRAM: u32 = 0x0300_0000;
    const MOV_R0_IWRAM: u32 = 0xE3A0_0403; // mov r0, #0x03000000
    const MOV_R1_5: u32 = 0xE3A0_1005; // mov r1, #5
    const MOV_R2_7: u32 = 0xE3A0_2007; // mov r2, #7
    const STR_R1_R0: u32 = 0xE580_1000; // str r1, [r0]
    const LDR_R3_R0: u32 = 0xE590_3000; // ldr r3, [r0]
    const STMIA_R0_R1_R2: u32 = 0xE880_0006; // stm r0, {r1, r2}

    fn hit(pc: u32, address: u32, kind: AccessKind, value: u32) -> Stop {
        Stop::Watchpoint(WatchHit { by: Master::Cpu { pc }, access: AccessKey { address, size: Size::Word, kind }, value })
    }

    /// A watched write stops after its instruction, with the write landed; resuming carries on.
    #[test]
    fn stops_after_a_watched_write() {
        let mut gba = Gba::new(rom(&[MOV_R0_IWRAM, MOV_R1_5, STR_R1_R0, MOV_R2_7, B_SELF]));
        gba.add_watchpoint(Watchpoint { range: IWRAM..=IWRAM, kind: WatchKind::Write });
        assert_eq!(gba.run(100), hit(CARTRIDGE_ENTRY + 8, IWRAM, AccessKind::Write, 5));
        assert_eq!(gba.peek32(IWRAM), 5, "the write has landed");
        assert_eq!(gba.cpu_state().registers[2], 0, "the next instruction hasn't run");
        assert_eq!(gba.run(100), Stop::StepLimit, "nothing else writes there");
    }

    #[test]
    fn a_removed_watchpoint_does_not_hit() {
        let mut gba = Gba::new(rom(&[MOV_R0_IWRAM, MOV_R1_5, STR_R1_R0, B_SELF]));
        let watchpoint = Watchpoint { range: IWRAM..=IWRAM, kind: WatchKind::Write };
        gba.add_watchpoint(watchpoint.clone());
        gba.remove_watchpoint(&watchpoint);
        assert_eq!(gba.run(100), Stop::StepLimit);
    }

    /// A read watchpoint ignores writes, and reports the value read.
    #[test]
    fn a_read_watchpoint_ignores_writes() {
        let mut gba = Gba::new(rom(&[MOV_R0_IWRAM, MOV_R1_5, STR_R1_R0, LDR_R3_R0, B_SELF]));
        gba.add_watchpoint(Watchpoint { range: IWRAM..=IWRAM + 3, kind: WatchKind::Read });
        assert_eq!(gba.run(100), hit(CARTRIDGE_ENTRY + 12, IWRAM, AccessKind::Read, 5));
        assert_eq!(gba.cpu_state().registers[3], 5);
    }

    /// An instruction making several matching accesses reports the first; it runs to the end.
    #[test]
    fn a_multiple_store_reports_its_first_match() {
        let mut gba = Gba::new(rom(&[MOV_R0_IWRAM, MOV_R1_5, MOV_R2_7, STMIA_R0_R1_R2, B_SELF]));
        gba.add_watchpoint(Watchpoint { range: IWRAM..=IWRAM + 7, kind: WatchKind::Access });
        assert_eq!(gba.run(100), hit(CARTRIDGE_ENTRY + 12, IWRAM, AccessKind::Write, 5));
        assert_eq!(gba.peek32(IWRAM + 4), 7, "the whole instruction ran");
        assert_eq!(gba.run(100), Stop::StepLimit, "and only one stop for it");
    }

    /// Fetching code isn't an access a watchpoint sees: that's what breakpoints are for.
    #[test]
    fn instruction_fetches_do_not_hit() {
        let mut gba = Gba::new(rom(&[B_SELF]));
        gba.add_watchpoint(Watchpoint { range: CARTRIDGE_ENTRY..=CARTRIDGE_ENTRY + 0xFF, kind: WatchKind::Access });
        assert_eq!(gba.run(100), Stop::StepLimit);
    }

    /// Debugger peeks and pokes aren't program accesses.
    #[test]
    fn peeks_and_pokes_do_not_hit() {
        let mut gba = Gba::new(rom(&[B_SELF]));
        gba.add_watchpoint(Watchpoint { range: IWRAM..=IWRAM, kind: WatchKind::Access });
        gba.poke32(IWRAM, 1);
        gba.peek32(IWRAM);
        assert_eq!(gba.run(100), Stop::StepLimit);
    }
}

/// DMA as a second bus master: the loop runs its units instead of instructions.
mod dma {
    use super::*;

    const IWRAM: u32 = 0x0300_0000;
    const MOV_R0_IO: u32 = 0xE3A0_0301; // mov r0, #0x04000000
    const ADD_R0_DMA3_COUNT: u32 = 0xE280_00DC; // add r0, r0, #0xDC: DMA3 CNT_L
    const MOV_R1_ENABLE: u32 = 0xE3A0_1902; // mov r1, #0x8000
    const STRH_R1_CONTROL: u32 = 0xE1C0_10B2; // strh r1, [r0, #2]: DMA3 CNT_H
    const ADD_R2_R2_1: u32 = 0xE282_2001; // add r2, r2, #1

    /// The `add` after the enabling `strh`: the first instruction once the DMA is over.
    const AFTER_ENABLE: u32 = CARTRIDGE_ENTRY + 16;
    /// Where the DMA copies to.
    const COPY: u32 = IWRAM + 0x100;

    /// A program that enables an immediate DMA3 of 4 halfwords, `IWRAM` to `COPY` (set up
    /// beforehand with pokes), with its 4th instruction (`strh`), then counts in r2.
    fn enabling_program() -> Gba {
        let program = [MOV_R0_IO, ADD_R0_DMA3_COUNT, MOV_R1_ENABLE, STRH_R1_CONTROL, ADD_R2_R2_1, B_SELF];
        let mut gba = Gba::new(rom(&program));
        for i in 0..4 {
            gba.poke16(IWRAM + 2 * i, 0xA0 + i as u16);
        }
        gba.poke32(0x0400_00D4, IWRAM); // SAD
        gba.poke32(0x0400_00D8, COPY); // DAD
        gba.poke16(0x0400_00DC, 4); // CNT_L
        gba
    }

    /// The 4 steps after the `strh` are the DMA's units, with the CPU stopped: the copy
    /// finishes before the counting starts.
    #[test]
    fn the_cpu_is_stopped_while_a_dma_runs() {
        let mut gba = enabling_program();
        gba.run(4); // up to and including the strh
        for unit in 1..=4 {
            gba.run(1);
            assert_eq!(gba.cpu_state().registers[2], 0, "unit {unit}: the CPU hasn't run");
            assert_eq!(gba.peek16(COPY + 2 * (unit - 1)), 0x9F + unit as u16, "unit {unit} copied");
        }
        gba.run(1);
        assert_eq!(gba.cpu_state().registers[2], 1, "the CPU runs again once the DMA is over");
    }

    /// Channel registers (`SAD` at `base`, then `DAD`, `CNT_L`, `CNT_H`), set and enabled with
    /// `control`.
    fn start(gba: &mut Gba, base: u32, from: u32, to: u32, count: u16, control: u16) {
        gba.poke32(base, from);
        gba.poke32(base + 4, to);
        gba.poke16(base + 8, count);
        gba.poke16(base + 10, control | ENABLE);
    }

    const DMA0: u32 = 0x0400_00B0;
    const DMA1: u32 = 0x0400_00BC;
    const DMA3: u32 = 0x0400_00D4;
    const ENABLE: u16 = 1 << 15;
    const FIXED_DESTINATION: u16 = 2 << 5;
    const FIXED_SOURCE: u16 = 2 << 7;
    const REPEAT: u16 = 1 << 9;
    const AT_VBLANK: u16 = 1 << 12;
    const AT_HBLANK: u16 = 2 << 12;
    const VCOUNT: u32 = 0x0400_0006;
    const EWRAM: u32 = 0x0200_0000;
    /// Never a line number: marks where the recording should have stopped.
    const UNWRITTEN: u16 = 0xFFFF;

    /// `n` halfwords from `addr`.
    fn halfwords(gba: &Gba, addr: u32, n: u32) -> Vec<u16> {
        (0..n).map(|i| gba.peek16(addr + 2 * i)).collect()
    }

    /// A repeating HBlank DMA copying `VCOUNT` into a buffer records the line of each run:
    /// once per line, lines 0–159, none during VBlank. Three frames, so two VBlanks in between.
    #[test]
    fn an_hblank_dma_runs_once_per_visible_line() {
        let mut gba = Gba::new(rom(&[B_SELF]));
        gba.poke16(EWRAM + 2 * 3 * 160, UNWRITTEN);
        start(&mut gba, DMA0, VCOUNT, EWRAM, 1, AT_HBLANK | REPEAT | FIXED_SOURCE);
        for _ in 0..3 {
            gba.run_frame();
        }
        let visible: Vec<u16> = (0..160).collect();
        assert_eq!(halfwords(&gba, EWRAM, 3 * 160), [visible.clone(), visible.clone(), visible].concat());
        assert_eq!(gba.peek16(EWRAM + 2 * 3 * 160), UNWRITTEN, "nothing more");
    }

    /// The same with a VBlank DMA: once per frame, on line 160. The unit runs on the step after
    /// the one ending the frame, hence the extra steps.
    #[test]
    fn a_vblank_dma_runs_once_per_frame() {
        let mut gba = Gba::new(rom(&[B_SELF]));
        start(&mut gba, DMA1, VCOUNT, EWRAM, 1, AT_VBLANK | REPEAT | FIXED_SOURCE);
        for _ in 0..3 {
            gba.run_frame();
        }
        gba.run(100);
        assert_eq!(halfwords(&gba, EWRAM, 4), [160, 160, 160, 0]);
    }

    /// An HBlank DMA0 preempting a long immediate DMA3 (several lines' worth). DMA0 copies
    /// `VCOUNT` into a word DMA3 keeps copying from, so DMA3's buffer is a record of DMA0's
    /// runs: the initial value until the first HBlank, then each line's number in turn. Every
    /// value appears in one run (DMA0 ran between two DMA3 units, and DMA3 carried on), and
    /// DMA3 finishes its count.
    #[test]
    fn an_hblank_dma_preempts_a_long_copy() {
        const MAILBOX: u32 = 0x0300_0000;
        const UNITS: u32 = 2000; // ~4 cycles each, ~6 lines
        let mut gba = Gba::new(rom(&[B_SELF]));
        gba.poke16(MAILBOX, UNWRITTEN);
        start(&mut gba, DMA0, VCOUNT, MAILBOX, 1, AT_HBLANK | REPEAT | FIXED_SOURCE | FIXED_DESTINATION);
        start(&mut gba, DMA3, MAILBOX, EWRAM, UNITS as u16, FIXED_SOURCE);
        gba.run(UNITS as u64 + 10);
        let copied = halfwords(&gba, EWRAM, UNITS);
        let mut runs = copied.clone();
        runs.dedup();
        assert!(runs.len() >= 6, "spans several lines: {runs:?}");
        let expected: Vec<u16> = [UNWRITTEN].into_iter().chain(0..runs.len() as u16 - 1).collect();
        assert_eq!(runs, expected);
        assert_eq!(gba.peek16(EWRAM + 2 * UNITS), 0, "exactly the count");
    }

    /// A breakpoint on the instruction after the enabling write stops once, when the DMA is
    /// over: not before each unit (the PC doesn't move during a DMA, so it would stop on every
    /// one, and resuming would never get past it).
    #[test]
    fn a_breakpoint_after_the_enabling_write_stops_once() {
        let mut gba = enabling_program();
        gba.add_breakpoint(AFTER_ENABLE);
        assert_eq!(gba.run(100), Stop::Breakpoint(AFTER_ENABLE));
        assert_eq!(gba.peek16(COPY + 6), 0xA3, "after the whole copy");
        assert_eq!(gba.cpu_state().registers[2], 0, "before the add");
        assert_eq!(gba.run(100), Stop::StepLimit, "resuming gets past it");
        assert_eq!(gba.cpu_state().registers[2], 1);
    }

    /// A `run` that starts mid-DMA (the last one hit its step limit there) still stops at the
    /// breakpoint: the instruction after the DMA isn't where it started.
    #[test]
    fn a_run_resumed_mid_dma_stops_at_the_breakpoint() {
        let mut gba = enabling_program();
        gba.add_breakpoint(AFTER_ENABLE);
        assert_eq!(gba.run(5), Stop::StepLimit, "the strh, then one unit");
        assert_eq!(gba.run(100), Stop::Breakpoint(AFTER_ENABLE));
        assert_eq!(gba.cpu_state().registers[2], 0);
    }

    /// A DMA write to a watched address stops after its unit, reporting the channel; the next
    /// unit hasn't moved.
    #[test]
    fn a_watchpoint_hit_by_dma_reports_the_channel() {
        use crate::profile::{AccessKey, AccessKind};
        use crate::state::Size;
        use crate::watch::{Master, WatchHit, WatchKind, Watchpoint};
        let mut gba = enabling_program();
        gba.add_watchpoint(Watchpoint { range: COPY + 2..=COPY + 3, kind: WatchKind::Write });
        let access = AccessKey { address: COPY + 2, size: Size::Half, kind: AccessKind::Write };
        assert_eq!(gba.run(100), Stop::Watchpoint(WatchHit { by: Master::Dma { channel: 3 }, access, value: 0xA1 }));
        assert_eq!((gba.peek16(COPY + 2), gba.peek16(COPY + 4)), (0xA1, 0), "that unit, not the next");
    }

    /// DMA units are recorded as their own entries, each before its accesses: the `strh` and
    /// its IO write, the four units, then the CPU again.
    #[test]
    fn the_timeline_records_each_unit() {
        use crate::trace::{DmaStep, TimelineCapacity, TimelineKind};
        let mut gba = enabling_program();
        gba.enable_timeline(TimelineCapacity::all(100));
        gba.run(9);
        let summary: Vec<String> = gba
            .timeline()
            .iter()
            .filter_map(|e| match e.kind {
                TimelineKind::Cpu(step) => Some(format!("cpu {:#x}", step.address)),
                TimelineKind::Io(access) => Some(format!("io {:#x}", access.offset)),
                TimelineKind::Dma(DmaStep { channel, source, destination, .. }) => Some(format!("dma{channel} {source:#x} -> {destination:#x}")),
                TimelineKind::Event(_) | TimelineKind::Input(_) | TimelineKind::Backup(_) => None,
            })
            .collect();
        let cpu = |offset: u32| format!("cpu {:#x}", CARTRIDGE_ENTRY + offset);
        let unit = |n: u32| format!("dma3 {:#x} -> {:#x}", IWRAM + 2 * n, COPY + 2 * n);
        assert_eq!(summary, [cpu(0), cpu(4), cpu(8), cpu(12), "io 0xde".into(), unit(0), unit(1), unit(2), unit(3), cpu(16)]);
    }
}

/// Timers in the whole console: a timer's IRQ reaches the CPU.
mod timers {
    use super::*;
    use crate::state::{Event, TimerEvent};
    use crate::trace::{StepKind, TimelineCapacity, TimelineKind};

    /// The program spins; timer 0 is set up (reload 0xFF00 at F/1: 256 cycles) with its IRQ,
    /// and `IE` / `IME` let it through. The overflow lands in the timeline at the predicted
    /// time, and the CPU takes the IRQ on the first step after it: the one before started
    /// earlier, the one taking it at or after it.
    #[test]
    fn a_timer_irq_is_taken_after_the_overflow() {
        let mut gba = Gba::new(rom(&[B_SELF]));
        gba.enable_timeline(TimelineCapacity::all(1000));
        gba.poke16(0x0400_0200, 1 << 3); // IE: timer 0
        gba.poke16(0x0400_0208, 1); // IME
        let started = gba.cycles();
        gba.poke16(0x0400_0100, 0xFF00); // TM0CNT_L: reload
        gba.poke16(0x0400_0102, 1 << 7 | 1 << 6); // TM0CNT_H: start, IRQ
        let taken = |gba: &Gba| gba.timeline().iter().any(|e| matches!(e.kind, TimelineKind::Cpu(step) if step.kind == StepKind::Interrupt));
        for _ in 0..100 {
            if taken(&gba) {
                break;
            }
            gba.run(1);
        }
        let timeline = gba.timeline();
        let overflow = timeline.iter().find(|e| e.kind == TimelineKind::Event(Event::Timer(TimerEvent::Overflow(0)))).map(|e| e.time);
        assert_eq!(overflow, Some(started + 256), "the overflow, when predicted");
        let steps: Vec<(u64, StepKind)> = timeline
            .iter()
            .filter_map(|e| match e.kind {
                TimelineKind::Cpu(step) => Some((e.time, step.kind)),
                _ => None,
            })
            .collect();
        let irq = steps.iter().position(|(_, kind)| *kind == StepKind::Interrupt).expect("the IRQ was taken");
        assert!(steps[irq - 1].0 < started + 256 && started + 256 <= steps[irq].0, "taken on the first step after the overflow: {steps:?}");
        assert_eq!(gba.cpu_state().cpsr.mode, crate::state::Mode::Irq);
    }
}

/// Halting the CPU with `HALTCNT` (`design/halt.md`): a program writes it, then counts in r2.
mod halt {
    use super::*;
    use crate::hardware::Timing;
    use crate::state::Mode;
    use crate::trace::{StepKind, TimelineCapacity, TimelineKind};

    const MOV_R0_IO: u32 = 0xE3A0_0301; // mov r0, #0x04000000
    const ADD_R0_SYSTEM_CONTROL: u32 = 0xE280_0C03; // add r0, r0, #0x300
    const MOV_R1_0: u32 = 0xE3A0_1000; // mov r1, #0
    const STRB_R1_HALTCNT: u32 = 0xE5C0_1001; // strb r1, [r0, #1]: HALTCNT = 0, halt
    const ADD_R2_R2_1: u32 = 0xE282_2001; // add r2, r2, #1
    /// The `add` after the halting `strb`: what the CPU runs on waking.
    const AFTER_HALT: u32 = CARTRIDGE_ENTRY + 16;
    const MODES: [Timing; 2] = [Timing::Scheduling, Timing::Polling];
    const POSTFLG: u32 = 0x0400_0300;

    /// The halting program, run up to and including the `strb`.
    pub(super) fn halted(timing: Timing) -> Gba {
        let mut gba = Gba::with_timing(rom(&[MOV_R0_IO, ADD_R0_SYSTEM_CONTROL, MOV_R1_0, STRB_R1_HALTCNT, ADD_R2_R2_1, B_SELF]), timing);
        gba.run(4);
        gba
    }

    /// Start timer 0 with its IRQ, overflowing 256 cycles from now, and let its interrupt
    /// through `IE` (and `IME` as `master` says). When it overflows.
    fn timer_irq_in_256(gba: &mut Gba, master: bool) -> u64 {
        gba.poke16(0x0400_0200, 1 << 3); // IE: timer 0
        gba.poke16(0x0400_0208, master as u16); // IME
        gba.poke16(0x0400_0100, 0xFF00);
        gba.poke16(0x0400_0102, 1 << 7 | 1 << 6);
        gba.cycles() + 256
    }

    /// No instruction runs while halted; one idle step jumps to the waking event (the timer,
    /// before the PPU's first event at 960), and with `IME` off the CPU carries on after the
    /// write without taking the IRQ.
    #[test]
    fn halts_until_an_enabled_interrupt_then_carries_on() {
        for timing in MODES {
            let mut gba = halted(timing);
            let overflow = timer_irq_in_256(&mut gba, false);
            assert!(gba.halted(), "{timing:?}");
            assert_eq!(gba.run(1), Stop::StepLimit);
            assert_eq!(gba.cycles(), overflow, "{timing:?}: time jumped to the overflow");
            assert!(!gba.halted(), "{timing:?}: IE AND IF wakes it, whatever IME says");
            assert_eq!(gba.cpu_state().registers[2], 0, "{timing:?}: nothing ran while halted");
            gba.run(1);
            assert_eq!(gba.cpu_state().registers[2], 1, "{timing:?}: the instruction after the write");
            assert_eq!(gba.cpu_state().cpsr.mode, Mode::System, "{timing:?}: no IRQ taken");
        }
    }

    /// With `IME` on (and the CPSR's I bit clear), the waking interrupt is taken.
    #[test]
    fn wakes_into_the_irq_when_enabled() {
        let mut gba = halted(Timing::Scheduling);
        timer_irq_in_256(&mut gba, true);
        gba.run(2);
        assert_eq!(gba.cpu_state().cpsr.mode, Mode::Irq);
        assert_eq!(gba.cpu_state().registers[2], 0, "the add hasn't run: the IRQ came first");
    }

    /// Nothing to wake it: it stays halted, and frames still end (the emulator doesn't hang).
    #[test]
    fn stays_halted_with_nothing_to_wake_it() {
        let mut gba = halted(Timing::Scheduling);
        gba.run_frame();
        gba.run_frame();
        assert!(gba.halted());
        assert_eq!(gba.cpu_state().registers[2], 0);
        assert!(gba.cycles() > 228 * LINE, "time went on");
    }

    /// Each idle step is time passing to the next event: the PPU's `HBlankStart` at 960, then
    /// `LineEnd` at 1232.
    #[test]
    fn an_idle_step_goes_to_the_next_event() {
        for timing in MODES {
            let mut gba = halted(timing);
            assert!(gba.cycles() < 960);
            gba.run(1);
            assert_eq!(gba.cycles(), 960, "{timing:?}");
            gba.run(1);
            assert_eq!(gba.cycles(), 1232, "{timing:?}");
        }
    }

    /// `POSTFLG` is 1 after the (skipped) BIOS, and a byte write to it doesn't halt; a halfword
    /// write covering `HALTCNT` does.
    #[test]
    fn only_writes_reaching_haltcnt_halt() {
        let mut gba = Gba::new(rom(&[B_SELF]));
        assert_eq!(gba.peek8(POSTFLG), 1, "as the BIOS leaves it");
        gba.poke8(POSTFLG, 0);
        assert_eq!((gba.peek8(POSTFLG), gba.halted()), (0, false));
        gba.poke16(POSTFLG, 0x0001);
        assert_eq!((gba.peek8(POSTFLG), gba.halted()), (1, true));
    }

    /// DMA runs while the CPU is halted: an HBlank DMA records `VCOUNT` on every visible line.
    #[test]
    fn dma_runs_while_halted() {
        let mut gba = halted(Timing::Scheduling);
        gba.poke32(0x0400_00B0, 0x0400_0006); // DMA0 SAD: VCOUNT
        gba.poke32(0x0400_00B4, 0x0200_0000); // DAD: EWRAM
        gba.poke16(0x0400_00B8, 1);
        gba.poke16(0x0400_00BA, 1 << 15 | 2 << 12 | 1 << 9 | 2 << 7); // HBlank, repeat, fixed source
        gba.run_frame();
        let lines: Vec<u16> = (0..160).map(|i| gba.peek16(0x0200_0000 + 2 * i)).collect();
        assert_eq!(lines, (0..160).collect::<Vec<u16>>());
        assert!(gba.halted(), "still halted: nothing enabled in IE");
    }

    /// A breakpoint on the instruction after the halting write stops once, when the CPU is
    /// about to run it after waking; not before each idle step. The timer wakes it after
    /// 2048 cycles (32 counts at F/64), so several idle steps come first (the PPU's events).
    #[test]
    fn a_breakpoint_after_the_halt_stops_once() {
        let mut gba = halted(Timing::Scheduling);
        gba.poke16(0x0400_0200, 1 << 3); // IE: timer 0
        gba.poke16(0x0400_0100, 0xFFE0);
        gba.poke16(0x0400_0102, 1 << 7 | 1 << 6 | 1); // start, IRQ, F/64
        let overflow = gba.cycles() + 32 * 64;
        gba.add_breakpoint(AFTER_HALT);
        assert_eq!(gba.run(100), Stop::Breakpoint(AFTER_HALT));
        assert_eq!(gba.cycles(), overflow, "stopped once woken, not at an idle step before");
        assert_eq!(gba.run(1), Stop::StepLimit);
        assert_eq!(gba.cpu_state().registers[2], 1);
    }

    /// Idle steps are CPU steps of kind `Halted`, at the instruction the CPU runs on waking.
    #[test]
    fn the_timeline_records_idle_steps() {
        let mut gba = halted(Timing::Scheduling);
        gba.enable_timeline(TimelineCapacity::all(100));
        gba.run(2);
        let steps: Vec<(StepKind, u32)> = gba
            .timeline()
            .iter()
            .filter_map(|e| match e.kind {
                TimelineKind::Cpu(step) => Some((step.kind, step.address)),
                _ => None,
            })
            .collect();
        assert_eq!(steps, [(StepKind::Halted, AFTER_HALT); 2]);
    }

    /// The scheduler equivalence check on a whole program: halted, woken by a timer IRQ which
    /// the CPU takes, both timing modes record the same timeline and end at the same time.
    #[test]
    fn both_timing_modes_agree() {
        let run = |timing| {
            let mut gba = halted(timing);
            gba.enable_timeline(TimelineCapacity::all(1000));
            timer_irq_in_256(&mut gba, true);
            gba.run(200);
            (gba.timeline(), gba.cycles(), gba.cpu_state())
        };
        let (scheduling, polling) = (run(Timing::Scheduling), run(Timing::Polling));
        assert!(scheduling.0.iter().any(|e| matches!(e.kind, TimelineKind::Cpu(step) if step.kind == StepKind::Interrupt)), "the IRQ was taken");
        assert_eq!(scheduling, polling);
    }
}

/// The keypad from the console's side: the host sets keys, a program reads them, and a held
/// key wakes a halted program.
mod keypad {
    use super::halt::halted;
    use super::*;
    use crate::hardware::Timing;
    use crate::state::{Button, Keys};

    const MOV_R0_IO: u32 = 0xE3A0_0301; // mov r0, #0x04000000
    const ADD_R0_KEYINPUT: u32 = 0xE280_0E13; // add r0, r0, #0x130
    const LDRH_R1_R0: u32 = 0xE1D0_10B0; // ldrh r1, [r0]

    /// Keys set between runs are what the program's next `KEYINPUT` read sees: held keys 0.
    #[test]
    fn a_program_reads_the_keys_the_host_set() {
        let mut gba = Gba::new(rom(&[MOV_R0_IO, ADD_R0_KEYINPUT, LDRH_R1_R0, B_SELF]));
        gba.set_keys([Button::Up, Button::B].into_iter().collect::<Keys>());
        gba.run(3);
        assert_eq!(gba.cpu_state().registers[1], 0x03FF & !(1 << 6 | 1 << 1));
    }

    /// The timeline records each change in the keys held, in order with what else happened,
    /// and nothing when the same keys are set again (as a frontend does every frame).
    #[test]
    fn the_timeline_records_input_changes() {
        use crate::trace::{TimelineCapacity, TimelineKind};
        let mut gba = Gba::new(rom(&[B_SELF]));
        gba.enable_timeline(TimelineCapacity::all(10_000));
        let a: Keys = [Button::A].into_iter().collect();
        gba.set_keys(a);
        let pressed_at = gba.cycles();
        gba.run(10);
        gba.set_keys(a);
        gba.run(10);
        gba.set_keys(Keys::default());
        let inputs: Vec<(u64, Keys)> = gba
            .timeline()
            .iter()
            .filter_map(|entry| match entry.kind {
                TimelineKind::Input(held) => Some((entry.time, held)),
                _ => None,
            })
            .collect();
        assert_eq!(inputs, [(pressed_at, a), (gba.cycles(), Keys::default())]);
        let timeline = gba.timeline();
        assert!(matches!(timeline.first().map(|e| e.kind), Some(TimelineKind::Input(_))), "first: pressed before any step");
        assert!(matches!(timeline.last().map(|e| e.kind), Some(TimelineKind::Input(_))), "last: released after them");
    }

    /// A program halted with the keypad IRQ enabled for Start stays halted when A is pressed,
    /// and wakes when Start is (`IME` off: it carries on after the halting write).
    #[test]
    fn a_watched_key_wakes_a_halted_program() {
        let mut gba = halted(Timing::Scheduling);
        gba.poke16(0x0400_0200, 1 << 12); // IE: keypad
        gba.poke16(0x0400_0132, 1 << 14 | 1 << Button::Start as u16); // KEYCNT: IRQ, OR, Start
        gba.set_keys([Button::A].into_iter().collect::<Keys>());
        gba.run_frame();
        assert!(gba.halted(), "A isn't watched");
        gba.set_keys([Button::A, Button::Start].into_iter().collect::<Keys>());
        assert!(!gba.halted(), "Start is");
        gba.run(1);
        assert_eq!(gba.cpu_state().registers[2], 1, "the instruction after the write ran");
    }
}

/// Stop mode (`HALTCNT` bit 7, `design/keypad.md`): the clock is off until a keypad interrupt.
/// The program: `HALTCNT = 0x80`, then count in r2.
mod stop {
    use super::*;
    use crate::state::{Button, Keys, Mode};

    const MOV_R0_IO: u32 = 0xE3A0_0301; // mov r0, #0x04000000
    const ADD_R0_SYSTEM_CONTROL: u32 = 0xE280_0C03; // add r0, r0, #0x300
    const MOV_R1_STOP: u32 = 0xE3A0_1080; // mov r1, #0x80
    const STRB_R1_HALTCNT: u32 = 0xE5C0_1001; // strb r1, [r0, #1]: HALTCNT = 0x80, stop
    const ADD_R2_R2_1: u32 = 0xE282_2001; // add r2, r2, #1
    const IE: u32 = 0x0400_0200;
    const IME: u32 = 0x0400_0208;
    const KEYCNT: u32 = 0x0400_0132;
    const TIMER0: u32 = 0x0400_0100;

    /// The stopping program, with the keypad IRQ set up for Start (`IE` too, `IME` as `master`
    /// says) and timer 0 running, run up to the `strb`: `run` returns as the CPU stops.
    fn stopped(master: bool) -> Gba {
        let mut gba = Gba::new(rom(&[MOV_R0_IO, ADD_R0_SYSTEM_CONTROL, MOV_R1_STOP, STRB_R1_HALTCNT, ADD_R2_R2_1, B_SELF]));
        gba.poke16(IE, 1 << 12);
        gba.poke16(IME, master as u16);
        gba.poke16(KEYCNT, 1 << 14 | 1 << Button::Start as u16);
        gba.poke16(TIMER0 + 2, 1 << 7); // start, F/1
        assert_eq!(gba.run(100), Stop::Stopped, "returned as the strb stopped it");
        gba
    }

    fn keys(keys: &[Button]) -> Keys {
        keys.iter().copied().collect()
    }

    /// While stopped nothing runs and no time passes: `run` and `run_frame` return at once, the
    /// cycle count, the PPU and the timer stay where they were.
    #[test]
    fn nothing_runs_while_stopped() {
        let mut gba = stopped(false);
        assert!(gba.stopped() && !gba.halted());
        let (cycles, ppu, timer) = (gba.cycles(), gba.ppu_state(), gba.peek16(TIMER0));
        assert_eq!(gba.run(100), Stop::Stopped);
        gba.run_frame();
        assert_eq!((gba.cycles(), gba.ppu_state(), gba.peek16(TIMER0)), (cycles, ppu, timer));
        assert_eq!(gba.cpu_state().registers[2], 0, "no instruction ran");
    }

    /// A key the keypad interrupt doesn't watch leaves it stopped; Start wakes it, and with
    /// `IME` off the program carries on after the write.
    #[test]
    fn a_watched_key_wakes_it() {
        let mut gba = stopped(false);
        gba.set_keys(keys(&[Button::A]));
        assert_eq!(gba.run(100), Stop::Stopped, "A isn't watched");
        gba.set_keys(keys(&[Button::A, Button::Start]));
        assert!(!gba.stopped());
        assert_eq!(gba.run(1), Stop::StepLimit);
        assert_eq!(gba.cpu_state().registers[2], 1, "the instruction after the write");
        assert_eq!(gba.cpu_state().cpsr.mode, Mode::System, "no IRQ taken");
    }

    /// With `IME` on, waking takes the keypad IRQ.
    #[test]
    fn waking_takes_the_irq_when_enabled() {
        let mut gba = stopped(true);
        gba.set_keys(keys(&[Button::Start]));
        gba.run(1);
        assert_eq!(gba.cpu_state().cpsr.mode, Mode::Irq);
        assert_eq!(gba.cpu_state().registers[2], 0, "the IRQ came first");
    }

    /// Once woken, time runs again: the frame ends, and the timer counts.
    #[test]
    fn time_runs_again_after_waking() {
        let mut gba = stopped(false);
        let (cycles, timer) = (gba.cycles(), gba.peek16(TIMER0));
        gba.set_keys(keys(&[Button::Start]));
        gba.run_frame();
        assert!(gba.cycles() > cycles);
        assert_ne!(gba.peek16(TIMER0), timer);
        assert!(!gba.stopped());
    }
}

/// `Gba::frame`: one buffer, complete when `run_frame` returns, and mid-frame showing exactly
/// where the beam is (new above it, the previous frame below), drawn up to the beam even with
/// nothing forcing catch-up.
mod frame {
    use super::*;

    const BACKDROP: u32 = 0x0500_0000;
    const DISPCNT: u32 = 0x0400_0000;
    const RED: u16 = 0x001F;
    const BLUE: u16 = 0x7C00;
    const WIDTH: usize = 240;
    const HEIGHT: usize = 160;
    const CYCLES_PER_PIXEL: u64 = 4;

    /// The second frame: the first starts before the poke can land (filling the CPU's
    /// pipeline takes a few cycles, enough for line 0's first pixels).
    #[test]
    fn complete_when_run_frame_returns() {
        let mut gba = Gba::new(rom(&[B_SELF]));
        gba.poke16(DISPCNT, 0); // the BIOS leaves forced blank on (white): off, as a game would
        gba.poke16(BACKDROP, RED);
        gba.run_frame();
        gba.run_frame();
        assert!(gba.frame().pixels().iter().all(|&color| color == RED));
    }

    #[test]
    fn mid_frame_it_shows_where_the_beam_is() {
        const STOP_LINE: u64 = 50;
        let mut gba = Gba::new(rom(&[B_SELF]));
        gba.poke16(DISPCNT, 0); // the BIOS leaves forced blank on (white): off, as a game would
        gba.poke16(BACKDROP, RED);
        gba.run_frame();
        gba.poke16(BACKDROP, BLUE); // in VBlank: nothing visible is drawn until line 0
        // Into line 50 of the next frame, partway along: the CPU only spins, so nothing
        // forces catch-up there.
        let stop = (gba.cycles() / FRAME + 1) * FRAME + STOP_LINE * LINE + 400;
        while gba.cycles() < stop {
            gba.run(1);
        }
        let now = gba.cycles() % FRAME;
        let (line, beam) = ((now / LINE) as usize, ((now % LINE) / CYCLES_PER_PIXEL) as usize);
        assert_eq!(line, STOP_LINE as usize);
        let frame = gba.frame();
        for y in 0..HEIGHT {
            let new = if y < line {
                WIDTH
            } else if y == line {
                beam.min(WIDTH)
            } else {
                0
            };
            let expected: Vec<u16> = (0..WIDTH).map(|x| if x < new { BLUE } else { RED }).collect();
            assert_eq!(frame.line(y), expected, "line {y} (beam at line {line}, pixel {beam})");
        }
    }
}

/// A save goes in with the cartridge, a game's store reaches it, and it comes back out.
mod save {
    use super::*;
    use crate::Cartridge;

    const MOV_R0_SRAM: u32 = 0xE3A0_040E; // mov r0, #0x0E000000
    const MOV_R1_0X42: u32 = 0xE3A0_1042; // mov r1, #0x42
    const STRB_R1_R0_1: u32 = 0xE5C0_1001; // strb r1, [r0, #1]

    #[test]
    fn round_trips_through_a_game() {
        let mut image = rom(&[MOV_R0_SRAM, MOV_R1_0X42, STRB_R1_R0_1, B_SELF]);
        image.extend(b"SRAM_V113\0\0\0"); // the ID, word-aligned
        let mut gba = Gba::new(Cartridge::new(image).with_save(&[0x11, 0x22]));
        assert_eq!(gba.peek8(0x0E00_0000), 0x11, "the save handed in");
        assert!(!gba.save_changed());
        gba.run(4);
        assert!(gba.save_changed());
        assert_eq!(gba.save().map(|save| &save[..2]), Some(&[0x11, 0x42][..]));
    }

    #[test]
    fn none_without_a_backup() {
        assert_eq!(Gba::new(rom(&[B_SELF])).save(), None);
    }

    #[test]
    fn rtc_settings_only_with_an_rtc() {
        let start = crate::DateTime { year: 2024, month: 2, day: 29, hour: 13, minute: 45, second: 30 };
        assert_eq!(Gba::new(rom(&[B_SELF])).rtc_settings(), None);
        let gba = Gba::new(Cartridge::new(rom(&[B_SELF])).with_rtc(start, crate::RtcSettings::default()));
        assert_eq!(gba.rtc_settings(), Some(crate::RtcSettings::default()));
    }

    #[test]
    fn disassembles_from_memory_in_arm_and_thumb() {
        let gba = Gba::new(rom(&[MOV_R0_1, B_SELF]));
        let arm = gba.disasm(CARTRIDGE_ENTRY, 2, false);
        assert_eq!(arm.len(), 2);
        assert!(arm[0].starts_with("0x08000000: e3a00001 mov r0, #1"), "{}", arm[0]);
        assert!(arm[1].starts_with("0x08000004: eafffffe b "), "{}", arm[1]);
        let thumb = gba.disasm(CARTRIDGE_ENTRY, 1, true);
        assert!(thumb[0].starts_with("0x08000000: 0001 "), "{}", thumb[0]);
    }

    #[test]
    fn device_snapshots_print_as_text() {
        let gba = Gba::new(rom(&[B_SELF]));
        assert!(gba.cpu_state().to_string().lines().any(|line| line.starts_with("banks.user.r8:")));
        assert!(gba.ppu_state().to_string().lines().any(|line| line == "line: 0"));
        assert!(gba.timer_state()[0].to_string().lines().any(|line| line == "reload: 0x0000"));
        assert!(gba.dma_state().to_string().lines().any(|line| line == "dma[0].source: 0x00000000"));
        assert!(gba.backup_state().to_string().lines().any(|line| line.starts_with("kind: ")));
    }

    #[test]
    fn text_tiles_read_a_text_backgrounds_map() {
        let mut gba = Gba::new(rom(&[B_SELF]));
        gba.poke16(0x0400_0000, 0); // DISPCNT: mode 0
        gba.poke16(0x0400_0008, 0); // BG0CNT: character base 0, screen base 0, 16 colours
        gba.poke16(0x0600_0000, 0x0041); // map entry 0: tile 0x41
        gba.poke16(0x0600_0002, 0x0042); // cell 1
        let tiles = gba.text_tiles(0).expect("BG0 is a text background in mode 0");
        assert_eq!((tiles.len(), tiles[0].len()), (20, 30), "20 rows of 30 cells");
        assert_eq!((tiles[0][0], tiles[0][1]), (0x41, 0x42));
        // Mode 1: BG0/BG1 are text, BG2 is affine (mode 0's BG2 is text).
        gba.poke16(0x0400_0000, 1);
        assert!(gba.text_tiles(1).is_some());
        assert_eq!(gba.text_tiles(2), None);
    }

    #[test]
    fn the_snapshot_shows_the_detected_backup() {
        let mut image = rom(&[B_SELF]);
        image.extend(b"SRAM_V113\0\0\0");
        let state = Gba::new(image).backup_state();
        assert_eq!((state.kind, state.size), (crate::BackupType::Sram, Some(32 * 1024)));
    }
}
