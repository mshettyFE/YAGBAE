//! The monitor commands as data: what a parsed command line turns into (`Monitor`), and what
//! running one produces (`Output`, or a `Refusal`). Nothing here parses or runs.
#![allow(dead_code)]

use gba_core::state::{Button, Size};
use gba_core::trace::{TimelineCapacity, TimelineRing};
use gba_core::watch::WatchHit;

/// One parsed monitor command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Monitor {
    Help {
        /// The command to describe; none lists every command.
        command: Option<String>,
    },
    Frame {
        n: u32,
    },
    Until {
        condition: Condition,
        max: u32,
    },
    Keys {
        buttons: Vec<Button>,
    },
    Press {
        buttons: Vec<Button>,
        frames: u32,
    },
    Cpu,
    Disasm {
        addr: u32,
        count: u32,
        /// The state to disassemble in; none uses the CPU's current state.
        state: Option<InstructionSet>,
    },
    Device {
        device: Device,
    },
    Text {
        bg: u8,
        offset: u8,
    },
    Shot {
        name: String,
    },
    /// `timeline on`: the ring sizes, seeded from `TimelineCapacity::default()` and overridden.
    TimelineOn {
        capacity: TimelineCapacity,
    },
    /// `timeline off`.
    TimelineOff,
    /// `timeline`: the last `count` entries, optionally only these rings.
    TimelineTail {
        count: usize,
        rings: Vec<TimelineRing>,
    },
    /// `state save`.
    StateSave {
        slot: String,
    },
    /// `state load`.
    StateLoad {
        slot: String,
    },
    /// `save`.
    Save {
        name: String,
    },
}

/// A device whose snapshot `device` prints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    Ppu,
    Irq,
    Timers,
    Dma,
    Keypad,
    Sched,
    Waits,
    Backup,
}

/// ARM or THUMB, for `disasm`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstructionSet {
    Arm,
    Thumb,
}

/// A `until` condition: one fixed form, each mapping to a core mechanism.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Condition {
    Pc(u32),
    Read { addr: u32, count: u32 },
    Write { addr: u32, count: u32 },
    Mem {
        size: Size,
        addr: u32,
        equal: bool,
        value: u32,
    },
    Vcount(u16),
    Irq,
}

/// What running a monitor command produced, before the RSP layer wraps it in `O` packets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    /// Text lines for the client, in order (`cpu`, `device`, `shot`'s path, …).
    pub lines: Vec<String>,
    /// A running command's terminal stop line, if it ran: the last line the client sees.
    pub stop: Option<StopLine>,
}

/// Why a running command stopped, and where.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StopLine {
    pub reason: StopReason,
    /// Frames completed since power-on (`Gba::frames`).
    pub frame: u64,
    /// Cycles since power-on (`Gba::cycles`).
    pub cycle: u64,
    /// The next instruction to run (`CpuState.pipeline.next_instruction`), not the pipelined r15.
    pub pc: u32,
}

/// The `stop <reason>` field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    /// The command did all the work it was asked for.
    Done,
    /// A breakpoint on the next instruction.
    Break { addr: u32 },
    /// A watchpoint hit: who made the access, and what.
    Watch(WatchHit),
    /// `until`'s condition held.
    Until,
    /// `until` hit its frame limit.
    Limit,
    /// The client sent `0x03`.
    Interrupt,
    /// The CPU is in Stop mode; only `keys` can wake it.
    Stopped,
}

/// A command that was understood but refused, with the line the client sees after `E01`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal(String);

impl Refusal {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }

    pub fn message(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refusal {}
