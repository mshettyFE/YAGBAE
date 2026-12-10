//! The GDB Remote Serial Protocol's packets as data: what a client's request becomes once the
//! framing and hex are undone (`Request`), and what the stub sends back (`Response`, one or more
//! `Reply` packets). Nothing here parses, encodes or answers; those are the next layer.
#![allow(dead_code)]

use gba_core::watch::{WatchHit, WatchKind};

/// One decoded request from the client: one `$…#…` packet, its payload already unescaped and
/// hex undone. The bare `0x03` interrupt isn't a packet and isn't here; the transport turns it
/// into a flag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// `qSupported`: the client announces its features; the stub announces its own.
    Supported,
    /// `qXfer:features:read:<annex>:<offset>,<length>`: read part of a feature document.
    Xfer {
        annex: String,
        offset: u32,
        length: u32,
    },
    /// `?`: why the target last stopped (a stop reply).
    WhyStopped,
    /// `g`: read every register.
    ReadRegisters,
    /// `G<hex>`: write every register. The block is raw bytes; the register layout decodes it.
    WriteRegisters {
        block: Vec<u8>,
    },
    /// `p<n>`: read register `n`.
    ReadRegister {
        index: u8,
    },
    /// `P<n>=<hex>`: write register `n`.
    WriteRegister {
        index: u8,
        value: u32,
    },
    /// `m<addr>,<length>`: read memory.
    ReadMemory {
        addr: u32,
        length: u32,
    },
    /// `M<addr>,<length>:<hex>`: write memory.
    WriteMemory {
        addr: u32,
        bytes: Vec<u8>,
    },
    /// `c`: continue until a stop point.
    Continue,
    /// `s`: one CPU instruction.
    Step,
    /// `Z0`/`Z1`: set a breakpoint at `addr`. `Z0` and `Z1` are treated alike, so which it was
    /// (and the packet's size argument) isn't kept.
    SetBreakpoint {
        addr: u32,
    },
    /// `z0`/`z1`: clear a breakpoint at `addr`.
    ClearBreakpoint {
        addr: u32,
    },
    /// `Z2`/`Z3`/`Z4`: set a watchpoint over `addr..addr + length`.
    SetWatchpoint {
        kind: WatchKind,
        addr: u32,
        length: u32,
    },
    /// `z2`/`z3`/`z4`: clear a watchpoint.
    ClearWatchpoint {
        kind: WatchKind,
        addr: u32,
        length: u32,
    },
    /// `qRcmd,<hex>`: a monitor command, hex already undone: the text for `monitor::parse`.
    Rcmd {
        command: String,
    },
    /// `QStartNoAckMode`: stop sending and expecting acknowledgements.
    StartNoAckMode,
    /// `qAttached`: one process, always attached.
    Attached,
    /// `qC`: the current thread.
    CurrentThread,
    /// `qfThreadInfo`: the first thread.
    FirstThread,
    /// `qsThreadInfo`: the next thread; the stub has only one.
    NextThread,
    /// `H<op><id>`: selects a thread. There's only one, so the operation and id are ignored.
    SetThread,
    /// `D`: detach, ending the session.
    Detach,
    /// `k`: kill, ending the session.
    Kill,
}

/// What the stub sends for one request. `qRcmd` sends its text as one
/// `O` packet per line, then `OK`; most requests send one; `D`/`k` send none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub packets: Vec<Reply>,
}

/// One packet's content, before framing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    /// `OK`.
    Ok,
    /// `E<nn>`: a numeric error (the message, if any, goes before it as `O` lines).
    Error(u8),
    /// A hex payload: `g`, `m`, `p`, `qSupported`, the fixed thread replies.
    Data(Vec<u8>),
    /// One `O` packet: a line of console output.
    Console(String),
    /// A `T` stop reply (`c`, `s`, `?`).
    Stop(StopReply),
    /// A `qXfer` read reply: a chunk, and whether more of the document follows.
    Xfer { more: bool, bytes: Vec<u8> },
    /// The empty reply: "not supported".
    Empty,
}

/// A `T` packet: why the target stopped. The encoder writes `T05` (SIGTRAP) or `T02` (SIGINT),
/// plus the reason pair the variant says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReply {
    /// `T05`, nothing more: a frame ended, a step limit, Stop mode, or the initial attach.
    Trap,
    /// `T05swbreak:;`: a breakpoint.
    Break,
    /// `T05` with `watch:<addr>;` (or `rwatch:`/`awatch:`): a watchpoint hit.
    Watch(WatchHit),
    /// `T02`: the client sent `0x03`.
    Interrupt,
}

/// One core register, in the order `target.xml` declares them (`org.gnu.gdb.arm.core`). The
/// discriminant is the GDB register number: the `g`/`G` block is one 32-bit word per register in
/// this order. `Fps` is a fixed 0 (the ARM7TDMI has no FPU).
/// Mostly a duplicate of values in GBA core. Seperate b/c CPSR/SPSR have strange semantics in core,
/// wheras they dont here. Also FPS is not a actual reg
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Register {
    R0 = 0,
    R1,
    R2,
    R3,
    R4,
    R5,
    R6,
    R7,
    R8,
    R9,
    R10,
    R11,
    R12,
    Sp,
    Lr,
    Pc,
    Cpsr,
    Fps,
}

impl Register {
    /// How many registers the `g`/`G` block holds.
    pub const COUNT: usize = 18;
}
