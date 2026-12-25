//! Hardware is flat data of all the non-CPU components of the core, so that they can talk to each
//! properly

pub(crate) mod apu;
mod bus_latch;
pub(crate) mod cartridge;
mod clocked;
pub(crate) mod dma;
pub(crate) mod interrupts;
mod io;
pub(crate) mod keypad;
mod memory_map;
pub(crate) mod ppu;
pub(crate) mod scheduler;
mod serial;
mod system_control;
pub(crate) mod timers;
mod unpredictable;
mod waitstates;

use crate::audio::{Consumer, Producer, Source};
use crate::bits::{align, lane, repeat_byte};
use crate::bus::{Access, Bus, Size, Timed, Width};
use crate::profile::{AccessKey, AccessKind, Profile, ProfileCounts};
use crate::state::{ApuState, BackupState, DmaState, InterruptState, KeypadState, PpuState, SchedulerState, TimerState, WaitState};
use crate::trace::{BackupCommand, CpuStep, DmaStep, IoAccess, IoDirection, Timeline, TimelineCapacity, TimelineEntry};
use crate::watch::{Watches, Watchpoint};
use apu::{Apu, ApuEvent};
use bus_latch::BusLatches;
use cartridge::{Cartridge, Save};
pub(crate) use clocked::Timing;
use clocked::{Clocked, Signals, dispatch};
use dma::{DMA_FIRST, DMA_LAST, Dma, Transfer};
use interrupts::Interrupts;
use keypad::{Keypad, Keys};
use memory_map::{Mapping, Target, decode};
pub(crate) use ppu::Rendering;
use ppu::{Layer, Ppu, Region};
use scheduler::{Event, Scheduler};
use serial::Serial;
use system_control::{PowerDown, SystemControl};
use timers::{TimerEvent, Timers};
use waitstates::WaitStates;

const KB: u32 = 1024;
const MB: u32 = 1024 * KB;

const BIOS_SIZE: u32 = 16 * KB;
const EWRAM_SIZE: u32 = 256 * KB;
const IWRAM_SIZE: u32 = 32 * KB;

/// The IO registers the BIOS's boot leaves non-zero when it jumps to the cartridge, as
/// `(offset, value)`: `DISPCNT` forced blank; backgrounds 2 and 3's affine `PA` / `PD` at 1.0;
/// `SOUNDCNT_H`, `SOUNDBIAS`; `RCNT` (serial in general-purpose mode). The list the Cult-of-GBA
/// BIOS copies from the official one ("setup IO registers in the same way the official BIOS
/// does"); the boot equivalence test (`gba/bios_tests.rs`) checks it against that BIOS's real
/// boot. *verify* against Nintendo's BIOS.
const BIOS_BOOT_IO: [(u32, u16); 8] =
    [(0x000, 0x0080), (0x020, 0x0100), (0x026, 0x0100), (0x030, 0x0100), (0x036, 0x0100), (0x082, 0x880E), (0x088, 0x0200), (0x134, 0x8000)];

/// The console's hardware. Holds the mutable machine (`state`) plus what a save state leaves
/// out: the ROM and BIOS (inputs) and the session's debugging state (timeline, profile,
/// watchpoints).
#[derive(Clone)]
pub(crate) struct Hardware {
    /// The mutable machine: what a save state restores (`HardwareState`).
    state: HardwareState,
    /// The BIOS image: an input, supplied again on load.
    bios: Box<[u8]>,
    /// The ROM: an input, supplied again on load.
    rom: Box<[u8]>,
    /// The backup was written since the host last asked. Host bookkeeping, not saved.
    save_changed: bool,
    /// The hardware timeline, when tracing is on (see `trace`).
    timeline: Option<Timeline>,
    /// Access counts per address, when profiling is on (see `profile`).
    profile: Option<ProfileCounts>,
    /// The watchpoints, and the first access that hit one (see `watch`).
    watches: Watches,
    /// The host's audio queue, when sound is enabled
    audio: Option<Producer>,
}

