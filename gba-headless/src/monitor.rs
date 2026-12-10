#![allow(dead_code)]

use gba_core::state::{Button, Size};
use gba_core::trace::{TimelineCapacity, TimelineRing};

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
