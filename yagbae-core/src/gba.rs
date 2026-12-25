//! The whole console: the CPU, the hardware it drives, and the loop that runs them.
//!
//! Each iteration picks which bus master runs next, lets it do one unit of work, then runs due
//! events (a sync point). DMA takes priority over the CPU.
//! CPU is stopped while a transfer runs: a step is then one DMA unit (see `design/dma.md`).

use std::collections::BTreeSet;

use crate::audio::{Consumer, Source};

use crate::cpu::{CPU, disassemble};
use crate::hardware::cartridge::{Cartridge, DateTime, RtcSettings};
use crate::hardware::ppu::Frame;
use crate::hardware::{Hardware, HardwareState};
use crate::input_log::InputLog;
use crate::profile::Profile;
use crate::save::StateError;
use crate::state::{
    ApuState, BackupState, CpuState, DmaState, InterruptState, KeypadState, Keys, Layer, PpuState, SchedulerState, TIMERS, TimerState, WaitState,
};
use crate::trace::{CpuStep, StepKind, TimelineCapacity, TimelineEntry};
use crate::watch::{Master, WatchHit, Watchpoint};

/// Why `run` returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// The PPU finished a frame (entered VBlank).
    FrameDone,
    /// The next instruction to execute is at a breakpoint. It hasn't run yet; running again
    /// executes it (a breakpoint doesn't stop the `run` that starts on it).
    Breakpoint(u32),
    /// A step (an instruction or a DMA unit) accessed a watched address. It has run (a watched
    /// write has landed); the hit says who made the access (`Master`), and what it accessed.
    Watchpoint(WatchHit),
    /// `run` took the number of steps it was allowed.
    StepLimit,
    /// The CPU is in Stop mode (`HALTCNT` bit 7): the clock is off, so nothing runs and no time
    /// passes. Only the host can wake it, by pressing keys that request an enabled keypad
    /// interrupt (`set_keys`); until then every `run` returns this at once.
    Stopped,
    /// `run_until`'s condition held.
    Condition,
}

/// Clone trait forms the basis for save states and rewind later.
#[derive(Clone)]
pub struct Gba {
    cpu: CPU,
    hardware: Hardware,
    /// Instruction addresses to stop before.
    breakpoints: BTreeSet<u32>,
    /// Whether the last `step` took an interrupt, for `run_until`'s `irq` condition.
    took_interrupt: bool,
    /// An input log to replay: its changes are applied as the run reaches their cycles.
    input: InputLog,
    /// The next change in `input` to apply.
    input_cursor: usize,
    /// An input log being recorded (`start_recording`) for a replay
    recording: Option<InputLog>,
    /// Every input change this session, oldest first, for a bug report's trailing window
    /// (`input_since` / `trim_history`). Always on: a change is small and rare.
    history: InputLog,
}

/// The mutable portions of GBA. This is the unit a save state is built from.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct MachineState {
    cpu: CPU,
    hardware: HardwareState,
}

/// A borrowed view of `MachineState`, so `Gba::machine_bytes` serialises the live machine
/// without the clone `Gba::machine` makes. The same fields in the same order, and so the same
/// bytes as `MachineState::to_bytes` (`encode_machine` is their one definition).
#[derive(serde::Serialize)]
struct MachineRef<'a> {
    cpu: &'a CPU,
    hardware: &'a HardwareState,
}

/// The CBOR of a machine view, used by both `MachineState::to_bytes` and `Gba::machine_bytes`
/// so the two can't drift.
fn encode_machine(machine: &MachineRef) -> Vec<u8> {
    let mut out = Vec::new();
    ciborium::into_writer(machine, &mut out).expect("serialising a state into a Vec can't fail");
    out
}

impl MachineState {
    /// The machine alone, as bytes: the unit a rewind ring deltas. Unlike `Gba::save_state` it
    /// carries no `StateFile` header, so no ROM CRC is paid per snapshot; the same fields in
    /// declaration order, so one machine always gives the same bytes (`from_bytes`'s inverse),
    /// which the ring's XOR relies on. See `Gba::machine_bytes` for the clone-free form.
    pub fn to_bytes(&self) -> Vec<u8> {
        encode_machine(&MachineRef { cpu: &self.cpu, hardware: &self.hardware })
    }
}