/// The mutable half of the machine: every field a save state keeps, and nothing else.
/// The CPU sits beside that in `Gba` (a sibling on purpose: the CPU mutably borrows the hardware it drives).
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct HardwareState {
    #[serde(with = "crate::save::byte_slice")]
    ewram: Box<[u8]>,
    #[serde(with = "crate::save::byte_slice")]
    iwram: Box<[u8]>,
    /// The cartridge's mutable half (its ROM and `save_changed` are outside; see `Hardware`).
    save: Save,
    /// Consumer: `IE`, `IF`, `IME`.
    interrupts: Interrupts,
    /// Consumer: `WAITCNT`, and what accesses cost.
    wait_states: WaitStates,
    /// Producer: scanline timing. Also holds palette RAM, VRAM and OAM (see `ppu`).
    ppu: Ppu,
    /// The second bus master: four DMA channels (see `dma`).
    dma: Dma,
    /// Producer: the four timers' overflows (see `timers`).
    timers: Timers,
    /// The sound registers. Consumer: their read/write mechanics (see `apu`); the engine is
    /// not here yet. `default` so a state from before the APU decodes.
    #[serde(default)]
    apu: Apu,
    /// `POSTFLG`, and `HALTCNT`'s power-down (see `system_control`).
    system_control: SystemControl,
    /// The buttons, as the host last set them (see `keypad`).
    keypad: Keypad,
    /// The link port, with nothing attached (see `serial`).
    serial: Serial,
    scheduler: Scheduler,
    /// How producers fill the scheduler
    timing: Timing,
    /// What the bus last carried: open bus and BIOS read protection (see `bus_latch`).
    latches: BusLatches,
    /// A DMA unit has used the bus since the CPU's last access, so the CPU's next access is
    /// non-sequential whatever it asks for (see `cpu_access`).
    dma_used_bus: bool,
}

/// Scheduling mode.
impl Default for Hardware {
    fn default() -> Hardware {
        Hardware::new(Timing::Scheduling)
    }
}

impl Hardware {
    pub fn new(timing: Timing) -> Hardware {
        Hardware::with_rendering(timing, Rendering::default())
    }

    /// With a choice of how drawing is driven: `Rendering::PerPixel`, the reference, for tests.
    pub fn with_rendering(timing: Timing, rendering: Rendering) -> Hardware {
        let zeroed = |size: u32| vec![0; size as usize].into_boxed_slice();
        let mut hardware = Hardware {
            state: HardwareState {
                ewram: zeroed(EWRAM_SIZE),
                iwram: zeroed(IWRAM_SIZE),
                save: Save::default(),
                interrupts: Interrupts::default(),
                wait_states: WaitStates::default(),
                ppu: Ppu::new(rendering),
                dma: Dma::default(),
                timers: Timers::new(timing),
                apu: Apu::new(timing),
                system_control: SystemControl::default(),
                keypad: Keypad::default(),
                serial: Serial::default(),
                scheduler: Scheduler::default(),
                timing,
                latches: BusLatches::default(),
                dma_used_bus: false,
            },
            bios: zeroed(BIOS_SIZE),
            rom: Box::new([]),
            save_changed: false,
            timeline: None,
            profile: None,
            watches: Watches::default(),
            audio: None,
        };
        // Power-on: when scheduling, producers seed their first events. When polling, their
        // counters start at zero and `poll` finds the events.
        if timing == Timing::Scheduling {
            hardware.state.ppu.start(&mut hardware.state.scheduler);
            hardware.state.timers.start(&mut hardware.state.scheduler);
            hardware.state.apu.start(&mut hardware.state.scheduler);
        }
        hardware
    }

    /// Copy a BIOS image in. Only the addressable 16 KB is used, so a longer image (a bad dump) is
    /// truncated rather than panicking, and a shorter one leaves the rest zeroed.
    pub fn load_bios(&mut self, image: &[u8]) {
        self.bios.fill(0);
        let kept = image.len().min(BIOS_SIZE as usize);
        self.bios[..kept].copy_from_slice(&image[..kept]);
    }

    /// Insert `cartridge` (or a ROM, with its backup detected).
    pub fn insert(&mut self, cartridge: impl Into<Cartridge>) {
        let (rom, save) = cartridge.into().into_parts();
        self.rom = rom;
        self.state.save = save;
    }

    /// The backup's contents, as a save file.
    pub fn save(&self) -> Option<&[u8]> {
        self.state.save.contents()
    }

    /// What a game has set on the RTC.
    pub fn rtc_settings(&self) -> Option<cartridge::RtcSettings> {
        self.state.save.rtc_settings()
    }

    /// The clock's time now, to keep for the next run, or `None` without an RTC.
    pub fn rtc_now(&self) -> Option<cartridge::DateTime> {
        self.state.save.rtc_now(self.state.scheduler.now)
    }

    /// Whether the backup (or the RTC's settings) changed since the last call.
    pub fn take_save_changed(&mut self) -> bool {
        std::mem::take(&mut self.save_changed)
    }

    /// Start collecting the APU's mixed samples in a queue.
    pub fn enable_audio(&mut self, capacity: usize) -> Consumer {
        let (producer, consumer) = crate::audio::Queue::new(capacity).split();
        self.audio = Some(producer);
        consumer
    }

    /// The DAC's current sampling rate in Hz (`SOUNDBIAS`), for the host resampler.
    pub fn audio_rate(&self) -> u32 {
        self.state.apu.audio_rate()
    }

