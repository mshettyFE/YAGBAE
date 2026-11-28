//! Hardware is flat data of all the non-CPU components of the core, so that they can talk to each
//! properly

mod clocked;
pub(crate) mod interrupts;
mod io;
mod memory_map;
pub(crate) mod ppu;
pub(crate) mod scheduler;
mod waitstates;

use crate::bus::{Access, Bus, Size, Timed, Width};
use crate::state::{InterruptState, PpuState, SchedulerState, WaitState};
use crate::profile::{AccessKey, AccessKind, Profile, ProfileCounts};
use crate::watch::{Watches, Watchpoint};
use crate::trace::{CpuStep, IoAccess, IoDirection, Timeline, TimelineCapacity, TimelineEntry};
use clocked::{Clocked, Signals, Timing, dispatch};
use interrupts::Interrupts;
use memory_map::{Mapping, Target, decode};
use ppu::Ppu;
use scheduler::{Event, Scheduler};
use waitstates::WaitStates;

const KB: u32 = 1024;
const MB: u32 = 1024 * KB;

const BIOS_SIZE: u32 = 16 * KB;
const EWRAM_SIZE: u32 = 256 * KB;
const IWRAM_SIZE: u32 = 32 * KB;
const IO_SIZE: u32 = KB;
const PALETTE_SIZE: u32 = KB;
const VRAM_SIZE: u32 = 96 * KB;
const OAM_SIZE: u32 = KB;
const MAX_ROM_SIZE: u32 = 32 * MB;
const SAVE_SIZE: u32 = 64 * KB;

/// VRAM offsets at or past this are object (sprite) tiles, where byte writes are ignored.
/// TODO: in bitmap modes (DISPCNT mode 3-5) the background area extends to 0x14000.
const VRAM_OBJ_START: u32 = 0x1_0000;

#[derive(Clone)]
pub(crate) struct Hardware {
    bios: Box<[u8]>,
    ewram: Box<[u8]>,
    iwram: Box<[u8]>,
    /// IO registers no device owns yet (see `io.rs`). Shrinks as devices are added.
    io_fallback: Box<[u8]>,
    palette: Box<[u8]>,
    vram: Box<[u8]>,
    oam: Box<[u8]>,
    rom: Box<[u8]>,
    /// SRAM. TODO: Flash and EEPROM saves, which are command-driven rather than memory.
    save: Box<[u8]>,
    /// Consumer: `IE`, `IF`, `IME`.
    interrupts: Interrupts,
    /// Consumer: `WAITCNT`, and what accesses cost.
    wait_states: WaitStates,
    /// Producer: scanline timing.
    ppu: Ppu,
    scheduler: Scheduler,
    /// How producers fill the scheduler
    timing: Timing,
    /// The hardware timeline, when tracing is on (see `trace`).
    timeline: Option<Timeline>,
    /// Access counts per address, when profiling is on (see `profile`).
    profile: Option<ProfileCounts>,
    /// The watchpoints, and the first access that hit one (see `watch`).
    watches: Watches,
    /// Open bus: what a read of unmapped memory returns, the last opcode the CPU fetched, as
    /// the bus latched it (see `latch_fetch`). Zero at power-on.
    open_bus: u32,
    /// BIOS read protection: whether the CPU latest fetch is from the BIOS,
    /// and the last word it fetched there, which data reads of the BIOS return otherwise.
    in_bios: bool,
    bios_latch: u32,
}

/// The BIOS latch as the real BIOS leaves it when it jumps to the cartridge.
/// If skipping bios, this is the value on boot.
const BIOS_LATCH_AFTER_BOOT: u32 = 0xE129_F000;

/// Scheduling mode.
impl Default for Hardware {
    fn default() -> Hardware {
        Hardware::new(Timing::Scheduling)
    }
}

