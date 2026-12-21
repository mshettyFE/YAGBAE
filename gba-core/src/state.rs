//! Snapshots: plain values describing part of the machine at one moment, for debuggers.
//!
//! Owned copies, built on demand (`Gba::cpu_state()`), so they can be kept across steps and
//! compared. Read-only views, not save states: they show what's useful to look at, not
//! everything needed to restore. The small value types they're made of (`Mode`, `Psr`,
//! `Interrupt`, `Event`, ...) are the emulator's own, re-exported here, not copies of them.
//! See `design/debugging.md`.

use std::fmt;

// The emulator's own value types, shared rather than mirrored: small, stable, plain data.
pub use crate::bus::Size;
pub use crate::hardware::cartridge::BackupType;
pub use crate::hardware::cartridge::eeprom::AddressWidth;
pub use crate::hardware::cartridge::flash::FlashStep;
pub use crate::cpu::psr::{Flags, Psr};
pub use crate::cpu::registers::Mode;
pub use crate::hardware::interrupts::Interrupt;
pub use crate::hardware::keypad::{Button, Keys, KeysError};
pub use crate::hardware::ppu::{Layer, Layers};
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

/// One sound channel: its registers as read, whether it's playing, and the clock and counter the
/// engine keeps (`apu.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelState {
    /// `SOUNDxCNT_X` / `SOUND4CNT_H` as written: the frequency (bits 0-10) and the length-flag
    /// (bit 14). The trigger bit isn't stored.
    pub frequency: u16,
    /// `SOUNDxCNT_H` / `SOUNDxCNT_L` / `SOUND3CNT_H` / `SOUND4CNT_L` as a read returns it:
    /// duty, length data, envelope, or the wave's volume.
    pub settings: u16,
    /// The channel's status bit (`SOUNDCNT_X` bits 0-3): on and playing.
    pub playing: bool,
    /// The channel's current volume: the envelope's (0-15) for 1, 2 and 4; the wave's volume
    /// field (0-3) for 3.
    pub volume: u8,
    /// The sample clock's reload, in master cycles: how often the channel steps.
    pub reload: u32,
    /// The length counter's remaining count.
    pub length: u16,
}

/// One Direct Sound FIFO (`apu.rs`): the timer that clocks it, its volume, the byte it replays,
/// and how many bytes are queued.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FifoState {
    /// The timer that clocks it (`SOUNDCNT_H` bits 10/14): 0 or 1.
    pub timer: u8,
    /// 100% (`true`) or 50% (`false`) volume (`SOUNDCNT_H` bits 2/3).
    pub full_volume: bool,
    /// The byte being replayed (the last one popped); 0 before any.
    pub replay: u8,
    /// Bytes queued and not yet replayed.
    pub queued: usize,
}

/// The sound chip: the control registers, the master enable, the DAC's rate and bias as the host
/// sees them, and the four PSG channels and two Direct Sound FIFOs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ApuState {
    pub soundcnt_l: u16,
    pub soundcnt_h: u16,
    pub soundcnt_x: u16,
    pub soundbias: u16,
    /// The master enable (`SOUNDCNT_X` bit 7): while clear, the PSG registers are gated.
    pub enabled: bool,
    /// The DAC's sampling rate in Hz (`SOUNDBIAS`'s cycle).
    pub rate: u32,
    /// The DAC's bias (`SOUNDBIAS`'s bias), the level silence sits at.
    pub bias: u16,
    /// The DAC's depth in bits (`SOUNDBIAS`'s amplitude resolution): 9, 8, 7 or 6.
    pub bits: u8,
    /// Channels 1-4.
    pub channels: [ChannelState; 4],
    /// FIFOs A and B.
    pub fifos: [FifoState; 2],
}

// ---------------------------------------------------------------------------------------------
// Text
//
// Each snapshot prints as text, one field per line as `path: value` (`timers[0].reload: 0xFFFF`),
// so a debugger's `device` is just `to_string`, and a transcript can be grepped and diffed. The
// raw register forms (hex) sit next to the decoded fields, for reading either way.