    /// The DAC's current bias (`SOUNDBIAS`), for the host conversion.
    pub fn audio_bias(&self) -> u16 {
        self.state.apu.audio_bias()
    }

    /// Render only `source` into the host output — a *stem* — or the full mix (`None`).
    pub fn solo(&mut self, source: Option<Source>) {
        self.state.apu.set_solo(source);
    }

    /// Samples the audio queue has dropped (full), or `None` without a queue: the transport's
    /// overflow count, for a capture's health (`audio.rs`).
    pub fn audio_dropped(&self) -> Option<usize> {
        self.audio.as_ref().map(Producer::dropped)
    }

    /// Stop collecting samples: the queue's consumer end is dropped.
    pub fn disable_audio(&mut self) {
        self.audio = None;
    }

    /// The mutable machine, for `Gba::machine`.
    pub(crate) fn machine_state(&self) -> HardwareState {
        self.state.clone()
    }

    /// The mutable machine by reference, for `Gba::machine_bytes`: it serialises without the
    /// clone `machine_state` makes.
    pub(crate) fn state_ref(&self) -> &HardwareState {
        &self.state
    }

    /// The ROM image, for the save-state header.
    pub(crate) fn rom_bytes(&self) -> &[u8] {
        &self.rom
    }

    /// The BIOS image, for the save-state header.
    pub(crate) fn bios_bytes(&self) -> &[u8] {
        &self.bios
    }

    /// Replace the mutable machine, for `Gba::restore`. Keeps the ROM, BIOS and session state;
    /// clears `save_changed` (a load doesn't leave a pending save).
    pub(crate) fn restore(&mut self, mut state: HardwareState) {
        // The backup and clock come from the ROM and the host, not the state: a state recorded
        // when detection got it wrong must not clobber the console's own chip, or a clock the
        // host didn't ask for (`Save::keep_console_backup`).
        state.save.keep_console_backup(&self.state.save);
        self.state = state;
        self.save_changed = false;
    }

    /// The access path for every read: the value (`load`), plus the side effects of a real
    /// access. Before an IO access, due events run (a sync point), so the registers are up to
    /// date; then the access's cost is charged.
    fn read<T: Width>(&mut self, addr: u32, access: Access) -> Timed<T> {
        self.read_as(addr, access, AccessKind::Read)
    }

    /// `read`, for a data read or an instruction fetch (`kind`). They differ in what the
    /// profile records, and in the latches: both drive the open-bus lines (a byte read aside,
    /// `*verify*`), a fetch also feeds the BIOS latch, and a data read of the BIOS from outside
    /// it gets the BIOS latch instead of driving. Later the prefetch buffer will care too.
    fn read_as<T: Width>(&mut self, addr: u32, access: Access, kind: AccessKind) -> Timed<T> {
        self.profile_access::<T>(addr, kind);
        let read: Timed<T> = match decode(addr) {
            Some(m) => {
                let mut read = self.read_mapped(m, addr, access);
                match kind {
                    AccessKind::Fetch => self.state.latches = self.state.latches.after_fetch(m, addr, read.value, || self.load::<u32>(m, addr)),
                    // Same cost as a real read; only the value may be withheld, and the ROM
                    // isn't enabled to drive the lines.
                    _ if m.target == Target::Bios && !self.state.latches.in_bios() => {
                        read.value = self.state.latches.bios_read(addr, read.value);
                    }
                    // Any other mapped read drives the lines too (`bus.md`, "Open bus"). Which
                    // lines a byte read drives isn't pinned, so bytes are left out for now.
                    _ if T::SIZE != Size::Byte => {
                        self.state.latches = self.state.latches.after_read(m, addr, read.value, || self.load::<u32>(m, addr));
                    }
                    _ => {}
                }
                read
            }
            None => self.charge(self.state.latches.open_bus(addr), 1),
        };
        self.watch_access::<T>(addr, kind, read.value.to_u32());
        read
    }

    /// `read_as` for a mapped address, past the debugging hooks: the access itself.
    fn read_mapped<T: Width>(&mut self, m: &Mapping, addr: u32, access: Access) -> Timed<T> {
        if m.target == Target::Io {
            self.run_due_events();
        }
        let value: T = self.load(m, addr);
        match m.target {
            Target::Io => self.trace_io(IoDirection::Read, m, addr, T::SIZE, value.to_u32()),
            // An EEPROM read strobe: the chip moves on to its next bit.
            Target::Rom { window } => {
                let rom_len = self.rom.len();
                if let Some(command) = self.state.save.after_read(rom_len, window, m.offset(addr), &mut self.save_changed)
                    && let Some(timeline) = &mut self.timeline
                {
                    timeline.backup(self.state.scheduler.now, command);
                }
            }
            _ => {}
        }
        let cycles = self.state.wait_states.cost(m, align(addr, T::SIZE), T::SIZE, access);
        self.charge(value, cycles)
    }