impl Gba {
    /// A console with `cartridge` (or a ROM) inserted, started without a BIOS: as if the BIOS
    /// had just jumped to the cartridge. The BIOS area is zeros, so an `swi` runs nothing useful.
    pub fn new(cartridge: impl Into<Cartridge>) -> Gba {
        Gba::skipping_boot(cartridge.into(), Hardware::default())
    }

    /// A console with `cartridge` inserted and `bios` as its BIOS (at most 16 KB), started as
    /// if the BIOS had just booted it: the same start as `new`, but `swi` runs the BIOS's code.
    /// See `design/bios.md`.
    pub fn with_bios(cartridge: impl Into<Cartridge>, bios: &[u8]) -> Gba {
        let mut hardware = Hardware::default();
        hardware.load_bios(bios);
        Gba::skipping_boot(cartridge.into(), hardware)
    }

    /// A console with `cartridge` inserted and `bios` as its BIOS, at power-on: the CPU starts
    /// at the reset vector, and the BIOS boots the cartridge itself (its boot screen, then a
    /// jump to `0x0800_0000`).
    pub fn boot(cartridge: impl Into<Cartridge>, bios: &[u8]) -> Gba {
        let mut hardware = Hardware::default();
        hardware.load_bios(bios);
        hardware.insert(cartridge);
        let mut cpu = CPU::default();
        cpu.reset(&mut hardware);
        Gba {
            cpu,
            hardware,
            breakpoints: BTreeSet::new(),
            took_interrupt: false,
            input: InputLog::new(),
            input_cursor: 0,
            recording: None,
            history: InputLog::new(),
        }
    }

    /// `new`, with the hardware's timers and PPU filling the scheduler as `timing` says: for
    /// checking the two modes against each other on whole programs.
    #[cfg(test)]
    pub(crate) fn with_timing(cartridge: impl Into<Cartridge>, timing: crate::hardware::Timing) -> Gba {
        Gba::skipping_boot(cartridge.into(), Hardware::new(timing))
    }

    /// `cartridge` in `hardware`, both started as the BIOS leaves them when it jumps to it.
    fn skipping_boot(cartridge: Cartridge, mut hardware: Hardware) -> Gba {
        hardware.insert(cartridge);
        let mut cpu = CPU::default();
        hardware.skip_bios();
        cpu.skip_bios(&mut hardware);
        Gba {
            cpu,
            hardware,
            breakpoints: BTreeSet::new(),
            took_interrupt: false,
            input: InputLog::new(),
            input_cursor: 0,
            recording: None,
            history: InputLog::new(),
        }
    }

    /// Run until something stops it: the end of a frame, a breakpoint, a watchpoint, or
    /// `max_steps` steps. A step that both hits a watchpoint and ends the frame stops for the
    /// watchpoint; the next `run` stops for the frame after one step.
    /// A step is one unit of work: a CPU instruction, a DMA unit, or, while the CPU is halted,
    /// time passing to the next event. While the CPU is stopped there are no steps at all:
    /// `run` returns `Stop::Stopped` without doing anything.
    pub fn run(&mut self, max_steps: u64) -> Stop {
        self.run_inner(max_steps, |_| false, true)
    }

    /// `run`, but also stopping with `Stop::Condition` when `stop` answers true: a debugger's
    /// `until`. Checked after each step, in the core's loop, so a condition costs no round trip
    /// per step. A real stop reason (breakpoint, watchpoint, frame) is checked first and wins.
    pub fn run_until(&mut self, max_steps: u64, stop: impl FnMut(&Gba) -> bool) -> Stop {
        self.run_inner(max_steps, stop, false)
    }

