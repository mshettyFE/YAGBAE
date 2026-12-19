//! Snapshots: plain values describing part of the machine at one moment, for debuggers.
//!
//! Owned copies, built on demand (`Gba::cpu_state()`), so they can be kept across steps and
//! compared. Read-only views, not save states: they show what's useful to look at, not
//! everything needed to restore. The small value types they're made of (`Mode`, `Psr`,
//! `Interrupt`, `Event`, ...) are the emulator's own, re-exported here, not copies of them.
//! See `design/debugging.md`.

// The emulator's own value types, shared rather than mirrored: small, stable, plain data.
pub use crate::bus::Size;
pub use crate::hardware::cartridge::BackupType;
pub use crate::hardware::cartridge::eeprom::AddressWidth;
pub use crate::hardware::cartridge::flash::FlashStep;
pub use crate::cpu::psr::{Flags, Psr};
pub use crate::cpu::registers::Mode;
pub use crate::hardware::interrupts::Interrupt;
pub use crate::hardware::keypad::{Button, Keys, KeysError};
pub use crate::hardware::ppu::PpuEvent;
pub use crate::hardware::scheduler::Event;
pub use crate::hardware::timers::{TimerEvent, TIMERS};
pub use crate::hardware::dma::StartTiming;
use crate::hardware::dma::CHANNELS;

/// Every mode's own copy of the banked registers. User and System mode share theirs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Banks {
    /// User / System R8–R14 (R8–R12 are also every mode's but FIQ's).
    pub user: [u32; 7],
    /// FIQ R8–R14.
    pub fiq: [u32; 7],
    /// R13 (SP) and R14 (LR) of each other mode.
    pub irq: [u32; 2],
    pub supervisor: [u32; 2],
    pub abort: [u32; 2],
    pub undefined: [u32; 2],
}

/// The SPSR of each mode that has one (User and System don't), raw: software can put anything
/// in an SPSR, including invalid mode bits. Decode with `Psr::try_from_bits`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spsrs {
    pub fiq: u32,
    pub irq: u32,
    pub supervisor: u32,
    pub abort: u32,
    pub undefined: u32,
}

/// The two fetched-but-not-executed instructions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pipeline {
    /// Where the next instruction to execute is (R15 runs two instructions ahead of it).
    pub next_instruction: u32,
    /// The next opcode to execute, then the one after it (THUMB opcodes in the low halfword).
    pub opcodes: [u32; 2],
}

/// The CPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CpuState {
    /// R0–R15 as the current mode sees them. R15 is the next fetch address.
    pub registers: [u32; 16],
    pub cpsr: Psr,
    pub spsrs: Spsrs,
    pub banks: Banks,
    pub pipeline: Pipeline,
}

/// The interrupt controller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InterruptState {
    /// `IE`.
    pub enable: u16,
    /// `IF`: the requests waiting to be acknowledged.
    pub requested: u16,
    /// `IME`.
    pub master_enable: bool,
    /// Sources both requested and enabled, in bit order. The CPU's IRQ line is high when this
    /// is non-empty and `master_enable` is set (and then the CPU's own I bit decides).
    pub pending: Vec<Interrupt>,
}

/// The PPU's timing and `DISPSTAT`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PpuState {
    /// The current line, 0–227 (`VCOUNT`).
    pub line: u16,
    /// Frames completed since power-on: how many times VBlank has started.
    pub frames: u64,
    pub hblank: bool,
    pub vblank: bool,
    /// `DISPSTAT` as a read returns it.
    pub dispstat: u16,
    /// `DISPSTAT`'s interrupt enables.
    pub vblank_irq: bool,
    pub hblank_irq: bool,
    pub vcount_irq: bool,
    /// The line the VCount match compares against (`DISPSTAT` bits 8–15).
    pub match_line: u16,
    pub line_matches: bool,
}

/// One timer: its counter and how it's set up (`TMxCNT_L` / `TMxCNT_H`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimerState {
    /// The counter now, as `CNT_L` reads.
    pub counter: u16,
    /// What the counter loads on start and on overflow.
    pub reload: u16,
    /// `CNT_H` as a read returns it.
    pub control: u16,
    /// Started (`CNT_H` bit 7).
    pub running: bool,
    /// Counting the overflows of the timer below instead of cycles. Never for timer 0, whose
    /// bit means nothing (it shows in `control`).
    pub count_up: bool,
    /// Cycles per count: 1, 64, 256 or 1024. Ignored while counting up.
    pub cycles_per_count: u32,
    /// An IRQ on overflow (`CNT_H` bit 6).
    pub irq: bool,
}

