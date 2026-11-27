//! Snapshots: plain values describing part of the machine at one moment, for debuggers.
//!
//! Owned copies, built on demand (`Gba::cpu_state()`), so they can be kept across steps and
//! compared. Their own public types, separate from the emulator's internals, so the internals
//! can change without changing this interface. Read-only views, not save states: they show
//! what's useful to look at, not everything needed to restore. See `design/debugging.md`.

/// A processor mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mode {
    User,
    Fiq,
    Irq,
    Supervisor,
    Abort,
    Undefined,
    System,
}

/// The condition flags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    pub n: bool,
    pub z: bool,
    pub c: bool,
    pub v: bool,
}

/// A status register (CPSR or SPSR): its raw value and what it means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusRegister {
    pub raw: u32,
    pub flags: Flags,
    pub irq_disabled: bool,
    pub fiq_disabled: bool,
    pub thumb: bool,
    /// `None` if the mode bits aren't a valid mode (possible in an SPSR, which software can
    /// fill with anything).
    pub mode: Option<Mode>,
}

impl StatusRegister {
    /// Decode a raw CPSR / SPSR value.
    pub fn from_raw(raw: u32) -> StatusRegister {
        let bit = |n: u32| raw & (1 << n) != 0;
        let mode = match raw & 0b11111 {
            0b10000 => Some(Mode::User),
            0b10001 => Some(Mode::Fiq),
            0b10010 => Some(Mode::Irq),
            0b10011 => Some(Mode::Supervisor),
            0b10111 => Some(Mode::Abort),
            0b11011 => Some(Mode::Undefined),
            0b11111 => Some(Mode::System),
            _ => None,
        };
        StatusRegister {
            raw,
            flags: Flags { n: bit(31), z: bit(30), c: bit(29), v: bit(28) },
            irq_disabled: bit(7),
            fiq_disabled: bit(6),
            thumb: bit(5),
            mode,
        }
    }
}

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

/// The SPSR of each mode that has one (User and System don't).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spsrs {
    pub fiq: StatusRegister,
    pub irq: StatusRegister,
    pub supervisor: StatusRegister,
    pub abort: StatusRegister,
    pub undefined: StatusRegister,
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
    pub cpsr: StatusRegister,
    pub spsrs: Spsrs,
    pub banks: Banks,
    pub pipeline: Pipeline,
}