    /// What's at `addr`, read without side effects: no cycles charged, no events run, no
    /// register reacts. For debuggers. Unmapped addresses read as open bus. The BIOS reads as
    /// itself, wherever the CPU is: protection is against programs, not debuggers.
    pub fn peek<T: Width>(&self, addr: u32) -> T {
        match decode(addr) {
            Some(m) => self.load(m, addr),
            None => self.state.latches.open_bus(addr),
        }
    }

    /// Start as the BIOS leaves things when it jumps to the cartridge (with `CPU::skip_bios`):
    /// the BIOS latch, `POSTFLG`, and the IO registers its boot leaves non-zero
    /// (`BIOS_BOOT_IO`). Memory is all zeros, as the BIOS's last `RegisterRamReset` leaves it.
    pub fn skip_bios(&mut self) {
        self.state.latches.skip_bios();
        self.state.system_control.skip_bios();
        for (offset, value) in BIOS_BOOT_IO {
            self.io_write::<u16>(offset, value);
        }
    }

    /// Write `data` at `addr` without the side effects of a bus access: no cycles charged, no
    /// events run. Unlike the bus, BIOS and ROM can be written (patched). IO registers still
    /// react as to any write (e.g. `IF` acknowledges): poking a register means writing it.
    pub fn poke<T: Width>(&mut self, addr: u32, data: T) {
        let Some(m) = decode(addr) else { return };
        let offset = m.offset(align(addr, T::SIZE));
        match m.target {
            Target::Bios => store(&mut self.bios, offset, data),
            Target::Rom { .. } => cartridge::poke_rom(&mut self.rom, offset, data),
            // Not a bus access: a backup command it completes isn't recorded.
            _ => {
                self.store_at(m, addr, data);
            }
        }
    }

    /// The value at `addr` in `m`: halfword and word accesses are forced down to alignment
    /// (rotating misaligned loads is the CPU's job). No side effects.
    fn load<T: Width>(&self, m: &Mapping, addr: u32) -> T {
        let offset = m.offset(align(addr, T::SIZE));
        match m.target {
            Target::Bios => load(&self.bios, offset),
            Target::Ewram => load(&self.state.ewram, offset),
            Target::Iwram => load(&self.state.iwram, offset),
            Target::Io => self.io_read(offset),
            Target::Palette => self.state.ppu.read_video(Region::Palette, offset),
            Target::Vram => self.state.ppu.read_video(Region::Vram, offset),
            Target::Oam => self.state.ppu.read_video(Region::Oam, offset),
            Target::Rom { window } => self.state.save.load_rom(&self.rom, window, offset, self.state.scheduler.now),
            Target::Save => self.state.save.load_backup(m.offset(addr)),
        }
    }

    /// The access path for every write: the store (`store_at`), plus a real access's side
    /// effects, as for `read`.
    fn write<T: Width>(&mut self, addr: u32, data: T, access: Access) -> Timed<()> {
        self.profile_access::<T>(addr, AccessKind::Write);
        self.watch_access::<T>(addr, AccessKind::Write, data.to_u32());
        let Some(m) = decode(addr) else {
            return self.charge((), 1);
        };
        // A sync point before anything that changes video state, as before IO: the events due
        // by now (per-pixel rendering's `Pixel`s among them) see memory as it was.
        if matches!(m.target, Target::Io | Target::Palette | Target::Vram | Target::Oam) {
            self.run_due_events();
        }
        if m.target == Target::Io {
            self.trace_io(IoDirection::Write, m, addr, T::SIZE, data.to_u32());
        }
        if let Some(command) = self.store_at(m, addr, data)
            && let Some(timeline) = &mut self.timeline
        {
            timeline.backup(self.state.scheduler.now, command);
        }
        let cycles = self.state.wait_states.cost(m, align(addr, T::SIZE), T::SIZE, access);
        self.charge((), cycles)
    }

