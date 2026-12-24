//! Running a parsed monitor command against the machine. `execute` is the layer that turns a
//! `Monitor` into an `Output`, touching the `Gba` — the parser and the data types stay pure.
//! See `design/headless.md`.
#![allow(dead_code)]

use yagbae_core::audio::{Output as AudioOutput, Sample, Source};
use yagbae_core::state::{Keys, Size};
use yagbae_core::watch::{WatchKind, Watchpoint};
use yagbae_core::{Gba, Replay, crc32};

use crate::look;
use crate::monitor::{self, Condition, Monitor, Output, Refusal, StopLine, StopReason};
use crate::output;
use crate::session::{Halt, Session};

/// The WAV dump's output rate, and a queue that holds a frame's samples at any `SOUNDBIAS`
/// rate (the fastest, 262.144 kHz, yields ~4400 a frame).
const WAV_RATE: u32 = 48_000;
const WAV_QUEUE: usize = 8192;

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
        Monitor::Cpu => Ok(looked(look::cpu(&session.gba))),
        Monitor::Disasm { addr, count, state } => {
            Ok(looked(look::disasm(&session.gba, addr, count, state)))
        }
        Monitor::Device { device } => Ok(looked(look::device(&session.gba, device))),
        Monitor::Text { bg, offset } => match look::text(&session.gba, bg, offset) {
            Some(lines) => Ok(looked(lines)),
            None => Err(Refusal::new(format!("background {bg} isn't a text background in this mode"))),
        },
        Monitor::TimelineOn { capacity } => {
            session.gba.enable_timeline(capacity);
            Ok(Output {
                lines: Vec::new(),
                stop: None,
            })
        }
        Monitor::TimelineOff => {
            session.gba.disable_timeline();
            Ok(Output {
                lines: Vec::new(),
                stop: None,
            })
        }
        Monitor::TimelineTail { count, rings } => Ok(looked(look::timeline_tail(&session.gba, count, &rings))),
        Monitor::Shot { name } => output::shot(session, &name).map(|path| looked(vec![path])),
        Monitor::Wav { name, frames, solo } => wav(session, &name, frames, solo),
        Monitor::Save { name } => output::save(session, &name).map(|path| looked(vec![path])),
        Monitor::StateSave { slot } => {
            session.slots.insert(slot, session.gba.machine());
            Ok(Output {
                lines: Vec::new(),
                stop: None,
            })
        }
        Monitor::StateLoad { slot } => {
            let machine = session
                .slots
                .get(&slot)
                .cloned()
                .ok_or_else(|| Refusal::new(format!("no state saved in `{slot}`")))?;
            session.gba.restore(machine);
            Ok(Output {
                lines: Vec::new(),
                stop: None,
            })
        }
        Monitor::Replay { name } => replay(session, &name),
    }
}

/// `wav`: enable sound, run `frames` frames capturing the audio, and write it as a WAV. `solo`
/// renders one source (a stem) instead of the full mix.
fn wav(session: &mut Session, name: &str, frames: u32, solo: Option<Source>) -> Result<Output, Refusal> {
    let path = output::file_path(&session.dir, name, "wav")?;
    let consumer = session.gba.enable_audio(WAV_QUEUE);
    session.gba.solo(solo);
    let mut audio = AudioOutput::new(consumer, session.gba.audio_rate(), WAV_RATE);
    let mut samples: Vec<i16> = Vec::new();
    let mut scratch = vec![Sample::default(); 1024];
    let reason = capture(session, frames, &mut audio, &mut samples, &mut scratch);
    let dropped = session.gba.audio_dropped().unwrap_or(0);
    session.gba.solo(None);
    session.gba.disable_audio();
    output::wav(&path, WAV_RATE, &samples)?;
    let mut out = running(session, reason);
    out.lines.push(path.display().to_string());
    // The capture's transport health: how much the queue dropped (a full queue is crackle).
    out.lines.push(format!("audio: {} frames, {dropped} dropped", samples.len() / 2));
    Ok(out)
}

/// Run `frames` frames, draining the audio after each, stopping early like `frame`.
fn capture(session: &mut Session, frames: u32, audio: &mut AudioOutput, samples: &mut Vec<i16>, scratch: &mut [Sample]) -> StopReason {
    let mut done = 0;
    while done < frames {
        match Halt::of(session.run_until(u64::MAX, |_| false)) {
            Halt::Frame => done += 1,
            Halt::Break { addr } => return StopReason::Break { addr },
            Halt::Watch(hit) => return StopReason::Watch(hit),
            Halt::Stopped => return StopReason::Stopped,
            Halt::Condition => return StopReason::Interrupt,
            Halt::StepLimit => {}
        }
        // The DAC rate and bias can change mid-run (`SOUNDBIAS`); keep the conversion current.
        audio.set_dac_rate(session.gba.audio_rate());
        drain(audio, samples, scratch, session.gba.audio_bias());
    }
    StopReason::Done
}

