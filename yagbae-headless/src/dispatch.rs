//! The RSP request dispatcher: what the stub answers for a parsed `Request`. It's the RSP-level
//! counterpart to the monitor executor — `Request` in, `Response` out — and the only place
//! `rsp` meets the core and `monitor`. See `design/headless.md`.
#![allow(dead_code)]

use yagbae_core::watch::Watchpoint;
use yagbae_core::Gba;

use crate::rsp::{PACKET_SIZE, Register, Reply, Request, Response, StopReply};
use crate::session::{Halt, Session};

/// GDB's standard ARM core description.
/// `r0`–`r12`, `sp`, `lr`, `pc`, `cpsr`, `fps`; `fps` is a constant 0 (no FPU).
fn target_xml() -> String {
    let mut xml = String::from(
        "\
<?xml version=\"1.0\"?>
<!DOCTYPE target SYSTEM \"gdb-target.dtd\">
<target version=\"1.0\">
  <architecture>arm</architecture>
  <feature name=\"org.gnu.gdb.arm.core\">\n",
    );
    for register in Register::ALL {
        xml.push_str(&format!(
            "    <reg name=\"{}\" bitsize=\"32\" type=\"{}\"/>\n",
            register.name(),
            register.type_name()
        ));
    }
    xml.push_str("  </feature>\n</target>\n");
    xml
}

/// What to send for a request; `None` when the session ends (`D`/`k`).
pub fn dispatch(session: &mut Session, request: Request) -> Option<Response> {
    match request {
        Request::Supported => reply(Reply::Raw(
            format!("PacketSize={PACKET_SIZE:x};qXfer:features:read+;swbreak+").into_bytes(),
        )),
        Request::Xfer {
            annex,
            offset,
            length,
        } => xfer(&annex, offset, length),
        Request::WhyStopped => reply(Reply::Stop(session.last_stop)),
        Request::ReadRegisters => reply(Reply::Data(block_bytes(&register_block(&session.gba)))),
        Request::WriteRegisters { block } => match decode_block(&block) {
            Some(block) => {
                write_block(session, block);
                reply(Reply::Ok)
            }
            None => error("the register block is the wrong size"),
        },
        Request::ReadRegister { index } => {
            let block = register_block(&session.gba);
            match block.get(usize::from(index)) {
                Some(word) => reply(Reply::Data(word.to_le_bytes().to_vec())),
                None => error("no such register"),
            }
        }
        Request::WriteRegister { index, value } => {
            let mut block = register_block(&session.gba);
            match block.get_mut(usize::from(index)) {
                Some(word) => {
                    *word = value;
                    write_block(session, block);
                    reply(Reply::Ok)
                }
                None => error("no such register"),
            }
        }
        Request::ReadMemory { addr, length } => {
            if length as usize > PACKET_SIZE {
                return error("the read is longer than PacketSize");
            }
            reply(Reply::Data(read_memory(&session.gba, addr, length)))
        }
        Request::WriteMemory { addr, bytes } => {
            if bytes.len() > PACKET_SIZE {
                return error("the write is longer than PacketSize");
            }
            for (i, &byte) in bytes.iter().enumerate() {
                session.gba.poke8(addr.wrapping_add(i as u32), byte);
            }
            reply(Reply::Ok)
        }
        Request::Continue => {
            let stop = continue_run(session);
            session.last_stop = stop;
            reply(Reply::Stop(stop))
        }
        Request::Step => {
            let stop = step(session);
            session.last_stop = stop;
            reply(Reply::Stop(stop))
        }
        Request::SetBreakpoint { addr } => {
            session.gba.add_breakpoint(addr);
            reply(Reply::Ok)
        }
        Request::ClearBreakpoint { addr } => {
            session.gba.remove_breakpoint(addr);
            reply(Reply::Ok)
        }
        Request::SetWatchpoint { kind, addr, length } => {
            session.gba.add_watchpoint(watchpoint(kind, addr, length));
            reply(Reply::Ok)
        }
        Request::ClearWatchpoint { kind, addr, length } => {
            session.gba.remove_watchpoint(&watchpoint(kind, addr, length));
            reply(Reply::Ok)
        }
        Request::Rcmd { command } => match crate::monitor::parse(&command) {
            Ok(monitor) => match crate::executor::execute(session, monitor) {
                Ok(output) => {
                    let mut packets: Vec<Reply> = output
                        .lines
                        .into_iter()
                        .map(|line| Reply::Console(format!("{line}\n")))
                        .collect();
                    if let Some(stop) = output.stop {
                        packets.push(Reply::Console(format!("{stop}\n")));
                    }
                    packets.push(Reply::Ok);
                    reply(packets)
                }
                Err(refusal) => refused(&refusal.to_string()),
            },
            Err(refusal) => refused(&refusal.to_string()),
        },
        Request::StartNoAckMode => reply(Reply::Ok),
        Request::Attached => reply(Reply::Raw(b"1".to_vec())),
        Request::CurrentThread => reply(Reply::Raw(b"QC1".to_vec())),
        Request::FirstThread => reply(Reply::Raw(b"m1".to_vec())),
        Request::NextThread => reply(Reply::Raw(b"l".to_vec())),
        Request::SetThread => reply(Reply::Ok),
        Request::Detach | Request::Kill => None,
    }
}