    /// Store `data` at `addr` in `m` as the bus would (read-only regions ignore it, byte-write
    /// quirks apply). Forced down to alignment like reads. Returns what a write to the save area
    /// did, for the timeline (which `poke` doesn't record).
    fn store_at<T: Width>(&mut self, m: &Mapping, addr: u32, data: T) -> Option<BackupCommand> {
        let offset = m.offset(align(addr, T::SIZE));
        if m.target == Target::Save {
            return self.state.save.store_backup(m.offset(addr), data, &mut self.save_changed);
        }
        match m.target {
            Target::Bios => {} // read-only
            Target::Rom { window } => {
                let now = self.state.scheduler.now;
                let rom_len = self.rom.len();
                self.state.save.store_rom(rom_len, window, offset, data, now, &mut self.save_changed);
            }
            Target::Ewram => store(&mut self.state.ewram, offset, data),
            Target::Iwram => store(&mut self.state.iwram, offset, data),
            Target::Io => self.io_write(offset, data),
            Target::Palette => self.state.ppu.write_video(Region::Palette, offset, data, self.state.scheduler.now),
            Target::Vram => self.state.ppu.write_video(Region::Vram, offset, data, self.state.scheduler.now),
            Target::Oam => self.state.ppu.write_video(Region::Oam, offset, data, self.state.scheduler.now),
            Target::Save => unreachable!("handled above"),
        }
        None
    }

    /// Device snapshots (see `state`).
    pub fn ppu_state(&self) -> PpuState {
        self.state.ppu.state()
    }

    /// Whether the debug layer toggles hide `layer` (rendering only).
    pub fn layer_hidden(&self, layer: Layer) -> bool {
        self.state.ppu.layer_hidden(layer)
    }

    /// Hide or show `layer` (rendering only; the registers are untouched). Catches up first, so
    /// it's safe to call mid-line: the pixels already drawn keep the state before the change.
    pub fn set_layer_hidden(&mut self, layer: Layer, hidden: bool) {
        let now = self.state.scheduler.now;
        self.state.ppu.set_layer_hidden(layer, hidden, now);
    }

    pub fn apu_state(&self) -> ApuState {
        self.state.apu.state()
    }

    /// Background `bg`'s visible text tiles, or `None` when it isn't a text background.
    pub fn text_tiles(&self, bg: usize) -> Option<Vec<[u16; 30]>> {
        self.state.ppu.text_tiles(bg)
    }

    /// The picture up to the beam. Relies on the events due having run, so the PPU's line is
    /// the current one: `Gba` only stops at a sync point (each step ends with one).
    pub fn frame(&mut self) -> &ppu::Frame {
        self.state.ppu.frame(self.state.scheduler.now)
    }

    /// Whether the PPU draws pixels this frame (see `Ppu::set_render_enabled`).
    pub fn render_enabled(&self) -> bool {
        self.state.ppu.render_enabled()
    }

    /// Draw this frame's pixels, or (off) only run the timing. Set between frames.
    pub fn set_render_enabled(&mut self, render: bool) {
        self.state.ppu.set_render_enabled(render);
    }

    pub fn interrupt_state(&self) -> InterruptState {
        self.state.interrupts.state()
    }

    pub fn wait_state(&self) -> WaitState {
        self.state.wait_states.state()
    }

    pub fn timer_state(&self) -> [TimerState; timers::TIMERS] {
        self.state.timers.state(self.state.scheduler.now)
    }

    pub fn keypad_state(&self) -> KeypadState {
        self.state.keypad.state()
    }

    pub fn backup_state(&self) -> BackupState {
        self.state.save.state(self.state.scheduler.now, self.save_changed)
    }

    pub fn scheduler_state(&self) -> SchedulerState {
        self.state.scheduler.state()
    }

    /// The four DMA channels: their registers, internal copies, and whether they want the bus.
    pub fn dma_state(&self) -> DmaState {
        self.state.dma.state()
    }

    /// Cycles since power-on.
    pub fn now(&self) -> u64 {
        self.state.scheduler.now
    }

    /// When the next scheduled event is due, or `u64::MAX` with nothing pending.
    pub fn next_event(&self) -> u64 {
        self.state.scheduler.next_due().unwrap_or(u64::MAX)
    }

    /// Frames completed since power-on (VBlank entries).
    pub fn frames(&self) -> u64 {
        self.state.ppu.frames()
    }

    /// Whether a frame has finished (the PPU entered VBlank) since the last call. Frame
    /// boundaries come from the PPU alone.
    pub fn take_frame_done(&mut self) -> bool {
        self.state.ppu.take_frame_done()
    }

    /// Start recording the hardware timeline, each kind's ring sized as `capacity` says.
    /// Replaces any timeline already recorded.
    pub fn enable_timeline(&mut self, capacity: TimelineCapacity) {
        self.timeline = Some(Timeline::new(capacity));
    }

    /// Stop recording, and free the timeline.
    pub fn disable_timeline(&mut self) {
        self.timeline = None;
    }

    /// Whether the timeline is recording.
    pub fn timeline_enabled(&self) -> bool {
        self.timeline.is_some()
    }

