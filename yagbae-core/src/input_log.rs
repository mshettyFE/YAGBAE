//! Input logs: the GBA buttons held at each change, stamped by emulated cycle.
//!
//! An input log is the input side of a run: the host applies a held-button set, and the machine is
//! deterministic, so the same start plus the same changes give the same run. Changes are
//! stamped with `Gba::cycles`, so a change can land mid-frame (a game polling `KEYINPUT`, the
//! keypad IRQ).
//!
//! [`Gba::attach_input`](crate::Gba::attach_input) attaches a log to a console; the run loop
//! applies each change as it reaches the change's cycle, so `run`, `run_frame`, `run_until` and
//! `step` all replay it, and a breakpoint or watchpoint still stops the run.

use std::fmt;
use std::str::FromStr;

use crate::state::{Keys, KeysError};

/// One input change: the buttons held from `cycle` on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputChange {
    /// Cycles since power-on when the host applied it (`Gba::cycles`).
    pub cycle: u64,
    /// The buttons held from then on (`Gba::set_keys`).
    pub buttons: Keys,
}

/// The buttons held at each change, from a known start (power on or savestate).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InputLog {
    changes: Vec<InputChange>,
}

impl InputLog {
    pub fn new() -> InputLog {
        InputLog::default()
    }

    /// The changes, oldest first.
    pub fn changes(&self) -> &[InputChange] {
        &self.changes
    }

    /// Record `buttons` as held from `cycle` on. A repeat of the current set is dropped, so a
    /// held set is one change, however long it lasts.
    pub fn record(&mut self, cycle: u64, buttons: Keys) {
        if self.changes.last().is_some_and(|last| last.buttons == buttons) {
            return;
        }
        self.changes.push(InputChange { cycle, buttons });
    }

    /// A copy of the log from `cycle` on: the latest change at or before `cycle` (the set held
    /// then) and every change after it. What a bug report's trailing window needs, so a replay can
    /// start at an anchor without the whole session.
    pub fn since(&self, cycle: u64) -> InputLog {
        let start = self.last_at_or_before(cycle).unwrap_or(0);
        InputLog { changes: self.changes[start..].to_vec() }
    }

    /// Drop changes before the last one at or before `before`, so the log stays bounded to the
    /// window a report keeps. The kept first change still establishes the set held at `before`.
    pub fn trim(&mut self, before: u64) {
        if let Some(start) = self.last_at_or_before(before) {
            self.changes.drain(..start);
        }
    }

    /// The index of the last change at or before `cycle`, if any.
    fn last_at_or_before(&self, cycle: u64) -> Option<usize> {
        self.changes.iter().rposition(|change| change.cycle <= cycle)
    }
}

/// The log's body: one `[+]<cycles> <buttons>` line per change, oldest first. The first line
/// is an absolute cycle; the rest are gaps, so the file stays small. A header (before `---`) is
/// ignored by [`InputLog::from_str`] and belongs to the file the runner reads, not this log.
impl fmt::Display for InputLog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut previous: Option<u64> = None;
        let mut lines = Vec::with_capacity(self.changes.len());
        for change in &self.changes {
            let stamp = match previous {
                None => change.cycle.to_string(),
                Some(previous) => format!("+{}", change.cycle - previous),
            };
            lines.push(format!("{stamp} {}", change.buttons));
            previous = Some(change.cycle);
        }
        f.write_str(&lines.join("\n"))
    }
}

/// Why an input log couldn't be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputLogError {
    /// A body line isn't `[+]<cycles> <buttons>`.
    Line(String),
    /// A cycles stamp isn't a number.
    Cycles(String),
    /// A `+gap` line has no earlier change to measure from.
    NoPreviousChange,
    /// A cycle count overflowed.
    Overflow,
    /// The held-buttons word isn't `A+B` or `-`.
    Buttons(KeysError),
}