/// `c`: run until a real stop (breakpoint, watchpoint, Stop mode, or interrupt), ignoring frame
/// boundaries.
fn continue_run(session: &mut Session) -> StopReply {
    loop {
        match Halt::of(session.run_until(u64::MAX, |_| false)) {
            Halt::Frame => continue,
            Halt::Break { .. } => return StopReply::Break,
            Halt::Watch(hit) => return StopReply::Watch(hit),
            Halt::Stopped | Halt::StepLimit => return StopReply::Trap,
            Halt::Condition => return StopReply::Interrupt,
        }
    }
}

/// `s`: one step. (The doc wants one *CPU instruction*; a step can be a DMA unit or idle time,
/// so this is the simple version for now.)
fn step(session: &mut Session) -> StopReply {
    match Halt::of(session.run_until(1, |_| false)) {
        Halt::Condition => StopReply::Interrupt,
        Halt::Break { .. } => StopReply::Break,
        Halt::Watch(hit) => StopReply::Watch(hit),
        Halt::Frame | Halt::Stopped | Halt::StepLimit => StopReply::Trap,
    }
}

/// `qXfer:features:read`: a slice of the target description.
fn xfer(annex: &str, offset: u32, length: u32) -> Option<Response> {
    if annex != "target.xml" {
        return reply(Reply::Empty);
    }
    let xml = target_xml();
    let bytes = xml.as_bytes();
    let start = offset as usize;
    if start >= bytes.len() {
        return reply(Reply::Xfer {
            more: false,
            bytes: Vec::new(),
        });
    }
    let end = start.saturating_add(length as usize).min(bytes.len());
    reply(Reply::Xfer {
        more: end < bytes.len(),
        bytes: bytes[start..end].to_vec(),
    })
}

/// The `g`/`G` block, in `Register` order. `pc` is the next instruction; `fps` is 0.
fn register_block(gba: &Gba) -> [u32; Register::COUNT] {
    let state = gba.cpu_state();
    let mut block = [0u32; Register::COUNT];
    block[..13].copy_from_slice(&state.registers[..13]);
    block[Register::Sp as usize] = state.registers[13];
    block[Register::Lr as usize] = state.registers[14];
    block[Register::Pc as usize] = state.pipeline.next_instruction;
    block[Register::Cpsr as usize] = state.cpsr.to_bits();
    block[Register::Fps as usize] = 0;
    block
}

/// Write a block back. GDB's `pc` is the next instruction; the core's setter wants the pipelined
/// r15, so offset it by the (new) pipeline depth.
fn write_block(session: &mut Session, block: [u32; Register::COUNT]) {
    let cpsr = block[Register::Cpsr as usize];
    let pc = block[Register::Pc as usize];
    let thumb = cpsr & 0x20 != 0;
    let size = if thumb { 2 } else { 4 };
    let mut registers = [0u32; 16];
    registers[..13].copy_from_slice(&block[..13]);
    registers[13] = block[Register::Sp as usize];
    registers[14] = block[Register::Lr as usize];
    registers[15] = pc.wrapping_add(2 * size);
    session.gba.set_cpu_registers(registers, cpsr);
}

