//! Running a parsed monitor command against the machine. `execute` is the layer that turns a
//! `Monitor` into an `Output`, touching the `Gba` — the parser and the data types stay pure.
//! See `design/headless.md`.
#![allow(dead_code)]

use std::sync::atomic::Ordering;

use gba_core::state::{Keys, Size};
use gba_core::watch::{WatchKind, Watchpoint};
use gba_core::{Gba, Stop};

use crate::monitor::{self, Condition, Monitor, Output, Refusal, StopLine, StopReason};
use crate::session::Session;

/// Run one parsed command. `Err` is a refusal, the line the client sees after `E01`.
pub fn execute(session: &mut Session, command: Monitor) -> Result<Output, Refusal> {
    match command {
        Monitor::Help { command } => help(command),
        Monitor::Frame { n } => {
            let reason = run_frames(session, n);
            Ok(running(session, reason))
        }
        Monitor::Until { condition, max } => {
            let reason = until(session, &condition, max);
            Ok(running(session, reason))
        }
        Monitor::Keys { buttons } => {
            session.gba.set_keys(keys(&buttons));
            Ok(Output {
                lines: Vec::new(),
                stop: None,
            })
        }
        Monitor::Press { buttons, frames } => {
            let reason = press(session, keys(&buttons), frames);
            Ok(running(session, reason))
        }
        _ => Err(Refusal::new("not implemented yet")),
    }
}

fn help(command: Option<String>) -> Result<Output, Refusal> {
    let text = monitor::help(command.as_deref())?;
    Ok(Output {
        lines: text.lines().map(str::to_string).collect(),
        stop: None,
    })
}

/// The `Output` for a command that ran the machine: just its terminal stop line.
fn running(session: &Session, reason: StopReason) -> Output {
    let state = session.gba.cpu_state();
    Output {
        lines: Vec::new(),
        stop: Some(StopLine {
            reason,
            frame: session.gba.frames(),
            cycle: session.gba.cycles(),
            pc: state.pipeline.next_instruction,
        }),
    }
}

fn keys(buttons: &[gba_core::state::Button]) -> Keys {
    buttons.iter().copied().collect()
}

/// Run `n` frames, stopping early on a breakpoint, watchpoint, Stop mode, or interrupt.
fn run_frames(session: &mut Session, n: u32) -> StopReason {
    let interrupted = session.interrupted.clone();
    let mut done = 0;
    while done < n {
        match session
            .gba
            .run_until(u64::MAX, |_| interrupted.load(Ordering::Relaxed))
        {
            Stop::FrameDone => done += 1,
            Stop::Breakpoint(addr) => return StopReason::Break { addr },
            Stop::Watchpoint(hit) => return StopReason::Watch(hit),
            Stop::Stopped => return StopReason::Stopped,
            Stop::Condition => return StopReason::Interrupt,
            Stop::StepLimit => {}
        }
    }
    StopReason::Done
}

/// `press`: hold for `n` frames, release, then two more for the release to settle. The first
/// non-`done` stop wins.
fn press(session: &mut Session, buttons: Keys, frames: u32) -> StopReason {
    session.gba.set_keys(buttons);
    let held = run_frames(session, frames);
    session.gba.set_keys(Keys::default());
    let settled = run_frames(session, 2);
    if held == StopReason::Done { settled } else { held }
}

/// Run until the condition holds, at most `max` frames (`Limit` when it doesn't).
fn until(session: &mut Session, condition: &Condition, max: u32) -> StopReason {
    if max == 0 {
        return StopReason::Limit;
    }
    match condition {
        Condition::Pc(addr) => until_pc(session, *addr, max),
        Condition::Read { addr, count } => until_watch(session, *addr, WatchKind::Read, *count, max),
        Condition::Write { addr, count } => {
            until_watch(session, *addr, WatchKind::Write, *count, max)
        }
        Condition::Mem {
            size,
            addr,
            equal,
            value,
        } => {
            let (size, addr, equal, value) = (*size, *addr, *equal, *value);
            until_predicate(session, max, move |gba| {
                let read = match size {
                    Size::Byte => gba.peek8(addr) as u32,
                    Size::Half => gba.peek16(addr) as u32,
                    Size::Word => gba.peek32(addr),
                };
                (read == value) == equal
            })
        }
        Condition::Vcount(line) => {
            let line = *line;
            until_predicate(session, max, move |gba| gba.ppu_state().line == line)
        }
        Condition::Irq => until_predicate(session, max, |gba| gba.took_interrupt()),
    }
}