impl fmt::Display for InputLogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InputLogError::Line(line) => write!(f, "`{line}`: expected `<cycles> <buttons>`"),
            InputLogError::Cycles(text) => write!(f, "`{text}` is not a cycle count"),
            InputLogError::NoPreviousChange => f.write_str("a `+gap` with no change before it"),
            InputLogError::Overflow => f.write_str("a cycle count overflowed"),
            InputLogError::Buttons(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for InputLogError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            InputLogError::Buttons(error) => Some(error),
            _ => None,
        }
    }
}

impl FromStr for InputLog {
    type Err = InputLogError;

    fn from_str(text: &str) -> Result<InputLog, InputLogError> {
        let lines: Vec<&str> = text.lines().collect();
        // A file has a header, then `---`, then the body; a bare log is all body.
        let start = lines.iter().position(|line| line.trim() == "---").map_or(0, |at| at + 1);
        let mut changes = Vec::new();
        let mut previous: Option<u64> = None;
        for line in &lines[start..] {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let (stamp, held) = line
                .split_once(char::is_whitespace)
                .ok_or_else(|| InputLogError::Line(line.to_string()))?;
            let cycle = match stamp.strip_prefix('+') {
                Some(gap) => {
                    let base = previous.ok_or(InputLogError::NoPreviousChange)?;
                    base.checked_add(parse_cycles(gap)?).ok_or(InputLogError::Overflow)?
                }
                None => parse_cycles(stamp)?,
            };
            let buttons = held.trim().parse::<Keys>().map_err(InputLogError::Buttons)?;
            changes.push(InputChange { cycle, buttons });
            previous = Some(cycle);
        }
        Ok(InputLog { changes })
    }
}