    /// The shared loop. `batched`: with no debugger hooks or input pending, run instructions flat
    /// out to the next event instead of stepping once and handling events after every step.
    fn run_inner(&mut self, max_steps: u64, mut stop: impl FnMut(&Gba) -> bool, batched: bool) -> Stop {
        self.apply_due_input();
        let mut steps = 0;
        let batched = batched && self.breakpoints.is_empty() && !self.hardware.has_watches() && !self.hardware.timeline_enabled();
        while steps < max_steps {
            if self.hardware.stopped() {
                return Stop::Stopped;
            }
            // Fast path: run instructions until an event is due (or a DMA/halt), then handle the
            // events once.
            if batched && self.input.changes().len() == self.input_cursor && !self.hardware.dma_active() && !self.hardware.halted() {
                while steps < max_steps
                    && !self.hardware.stopped()
                    && !self.hardware.dma_active()
                    && !self.hardware.halted()
                    && self.hardware.now() < self.hardware.next_event()
                {
                    self.hardware.end_halt();
                    let irq = self.hardware.irq_line();
                    self.took_interrupt = self.cpu.takes_irq(irq);
                    self.cpu.step(&mut self.hardware, irq);
                    steps += 1;
                }
                self.hardware.run_due_events();
                if self.hardware.take_frame_done() {
                    return Stop::FrameDone;
                }
                if stop(self) {
                    return Stop::Condition;
                }
                continue;
            }
            // Breakpoints are checked only when the CPU is about to run. During a DMA, or while
            // halted, the PC doesn't move, so checking before each step would stop on every one.
            // A breakpoint on the instruction `run` starts at doesn't stop it, so running again
            // after a `Stop::Breakpoint` continues past it (step > 0 logic). A `run` that starts
            // mid-DMA has taken steps by the time the CPU runs, so it does stop there.
            if steps > 0 && !self.hardware.dma_active() && !self.hardware.halted() {
                let next = self.cpu.next_instruction_address();
                if self.breakpoints.contains(&next) {
                    return Stop::Breakpoint(next);
                }
            }
            let by = self.step();
            steps += 1;
            self.apply_due_input();
            if let Some((access, value)) = self.hardware.take_watch_hit() {
                let by = by.expect("an idle step makes no accesses");
                return Stop::Watchpoint(WatchHit { by, access, value });
            }
            if self.hardware.take_frame_done() {
                return Stop::FrameDone;
            }
            if stop(self) {
                return Stop::Condition;
            }
        }
        Stop::StepLimit
    }

    /// Run to the end of the current frame, ignoring breakpoints' stops along the way. What a
    /// frontend calls once per displayed frame. Returns early if the CPU is (or goes into)
    /// Stop mode: that frame would never end. The next call after a waking `set_keys` carries on.
    pub fn run_frame(&mut self) {
        loop {
            match self.run(u64::MAX) {
                Stop::FrameDone | Stop::Stopped => return,
                Stop::Breakpoint(_) | Stop::Watchpoint(_) | Stop::StepLimit | Stop::Condition => {}
            }
        }
    }

    /// The mutable portions of GBA. This is the unit a save state is built from.
    pub fn machine(&self) -> MachineState {
        MachineState { cpu: self.cpu.clone(), hardware: self.hardware.machine_state() }
    }

    /// `machine` as bytes, serialised straight out of the live console: the same bytes as
    /// `self.machine().to_bytes()` without the `MachineState` clone. What the rewind ring
    /// snapshots.
    pub fn machine_bytes(&self) -> Vec<u8> {
        encode_machine(&MachineRef { cpu: &self.cpu, hardware: self.hardware.state_ref() })
    }

    /// Restore a machine captured by `machine`, keeping this console's ROM, BIOS and session
    /// state. Clears `save_changed`: a load doesn't leave a pending save.
    pub fn restore(&mut self, machine: MachineState) {
        self.cpu = machine.cpu;
        self.hardware.restore(machine.hardware);
    }

    /// The ROM image, for the save-state header.
    pub(crate) fn rom(&self) -> &[u8] {
        self.hardware.rom_bytes()
    }