/// The keypad: what's held, and how its interrupt is set up (`KEYCNT`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeypadState {
    /// The keys held down, as the host last set them (`Gba::set_keys`).
    pub held: Keys,
    /// `KEYINPUT` as a read returns it: a held key reads 0.
    pub keyinput: u16,
    /// `KEYCNT` as a read returns it.
    pub control: u16,
    /// The keys the interrupt watches (`KEYCNT` bits 0–9).
    pub watched: Keys,
    /// The interrupt is enabled (`KEYCNT` bit 14).
    pub irq: bool,
    /// The condition (`KEYCNT` bit 15): all the watched keys held (AND), rather than any (OR).
    pub all_watched: bool,
    /// The condition holds now: enabled, and the watched keys held as `all_watched` says. The
    /// interrupt was requested when this last became true.
    pub condition: bool,
}

/// Wait states for one GamePak ROM window, as `WAITCNT` sets them (each access costs 1 cycle
/// plus these).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RomWaits {
    pub non_sequential: u32,
    pub sequential: u32,
}

/// `WAITCNT` and the wait states it configures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaitState {
    pub waitcnt: u16,
    /// ROM windows 0, 1 and 2 (`0x08`, `0x0A`, `0x0C`).
    pub rom: [RomWaits; 3],
    pub save: u32,
    /// `WAITCNT` bit 14. Stored and reported; the prefetch buffer isn't modelled yet.
    pub prefetch: bool,
}

/// One DMA channel: its visible registers as last written, the copies a running transfer works
/// on, and how `CNT_H` sets it up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DmaChannelState {
    /// `SAD`, as last written (masked to the channel's width).
    pub source: u32,
    /// `DAD`.
    pub destination: u32,
    /// `CNT_L`, as last written.
    pub count: u16,
    /// `CNT_H`.
    pub control: u16,
    /// The internal copies: latched from the visible registers when the channel was enabled,
    /// stepped as units finish. What a running transfer actually uses.
    pub internal: DmaInternalState,
    /// Started and not yet finished: the channel wants the bus.
    pub active: bool,
    /// Enabled (`CNT_H` bit 15).
    pub enabled: bool,
    /// When the channel starts (`CNT_H` bits 12–13).
    pub start_timing: StartTiming,
    /// The unit size: halfword or word (`CNT_H` bit 10).
    pub unit: Size,
    /// Repeat (`CNT_H` bit 9).
    pub repeat: bool,
    /// Interrupt at the end (`CNT_H` bit 14).
    pub irq: bool,
    /// This channel's last unit used the bus, so its next one is sequential.
    pub sequential: bool,
    /// The next unit is a transfer's first: it pays the startup cost.
    pub starting: bool,
}

/// A DMA channel's internal registers (GBATEK's "latched copies").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DmaInternalState {
    pub source: u32,
    pub destination: u32,
    /// Units left.
    pub count: u32,
}

/// The four DMA channels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DmaState {
    pub channels: [DmaChannelState; CHANNELS],
}

/// Time, and the work scheduled for later.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchedulerState {
    /// Cycles since power-on.
    pub now: u64,
    /// Pending `(time, event)`, earliest first.
    pub pending: Vec<(u64, Event)>,
}

/// The cartridge's backup chip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupState {
    /// As detected, or as the host said (`Cartridge::with_backup_type`).
    pub kind: BackupType,
    /// The save file's size: `None` without a backup, or for EEPROM before its size is known.
    pub size: Option<usize>,
    /// Written since the host last asked: what `Gba::save_changed` would say, without clearing it.
    pub save_changed: bool,
    pub chip: ChipState,
}

/// What the chip is in the middle of. SRAM is plain memory: nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChipState {
    None,
    Sram,
    Flash(FlashState),
    Eeprom(EepromState),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlashState {
    /// Where it is in a command: waiting for an unlock, the command byte, the data...
    pub step: FlashStep,
    /// Reads at 0 and 1 show `id` (manufacturer, then device).
    pub id_mode: bool,
    /// The 64 KB bank the area shows (only 0 on a 64 KB chip).
    pub bank: usize,
    /// The chip's ID: device code high, manufacturer low.
    pub id: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EepromState {
    /// `None` until the first command fixes it, unless the host said.
    pub width: Option<AddressWidth>,
    /// The bits written since the last read, first first: a command being sent. It runs at
    /// the next read.
    pub input: Vec<bool>,
    /// A read command's bits still to be read out, next first.
    pub output: Vec<bool>,
    /// When the last write's busy period ends.
    pub ready_at: u64,
    /// Before `ready_at`: with nothing to read out, reads show 0.
    pub busy: bool,
}