/// `path: 0x<word>`.
fn word(path: &str, value: u32) -> String {
    format!("{path}: {value:#010x}")
}

/// `path: 0x<halfword>`.
fn half(path: &str, value: u16) -> String {
    format!("{path}: {value:#06x}")
}

/// `path: <value>`, decimal, or a flag as `true` / `false`.
fn number(path: &str, value: impl fmt::Display) -> String {
    format!("{path}: {value}")
}

/// Everything RSP's ARM register layout leaves out: the banked registers, every mode's `spsr`,
/// and the pipeline.
impl fmt::Display for CpuState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut lines = Vec::new();
        for (mode, registers) in [("user", &self.banks.user), ("fiq", &self.banks.fiq)] {
            const NAMES: [&str; 7] = ["r8", "r9", "r10", "r11", "r12", "sp", "lr"];
            for (name, &value) in NAMES.iter().zip(registers) {
                lines.push(word(&format!("banks.{mode}.{name}"), value));
            }
        }
        for (mode, registers) in [
            ("irq", self.banks.irq),
            ("supervisor", self.banks.supervisor),
            ("abort", self.banks.abort),
            ("undefined", self.banks.undefined),
        ] {
            lines.push(word(&format!("banks.{mode}.sp"), registers[0]));
            lines.push(word(&format!("banks.{mode}.lr"), registers[1]));
        }
        for (mode, spsr) in [
            ("fiq", self.spsrs.fiq),
            ("irq", self.spsrs.irq),
            ("supervisor", self.spsrs.supervisor),
            ("abort", self.spsrs.abort),
            ("undefined", self.spsrs.undefined),
        ] {
            lines.push(word(&format!("spsrs.{mode}"), spsr));
        }
        lines.push(word("pipeline.next", self.pipeline.next_instruction));
        lines.push(word("pipeline.opcode0", self.pipeline.opcodes[0]));
        lines.push(word("pipeline.opcode1", self.pipeline.opcodes[1]));
        f.write_str(&lines.join("\n"))
    }
}

impl fmt::Display for PpuState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let lines = [
            number("line", self.line),
            number("frames", self.frames),
            number("hblank", self.hblank),
            number("vblank", self.vblank),
            half("dispstat", self.dispstat),
            number("vblank_irq", self.vblank_irq),
            number("hblank_irq", self.hblank_irq),
            number("vcount_irq", self.vcount_irq),
            number("match_line", self.match_line),
            number("line_matches", self.line_matches),
        ];
        f.write_str(&lines.join("\n"))
    }
}

impl fmt::Display for InterruptState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let pending = if self.pending.is_empty() {
            "-".to_string()
        } else {
            self.pending.iter().map(|source| format!("{source:?}")).collect::<Vec<_>>().join("+")
        };
        let lines = [
            half("ie", self.enable),
            half("if", self.requested),
            number("ime", self.master_enable),
            format!("pending: {pending}"),
        ];
        f.write_str(&lines.join("\n"))
    }
}

/// One timer's fields, unprefixed: the caller adds the index (`timers[0].reload: 0xFFFF`).
impl fmt::Display for TimerState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let lines = [
            half("counter", self.counter),
            half("reload", self.reload),
            half("control", self.control),
            number("running", self.running),
            number("count_up", self.count_up),
            number("cycles_per_count", self.cycles_per_count),
            number("irq", self.irq),
        ];
        f.write_str(&lines.join("\n"))
    }
}

impl fmt::Display for DmaState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut lines = Vec::new();
        for (at, channel) in self.channels.iter().enumerate() {
            let path = |field: &str| format!("dma[{at}].{field}");
            lines.push(word(&path("source"), channel.source));
            lines.push(word(&path("destination"), channel.destination));
            lines.push(half(&path("count"), channel.count));
            lines.push(half(&path("control"), channel.control));
            lines.push(word(&path("internal.source"), channel.internal.source));
            lines.push(word(&path("internal.destination"), channel.internal.destination));
            lines.push(number(&path("internal.count"), channel.internal.count));
            lines.push(number(&path("active"), channel.active));
            lines.push(number(&path("enabled"), channel.enabled));
            lines.push(number(&path("start_timing"), format!("{:?}", channel.start_timing)));
            lines.push(number(&path("unit"), format!("{:?}", channel.unit)));
            lines.push(number(&path("repeat"), channel.repeat));
            lines.push(number(&path("irq"), channel.irq));
            lines.push(number(&path("sequential"), channel.sequential));
            lines.push(number(&path("starting"), channel.starting));
        }
        f.write_str(&lines.join("\n"))
    }
}