    /// The BIOS image, for the save-state header.
    pub(crate) fn bios(&self) -> &[u8] {
        self.hardware.bios_bytes()
    }

    /// The machine as bytes: a fixed header (magic, format version, ROM and BIOS CRC-32)
    /// followed by the `MachineState` as a CBOR item. See `design/savestate.md`.
    /// The whole machine as save-state bytes, including a small preview of the current picture for
    /// a slot grid (`Thumbnail::from_state` reads it back). Catches the PPU up first, so it needs
    /// `&mut`.
    pub fn save_state(&mut self) -> Vec<u8> {
        let thumbnail = crate::save::Thumbnail::of(self.frame());
        crate::save::save(self, thumbnail)
    }

    /// Load a state written by `save_state`, keeping this console's ROM and BIOS (checked
    /// against the header) and its session state. Refused, with the console unchanged, on
    /// `StateError`. See `design/savestate.md`.
    pub fn load_state(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        crate::save::load(self, bytes)
    }

    /// Stop before executing the instruction at `addr`.
    pub fn add_breakpoint(&mut self, addr: u32) {
        self.breakpoints.insert(addr);
    }

    pub fn remove_breakpoint(&mut self, addr: u32) {
        self.breakpoints.remove(&addr);
    }

    /// Stop after an instruction that accesses `watchpoint`'s range as its kind says.
    pub fn add_watchpoint(&mut self, watchpoint: Watchpoint) {
        self.hardware.add_watchpoint(watchpoint);
    }

    /// Remove a watchpoint added before, as it was added.
    pub fn remove_watchpoint(&mut self, watchpoint: &Watchpoint) {
        self.hardware.remove_watchpoint(watchpoint);
    }

    /// Memory at `addr`, read without side effects (no time passes, no register reacts): for
    /// debuggers. One method per size, like the bus.
    pub fn peek8(&self, addr: u32) -> u8 {
        self.hardware.peek(addr)
    }

    pub fn peek16(&self, addr: u32) -> u16 {
        self.hardware.peek(addr)
    }

    pub fn peek32(&self, addr: u32) -> u32 {
        self.hardware.peek(addr)
    }

    /// Write memory at `addr` without a bus access's side effects (no time passes). BIOS and ROM
    /// can be patched; IO registers react as to any write.
    pub fn poke8(&mut self, addr: u32, data: u8) {
        self.hardware.poke(addr, data);
    }

    pub fn poke16(&mut self, addr: u32, data: u16) {
        self.hardware.poke(addr, data);
    }

    pub fn poke32(&mut self, addr: u32, data: u32) {
        self.hardware.poke(addr, data);
    }

    /// One unit of work, then the events that came due. Says which master
    /// ran, `None` for an idle step.
    fn step(&mut self) -> Option<Master> {
        self.took_interrupt = false;
        let by = if let Some(channel) = self.hardware.dma_step() {
            Some(Master::Dma { channel })
        } else if self.hardware.halted() {
            self.trace_cpu_step(StepKind::Halted);
            self.hardware.idle();
            None
        } else {
            self.hardware.end_halt();
            let irq = self.hardware.irq_line();
            self.took_interrupt = self.cpu.takes_irq(irq);
            let pc = self.cpu.next_instruction_address();
            if self.hardware.timeline_enabled() {
                let kind = if self.took_interrupt { StepKind::Interrupt } else { StepKind::Instruction };
                self.trace_cpu_step(kind);
            }
            self.cpu.step(&mut self.hardware, irq);
            Some(Master::Cpu { pc })
        };
        self.hardware.run_due_events();
        by
    }

    /// Record the CPU's step in the timeline, if it's on: at the next instruction, before it
    /// runs.
    fn trace_cpu_step(&mut self, kind: StepKind) {
        if self.hardware.timeline_enabled() {
            let address = self.cpu.next_instruction_address();
            self.hardware.trace_step(CpuStep { kind, address, opcode: self.cpu.next_opcode(), cpsr: self.cpu.cpsr() });
        }
    }

