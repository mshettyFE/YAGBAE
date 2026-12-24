//! The GDB Remote Serial Protocol's packets as data: what a client's request becomes once the
//! framing and hex are undone (`Request`), and what the stub sends back (`Response`, one or more
//! `Reply` packets). Nothing here parses, encodes or answers; those are the next layer.
#![allow(dead_code)]

use yagbae_core::watch::{WatchHit, WatchKind};

/// The announced `PacketSize`: the most bytes one packet may carry, and the size of the read
/// buffer that unframes them.
pub const PACKET_SIZE: usize = 0x1000;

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

impl From<Reply> for Response {
    fn from(reply: Reply) -> Response {
        Response { packets: vec![reply] }
    }
}

impl From<Vec<Reply>> for Response {
    fn from(packets: Vec<Reply>) -> Response {
        Response { packets }
    }
}

/// One packet's content, before framing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    /// `OK`.
    Ok,
    /// `E<nn>`: a numeric error (the message, if any, goes before it as `O` lines).
    Error(u8),
    /// A hex-encoded payload: `g`, `m`, `p`.
    Data(Vec<u8>),
    /// A raw payload, written as-is: `qSupported`'s feature list, the fixed thread replies.
    Raw(Vec<u8>),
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

    /// Every register, in GDB's numbering.
    pub const ALL: [Register; Register::COUNT] = [
        Register::R0,
        Register::R1,
        Register::R2,
        Register::R3,
        Register::R4,
        Register::R5,
        Register::R6,
        Register::R7,
        Register::R8,
        Register::R9,
        Register::R10,
        Register::R11,
        Register::R12,
        Register::Sp,
        Register::Lr,
        Register::Pc,
        Register::Cpsr,
        Register::Fps,
    ];

    /// The register's name, as `target.xml` and GDB write it.
    pub const fn name(self) -> &'static str {
        match self {
            Register::R0 => "r0",
            Register::R1 => "r1",
            Register::R2 => "r2",
            Register::R3 => "r3",
            Register::R4 => "r4",
            Register::R5 => "r5",
            Register::R6 => "r6",
            Register::R7 => "r7",
            Register::R8 => "r8",
            Register::R9 => "r9",
            Register::R10 => "r10",
            Register::R11 => "r11",
            Register::R12 => "r12",
            Register::Sp => "sp",
            Register::Lr => "lr",
            Register::Pc => "pc",
            Register::Cpsr => "cpsr",
            Register::Fps => "fps",
        }
    }

    /// The register's XML type in `target.xml`.
    pub const fn type_name(self) -> &'static str {
        match self {
            Register::Sp => "data_ptr",
            Register::Lr => "data_ptr",
            Register::Pc => "code_ptr",
            _ => "uint32",
        }
    }
}

/// Parse one packet's data (the bytes between `$` and `#`, already unescaped) into a request.
/// `None` is "not supported": the dispatcher answers with the empty reply.
///
/// Numbers are bare hex, as RSP sends them (no `0x`, unlike the monitor commands).
pub fn parse(data: &[u8]) -> Option<Request> {
    // Whole-word commands first: they have no separator before their arguments.
    if data == b"QStartNoAckMode" {
        return Some(Request::StartNoAckMode);
    }
    if data == b"qAttached" {
        return Some(Request::Attached);
    }
    if data == b"qC" {
        return Some(Request::CurrentThread);
    }
    if data == b"qfThreadInfo" {
        return Some(Request::FirstThread);
    }
    if data == b"qsThreadInfo" {
        return Some(Request::NextThread);
    }
    if data == b"qSupported" || data.starts_with(b"qSupported:") {
        return Some(Request::Supported);
    }
    if let Some(payload) = data.strip_prefix(b"qRcmd,") {
        let bytes = hex_bytes(payload)?;
        return Some(Request::Rcmd {
            command: String::from_utf8(bytes).ok()?,
        });
    }
    if let Some(rest) = data.strip_prefix(b"qXfer:") {
        return parse_xfer(rest);
    }

    let (&command, rest) = data.split_first()?;
    match command {
        b'?' => (data == b"?").then_some(Request::WhyStopped),
        b'g' => (data == b"g").then_some(Request::ReadRegisters),
        b'G' => Some(Request::WriteRegisters {
            block: hex_bytes(rest)?,
        }),
        b'p' => Some(Request::ReadRegister {
            index: hex_u8(rest)?,
        }),
        b'P' => {
            let (index, value) = split_once(rest, b'=')?;
            Some(Request::WriteRegister {
                index: hex_u8(index)?,
                value: hex_word(value)?,
            })
        }
        b'm' => {
            let (addr, length) = split_once(rest, b',')?;
            Some(Request::ReadMemory {
                addr: hex_u32(addr)?,
                length: hex_u32(length)?,
            })
        }
        b'M' => {
            let (address, bytes) = split_once(rest, b':')?;
            let (addr, _length) = split_once(address, b',')?;
            Some(Request::WriteMemory {
                addr: hex_u32(addr)?,
                bytes: hex_bytes(bytes)?,
            })
        }
        b'c' => (data == b"c").then_some(Request::Continue),
        b's' => (data == b"s").then_some(Request::Step),
        b'D' => (data == b"D").then_some(Request::Detach),
        b'k' => (data == b"k").then_some(Request::Kill),
        b'H' => rest
            .first()
            .copied()
            .is_some_and(|operation| matches!(operation, b'g' | b'c'))
            .then_some(Request::SetThread),
        b'Z' | b'z' => parse_breakpoint_or_watch(command, rest),
        _ => None,
    }
}