/// `pc <addr>`: a breakpoint (the condition holds when the next instruction is at `addr`).
fn until_pc(session: &mut Session, addr: u32, max: u32) -> StopReason {
    session.gba.add_breakpoint(addr);
    let interrupted = session.interrupted.clone();
    let mut frames = 0u64;
    let reason = loop {
        match session
            .gba
            .run_until(u64::MAX, |_| interrupted.load(Ordering::Relaxed))
        {
            Stop::Breakpoint(hit) if hit == addr => break StopReason::Until,
            Stop::Breakpoint(hit) => break StopReason::Break { addr: hit },
            Stop::FrameDone => {
                frames += 1;
                if frames >= u64::from(max) {
                    break StopReason::Limit;
                }
            }
            Stop::Watchpoint(hit) => break StopReason::Watch(hit),
            Stop::Stopped => break StopReason::Stopped,
            Stop::Condition => break StopReason::Interrupt,
            Stop::StepLimit => {}
        }
    };
    session.gba.remove_breakpoint(addr);
    reason
}

/// `read`/`write <addr> count <n>`: a watchpoint, armed and counted down to the nth hit.
fn until_watch(session: &mut Session, addr: u32, kind: WatchKind, count: u32, max: u32) -> StopReason {
    let watchpoint = Watchpoint {
        range: addr..=addr,
        kind,
    };
    session.gba.add_watchpoint(watchpoint.clone());
    let interrupted = session.interrupted.clone();
    let mut remaining = count.max(1);
    let mut frames = 0u64;
    let reason = loop {
        match session
            .gba
            .run_until(u64::MAX, |_| interrupted.load(Ordering::Relaxed))
        {
            Stop::Watchpoint(_) => {
                remaining -= 1;
                if remaining == 0 {
                    break StopReason::Until;
                }
            }
            Stop::FrameDone => {
                frames += 1;
                if frames >= u64::from(max) {
                    break StopReason::Limit;
                }
            }
            Stop::Breakpoint(addr) => break StopReason::Break { addr },
            Stop::Stopped => break StopReason::Stopped,
            Stop::Condition => break StopReason::Interrupt,
            Stop::StepLimit => {}
        }
    };
    session.gba.remove_watchpoint(&watchpoint);
    reason
}