fn parse_cycles(text: &str) -> Result<u64, InputLogError> {
    text.parse().map_err(|_| InputLogError::Cycles(text.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Button;

    const ROM: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/roms/thumb.gba"));

    fn keys(buttons: &[Button]) -> Keys {
        buttons.iter().copied().collect()
    }

    #[test]
    fn text_round_trip() {
        let mut log = InputLog::new();
        log.record(0, Keys::default());
        log.record(280_896, keys(&[Button::A]));
        log.record(280_912, keys(&[Button::A, Button::B]));
        log.record(842_688, Keys::default());
        let text = log.to_string();
        assert_eq!(
            text,
            "0 -\n+280896 A\n+16 A+B\n+561776 -",
            "gaps since the previous change, the first line absolute"
        );
        assert_eq!(text.parse::<InputLog>().unwrap(), log);
    }

    /// `since` starts at the change that establishes the set held at the cycle, then everything
    /// after it.
    #[test]
    fn since_keeps_the_set_held_at_the_cycle() {
        let mut log = InputLog::new();
        log.record(0, Keys::default());
        log.record(100, keys(&[Button::A]));
        log.record(200, keys(&[Button::B]));
        log.record(300, keys(&[Button::A, Button::B]));
        assert_eq!(
            log.since(250).changes(),
            &[InputChange { cycle: 200, buttons: keys(&[Button::B]) }, InputChange { cycle: 300, buttons: keys(&[Button::A, Button::B]) }],
            "B is held at 250, then A+B"
        );
    }

    /// `trim` drops all but the change at the bound, so the set held there is still known.
    #[test]
    fn trim_drops_all_but_the_change_at_the_bound() {
        let mut log = InputLog::new();
        log.record(0, Keys::default());
        log.record(100, keys(&[Button::A]));
        log.record(200, keys(&[Button::B]));
        log.trim(150);
        assert_eq!(log.changes(), &[InputChange { cycle: 100, buttons: keys(&[Button::A]) }, InputChange { cycle: 200, buttons: keys(&[Button::B]) }]);
    }

    /// The console keeps its live input history, and `input_since` slices it from an anchor.
    #[test]
    fn the_console_records_its_input_history() {
        use crate::gba::Gba;
        let mut gba = Gba::new(ROM.to_vec());
        gba.set_keys(Keys::default());
        gba.run(20_000);
        let at = gba.cycles();
        gba.set_keys(keys(&[Button::A]));
        gba.run(20_000);
        gba.set_keys(Keys::default());
        let since = gba.input_since(at);
        assert_eq!(since.changes().first().map(|change| change.buttons), Some(keys(&[Button::A])), "the set held at the anchor");
        assert_eq!(since.changes().len(), 2, "A, then released");
        gba.trim_history(at);
        assert_eq!(gba.history().changes().first().map(|change| change.buttons), Some(keys(&[Button::A])), "trimmed to the anchor's change");
    }

    /// A held set is one change, however many frames it spans.
    #[test]
    fn a_repeat_is_dropped() {
        let mut log = InputLog::new();
        log.record(0, Keys::default());
        log.record(100, keys(&[Button::A]));
        log.record(200, keys(&[Button::A]));
        assert_eq!(log.changes().len(), 2);
    }

    /// Parsing ignores the header the runner's file wraps around the log.
    #[test]
    fn the_header_is_ignored() {
        let text = "rom crc32=12345678 code=BPEE\nbios built-in crc32=9abcdef0\n---\n0 -\n+280896 A\n";
        let log: InputLog = text.parse().unwrap();
        assert_eq!(log.changes(), &[InputChange { cycle: 0, buttons: Keys::default() }, InputChange { cycle: 280_896, buttons: keys(&[Button::A]) }]);
    }

    /// Attaching a log and running reproduces the recorded run, including a change mid-frame.
    #[test]
    fn attached_input_reproduces_the_run() {
        use crate::gba::{Gba, Stop};

        let mut recorded = Gba::new(ROM.to_vec());
        let mut log = InputLog::new();
        log.record(recorded.cycles(), Keys::default());
        recorded.set_keys(Keys::default());
        recorded.run(20_000);
        log.record(recorded.cycles(), keys(&[Button::A]));
        recorded.set_keys(keys(&[Button::A]));
        recorded.run(20_000);
        log.record(recorded.cycles(), Keys::default());
        recorded.set_keys(Keys::default());
        let end = recorded.cycles();
        let expected = recorded.save_state();

        let mut replayed = Gba::new(ROM.to_vec());
        replayed.attach_input(log);
        // Run to the recorded end; a frame boundary just sends us back around.
        while replayed.cycles() < end {
            match replayed.run_until(u64::MAX, |gba| gba.cycles() >= end) {
                Stop::Condition | Stop::Stopped => break,
                _ => {}
            }
        }
        assert_eq!(replayed.cycles(), end, "same cycle reached");
        assert_eq!(replayed.keypad_state().held, Keys::default(), "the last change applied");
        assert_eq!(replayed.save_state(), expected, "the machine is the recorded one");
    }

    /// A breakpoint stops an attached replay (it isn't run through), and as the run keeps going
    /// the attached changes are still applied at their cycles.
    #[test]
    fn a_breakpoint_stops_an_attached_replay_but_input_keeps_applying() {
        use crate::gba::{Gba, Stop};

        const ENTRY: u32 = 0x0800_0000;
        const B_SELF: u32 = 0xEAFF_FFFE; // b .
        let rom: Vec<u8> = [0xE3A0_0001u32, B_SELF].iter().flat_map(|op| op.to_le_bytes()).collect();

        let mut gba = Gba::new(rom);
        gba.attach_input("0 -\n+20000 A".parse().unwrap());
        gba.add_breakpoint(ENTRY + 4);

        let mut applied = false;
        for _ in 0..100_000 {
            assert_eq!(gba.run_until(u64::MAX, |_| false), Stop::Breakpoint(ENTRY + 4), "the breakpoint is honored, not run through");
            if gba.keypad_state().held == keys(&[Button::A]) {
                applied = true;
                break;
            }
        }
        assert!(applied, "the attached change applied while stopping at the breakpoint");
    }
}
