//! The GDB Remote Serial Protocol's inbound packets as data: what a client's request becomes
//! once the framing and hex are undone, and what the dispatcher matches on.
#![allow(dead_code)]

use gba_core::watch::WatchKind;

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