    /// Record a CPU step in the timeline, if it's on. Called by the loop before the step runs.
    pub fn trace_step(&mut self, step: CpuStep) {
        if let Some(timeline) = &mut self.timeline {
            timeline.step(self.state.scheduler.now, step);
        }
    }

    /// The recorded timeline, merged, oldest first; empty when tracing is off.
    pub fn timeline(&self) -> Vec<TimelineEntry> {
        self.timeline.as_ref().map_or_else(Vec::new, Timeline::merged)
    }

    /// The timeline as text, merged and with each ring's coverage marked; `None` when tracing is
    /// off.
    pub fn timeline_dump(&self) -> Option<String> {
        self.timeline.as_ref().map(Timeline::dump)
    }

    /// Record a bus access to the IO block in the timeline, if it's on. After due events have
    /// run, so the merged order shows them first.
    fn trace_io(&mut self, direction: IoDirection, m: &Mapping, addr: u32, size: Size, value: u32) {
        if let Some(timeline) = &mut self.timeline {
            let offset = m.offset(align(addr, size));
            timeline.io(self.state.scheduler.now, IoAccess { direction, offset, size, value });
        }
    }

    /// Count a bus access in the profile, if it's on: under its aligned address, size and kind,
    /// whatever the address is.
    fn profile_access<T: Width>(&mut self, addr: u32, kind: AccessKind) {
        if let Some(profile) = &mut self.profile {
            profile.record(AccessKey { address: align(addr, T::SIZE), size: T::SIZE, kind });
        }
    }

    /// Check a bus access against the watchpoints, if there are any.
    fn watch_access<T: Width>(&mut self, addr: u32, kind: AccessKind, value: u32) {
        if !self.watches.is_empty() {
            self.watches.check(AccessKey { address: align(addr, T::SIZE), size: T::SIZE, kind }, value);
        }
    }

    pub fn add_watchpoint(&mut self, watchpoint: Watchpoint) {
        self.watches.add(watchpoint);
    }

    pub fn remove_watchpoint(&mut self, watchpoint: &Watchpoint) {
        self.watches.remove(watchpoint);
    }

    /// The first access to hit a watchpoint since the last call, with the value it moved.
    pub fn take_watch_hit(&mut self) -> Option<(AccessKey, u32)> {
        self.watches.take_hit()
    }

    /// Whether any watchpoints are set.
    pub fn has_watches(&self) -> bool {
        !self.watches.is_empty()
    }

    /// Start profiling, from empty. Replaces any profile already recorded.
    pub fn enable_profile(&mut self) {
        self.profile = Some(ProfileCounts::default());
    }

    /// Stop profiling, and free the counts.
    pub fn disable_profile(&mut self) {
        self.profile = None;
    }

    /// The profile so far; empty when profiling is off.
    pub fn profile(&self) -> Profile {
        self.profile.as_ref().map_or_else(Profile::default, ProfileCounts::profile)
    }

    /// The profile's missing-hardware view, classifying each address with the memory map:
    /// unmapped memory (open bus), and IO accesses touching a register no device implements
    /// (a word access covers two halfword registers; it's kept if either is missing).
    pub fn missing_hardware(&self) -> Profile {
        self.profile().filter(|key| match decode(key.address) {
            None => true,
            Some(m) if m.target == Target::Io => {
                let first = align(m.offset(key.address), Size::Half);
                (first..first + key.size.bytes().max(2)).step_by(2).any(|offset| !io::implemented(offset))
            }
            Some(_) => false,
        })
    }

    /// The CPU's IRQ input. Not inlined to keep Hardware interface intact
    pub fn irq_line(&self) -> bool {
        self.state.interrupts.irq_line()
    }

    /// Hand every due event to the device that owns it, one at a time.
    /// A handler can schedule an event that's already due.
    /// Runs at the sync points: after each CPU instruction or DMA
    /// unit, and before any IO access. See `design/scheduler.md`.
    pub fn run_due_events(&mut self) {
        while let Some((at, event)) = self.state.scheduler.pop_due() {
            if let Some(timeline) = &mut self.timeline {
                timeline.event(at, event);
            }
            // Split the borrows: the producer, the consumers it may signal, and the queue.
            let HardwareState { ppu, timers, apu, interrupts, dma, scheduler, timing, .. } = &mut self.state;
            // `signals` lends `interrupts`/`dma` to the handler only. The timer's overflow then
            // clocks the sound FIFOs, which may request DMA, so that runs after `signals` drops.
            let follow_up = {
                let mut signals = Signals::new(at, interrupts, dma);
                match event {
                    Event::Ppu(event) => dispatch(ppu, event, at, &mut signals, scheduler, *timing),
                    Event::Timer(event) => dispatch(timers, event, at, &mut signals, scheduler, *timing),
                    Event::Apu(event) => dispatch(apu, event, at, &mut signals, scheduler, *timing),
                }
                signals.take_follow_up()
            };
            // A timer overflow clocks the sound FIFOs selected on it.
            if let Event::Timer(TimerEvent::Overflow(n)) = event {
                apu.timer_overflow(n, dma);
            }
            // The APU mixed one sample: hand it to the host queue, if one is attached.
            if let Event::Apu(ApuEvent::Sample) = event
                && let Some(audio) = &self.audio
            {
                audio.push(apu.last_sample());
            }
            // Events due at the same time, so this loop pops it next.
            if let Some(follow_up) = follow_up {
                scheduler.push(follow_up, at);
            }
        }
    }