/// Pull everything the queue has through the resampler into `samples`, interleaved.
fn drain(audio: &mut AudioOutput, samples: &mut Vec<i16>, scratch: &mut [Sample], bias: u16) {
    loop {
        let n = audio.fill(scratch);
        if n == 0 {
            return;
        }
        for sample in &scratch[..n] {
            samples.extend_from_slice(&sample.to_i16(bias));
        }
    }
}

fn help(command: Option<String>) -> Result<Output, Refusal> {
    let text = monitor::help(command.as_deref())?;
    Ok(Output {
        lines: text.lines().map(str::to_string).collect(),
        stop: None,
    })
}

/// `replay`: load the paired start state, then run the input log to the recording's end.
/// Breakpoints, watchpoints and interrupts still stop it; the stop line says where.
fn replay(session: &mut Session, name: &str) -> Result<Output, Refusal> {
    let replay_path = output::file_path(&session.dir, name, "replay")?;
    let state_path = output::file_path(&session.dir, name, "state")?;
    let text = String::from_utf8(output::read(&replay_path)?).map_err(|_| Refusal::new(format!("{} isn't UTF-8 text", replay_path.display())))?;
    let replay: Replay = text.parse().map_err(|error| Refusal::new(format!("{}: {error}", replay_path.display())))?;

    let state = output::read(&state_path)?;
    if crc32(&state) != replay.header.state_crc32 {
        return Err(Refusal::new(format!("{} isn't the state the replay was made against", state_path.display())));
    }
    session.gba.load_state(&state).map_err(|error| Refusal::new(format!("{}: {error}", state_path.display())))?;

    let target = replay.end.or_else(|| replay.log.changes().last().map(|change| change.cycle)).unwrap_or(0);
    session.gba.attach_input(replay.log);
    let reason = advance(session, u32::MAX, 0, None, move |gba| gba.cycles() >= target);
    Ok(running(session, if reason == StopReason::Until { StopReason::Done } else { reason }))
}