/// `qXfer:<object>:<operation>:<annex>:<offset>,<length>`. Only `features:read` is supported.
fn parse_xfer(rest: &[u8]) -> Option<Request> {
    let (object, rest) = split_once(rest, b':')?;
    let (operation, rest) = split_once(rest, b':')?;
    if object != b"features" || operation != b"read" {
        return None;
    }
    let (annex, range) = split_once(rest, b':')?;
    let (offset, length) = split_once(range, b',')?;
    Some(Request::Xfer {
        annex: String::from_utf8(annex.to_vec()).ok()?,
        offset: hex_u32(offset)?,
        length: hex_u32(length)?,
    })
}

/// `Z`/`z` then `<type>,<addr>,<kind>`: `0`/`1` breakpoints (kind is the size, ignored),
/// `2`/`3`/`4` watchpoints (`write`/`read`/`access`; kind is the length).
fn parse_breakpoint_or_watch(command: u8, rest: &[u8]) -> Option<Request> {
    let (kind, range) = split_once(rest, b',')?;
    let kind = *kind.first()?;
    let (addr, third) = split_once(range, b',')?;
    let addr = hex_u32(addr)?;
    let clear = command == b'z';
    let request = match kind {
        b'0' | b'1' => {
            if clear {
                Request::ClearBreakpoint { addr }
            } else {
                Request::SetBreakpoint { addr }
            }
        }
        b'2' | b'3' | b'4' => {
            let watch = match kind {
                b'2' => WatchKind::Write,
                b'3' => WatchKind::Read,
                _ => WatchKind::Access,
            };
            let length = hex_u32(third)?;
            if clear {
                Request::ClearWatchpoint {
                    kind: watch,
                    addr,
                    length,
                }
            } else {
                Request::SetWatchpoint {
                    kind: watch,
                    addr,
                    length,
                }
            }
        }
        _ => return None,
    };
    Some(request)
}

/// Split at the first `delimiter`, discarding it.
fn split_once(data: &[u8], delimiter: u8) -> Option<(&[u8], &[u8])> {
    let at = data.iter().position(|&byte| byte == delimiter)?;
    Some((&data[..at], &data[at + 1..]))
}

/// A bare hex number. Fails on an empty string or more than 32 bits' worth.
fn hex_u32(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() {
        return None;
    }
    let mut value = 0u32;
    for &byte in bytes {
        value = value.checked_mul(16)?.checked_add(hex_digit(byte)? as u32)?;
    }
    Some(value)
}

fn hex_u8(bytes: &[u8]) -> Option<u8> {
    u8::try_from(hex_u32(bytes)?).ok()
}

/// A 32-bit register value: the hex bytes in target (little-endian) order, zero-padded to 4.
fn hex_word(bytes: &[u8]) -> Option<u32> {
    let raw = hex_bytes(bytes)?;
    if raw.len() > 4 {
        return None;
    }
    let mut word = [0u8; 4];
    word[..raw.len()].copy_from_slice(&raw);
    Some(u32::from_le_bytes(word))
}