    /// The backup's contents, as a save file: what to write to disk. `None` without a backup
    /// (or EEPROM before its size is known).
    pub fn save(&self) -> Option<&[u8]> {
        self.hardware.save()
    }

    /// What a game has set on the RTC, to store with the save file and hand back next time
    /// (`Cartridge::with_rtc`). `None` without an RTC.
    pub fn rtc_settings(&self) -> Option<RtcSettings> {
        self.hardware.rtc_settings()
    }

    /// The clock's time now, to keep for the next run, or `None` without an RTC.
    pub fn rtc_now(&self) -> Option<DateTime> {
        self.hardware.rtc_now()
    }

    /// Whether the backup was written, or a game set the RTC, since the last call: when there's
    /// something new to save. Pokes count.
    pub fn save_changed(&mut self) -> bool {
        self.hardware.take_save_changed()
    }

    /// Start collecting mixed samples in a queue
    pub fn enable_audio(&mut self, capacity: usize) -> Consumer {
        self.hardware.enable_audio(capacity)
    }

    /// The DAC's current sampling rate in Hz (`SOUNDBIAS`), for the host resampler.
    pub fn audio_rate(&self) -> u32 {
        self.hardware.audio_rate()
    }

    /// The DAC's current bias (`SOUNDBIAS`), for the host conversion.
    pub fn audio_bias(&self) -> u16 {
        self.hardware.audio_bias()
    }

    /// Render only `source` into the host output — a *stem* — or the full mix (`None`).
    pub fn solo(&mut self, source: Option<Source>) {
        self.hardware.solo(source);
    }

    /// Samples the audio queue has dropped (full), or `None` without one: the transport's
    /// overflow count, for a capture's health (`audio.rs`).
    pub fn audio_dropped(&self) -> Option<usize> {
        self.hardware.audio_dropped()
    }

    /// Stop collecting mixed samples (the host drops the consumer end).
    pub fn disable_audio(&mut self) {
        self.hardware.disable_audio();
    }

    /// The keys held down from now on, until the next call: the player's input. Call between
    /// `run`s (a frontend: once a frame, before `run_frame`). Pressing the keys `KEYCNT`
    /// watches requests the keypad interrupt, seen by the next step.
    pub fn set_keys(&mut self, keys: Keys) {
        // The hardware records the change to the timeline (if tracing); record the same change to
        // the replay log (if recording)
        if let Some((cycle, held)) = self.hardware.set_keys(keys) {
            self.history.record(cycle, held);
            if let Some(recording) = &mut self.recording {
                recording.record(cycle, held);
            }
        }
    }

    /// Attach an input log to replay: its changes are applied as the run reaches their
    /// cycles, through `run`, `run_frame`, `run_until` and `step`.
    pub fn attach_input(&mut self, log: InputLog) {
        self.input = log;
        self.input_cursor = 0;
        self.apply_due_input();
    }

    /// Stop replaying the attached input log.
    pub fn detach_input(&mut self) {
        self.input = InputLog::new();
        self.input_cursor = 0;
    }

    /// Start recording input changes into a fresh log, seeded with the keys held now.
    pub fn start_recording(&mut self) {
        let cycle = self.cycles();
        let held = self.keypad_state().held;
        let mut log = InputLog::new();
        log.record(cycle, held);
        self.recording = Some(log);
    }

    /// Stop recording and return the log (`None` if not recording).
    pub fn stop_recording(&mut self) -> Option<InputLog> {
        self.recording.take()
    }

    /// The input recorded so far, if recording.
    pub fn recording(&self) -> Option<&InputLog> {
        self.recording.as_ref()
    }

    /// Every input change this session, oldest first: the live history a bug report slices.
    pub fn history(&self) -> &InputLog {
        &self.history
    }

    /// The input history from `cycle` on: the set held then and every change after. What a report
    /// pairs with an anchor so the run can be replayed from it.
    pub fn input_since(&self, cycle: u64) -> InputLog {
        self.history.since(cycle)
    }