    /// Whether a DMA channel wants the bus. While one does, the CPU is stopped
    pub fn dma_active(&self) -> bool {
        self.state.dma.active()
    }

    /// One DMA unit: the highest-priority active channel's read then write, through the same
    /// access path as the CPU's (wait states, IO dispatch, profile, watchpoints). Recorded in
    /// the timeline before it moves. The channel that moved it, or `None` (and nothing done) if
    /// no channel is active.
    pub fn dma_step(&mut self) -> Option<usize> {
        let transfer = self.state.dma.next()?;
        if let Some(timeline) = &mut self.timeline {
            let Transfer { channel, source, destination, size, .. } = transfer;
            timeline.dma(self.state.scheduler.now, DmaStep { channel, source, destination, size });
        }
        if transfer.first {
            self.advance(dma_startup_cycles(&transfer));
        }
        match transfer.size {
            Size::Half => self.dma_move::<u16>(&transfer),
            Size::Word => self.dma_move::<u32>(&transfer),
            Size::Byte => unreachable!("DMA moves halfwords or words"),
        }
        self.state.dma.done(&transfer, &mut self.state.interrupts);
        self.state.dma_used_bus = true;
        Some(transfer.channel)
    }

    /// `transfer`'s read and write, as `T`. Both take the transfer's access type. The read
    /// drives the lines through the normal read path, so what a unit moved is what the bus
    /// carries until something drives it again (`bus.md`).
    fn dma_move<T: Width>(&mut self, transfer: &Transfer) {
        let value: T = self.read(transfer.source, transfer.access).value;
        if writes_dma_registers(transfer.destination) {
            unpredictable::dma_writes_dma_registers(transfer.channel, transfer.destination);
        }
        self.write(transfer.destination, value, transfer.access);
    }

    /// The access type to charge for a CPU access the CPU asked to make as `access`: after a
    /// DMA unit it's non-sequential, since the bus was used in between.
    fn cpu_access(&mut self, access: Access) -> Access {
        if std::mem::take(&mut self.state.dma_used_bus) { Access::NonSeq } else { access }
    }

    /// The keys held down from now on, as the host says (between `Gba::run`s). May request the
    /// keypad interrupt. Returns `(cycle, held)` when the held set actually changed.
    pub fn set_keys(&mut self, keys: Keys) -> Option<(u64, Keys)> {
        let before = self.state.keypad.held();
        self.state.keypad.set_pressed(keys, &mut self.state.interrupts);
        let held = self.state.keypad.held();
        if held == before {
            return None;
        }
        let now = self.state.scheduler.now;
        if let Some(timeline) = &mut self.timeline {
            timeline.input(now, held);
        }
        Some((now, held))
    }

    /// Whether the CPU is halted. `IME` and the CPSR's I bit don't matter: a request
    /// wakes the CPU either way, and then the CPU decides whether to take it. See
    /// `design/halt.md`.
    pub fn halted(&self) -> bool {
        self.asleep_in(PowerDown::Halt)
    }

    /// Whether the CPU is stopped: the clock is off, and nothing runs until an enabled
    /// interrupt is requested, which only the host's input can do (`set_keys`).
    pub fn stopped(&self) -> bool {
        self.asleep_in(PowerDown::Stop)
    }

    /// Powered down to `state` by `HALTCNT`, and not woken yet: no enabled interrupt requested.
    fn asleep_in(&self, state: PowerDown) -> bool {
        self.state.system_control.power_down() == Some(state) && !self.state.interrupts.pending()
    }

    /// The CPU is about to run: a halt or stop it was woken from is over.
    pub fn end_halt(&mut self) {
        self.state.system_control.wake();
    }

    /// The CPU is halted: let time pass to the next event (then the loop runs it, as after any
    /// step). Scheduling jumps to the next predicted event; polling counts cycle by cycle until
    /// a device pushes one.
    pub fn idle(&mut self) {
        match self.state.timing {
            Timing::Scheduling => {
                let due = self.state.scheduler.next_due().expect("the PPU always has an event pending");
                let cycles = due.saturating_sub(self.state.scheduler.now);
                self.advance(u32::try_from(cycles).expect("events are less than 2^32 cycles apart"));
            }
            Timing::Polling => {
                while self.state.scheduler.next_due().is_none() {
                    self.advance(1);
                }
            }
        }
    }