/// An even-length run of hex, as raw bytes. The caller decides their meaning (endianness and
/// so on).
fn hex_bytes(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() % 2 != 0 {
        return None;
    }
    let mut decoded = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        let high = hex_digit(pair[0])?;
        let low = hex_digit(pair[1])?;
        decoded.push((high << 4) | low);
    }
    Some(decoded)
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_str(data: &str) -> Option<Request> {
        parse(data.as_bytes())
    }

    #[test]
    fn bare_commands() {
        assert_eq!(parse(b"?"), Some(Request::WhyStopped));
        assert_eq!(parse(b"g"), Some(Request::ReadRegisters));
        assert_eq!(parse(b"c"), Some(Request::Continue));
        assert_eq!(parse(b"s"), Some(Request::Step));
        assert_eq!(parse(b"D"), Some(Request::Detach));
        assert_eq!(parse(b"k"), Some(Request::Kill));
        assert_eq!(parse(b"QStartNoAckMode"), Some(Request::StartNoAckMode));
        assert_eq!(parse(b"qAttached"), Some(Request::Attached));
        assert_eq!(parse(b"qC"), Some(Request::CurrentThread));
        assert_eq!(parse(b"qfThreadInfo"), Some(Request::FirstThread));
        assert_eq!(parse(b"qsThreadInfo"), Some(Request::NextThread));
        assert_eq!(parse(b"Hc-1"), Some(Request::SetThread));
    }

    #[test]
    fn qsupported_ignores_the_client_feature_list() {
        assert_eq!(parse(b"qSupported"), Some(Request::Supported));
        assert_eq!(parse(b"qSupported:multiprocess+;swbreak+"), Some(Request::Supported));
    }

    #[test]
    fn registers_are_hex() {
        assert_eq!(parse(b"p10"), Some(Request::ReadRegister { index: 0x10 }));
        assert_eq!(
            parse(b"P10=efbeadde"),
            Some(Request::WriteRegister {
                index: 0x10,
                value: 0xDEAD_BEEF,
            })
        );
        assert_eq!(
            parse(b"P10=ef"),
            Some(Request::WriteRegister {
                index: 0x10,
                value: 0xEF,
            }),
            "a short value is zero-padded"
        );
        assert_eq!(
            parse(b"G0102"),
            Some(Request::WriteRegisters {
                block: vec![0x01, 0x02],
            })
        );
    }

    #[test]
    fn memory_is_address_comma_length_then_bytes() {
        assert_eq!(
            parse(b"m04000004,10"),
            Some(Request::ReadMemory {
                addr: 0x0400_0004,
                length: 0x10,
            })
        );
        assert_eq!(
            parse(b"M04000004,2:abcd"),
            Some(Request::WriteMemory {
                addr: 0x0400_0004,
                bytes: vec![0xAB, 0xCD],
            })
        );
    }

    #[test]
    fn breakpoints_drop_the_size() {
        assert_eq!(
            parse(b"Z0,08000100,4"),
            Some(Request::SetBreakpoint { addr: 0x0800_0100 })
        );
        assert_eq!(
            parse(b"Z1,08000100,2"),
            Some(Request::SetBreakpoint { addr: 0x0800_0100 })
        );
        assert_eq!(
            parse(b"z0,08000100,4"),
            Some(Request::ClearBreakpoint { addr: 0x0800_0100 })
        );
    }

    #[test]
    fn watchpoint_kinds_map_to_the_core() {
        assert_eq!(
            parse(b"Z2,04000004,2"),
            Some(Request::SetWatchpoint {
                kind: WatchKind::Write,
                addr: 0x0400_0004,
                length: 2,
            })
        );
        assert_eq!(
            parse(b"Z3,04000004,2"),
            Some(Request::SetWatchpoint {
                kind: WatchKind::Read,
                addr: 0x0400_0004,
                length: 2,
            })
        );
        assert_eq!(
            parse(b"Z4,04000004,2"),
            Some(Request::SetWatchpoint {
                kind: WatchKind::Access,
                addr: 0x0400_0004,
                length: 2,
            })
        );
        assert_eq!(
            parse(b"z3,04000004,2"),
            Some(Request::ClearWatchpoint {
                kind: WatchKind::Read,
                addr: 0x0400_0004,
                length: 2,
            })
        );
    }

    #[test]
    fn rcmd_decodes_the_monitor_text() {
        assert_eq!(
            parse_str("qRcmd,6672616d652033"),
            Some(Request::Rcmd {
                command: "frame 3".to_string(),
            })
        );
    }

    #[test]
    fn xfer_only_features_read() {
        assert_eq!(
            parse(b"qXfer:features:read:target.xml:0,100"),
            Some(Request::Xfer {
                annex: "target.xml".to_string(),
                offset: 0,
                length: 0x100,
            })
        );
        assert_eq!(parse(b"qXfer:features:write:target.xml:0,1"), None);
        assert_eq!(parse(b"qXfer:memory-map:read::0,1"), None);
    }

    #[test]
    fn unsupported_and_malformed_are_none() {
        assert_eq!(parse(b"vCont?"), None);
        assert_eq!(parse(b"qSymbol::"), None);
        assert_eq!(parse(b""), None);
        assert_eq!(parse(b"m04000004"), None, "no length");
        assert_eq!(parse(b"m04000004,"), None, "empty length");
        assert_eq!(parse(b"P10-deadbeef"), None, "no equals");
        assert_eq!(parse(b"G0"), None, "odd hex");
        assert_eq!(parse(b"pzz"), None, "not hex");
    }
}