    /// Drop history before the last change at or before `before`, bounding it to the report window
    /// (the kept change still establishes the set held there).
    pub fn trim_history(&mut self, before: u64) {
        self.history.trim(before);
    }

    /// Apply every attached change whose cycle the run has reached.
    fn apply_due_input(&mut self) {
        while let Some(change) = self.input.changes().get(self.input_cursor).copied() {
            if change.cycle > self.hardware.now() {
                break;
            }
            self.input_cursor += 1;
            self.set_keys(change.buttons);
        }
    }

    /// Whether the CPU is halted (`HALTCNT`), waiting for an enabled interrupt.
    pub fn halted(&self) -> bool {
        self.hardware.halted()
    }

    /// Whether the CPU is stopped (`HALTCNT` bit 7): nothing runs until `set_keys` requests an
    /// enabled keypad interrupt (see `Stop::Stopped`).
    pub fn stopped(&self) -> bool {
        self.hardware.stopped()
    }

    /// Whether the last step took an interrupt: `run_until`'s `irq` condition.
    pub fn took_interrupt(&self) -> bool {
        self.took_interrupt
    }

    /// The CPU as it is now: registers (current view and every bank), status registers,
    /// pipeline. A copy, so it can be kept and compared with a later one.
    pub fn cpu_state(&self) -> CpuState {
        self.cpu.state()
    }

    /// Disassemble `count` instructions from `address`, ARM or THUMB, reading each opcode
    /// through `peek`: one line per instruction, `0x<addr>: <opcode> <text>`.
    /// No side effects: `peek`, so no cycles or events run.
    pub fn disasm(&self, address: u32, count: u32, thumb: bool) -> Vec<String> {
        let mut lines = Vec::with_capacity(count as usize);
        let mut address = address;
        for _ in 0..count {
            if thumb {
                let opcode = self.peek16(address) as u32;
                lines.push(format!("{address:#010x}: {opcode:04x} {}", disassemble(address, opcode, true)));
                address = address.wrapping_add(2);
            } else {
                let opcode = self.peek32(address);
                lines.push(format!("{address:#010x}: {opcode:08x} {}", disassemble(address, opcode, false)));
                address = address.wrapping_add(4);
            }
        }
        lines
    }

    /// Write the current-mode R0–R15 and the CPSR: what a debugger's `G`/`P` set.
    /// Writing R15 or switching the THUMB state refills the pipeline, so the next
    /// `run` starts where the values say. The banked registers and SPSRs are left alone.
    pub fn set_cpu_registers(&mut self, registers: [u32; 16], cpsr: u32) {
        self.cpu.write_state(&mut self.hardware, registers, cpsr);
    }

    /// The PPU's timing and `DISPSTAT`.
    pub fn ppu_state(&self) -> PpuState {
        self.hardware.ppu_state()
    }

    pub fn apu_state(&self) -> ApuState {
        self.hardware.apu_state()
    }

    /// The picture as the beam has drawn it so far
    /// `&mut`: catch-up draws lazily, so this draws up to the beam first.
    pub fn frame(&mut self) -> &Frame {
        self.hardware.frame()
    }

    /// Draw this frame's pixels, or (off) only run the timing: the guest can't read the
    /// framebuffer, so a frame the host won't show needn't be rendered. Set between frames.
    pub fn set_render_enabled(&mut self, render: bool) {
        self.hardware.set_render_enabled(render);
    }

    /// Whether the PPU draws pixels this frame.
    pub fn render_enabled(&self) -> bool {
        self.hardware.render_enabled()
    }

    /// Whether the debug layer toggles hide `layer` (rendering only).
    pub fn layer_hidden(&self, layer: Layer) -> bool {
        self.hardware.layer_hidden(layer)
    }

    /// Hide or show `layer` (rendering only; the registers are untouched).
    pub fn set_layer_hidden(&mut self, layer: Layer, hidden: bool) {
        self.hardware.set_layer_hidden(layer, hidden);
    }