impl Hardware {
    pub fn new(timing: Timing) -> Hardware {
        let zeroed = |size: u32| vec![0; size as usize].into_boxed_slice();
        let mut hardware = Hardware {
            bios: zeroed(BIOS_SIZE),
            ewram: zeroed(EWRAM_SIZE),
            iwram: zeroed(IWRAM_SIZE),
            io_fallback: zeroed(IO_SIZE),
            palette: zeroed(PALETTE_SIZE),
            vram: zeroed(VRAM_SIZE),
            oam: zeroed(OAM_SIZE),
            rom: Box::new([]),
            save: zeroed(SAVE_SIZE),
            interrupts: Interrupts::default(),
            wait_states: WaitStates::default(),
            ppu: Ppu::default(),
            scheduler: Scheduler::default(),
            timing,
            timeline: None,
            profile: None,
            watches: Watches::default(),
            open_bus: 0,
            in_bios: false,
            bios_latch: 0,
        };
        // Power-on: when scheduling, producers seed their first events. When polling, their
        // counters start at zero and `poll` finds the events.
        if timing == Timing::Scheduling {
            hardware.ppu.start(&mut hardware.scheduler);
        }
        hardware
    }

    /// Copy a BIOS image in. Panics if it's larger than 16 KB.
    pub fn load_bios(&mut self, image: &[u8]) {
        assert!(image.len() <= BIOS_SIZE as usize, "BIOS is {} bytes; at most {BIOS_SIZE}", image.len());
        self.bios[..image.len()].copy_from_slice(image);
    }

    /// Insert a cartridge ROM. Panics if it's larger than 32 MB.
    pub fn load_rom(&mut self, image: Vec<u8>) {
        assert!(image.len() <= MAX_ROM_SIZE as usize, "ROM is {} bytes; at most {MAX_ROM_SIZE}", image.len());
        self.rom = image.into_boxed_slice();
    }

    /// The access path for every read: the value (`load`), plus the side effects of a real
    /// access. Before an IO access, due events run (a sync point), so the registers are up to
    /// date; then the access's cost is charged.
    fn read<T: Width>(&mut self, addr: u32, access: Access) -> Timed<T> {
        self.read_as(addr, access, AccessKind::Read)
    }