fn block_bytes(block: &[u32; Register::COUNT]) -> Vec<u8> {
    block.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn decode_block(bytes: &[u8]) -> Option<[u32; Register::COUNT]> {
    if bytes.len() != Register::COUNT * 4 {
        return None;
    }
    let mut block = [0u32; Register::COUNT];
    for (word, chunk) in block.iter_mut().zip(bytes.chunks_exact(4)) {
        *word = u32::from_le_bytes(chunk.try_into().unwrap());
    }
    Some(block)
}

fn read_memory(gba: &Gba, addr: u32, length: u32) -> Vec<u8> {
    (0..length)
        .map(|i| gba.peek8(addr.wrapping_add(i)))
        .collect()
}

fn watchpoint(kind: yagbae_core::watch::WatchKind, addr: u32, length: u32) -> Watchpoint {
    // A watchpoint over `addr..addr + length`. Clamp at the top of the address space: a request
    // whose range reaches past 2**32 must not overflow (and panic) here.
    let last = addr.saturating_add(length.max(1) - 1);
    Watchpoint {
        range: addr..=last,
        kind,
    }
}

// ---------------------------------------------------------------------------------------------
// Reply constructors
// ---------------------------------------------------------------------------------------------

fn reply(response: impl Into<Response>) -> Option<Response> {
    Some(response.into())
}

fn error(message: &str) -> Option<Response> {
    reply(vec![Reply::Console(message.to_string()), Reply::Error(1)])
}

/// A refused `qRcmd`. GDB's `rcmd` accepts only `OK` as the terminator — an `E` reply is a
/// protocol error that drops the connection — so the message goes out as an `O` line and the
/// reply ends `OK`. The `E01` from `error` above is fine for `g`/`m`/`p`/`P`, which GDB handles.
fn refused(message: &str) -> Option<Response> {
    reply(vec![Reply::Console(message.to_string()), Reply::Ok])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::Session;
    use yagbae_core::watch::WatchKind;

    const MOV_R0_1: u32 = 0xE3A0_0001; // mov r0, #1
    const B_SELF: u32 = 0xEAFF_FFFE; // b .
    const ENTRY: u32 = 0x0800_0000;

    fn rom(opcodes: &[u32]) -> Vec<u8> {
        opcodes.iter().flat_map(|op| op.to_le_bytes()).collect()
    }

    fn session(opcodes: &[u32]) -> Session {
        Session::new(Gba::new(rom(opcodes)), std::path::PathBuf::from("headless-out"))
    }

    fn expect_reply(outcome: Option<Response>) -> Vec<Reply> {
        outcome.expect("expected a reply").packets
    }

    #[test]
    fn qsupported_announces_the_features() {
        let mut session = session(&[B_SELF]);
        let packets = expect_reply(dispatch(&mut session, Request::Supported));
        let Reply::Raw(features) = &packets[0] else {
            panic!("not raw");
        };
        let text = String::from_utf8(features.clone()).unwrap();
        assert!(text.contains("qXfer:features:read+"));
        assert!(text.contains("swbreak+"));
    }

    #[test]
    fn xfer_serves_target_xml() {
        let mut session = session(&[B_SELF]);
        let packets = expect_reply(dispatch(
            &mut session,
            Request::Xfer {
                annex: "target.xml".to_string(),
                offset: 0,
                length: 10,
            },
        ));
        let Reply::Xfer { more, bytes } = &packets[0] else {
            panic!("not xfer");
        };
        assert!(more);
        assert_eq!(bytes, &target_xml().as_bytes()[..10]);
    }

    #[test]
    fn read_registers_mirror_cpu_state() {
        let mut session = session(&[MOV_R0_1, B_SELF]);
        let packets = expect_reply(dispatch(&mut session, Request::ReadRegisters));
        let Reply::Data(bytes) = &packets[0] else {
            panic!("not data");
        };
        let block = decode_block(bytes).unwrap();
        let state = session.gba.cpu_state();
        assert_eq!(block[0], state.registers[0], "r0");
        assert_eq!(block[Register::Pc as usize], state.pipeline.next_instruction);
        assert_eq!(block[Register::Cpsr as usize], state.cpsr.to_bits());
        assert_eq!(block[Register::Fps as usize], 0);
    }

    #[test]
    fn write_register_takes_effect() {
        let mut session = session(&[B_SELF]);
        expect_reply(dispatch(
            &mut session,
            Request::WriteRegister {
                index: 5,
                value: 0xDEAD_BEEF,
            },
        ));
        assert_eq!(session.gba.cpu_state().registers[5], 0xDEAD_BEEF);
    }

    #[test]
    fn memory_round_trips() {
        let mut session = session(&[B_SELF]);
        expect_reply(dispatch(
            &mut session,
            Request::WriteMemory {
                addr: 0x0300_0000,
                bytes: vec![0xAB, 0xCD],
            },
        ));
        let packets = expect_reply(dispatch(
            &mut session,
            Request::ReadMemory {
                addr: 0x0300_0000,
                length: 2,
            },
        ));
        assert_eq!(packets[0], Reply::Data(vec![0xAB, 0xCD]));
    }

    #[test]
    fn breakpoint_stops_continue() {
        let mut session = session(&[MOV_R0_1, MOV_R0_1, B_SELF]);
        let target = ENTRY + 4;
        expect_reply(dispatch(
            &mut session,
            Request::SetBreakpoint { addr: target },
        ));
        let packets = expect_reply(dispatch(&mut session, Request::Continue));
        assert_eq!(packets[0], Reply::Stop(StopReply::Break));
        assert_eq!(session.last_stop, StopReply::Break);
        let packets = expect_reply(dispatch(&mut session, Request::WhyStopped));
        assert_eq!(packets[0], Reply::Stop(StopReply::Break));
    }

    #[test]
    fn watchpoint_stops_continue() {
        // mov r1, #0x03000000; str r0, [r1]; b .
        const MOV_R1_IWRAM: u32 = 0xE3A0_1403;
        const STR_R0_R1: u32 = 0xE581_0000;
        let mut session = session(&[MOV_R1_IWRAM, STR_R0_R1, B_SELF]);
        dispatch(
            &mut session,
            Request::SetWatchpoint {
                kind: WatchKind::Write,
                addr: 0x0300_0000,
                length: 4,
            },
        );
        let packets = expect_reply(dispatch(&mut session, Request::Continue));
        let Reply::Stop(StopReply::Watch(hit)) = &packets[0] else {
            panic!("expected a watch stop, got {:?}", packets[0]);
        };
        assert_eq!(hit.access.address, 0x0300_0000);
    }

    #[test]
    fn watchpoint_clear_matches_set() {
        let mut session = session(&[B_SELF]);
        dispatch(
            &mut session,
            Request::SetWatchpoint {
                kind: WatchKind::Write,
                addr: 0x0300_0000,
                length: 4,
            },
        );
        // No panic / removal is a no-op if it doesn't match.
        let outcome = dispatch(
            &mut session,
            Request::ClearWatchpoint {
                kind: WatchKind::Write,
                addr: 0x0300_0000,
                length: 4,
            },
        );
        assert_eq!(expect_reply(outcome), vec![Reply::Ok]);
    }

    #[test]
    fn threads_and_detach() {
        let mut session = session(&[B_SELF]);
        assert_eq!(expect_reply(dispatch(&mut session, Request::Attached)), vec![Reply::Raw(b"1".to_vec())]);
        assert_eq!(expect_reply(dispatch(&mut session, Request::FirstThread)), vec![Reply::Raw(b"m1".to_vec())]);
        assert_eq!(expect_reply(dispatch(&mut session, Request::NextThread)), vec![Reply::Raw(b"l".to_vec())]);
        assert!(dispatch(&mut session, Request::Detach).is_none());
        assert!(dispatch(&mut session, Request::Kill).is_none());
    }

    #[test]
    fn invalid_memory_length_is_fine_and_block_size_is_checked() {
        let mut session = session(&[B_SELF]);
        let outcome = dispatch(
            &mut session,
            Request::WriteRegisters {
                block: vec![0; 4],
            },
        );
        assert!(matches!(expect_reply(outcome)[1], Reply::Error(1)));
    }

    #[test]
    fn step_runs_one() {
        let mut session = session(&[MOV_R0_1, B_SELF]);
        let packets = expect_reply(dispatch(&mut session, Request::Step));
        assert_eq!(packets[0], Reply::Stop(StopReply::Trap));
    }

    #[test]
    fn requests_longer_than_packet_size_are_refused() {
        let mut session = session(&[B_SELF]);
        let packets = expect_reply(dispatch(
            &mut session,
            Request::ReadMemory {
                addr: 0,
                length: (PACKET_SIZE + 1) as u32,
            },
        ));
        assert!(matches!(packets.last(), Some(Reply::Error(1))), "a huge read is refused");
        // At the cap, the read still happens.
        let packets = expect_reply(dispatch(
            &mut session,
            Request::ReadMemory {
                addr: 0,
                length: PACKET_SIZE as u32,
            },
        ));
        assert!(matches!(packets[0], Reply::Data(_)), "a read at the cap is served");
    }

    #[test]
    fn a_refused_qrcmd_ends_ok_for_gdb() {
        let mut session = session(&[B_SELF]);
        let packets = expect_reply(dispatch(
            &mut session,
            Request::Rcmd {
                command: "frobnicate".to_string(),
            },
        ));
        assert!(matches!(packets.first(), Some(Reply::Console(_))), "the message is an O line");
        assert!(matches!(packets.last(), Some(Reply::Ok)), "GDB's rcmd accepts only OK");
    }

    #[test]
    fn watchpoint_struct_uses_length() {
        let wp = watchpoint(WatchKind::Read, 0x0400_0004, 2);
        assert_eq!(wp.range, 0x0400_0004..=0x0400_0005);
    }

    #[test]
    fn watchpoint_range_does_not_overflow() {
        assert_eq!(watchpoint(WatchKind::Write, 0xFFFF_FFFF, 1).range, 0xFFFF_FFFF..=0xFFFF_FFFF);
        assert_eq!(watchpoint(WatchKind::Write, 0xFFFF_FFFE, 4).range, 0xFFFF_FFFE..=0xFFFF_FFFF);
        assert_eq!(watchpoint(WatchKind::Write, 0xFFFF_FFF0, 0).range, 0xFFFF_FFF0..=0xFFFF_FFF0);
    }
}