impl fmt::Display for KeypadState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let lines = [
            number("held", self.held),
            half("keyinput", self.keyinput),
            half("control", self.control),
            number("watched", self.watched),
            number("irq", self.irq),
            number("all_watched", self.all_watched),
            number("condition", self.condition),
        ];
        f.write_str(&lines.join("\n"))
    }
}

impl fmt::Display for SchedulerState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut lines = vec![number("now", self.now), number("pending", self.pending.len())];
        for (at, &(time, event)) in self.pending.iter().enumerate() {
            lines.push(format!("pending[{at}]: {time} {event:?}"));
        }
        f.write_str(&lines.join("\n"))
    }
}

impl fmt::Display for WaitState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut lines = vec![half("waitcnt", self.waitcnt)];
        for (at, rom) in self.rom.iter().enumerate() {
            lines.push(number(&format!("rom[{at}].non_sequential"), rom.non_sequential));
            lines.push(number(&format!("rom[{at}].sequential"), rom.sequential));
        }
        lines.push(number("save", self.save));
        lines.push(number("prefetch", self.prefetch));
        f.write_str(&lines.join("\n"))
    }
}

impl fmt::Display for BackupState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let size = self.size.map_or_else(|| "-".to_string(), |size| size.to_string());
        let lines = [
            format!("kind: {:?}", self.kind),
            format!("size: {size}"),
            number("save_changed", self.save_changed),
            format!("chip: {}", chip(&self.chip)),
        ];
        f.write_str(&lines.join("\n"))
    }
}

impl fmt::Display for ApuState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut lines = vec![
            half("soundcnt_l", self.soundcnt_l),
            half("soundcnt_h", self.soundcnt_h),
            half("soundcnt_x", self.soundcnt_x),
            half("soundbias", self.soundbias),
            number("enabled", self.enabled),
            number("rate", self.rate),
            half("bias", self.bias),
            number("bits", self.bits),
        ];
        for (at, channel) in self.channels.iter().enumerate() {
            let path = |field: &str| format!("channels[{at}].{field}");
            lines.push(half(&path("frequency"), channel.frequency));
            lines.push(half(&path("settings"), channel.settings));
            lines.push(number(&path("playing"), channel.playing));
            lines.push(number(&path("volume"), channel.volume));
            lines.push(number(&path("reload"), channel.reload));
            lines.push(number(&path("length"), channel.length));
        }
        for (at, fifo) in self.fifos.iter().enumerate() {
            let path = |field: &str| format!("fifo[{at}].{field}");
            lines.push(number(&path("timer"), fifo.timer));
            lines.push(number(&path("full_volume"), fifo.full_volume));
            lines.push(half(&path("replay"), fifo.replay as u16));
            lines.push(number(&path("queued"), fifo.queued));
        }
        f.write_str(&lines.join("\n"))
    }
}

/// The chip's hold on the save, compressed onto one line: the fields a command cares about.
fn chip(state: &ChipState) -> String {
    match state {
        ChipState::None => "none".to_string(),
        ChipState::Sram => "sram".to_string(),
        ChipState::Flash(flash) => format!(
            "flash step={:?} id={:#06x} bank={} id_mode={}",
            flash.step, flash.id, flash.bank, flash.id_mode
        ),
        ChipState::Eeprom(eeprom) => {
            let width = eeprom.width.map_or_else(|| "-".to_string(), |width| format!("{width:?}"));
            format!(
                "eeprom width={width} input={} output={} ready_at={} busy={}",
                eeprom.input.len(),
                eeprom.output.len(),
                eeprom.ready_at,
                eeprom.busy
            )
        }
    }
}