    /// Background `bg`'s visible text tiles: one per 8×8 screen cell, 30 across and 20 down,
    /// sampled at the cell's top-left pixel. `None` when it isn't a text background in the
    /// current mode. No side effects: it reads VRAM and the registers, not the drawn picture.
    /// For a debugger's `text`.
    pub fn text_tiles(&self, bg: usize) -> Option<Vec<[u16; 30]>> {
        self.hardware.text_tiles(bg)
    }

    /// `IE`, `IF`, `IME`, and what's pending.
    pub fn interrupt_state(&self) -> InterruptState {
        self.hardware.interrupt_state()
    }

    /// `WAITCNT` and the wait states it sets.
    pub fn wait_state(&self) -> WaitState {
        self.hardware.wait_state()
    }

    /// The four timers: counters now, and their setup.
    pub fn timer_state(&self) -> [TimerState; TIMERS] {
        self.hardware.timer_state()
    }

    /// The keypad: the keys held, `KEYINPUT` as read, and `KEYCNT` decoded.
    pub fn keypad_state(&self) -> KeypadState {
        self.hardware.keypad_state()
    }

    /// The backup chip: its type, its save file's size, and where it is in a command.
    pub fn backup_state(&self) -> BackupState {
        self.hardware.backup_state()
    }

    /// Time and the pending events.
    pub fn scheduler_state(&self) -> SchedulerState {
        self.hardware.scheduler_state()
    }

    /// The four DMA channels: their registers, internal copies, and whether they want the bus.
    pub fn dma_state(&self) -> DmaState {
        self.hardware.dma_state()
    }

    /// Start recording the hardware timeline (handled events and IO accesses), each kind's ring
    /// sized as `capacity` says (`TimelineCapacity::default()` is a reasonable start). Off by
    /// default; switch on or off between runs.
    pub fn enable_timeline(&mut self, capacity: TimelineCapacity) {
        self.hardware.enable_timeline(capacity);
    }

    /// Stop recording, and free the timeline.
    pub fn disable_timeline(&mut self) {
        self.hardware.disable_timeline();
    }

    /// The recorded timeline, every kind merged into the order things happened, oldest first.
    /// Empty when tracing is off.
    pub fn timeline(&self) -> Vec<TimelineEntry> {
        self.hardware.timeline()
    }

    /// The timeline as text for a failure report or a dump file: every kind merged by the shared
    /// sequence number, oldest first, under a header naming each ring's coverage. `None` when
    /// tracing is off.
    pub fn timeline_dump(&self) -> Option<String> {
        self.hardware.timeline_dump()
    }

    /// Whether the timeline is recording.
    pub fn timeline_enabled(&self) -> bool {
        self.hardware.timeline_enabled()
    }

    /// Start profiling: count every bus access (fetches, data reads, writes) per address. Off
    /// by default, since it costs a map update per access; switch on or off between runs.
    pub fn enable_profile(&mut self) {
        self.hardware.enable_profile();
    }

    /// Stop profiling, and free the counts.
    pub fn disable_profile(&mut self) {
        self.hardware.disable_profile();
    }

    /// The profile so far, in address order; empty when profiling is off. Analyse it by
    /// filtering (`Profile::filter`) on what the addresses are.
    pub fn profile(&self) -> Profile {
        self.hardware.profile()
    }

    /// What the program tried to use that isn't there, from the profile (so only while it's
    /// on): unmapped memory, and IO registers no device implements yet.
    pub fn missing_hardware(&self) -> Profile {
        self.hardware.missing_hardware()
    }

    /// Cycles since power-on.
    pub fn cycles(&self) -> u64 {
        self.hardware.now()
    }

    /// Frames completed since power-on (VBlank entries): what the monitor's stop line and
    /// `until`'s `max` count in.
    pub fn frames(&self) -> u64 {
        self.hardware.frames()
    }
}

#[cfg(test)]
mod bios_tests;
#[cfg(test)]
mod rom_tests;
#[cfg(test)]
mod tests;