    /// `read`, for a data read or an instruction fetch (`kind`). They differ in what the
    /// profile records, and in the latches: a fetch updates them (open bus, BIOS), a data read
    /// of the BIOS from outside it gets the BIOS latch. Later the prefetch buffer will care too.
    fn read_as<T: Width>(&mut self, addr: u32, access: Access, kind: AccessKind) -> Timed<T> {
        self.profile_access::<T>(addr, kind);
        let read: Timed<T> = match decode(addr) {
            Some(m) => {
                let mut read = self.read_mapped(m, addr, access);
                match kind {
                    AccessKind::Fetch => self.latch_fetch(m, addr, read.value),
                    // Same cost as a real read; only the value is withheld.
                    _ if m.target == Target::Bios && !self.in_bios => read.value = lanes(self.bios_latch, addr),
                    _ => {}
                }
                read
            }
            None => self.charge(lanes(self.open_bus, addr), 1),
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
        if m.target == Target::Io {
            self.trace_io(IoDirection::Read, m, addr, T::SIZE, value.to_u32());
        }
        let cycles = self.wait_states.cost(m, align::<T>(addr), T::SIZE, access);
        self.charge(value, cycles)
    }

    /// What's at `addr`, read without side effects: no cycles charged, no events run, no
    /// register reacts. For debuggers. Unmapped addresses read as open bus. The BIOS reads as
    /// itself, wherever the CPU is: protection is against programs, not debuggers.
    pub fn peek<T: Width>(&self, addr: u32) -> T {
        match decode(addr) {
            Some(m) => self.load(m, addr),
            None => lanes(self.open_bus, addr),
        }
    }

    /// Start as the BIOS leaves things when it jumps to the cartridge (with `CPU::skip_bios`).
    pub fn skip_bios(&mut self) {
        self.bios_latch = BIOS_LATCH_AFTER_BOOT;
    }

    /// Update the open-bus latch after fetching `opcode` at `addr`, as the bus carries it
    /// (GBATEK "Unpredictable Things", reading unused memory). An ARM fetch latches the word.
    /// A THUMB fetch latches a halfword, and the latch's other half depends on the bus:
    ///
    /// - 16-bit buses (EWRAM, palette, VRAM, cartridge) carry the halfword on both halves.
    /// - 32-bit BIOS and OAM carry the whole aligned word the halfword is in.
    /// - IWRAM, also 32-bit, drives only the addressed half; the other keeps its old value.
    ///
    /// The CPU fetches at the start of each instruction, before its data accesses, so a data
    /// read of open bus sees `[$+8]` (ARM) or `[$+4]` (THUMB) as GBATEK says.
    ///
    /// Also BIOS read protection's state (GBATEK "BIOS Memory"): the CPU is in the BIOS when its
    /// last fetch was, and a BIOS fetch latches the aligned word it's in (the BIOS bus is 32
    /// bits, so a THUMB fetch carries both halves too).
    fn latch_fetch<T: Width>(&mut self, m: &Mapping, addr: u32, opcode: T) {
        self.in_bios = m.target == Target::Bios;
        if self.in_bios {
            self.bios_latch = self.load::<u32>(m, addr);
        }
        let opcode = opcode.to_u32();
        self.open_bus = match T::SIZE {
            Size::Word => opcode,
            Size::Half | Size::Byte => match m.target {
                Target::Iwram if addr & 2 == 0 => (self.open_bus & 0xFFFF_0000) | opcode,
                Target::Iwram => (self.open_bus & 0x0000_FFFF) | opcode << 16,
                _ if m.bus_width == Size::Word => self.load::<u32>(m, addr),
                _ => opcode * 0x0001_0001,
            },
        };
    }

    /// Write `data` at `addr` without the side effects of a bus access: no cycles charged, no
    /// events run. Unlike the bus, BIOS and ROM can be written (patched). IO registers still
    /// react as to any write (e.g. `IF` acknowledges): poking a register means writing it.
    pub fn poke<T: Width>(&mut self, addr: u32, data: T) {
        let Some(m) = decode(addr) else { return };
        let offset = m.offset(align::<T>(addr));
        match m.target {
            Target::Bios => store(&mut self.bios, offset, data),
            Target::Rom { .. } if ((offset + T::SIZE.bytes()) as usize) <= self.rom.len() => store(&mut self.rom, offset, data),
            _ => self.store_at(m, addr, data),
        }
    }

    /// The value at `addr` in `m`: halfword and word accesses are forced down to alignment
    /// (rotating misaligned loads is the CPU's job). No side effects.
    fn load<T: Width>(&self, m: &Mapping, addr: u32) -> T {
        let offset = m.offset(align::<T>(addr));
        match m.target {
            Target::Bios => load(&self.bios, offset),
            Target::Ewram => load(&self.ewram, offset),
            Target::Iwram => load(&self.iwram, offset),
            Target::Io => self.io_read(offset),
            Target::Palette => load(&self.palette, offset),
            Target::Vram => load(&self.vram, vram_offset(offset)),
            Target::Oam => load(&self.oam, offset),
            Target::Rom { .. } => self.load_rom_value(offset),
            // 8-bit bus: wider reads see the addressed byte repeated across the value.
            Target::Save => T::from_u32(self.save[m.offset(addr) as usize] as u32 * 0x0101_0101),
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
        if m.target == Target::Io {
            self.run_due_events();
            self.trace_io(IoDirection::Write, m, addr, T::SIZE, data.to_u32());
        }
        self.store_at(m, addr, data);
        let cycles = self.wait_states.cost(m, align::<T>(addr), T::SIZE, access);
        self.charge((), cycles)
    }

    /// Store `data` at `addr` in `m` as the bus would (read-only regions ignore it, byte-write
    /// quirks apply). Forced down to alignment like reads.
    fn store_at<T: Width>(&mut self, m: &Mapping, addr: u32, data: T) {
        let offset = m.offset(align::<T>(addr));
        match m.target {
            Target::Bios | Target::Rom { .. } => {} // read-only
            Target::Ewram => store(&mut self.ewram, offset, data),
            Target::Iwram => store(&mut self.iwram, offset, data),
            Target::Io => self.io_write(offset, data),
            Target::Palette => store_video(&mut self.palette, offset, data),
            Target::Vram => {
                let offset = vram_offset(offset);
                if T::SIZE != Size::Byte || offset < VRAM_OBJ_START {
                    store_video(&mut self.vram, offset, data);
                }
            }
            // Byte writes to OAM are ignored.
            Target::Oam if T::SIZE == Size::Byte => {}
            Target::Oam => store(&mut self.oam, offset, data),
            // 8-bit bus: wider writes store the byte lane the address selects. Unverified.
            Target::Save => {
                let lane = addr & (T::SIZE.bytes() - 1);
                self.save[m.offset(addr) as usize] = (data.to_u32() >> (8 * lane)) as u8;
            }
        }
    }

    /// ROM, or past the end of a smaller ROM, the value the cartridge bus floats to: each
    /// halfword reads as its own offset / 2.
    fn load_rom_value<T: Width>(&self, offset: u32) -> T {
        if (offset + T::SIZE.bytes()) as usize <= self.rom.len() {
            return load(&self.rom, offset);
        }
        let half = |offset: u32| (offset >> 1) & 0xFFFF;
        T::from_u32(match T::SIZE {
            Size::Word => half(offset) | half(offset + 2) << 16,
            Size::Half | Size::Byte => half(offset) >> (8 * (offset & 1)),
        })
    }

    /// Device snapshots (see `state`).
    pub fn ppu_state(&self) -> PpuState {
        self.ppu.state()
    }

    pub fn interrupt_state(&self) -> InterruptState {
        self.interrupts.state()
    }

    pub fn wait_state(&self) -> WaitState {
        self.wait_states.state()
    }

    pub fn scheduler_state(&self) -> SchedulerState {
        self.scheduler.state()
    }

    /// Cycles since power-on.
    pub fn now(&self) -> u64 {
        self.scheduler.now
    }

    /// Whether a frame has finished (the PPU entered VBlank) since the last call. Frame
    /// boundaries come from the PPU alone.
    pub fn take_frame_done(&mut self) -> bool {
        self.ppu.take_frame_done()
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
            timeline.step(self.scheduler.now, step);
        }
    }

    /// The recorded timeline, merged, oldest first; empty when tracing is off.
    pub fn timeline(&self) -> Vec<TimelineEntry> {
        self.timeline.as_ref().map_or_else(Vec::new, Timeline::merged)
    }

    /// Record a bus access to the IO block in the timeline, if it's on. After due events have
    /// run, so the merged order shows them first.
    fn trace_io(&mut self, direction: IoDirection, m: &Mapping, addr: u32, size: Size, value: u32) {
        if let Some(timeline) = &mut self.timeline {
            let offset = m.offset(addr & !(size.bytes() - 1));
            timeline.io(self.scheduler.now, IoAccess { direction, offset, size, value });
        }
    }

    /// Count a bus access in the profile, if it's on: under its aligned address, size and kind,
    /// whatever the address is.
    fn profile_access<T: Width>(&mut self, addr: u32, kind: AccessKind) {
        if let Some(profile) = &mut self.profile {
            profile.record(AccessKey { address: align::<T>(addr), size: T::SIZE, kind });
        }
    }

    /// Check a bus access against the watchpoints, if there are any.
    fn watch_access<T: Width>(&mut self, addr: u32, kind: AccessKind, value: u32) {
        if !self.watches.is_empty() {
            self.watches.check(AccessKey { address: align::<T>(addr), size: T::SIZE, kind }, value);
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
                let first = m.offset(key.address) & !1;
                (first..first + key.size.bytes().max(2)).step_by(2).any(|offset| !io::implemented(offset))
            }
            Some(_) => false,
        })
    }

    /// The CPU's IRQ input. Not inlined to keep Hardware interface intact
    pub fn irq_line(&self) -> bool {
        self.interrupts.irq_line()
    }

    /// Hand every due event to the device that owns it, one at a time (a handler can schedule
    /// an event that's already due). Runs at the sync points: after each CPU instruction or DMA
    /// unit, and before any IO access. See `design/scheduler.md`.
    pub fn run_due_events(&mut self) {
        while let Some((at, event)) = self.scheduler.pop_due() {
            if let Some(timeline) = &mut self.timeline {
                timeline.event(at, event);
            }
            // Split the borrows: the producer, the consumers it may signal, and the queue.
            let Hardware { ppu, interrupts, scheduler, timing, .. } = self;
            let mut signals = Signals { interrupts };
            match event {
                Event::Ppu(event) => dispatch(ppu, event, at, &mut signals, scheduler, *timing),
            }
        }
    }

    /// Advance time. When polling, one cycle at a time, with every producer polled each cycle.
    fn advance(&mut self, cycles: u32) {
        match self.timing {
            Timing::Scheduling => self.scheduler.tick(cycles),
            Timing::Polling => {
                for _ in 0..cycles {
                    self.scheduler.tick(1);
                    self.ppu.poll(&mut self.scheduler);
                }
            }
        }
    }

    /// Advance time by an access's cost and hand it back with the value.
    fn charge<T>(&mut self, value: T, cycles: u32) -> Timed<T> {
        self.advance(cycles);
        Timed { value, cycles }
    }
}