    /// Advance time. When polling, one cycle at a time, with every producer polled each cycle.
    fn advance(&mut self, cycles: u32) {
        match self.state.timing {
            Timing::Scheduling => self.state.scheduler.tick(cycles),
            Timing::Polling => {
                for _ in 0..cycles {
                    self.state.scheduler.tick(1);
                    self.state.ppu.poll(&mut self.state.scheduler);
                    self.state.timers.poll(&mut self.state.scheduler);
                    self.state.apu.poll(&mut self.state.scheduler);
                }
            }
        }
    }

    /// Advance time by an access's cost and hand it back with the value.
    fn charge<T>(&mut self, value: T, cycles: u32) -> Timed<T> {
        self.advance(cycles);
        Timed {
            value,
            #[cfg(test)]
            cycles,
        }
    }
}

impl Bus for Hardware {
    fn read8(&mut self, addr: u32, access: Access) -> Timed<u8> {
        let access = self.cpu_access(access);
        self.read(addr, access)
    }
    fn read16(&mut self, addr: u32, access: Access) -> Timed<u16> {
        let access = self.cpu_access(access);
        self.read(addr, access)
    }
    fn read32(&mut self, addr: u32, access: Access) -> Timed<u32> {
        let access = self.cpu_access(access);
        self.read(addr, access)
    }
    fn write8(&mut self, addr: u32, data: u8, access: Access) -> Timed<()> {
        let access = self.cpu_access(access);
        self.write(addr, data, access)
    }
    fn write16(&mut self, addr: u32, data: u16, access: Access) -> Timed<()> {
        let access = self.cpu_access(access);
        self.write(addr, data, access)
    }
    fn write32(&mut self, addr: u32, data: u32, access: Access) -> Timed<()> {
        let access = self.cpu_access(access);
        self.write(addr, data, access)
    }
    fn internal_cycles(&mut self, cycles: u32) {
        self.advance(cycles);
    }
    fn fetch16(&mut self, addr: u32, access: Access) -> Timed<u16> {
        let access = self.cpu_access(access);
        self.read_as(addr, access, AccessKind::Fetch)
    }
    fn fetch32(&mut self, addr: u32, access: Access) -> Timed<u32> {
        let access = self.cpu_access(access);
        self.read_as(addr, access, AccessKind::Fetch)
    }
}

/// A DMA transfer's internal cycles, charged before its first unit.
/// GBATEK gives only the total `2N + 2(n-1)S + xI`
fn dma_startup_cycles(transfer: &Transfer) -> u32 {
    if in_gamepak(transfer.source) && in_gamepak(transfer.destination) { 4 } else { 2 }
}

/// Whether `addr` is in the cartridge's memory: ROM (any wait-state window) or SRAM.
fn in_gamepak(addr: u32) -> bool {
    match decode(addr) {
        Some(m) => matches!(m.target, Target::Rom { .. } | Target::Save),
        None => false, // unmapped
    }
}

/// Whether a write at `addr` lands in the DMA registers.
fn writes_dma_registers(addr: u32) -> bool {
    match decode(addr) {
        Some(m) if m.target == Target::Io => (DMA_FIRST..=DMA_LAST).contains(&m.offset(addr)),
        _ => false, // unmapped, or not IO
    }
}

/// Little-endian load of a `T` at `offset`.
fn load<T: Width>(memory: &[u8], offset: u32) -> T {
    let bytes = &memory[offset as usize..][..T::SIZE.bytes() as usize];
    T::from_u32(bytes.iter().rev().fold(0, |value, &b| value << 8 | b as u32))
}

/// Little-endian store of a `T` at `offset`.
fn store<T: Width>(memory: &mut [u8], offset: u32, data: T) {
    let bytes = &mut memory[offset as usize..][..T::SIZE.bytes() as usize];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = lane(data, i as u32);
    }
}

/// Store to palette RAM or VRAM, whose 16-bit bus can't write a single byte: a byte write
/// lands in both bytes of its halfword.
fn store_video<T: Width>(memory: &mut [u8], offset: u32, data: T) {
    match T::SIZE {
        Size::Byte => store(memory, align(offset, Size::Half), repeat_byte(data.to_u32() as u8) as u16),
        Size::Half | Size::Word => store(memory, offset, data),
    }
}

#[cfg(test)]
mod inspection_tests;
#[cfg(test)]
mod tests;