/// The `Output` for a command that only looked: its lines, and no stop line.
fn looked(lines: Vec<String>) -> Output {
    Output {
        lines,
        stop: None,
    }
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

fn keys(buttons: &[yagbae_core::state::Button]) -> Keys {
    buttons.iter().copied().collect()
}

/// Run `n` frames, stopping early on a breakpoint, watchpoint, Stop mode, or interrupt.
fn run_frames(session: &mut Session, n: u32) -> StopReason {
    let mut done = 0;
    while done < n {
        match Halt::of(session.run_until(u64::MAX, |_| false)) {
            Halt::Frame => done += 1,
            Halt::Break { addr } => return StopReason::Break { addr },
            Halt::Watch(hit) => return StopReason::Watch(hit),
            Halt::Stopped => return StopReason::Stopped,
            Halt::Condition => return StopReason::Interrupt,
            Halt::StepLimit => {}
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
        Condition::Pc(addr) => {
            session.gba.add_breakpoint(*addr);
            let reason = advance(session, max, 0, Some(*addr), |_| false);
            session.gba.remove_breakpoint(*addr);
            reason
        }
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
            advance(session, max, 0, None, move |gba| {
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
            advance(session, max, 0, None, move |gba| gba.ppu_state().line == line)
        }
        Condition::Irq => advance(session, max, 0, None, |gba| gba.took_interrupt()),
    }
}

/// The one runner for `until`: run, stopping on the condition — a predicate, a breakpoint at
/// `condition_break`, or `watch_hits` watchpoint hits (0 = any watchpoint is a real stop) — on
/// any other stop, or after `max` frames.
fn advance(
    session: &mut Session,
    max: u32,
    watch_hits: u32,
    condition_break: Option<u32>,
    mut condition: impl FnMut(&Gba) -> bool,
) -> StopReason {
    let mut frames = 0u64;
    let mut remaining = watch_hits;
    loop {
        match Halt::of(session.run_until(u64::MAX, &mut condition)) {
            Halt::Condition => {
                return if session.interrupted() {
                    StopReason::Interrupt
                } else {
                    StopReason::Until
                };
            }
            Halt::Break { addr } if condition_break == Some(addr) => return StopReason::Until,
            Halt::Break { addr } => return StopReason::Break { addr },
            Halt::Watch(hit) => {
                if remaining == 0 {
                    return StopReason::Watch(hit);
                }
                remaining -= 1;
                if remaining == 0 {
                    return StopReason::Until;
                }
            }
            Halt::Frame => {
                frames += 1;
                if frames >= u64::from(max) {
                    return StopReason::Limit;
                }
            }
            Halt::Stopped => return StopReason::Stopped,
            Halt::StepLimit => {}
        }
    }
}

/// `read`/`write <addr> count <n>`: a watchpoint, armed and counted down to the nth hit.
fn until_watch(session: &mut Session, addr: u32, kind: WatchKind, count: u32, max: u32) -> StopReason {
    let watchpoint = Watchpoint {
        range: addr..=addr,
        kind,
    };
    session.gba.add_watchpoint(watchpoint.clone());
    let reason = advance(session, max, count.max(1), None, |_| false);
    session.gba.remove_watchpoint(&watchpoint);
    reason
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitor::parse;
    use yagbae_core::state::{Button, Mode};
    use yagbae_core::{Header, InputLog};
    use std::sync::atomic::Ordering;

    const MOV_R0_1: u32 = 0xE3A0_0001; // mov r0, #1
    const B_SELF: u32 = 0xEAFF_FFFE; // b .
    const ENTRY: u32 = 0x0800_0000;

    fn rom(opcodes: &[u32]) -> Vec<u8> {
        opcodes.iter().flat_map(|op| op.to_le_bytes()).collect()
    }

    fn session(opcodes: &[u32]) -> Session {
        Session::new(Gba::new(rom(opcodes)), std::path::PathBuf::from("headless-out"))
    }

    fn run(session: &mut Session, line: &str) -> StopLine {
        execute(session, parse(line).unwrap())
            .unwrap()
            .stop
            .expect("a running command stops")
    }

    #[test]
    fn wav_writes_a_riff_file_of_captured_audio() {
        let dir = std::env::temp_dir().join(format!("yagbae-headless-wav-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // mov r0, #0x04000000; mov r1, #0x80; strh r1, [r0, #0x84]; b . (enable sound)
        let mut session = Session::new(Gba::new(rom(&[0xE3A0_0404, 0xE3A0_1080, 0xE1C0_18B4, 0xEAFF_FFFE])), dir.clone());
        let output = execute(&mut session, parse("wav clip 2").unwrap()).unwrap();
        let path = output.lines.iter().find(|line| line.ends_with("clip.wav")).expect("the path is printed");
        let bytes = std::fs::read(path).unwrap();
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        let data_len = u32::from_le_bytes(bytes[40..44].try_into().unwrap());
        assert!(data_len > 0, "captured some samples");
        let stats = output.lines.last().expect("the stats line is printed");
        assert!(stats.starts_with("audio: ") && stats.ends_with("0 dropped"), "{stats}");
        assert_eq!(output.stop.expect("a running command stops").reason, StopReason::Done);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn wav_solo_writes_a_stem() {
        let dir = std::env::temp_dir().join(format!("yagbae-headless-wav-solo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut session = Session::new(Gba::new(rom(&[0xE3A0_0404, 0xE3A0_1080, 0xE1C0_18B4, 0xEAFF_FFFE])), dir.clone());
        let output = execute(&mut session, parse("wav clip 2 solo ch1").unwrap()).unwrap();
        let path = output.lines.iter().find(|line| line.ends_with("clip.wav")).expect("the path is printed");
        assert!(std::fs::metadata(path).is_ok(), "the stem was written");
        std::fs::remove_dir_all(&dir).ok();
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
    fn looking_commands_print_lines() {
        let mut session = session(&[B_SELF]);
        let cpu = execute(&mut session, parse("cpu").unwrap()).unwrap();
        assert!(cpu.lines.iter().any(|line| line.starts_with("banks.user.r8:")));
        let disasm = execute(&mut session, parse("disasm 0x08000000 1 arm").unwrap()).unwrap();
        assert!(disasm.lines[0].starts_with("0x08000000: eafffffe "));
        let device = execute(&mut session, parse("device ppu").unwrap()).unwrap();
        assert!(device.lines.iter().any(|line| line.starts_with("line:")));
    }

    #[test]
    fn text_prints_a_text_backgrounds_characters() {
        let mut session = session(&[B_SELF]);
        session.gba.poke16(0x0400_0000, 0); // mode 0
        session.gba.poke16(0x0400_0008, 0); // BG0: character base 0, screen base 0
        session.gba.poke16(0x0600_0000, 0x0041); // tile 0x41, 'A' with the default offset 32
        let output = execute(&mut session, parse("text 0").unwrap()).unwrap();
        assert_eq!(output.lines.len(), 20);
        assert_eq!(output.lines[0].chars().count(), 30);
        assert!(output.lines[0].starts_with('A'), "{:?}", output.lines[0]);
        session.gba.poke16(0x0400_0000, 2); // mode 2: no text backgrounds
        assert!(execute(&mut session, parse("text 0").unwrap()).is_err());
    }

    #[test]
    fn timeline_records_filters_and_clears() {
        let mut session = session(&[B_SELF]);
        assert!(execute(&mut session, parse("timeline").unwrap()).unwrap().lines.is_empty(), "off: nothing");
        execute(&mut session, parse("timeline on").unwrap()).unwrap();
        run(&mut session, "frame 1");
        let steps = execute(&mut session, parse("timeline 5 steps").unwrap()).unwrap();
        assert!(!steps.lines.is_empty(), "CPU steps were recorded");
        assert!(steps.lines.iter().all(|line| line.contains("cpu")), "{:?}", steps.lines);
        assert!(execute(&mut session, parse("timeline 5 backup").unwrap()).unwrap().lines.is_empty());
        execute(&mut session, parse("timeline off").unwrap()).unwrap();
        assert!(execute(&mut session, parse("timeline").unwrap()).unwrap().lines.is_empty());
    }

    #[test]
    fn shot_and_save_write_into_the_session_directory() {
        let dir = std::env::temp_dir().join(format!("yagbae-headless-exec-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut session = Session::new(Gba::new(rom(&[B_SELF])), dir.clone());
        let shot = execute(&mut session, parse("shot frame").unwrap()).unwrap();
        assert!(shot.lines[0].ends_with("frame.png"), "{}", shot.lines[0]);
        assert!(std::fs::metadata(&shot.lines[0]).is_ok(), "the file was written");
        assert!(execute(&mut session, parse("save cool").unwrap()).is_err(), "this ROM has no backup");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn replay_loads_the_state_and_runs_the_log_to_its_end() {
        let dir = std::env::temp_dir().join(format!("yagbae-headless-replay-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut session = Session::new(Gba::new(rom(&[B_SELF])), dir.clone());

        // A pair as the frontend would write it: a captured state and a log from its cycle.
        let state = session.gba.save_state();
        let start = session.gba.cycles();
        let mut log = InputLog::new();
        log.record(start, yagbae_core::state::Keys::default());
        let replay = Replay { header: Header { rom_crc32: 0, game_code: None, state_crc32: crc32(&state) }, end: Some(start + 10_000), log };
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("run.replay"), replay.to_string()).unwrap();
        std::fs::write(dir.join("run.state"), &state).unwrap();

        let output = execute(&mut session, parse("replay run").unwrap()).unwrap();
        assert_eq!(output.stop.expect("a running command stops").reason, StopReason::Done);
        assert!(session.gba.cycles() >= start + 10_000, "ran to the recording's end");

        // A state that isn't the one the replay was made against is refused.
        std::fs::write(dir.join("run.state"), b"not the state").unwrap();
        assert!(execute(&mut session, parse("replay run").unwrap()).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn stop_line_text() {
        let mut session = session(&[B_SELF]);
        let stop = run(&mut session, "frame 1");
        assert!(stop.to_string().starts_with("stop done frame=1 cycle="));
    }

    #[test]
    fn state_save_and_load_restore_the_machine() {
        let mut session = session(&[B_SELF]);
        run(&mut session, "frame 2");
        execute(&mut session, parse("state save before").unwrap()).unwrap();
        let before = session.gba.cpu_state();
        let cycles = session.gba.cycles();

        run(&mut session, "frame 5");
        assert_ne!(session.gba.cycles(), cycles, "it moved on");

        execute(&mut session, parse("state load before").unwrap()).unwrap();
        assert_eq!(session.gba.cpu_state(), before, "the machine is back");
        assert_eq!(session.gba.cycles(), cycles);

        assert!(execute(&mut session, parse("state load nope").unwrap()).is_err(), "an unknown slot is refused");
    }
}