/// `mem`/`vcount`/`irq`: a predicate checked in the core's own loop.
fn until_predicate(
    session: &mut Session,
    max: u32,
    mut predicate: impl FnMut(&Gba) -> bool,
) -> StopReason {
    let interrupted = session.interrupted.clone();
    let mut frames = 0u64;
    loop {
        match session.gba.run_until(u64::MAX, |gba| {
            predicate(gba) || interrupted.load(Ordering::Relaxed)
        }) {
            Stop::Condition => {
                return if interrupted.load(Ordering::Relaxed) {
                    StopReason::Interrupt
                } else {
                    StopReason::Until
                };
            }
            Stop::FrameDone => {
                frames += 1;
                if frames >= u64::from(max) {
                    return StopReason::Limit;
                }
            }
            Stop::Breakpoint(addr) => return StopReason::Break { addr },
            Stop::Watchpoint(hit) => return StopReason::Watch(hit),
            Stop::Stopped => return StopReason::Stopped,
            Stop::StepLimit => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitor::parse;
    use gba_core::state::{Button, Mode};

    const MOV_R0_1: u32 = 0xE3A0_0001; // mov r0, #1
    const B_SELF: u32 = 0xEAFF_FFFE; // b .
    const ENTRY: u32 = 0x0800_0000;

    fn rom(opcodes: &[u32]) -> Vec<u8> {
        opcodes.iter().flat_map(|op| op.to_le_bytes()).collect()
    }

    fn session(opcodes: &[u32]) -> Session {
        Session::new(Gba::new(rom(opcodes)))
    }

    fn run(session: &mut Session, line: &str) -> StopLine {
        execute(session, parse(line).unwrap())
            .unwrap()
            .stop
            .expect("a running command stops")
    }

    #[test]
    fn frame_runs_to_vblank() {
        let mut session = session(&[B_SELF]);
        let stop = run(&mut session, "frame 2");
        assert_eq!(stop.reason, StopReason::Done);
        assert_eq!(stop.frame, 2);
    }

    #[test]
    fn frame_stops_for_an_interrupt() {
        let mut session = session(&[B_SELF]);
        session.interrupted.store(true, Ordering::Relaxed);
        assert_eq!(run(&mut session, "frame 1").reason, StopReason::Interrupt);
    }

    #[test]
    fn until_pc_stops_at_the_instruction() {
        let mut session = session(&[MOV_R0_1, MOV_R0_1, B_SELF]);
        let target = ENTRY + 4;
        let stop = run(&mut session, &format!("until pc {target:#x}"));
        assert_eq!(stop.reason, StopReason::Until);
        assert_eq!(session.gba.cpu_state().pipeline.next_instruction, target);
    }

    #[test]
    fn until_vcount_reaches_the_line() {
        let mut session = session(&[B_SELF]);
        let stop = run(&mut session, "until vcount 50");
        assert_eq!(stop.reason, StopReason::Until);
        assert_eq!(session.gba.ppu_state().line, 50);
    }

    #[test]
    fn until_mem_and_irq() {
        let mut session = session(&[B_SELF]);
        // IE: timer 0, IME, timer 0 reload + start with IRQ.
        session.gba.poke16(0x0400_0200, 1 << 3);
        session.gba.poke16(0x0400_0208, 1);
        session.gba.poke16(0x0400_0100, 0xFF00);
        session.gba.poke16(0x0400_0102, 1 << 7 | 1 << 6);
        let stop = run(&mut session, "until mem16 0x04000208 == 1");
        assert_eq!(stop.reason, StopReason::Until, "already true: the first step satisfies it");

        let stop = run(&mut session, "until irq");
        assert_eq!(stop.reason, StopReason::Until);
        assert_eq!(session.gba.cpu_state().cpsr.mode, Mode::Irq);
    }

    #[test]
    fn until_limit_gives_up() {
        let mut session = session(&[B_SELF]);
        assert_eq!(run(&mut session, "until vcount 50 max 0").reason, StopReason::Limit);
    }

    #[test]
    fn keys_and_press() {
        let mut session = session(&[B_SELF]);
        execute(&mut session, parse("keys A B").unwrap()).unwrap();
        assert_eq!(
            (session.gba.keypad_state().held.contains(Button::A), session.gba.keypad_state().held.contains(Button::B)),
            (true, true)
        );
        execute(&mut session, parse("keys").unwrap()).unwrap();
        assert_eq!(session.gba.keypad_state().held, Keys::default());

        let stop = run(&mut session, "press A 1");
        assert_eq!(stop.reason, StopReason::Done);
        assert_eq!(session.gba.keypad_state().held, Keys::default(), "released");
    }

    #[test]
    fn help_prints_its_text() {
        let mut session = session(&[B_SELF]);
        let output = execute(&mut session, parse("help frame").unwrap()).unwrap();
        assert!(output.lines.iter().any(|line| line.contains("frame [n]")));
        assert_eq!(output.stop, None);
    }

    #[test]
    fn stop_line_text() {
        let mut session = session(&[B_SELF]);
        let stop = run(&mut session, "frame 1");
        assert!(stop.to_string().starts_with("stop done frame=1 cycle="));
    }
}