impl Bus for Hardware {
    fn read8(&mut self, addr: u32, access: Access) -> Timed<u8> {
        self.read(addr, access)
    }
    fn read16(&mut self, addr: u32, access: Access) -> Timed<u16> {
        self.read(addr, access)
    }
    fn read32(&mut self, addr: u32, access: Access) -> Timed<u32> {
        self.read(addr, access)
    }
    fn write8(&mut self, addr: u32, data: u8, access: Access) -> Timed<()> {
        self.write(addr, data, access)
    }
    fn write16(&mut self, addr: u32, data: u16, access: Access) -> Timed<()> {
        self.write(addr, data, access)
    }
    fn write32(&mut self, addr: u32, data: u32, access: Access) -> Timed<()> {
        self.write(addr, data, access)
    }
    fn internal_cycles(&mut self, cycles: u32) {
        self.advance(cycles);
    }
    fn fetch16(&mut self, addr: u32, access: Access) -> Timed<u16> {
        self.read_as(addr, access, AccessKind::Fetch)
    }
    fn fetch32(&mut self, addr: u32, access: Access) -> Timed<u32> {
        self.read_as(addr, access, AccessKind::Fetch)
    }
}

/// The byte lanes of a 32-bit `latch` that a read of `T` at `addr` selects: a byte at
/// `addr & 3`, a halfword at `addr & 2`, the word.
fn lanes<T: Width>(latch: u32, addr: u32) -> T {
    let lane = addr & 3 & !(T::SIZE.bytes() - 1);
    T::from_u32(latch >> (8 * lane))
}

fn align<T: Width>(addr: u32) -> u32 {
    addr & !(T::SIZE.bytes() - 1)
}

/// VRAM's 128 KB period holds 96 KB: the last 32 KB mirrors the 32 KB before it.
fn vram_offset(offset: u32) -> u32 {
    if offset >= VRAM_SIZE { offset - 32 * KB } else { offset }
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
        *b = (data.to_u32() >> (8 * i)) as u8;
    }
}

/// Store to palette RAM or VRAM, whose 16-bit bus can't write a single byte: a byte write
/// lands in both bytes of its halfword.
fn store_video<T: Width>(memory: &mut [u8], offset: u32, data: T) {
    match T::SIZE {
        Size::Byte => store(memory, offset & !1, data.to_u32() as u16 * 0x0101),
        Size::Half | Size::Word => store(memory, offset, data),
    }
}

#[cfg(test)]
mod inspection_tests;
#[cfg(test)]
mod tests;
