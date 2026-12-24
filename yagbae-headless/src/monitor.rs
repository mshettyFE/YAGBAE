//! The monitor commands: the value types (`Monitor`, `Output`, …) a command line becomes and
//! what running one produces, and the parser (`parse`) that reads a line into a `Monitor`.
//! Running a command against the `Gba` is the next layer.
#![allow(dead_code)]

use yagbae_core::audio::Source;
use yagbae_core::profile::AccessKind;
use yagbae_core::state::{Button, Size};
use yagbae_core::trace::{TimelineCapacity, TimelineRing};
use yagbae_core::watch::{Master, WatchHit};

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
    /// `wav`: run frames and capture the audio to a file, optionally a single source (a stem).
    Wav {
        name: String,
        frames: u32,
        solo: Option<Source>,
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
    /// `replay`.
    Replay {
        name: String,
    },
}

/// A device whose snapshot `device` prints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    Ppu,
    Apu,
    Irq,
    Timers,
    Dma,
    Keypad,
    Sched,
    Waits,
    Backup,
}

impl Device {
    /// The device a `device` argument names, if any.
    pub fn from_name(word: &str) -> Option<Device> {
        Some(match word {
            "ppu" => Device::Ppu,
            "apu" => Device::Apu,
            "irq" => Device::Irq,
            "timers" => Device::Timers,
            "dma" => Device::Dma,
            "keypad" => Device::Keypad,
            "sched" => Device::Sched,
            "waits" => Device::Waits,
            "backup" => Device::Backup,
            _ => return None,
        })
    }
}

/// ARM or THUMB, for `disasm`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstructionSet {
    Arm,
    Thumb,
}

impl InstructionSet {
    /// The instruction set `arm` or `thumb` names, if either.
    pub fn from_name(word: &str) -> Option<InstructionSet> {
        Some(match word {
            "arm" => InstructionSet::Arm,
            "thumb" => InstructionSet::Thumb,
            _ => return None,
        })
    }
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

/// `stop <reason> frame=<n> cycle=<n> pc=0x<pc>`, the last line a running command prints.
impl std::fmt::Display for StopLine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "stop ")?;
        match self.reason {
            StopReason::Done => write!(f, "done")?,
            StopReason::Break { addr } => write!(f, "break {addr:#x}")?,
            StopReason::Watch(hit) => {
                let direction = match hit.access.kind {
                    AccessKind::Read => 'r',
                    _ => 'w',
                };
                write!(
                    f,
                    "watch {direction} {} {:#x} = {:#x} by ",
                    hit.access.size.bytes(),
                    hit.access.address,
                    hit.value,
                )?;
                match hit.by {
                    Master::Cpu { pc } => write!(f, "cpu pc={pc:#x}")?,
                    Master::Dma { channel } => write!(f, "dma{channel}")?,
                }
            }
            StopReason::Until => write!(f, "until")?,
            StopReason::Limit => write!(f, "limit")?,
            StopReason::Interrupt => write!(f, "interrupt")?,
            StopReason::Stopped => write!(f, "stopped")?,
        }
        write!(f, " frame={} cycle={} pc={:#x}", self.frame, self.cycle, self.pc)
    }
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

// ---------------------------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------------------------

/// A cursor over the words after a command's name. Each command consumes what it expects;
/// `finish` refuses anything left over, so a typo isn't silently ignored.
pub struct Args<'a> {
    words: Vec<&'a str>,
    at: usize,
}

impl<'a> Args<'a> {
    pub fn new(words: Vec<&'a str>) -> Self {
        Self { words, at: 0 }
    }

    pub fn peek(&self) -> Option<&'a str> {
        self.words.get(self.at).copied()
    }

    pub fn next_word(&mut self) -> Option<&'a str> {
        let word = self.peek();
        if word.is_some() {
            self.at += 1;
        }
        word
    }

    /// Refuse if any words are left over.
    pub fn finish(&self) -> Result<(), Refusal> {
        match self.peek() {
            None => Ok(()),
            Some(word) => Err(Refusal::new(format!("unexpected `{word}`"))),
        }
    }

    /// An address or other small number.
    pub fn address(&mut self) -> Result<u32, Refusal> {
        self.number_u32()
    }

    pub fn number_u32(&mut self) -> Result<u32, Refusal> {
        let word = self
            .next_word()
            .ok_or_else(|| Refusal::new("expected a number"))?;
        let number = parse_number(word)?;
        u32::try_from(number).map_err(|_| Refusal::new(format!("`{word}` is out of range")))
    }

    /// The optional `count <n>` following an address in `read`/`write` conditions, default 1.
    pub fn optional_count(&mut self) -> Result<u32, Refusal> {
        if self.peek() == Some("count") {
            self.next_word();
            self.number_u32()
        } else {
            Ok(1)
        }
    }
}

/// Decimal, or `0x` hex (unlike RSP's bare hex).
fn parse_number(token: &str) -> Result<u64, Refusal> {
    let (digits, radix) = match token.strip_prefix("0x").or_else(|| token.strip_prefix("0X")) {
        Some(hex) => (hex, 16),
        None => (token, 10),
    };
    if digits.is_empty() {
        return Err(Refusal::new(format!("`{token}` is not a number")));
    }
    u64::from_str_radix(digits, radix).map_err(|_| Refusal::new(format!("`{token}` is not a number")))
}

fn is_number(token: &str) -> bool {
    parse_number(token).is_ok()
}

fn parse_button(word: &str) -> Result<Button, Refusal> {
    Button::from_name(word).ok_or_else(|| Refusal::new(format!("unknown button `{word}`")))
}

fn parse_timeline_ring(word: &str) -> Result<TimelineRing, Refusal> {
    TimelineRing::ALL
        .into_iter()
        .find(|ring| ring.name() == word)
        .ok_or_else(|| Refusal::new(format!("unknown timeline kind `{word}`")))
}

impl Condition {
    /// A `until` condition: a keyword fixes how many operands follow it.
    fn parse(args: &mut Args) -> Result<Condition, Refusal> {
        let kind = args
            .next_word()
            .ok_or_else(|| Refusal::new("expected a condition"))?;
        match kind {
            "pc" => Ok(Condition::Pc(args.address()?)),
            "read" => {
                let addr = args.address()?;
                let count = args.optional_count()?;
                Ok(Condition::Read { addr, count })
            }
            "write" => {
                let addr = args.address()?;
                let count = args.optional_count()?;
                Ok(Condition::Write { addr, count })
            }
            "mem8" | "mem16" | "mem32" => {
                let size = match kind {
                    "mem8" => Size::Byte,
                    "mem16" => Size::Half,
                    _ => Size::Word,
                };
                let addr = args.address()?;
                let operator = args
                    .next_word()
                    .ok_or_else(|| Refusal::new("expected `==` or `!=`"))?;
                let equal = match operator {
                    "==" => true,
                    "!=" => false,
                    _ => {
                        return Err(Refusal::new(format!(
                            "expected `==` or `!=`, got `{operator}`"
                        )));
                    }
                };
                let value = args.number_u32()?;
                Ok(Condition::Mem {
                    size,
                    addr,
                    equal,
                    value,
                })
            }
            "vcount" => {
                let line = args.number_u32()?;
                let line =
                    u16::try_from(line).map_err(|_| Refusal::new("scanline out of range"))?;
                Ok(Condition::Vcount(line))
            }
            "irq" => Ok(Condition::Irq),
            _ => Err(Refusal::new(format!("unknown condition `{kind}`"))),
        }
    }
}

// Each command: its parser, summary, full help and example, together.
mod help {
    use super::*;
    pub const SUMMARY: &str = "list the commands, or describe one";
    pub const HELP: &str = "\
help [<command>]

With no argument, list every command: its name, then a one-line description. With a command
name, print that command's syntax, arguments with their defaults, output, and an example.";
    pub const EXAMPLE: &str = "help frame";
    pub fn parse(args: &mut Args) -> Result<Monitor, Refusal> {
        Ok(Monitor::Help {
            command: args.next_word().map(str::to_string),
        })
    }
}

mod frame {
    use super::*;
    pub const SUMMARY: &str = "run n frames (1), to the start of VBlank each";
    pub const HELP: &str = "\
frame [n]

Run `n` frames (default 1), stopping at the start of VBlank each. Ends with a stop line.";
    pub const EXAMPLE: &str = "frame 3";
    pub fn parse(args: &mut Args) -> Result<Monitor, Refusal> {
        let n = match args.peek() {
            Some(_) => args.number_u32()?,
            None => 1,
        };
        Ok(Monitor::Frame { n })
    }
}

mod until {
    use super::*;
    pub const SUMMARY: &str = "run until a condition holds, at most max frames (600)";
    pub const HELP: &str = "\
until <condition> [max <frames>]

Run until <condition> holds, at most `max` frames (default 600). Ends with a stop line.

Conditions:
  pc <addr>                              the next instruction is at <addr>
  read <addr> [count <n>]                the nth read touching <addr> (1)
  write <addr> [count <n>]               the nth write touching <addr>
  mem8|mem16|mem32 <addr> ==|!= <value>  memory compares so (read with peek)
  vcount <line>                          the PPU is on scanline <line>
  irq                                    the CPU has taken an interrupt";
    pub const EXAMPLE: &str = "until pc 0x08000100";
    pub fn parse(args: &mut Args) -> Result<Monitor, Refusal> {
        let condition = Condition::parse(args)?;
        let max = if args.peek() == Some("max") {
            args.next_word();
            args.number_u32()?
        } else {
            600
        };
        Ok(Monitor::Until { condition, max })
    }
}

mod keys {
    use super::*;
    pub const SUMMARY: &str = "hold exactly these buttons from now on; none releases all";
    pub const HELP: &str = "\
keys [<button>...]

Hold exactly these buttons from now on; with no buttons, release all. Does not run the machine.
Buttons: A B L R Start Select Up Down Left Right";
    pub const EXAMPLE: &str = "keys A";
    pub fn parse(args: &mut Args) -> Result<Monitor, Refusal> {
        let mut buttons = Vec::new();
        while let Some(word) = args.next_word() {
            for part in word.split('+') {
                buttons.push(parse_button(part)?);
            }
        }
        Ok(Monitor::Keys { buttons })
    }
}

mod press {
    use super::*;
    pub const SUMMARY: &str = "tap buttons for n frames (2), release, settle for 2 more";
    pub const HELP: &str = "\
press <button>[+<button>...] [n]

Hold these buttons for `n` frames (default 2), release them, then run 2 more frames for the
release to settle. Ends with a stop line.

Sugar for: keys <buttons>; frame n; keys; frame 2.";
    pub const EXAMPLE: &str = "press A";
    pub fn parse(args: &mut Args) -> Result<Monitor, Refusal> {
        let word = args
            .next_word()
            .ok_or_else(|| Refusal::new("press needs a button"))?;
        let mut buttons = Vec::new();
        for part in word.split('+') {
            buttons.push(parse_button(part)?);
        }
        let frames = match args.peek() {
            Some(_) => args.number_u32()?,
            None => 2,
        };
        Ok(Monitor::Press { buttons, frames })
    }
}

mod cpu {
    use super::*;
    pub const SUMMARY: &str = "the registers RSP's ARM layout leaves out";
    pub const HELP: &str = "\
cpu

Print everything RSP's ARM register layout leaves out: the banked registers, every mode's spsr,
and the pipeline.";
    pub const EXAMPLE: &str = "cpu";
    pub fn parse(args: &mut Args) -> Result<Monitor, Refusal> {
        let _ = args;
        Ok(Monitor::Cpu)
    }
}

mod disasm {
    use super::*;
    pub const SUMMARY: &str = "disassemble n instructions (1) at an address";
    pub const HELP: &str = "\
disasm <addr> [n] [arm|thumb]

Disassemble `n` instructions (default 1) from <addr>, one per line as
`0x<addr>: <opcode> <text>`. Without `arm`/`thumb`, use the CPU's current state.";
    pub const EXAMPLE: &str = "disasm 0x08000100 4 arm";
    pub fn parse(args: &mut Args) -> Result<Monitor, Refusal> {
        let addr = args.address()?;
        let count = match args.peek() {
            None => 1,
            Some(word) if InstructionSet::from_name(word).is_some() => 1,
            Some(_) => args.number_u32()?,
        };
        let state = match args.peek().and_then(InstructionSet::from_name) {
            Some(state) => {
                args.next_word();
                Some(state)
            }
            None => None,
        };
        Ok(Monitor::Disasm { addr, count, state })
    }
}

mod device {
    use super::*;
    pub const SUMMARY: &str = "a device's snapshot, one field per line";
    pub const HELP: &str = "\
device <name>

Print the device's snapshot, one field per line as `path: value` (`timers[0].reload: 0xFFFF`).
Names: ppu apu irq timers dma keypad sched waits backup";
    pub const EXAMPLE: &str = "device ppu";
    pub fn parse(args: &mut Args) -> Result<Monitor, Refusal> {
        let name = args
            .next_word()
            .ok_or_else(|| Refusal::new("device needs a name"))?;
        Device::from_name(name)
            .map(|device| Monitor::Device { device })
            .ok_or_else(|| Refusal::new(format!("unknown device `{name}`")))
    }
}

mod text {
    use super::*;
    pub const SUMMARY: &str = "the on-screen text of a background, as text";
    pub const HELP: &str = "\
text <bg> [offset <n>]

Decode the text background <bg> (0-3) through its ASCII font and print the visible 30x20
characters. `offset` is the tile index of ASCII space (default 32). A non-text-mode background
is refused.";
    pub const EXAMPLE: &str = "text 1 offset 32";
    pub fn parse(args: &mut Args) -> Result<Monitor, Refusal> {
        let bg = args.number_u32()?;
        let bg = match u8::try_from(bg) {
            Ok(bg) if bg <= 3 => bg,
            _ => return Err(Refusal::new("background must be 0-3")),
        };
        let offset = if args.peek() == Some("offset") {
            args.next_word();
            let offset = args.number_u32()?;
            u8::try_from(offset).map_err(|_| Refusal::new("offset out of range"))?
        } else {
            32
        };
        Ok(Monitor::Text { bg, offset })
    }
}

mod shot {
    use super::*;
    pub const SUMMARY: &str = "write the current frame as a PNG";
    pub const HELP: &str = "\
shot <name>

Write the current frame as PNG to `<dir>/<name>.png` and print the path, where `<dir>` is the
`--dir` directory. The name is a bare file name: no `/`, no `..`.";
    pub const EXAMPLE: &str = "shot frame";
    pub fn parse(args: &mut Args) -> Result<Monitor, Refusal> {
        let name = args
            .next_word()
            .ok_or_else(|| Refusal::new("shot needs a name"))?;
        Ok(Monitor::Shot {
            name: name.to_string(),
        })
    }
}

mod wav {
    use super::*;
    /// Frames run with no argument, and the cap (about one second, and one minute).
    pub const DEFAULT_FRAMES: u32 = 60;
    pub const MAX_FRAMES: u32 = 3600;
    pub const SUMMARY: &str = "run frames and write the audio to a WAV";
    pub const HELP: &str = "\
wav <name> [frames] [solo <source>]

Enable sound, run `frames` frames (default 60, at most 3600), and write the audio to
`<dir>/<name>.wav` as stereo 16-bit PCM at 48000 Hz, where `<dir>` is the `--dir` directory.
`solo` renders only one source (a *stem*): `ch1`-`ch4` for the PSG channels, `a` or `b` for the
Direct Sound FIFOs; without it, the full mix. The name is a bare file name: no `/`, no `..`.
Ends with a stop line.";
    pub const EXAMPLE: &str = "wav clip 120";
    pub fn parse(args: &mut Args) -> Result<Monitor, Refusal> {
        let name = args.next_word().ok_or_else(|| Refusal::new("wav needs a name"))?.to_string();
        let frames = match args.peek() {
            None => DEFAULT_FRAMES,
            Some(word) if is_number(word) => args.number_u32()?,
            Some(_) => DEFAULT_FRAMES, // the next word is `solo`
        };
        if frames > MAX_FRAMES {
            return Err(Refusal::new(format!("at most {MAX_FRAMES} frames")));
        }
        let solo = if args.peek() == Some("solo") {
            args.next_word();
            Some(parse_source(args.next_word().ok_or_else(|| Refusal::new("solo needs a source"))?)?)
        } else {
            None
        };
        Ok(Monitor::Wav { name, frames, solo })
    }
}

/// The source a `wav`'s `solo` names: `ch1`-`ch4`, `a` or `b`.
fn parse_source(word: &str) -> Result<Source, Refusal> {
    Ok(match word {
        "ch1" => Source::Psg(0),
        "ch2" => Source::Psg(1),
        "ch3" => Source::Psg(2),
        "ch4" => Source::Psg(3),
        "a" => Source::Fifo(0),
        "b" => Source::Fifo(1),
        _ => return Err(Refusal::new(format!("unknown source `{word}` (ch1-ch4, a, b)"))),
    })
}

mod timeline {
    use super::*;
    pub const SUMMARY: &str = "record, stop, or print the timeline";
    pub const HELP: &str = "\
timeline on [<kind>=<n>...]
timeline off
timeline [n] [<kind>...]

`on` starts recording, with a ring size per kind (the core's defaults: events 4096, io 65536,
steps 65536, dma 65536, input 1024, backup 262144):
events, io, steps, dma, input, backup.
`off` stops and discards.
With neither, print the last `n` entries (default 32), oldest first, optionally only these
kinds, one per line.";
    pub const EXAMPLE: &str = "timeline on events=1024";
    pub fn parse(args: &mut Args) -> Result<Monitor, Refusal> {
        match args.peek() {
            Some("on") => {
                args.next_word();
                Ok(Monitor::TimelineOn {
                    capacity: parse_sizes(args)?,
                })
            }
            Some("off") => {
                args.next_word();
                Ok(Monitor::TimelineOff)
            }
            _ => {
                let count = match args.peek() {
                    Some(word) if is_number(word) => args.number_u32()? as usize,
                    _ => 32,
                };
                let mut rings = Vec::new();
                while let Some(word) = args.next_word() {
                    rings.push(parse_timeline_ring(word)?);
                }
                Ok(Monitor::TimelineTail { count, rings })
            }
        }
    }

    fn parse_sizes(args: &mut Args) -> Result<TimelineCapacity, Refusal> {
        let mut capacity = TimelineCapacity::default();
        while let Some(word) = args.next_word() {
            let (ring, size) = word
                .split_once('=')
                .ok_or_else(|| Refusal::new(format!("expected `<kind>=<n>`, got `{word}`")))?;
            let ring = parse_timeline_ring(ring)?;
            let size = parse_number(size)?;
            let size = usize::try_from(size).map_err(|_| Refusal::new("ring size out of range"))?;
            capacity.set(ring, size);
        }
        Ok(capacity)
    }
}

mod state {
    use super::*;
    pub const SUMMARY: &str = "save or load a whole-machine snapshot in memory";
    pub const HELP: &str = "\
state save <slot>
state load <slot>

Save or load a snapshot of the whole machine, in memory. Slots are names, and last for the
session.";
    pub const EXAMPLE: &str = "state save before";
    pub fn parse(args: &mut Args) -> Result<Monitor, Refusal> {
        let operation = args
            .next_word()
            .ok_or_else(|| Refusal::new("state needs `save` or `load`"))?;
        let slot = args
            .next_word()
            .ok_or_else(|| Refusal::new("state needs a slot"))?
            .to_string();
        match operation {
            "save" => Ok(Monitor::StateSave { slot }),
            "load" => Ok(Monitor::StateLoad { slot }),
            _ => Err(Refusal::new(format!(
                "state takes `save` or `load`, not `{operation}`"
            ))),
        }
    }
}

mod save {
    use super::*;
    pub const SUMMARY: &str = "write the cartridge backup to a .sav file";
    pub const HELP: &str = "\
save <name>

Write the backup's contents to `<dir>/<name>.sav` and print the path, where `<dir>` is the
`--dir` directory. The name is a bare file name: no `/`, no `..`.";
    pub const EXAMPLE: &str = "save cool";
    pub fn parse(args: &mut Args) -> Result<Monitor, Refusal> {
        let name = args
            .next_word()
            .ok_or_else(|| Refusal::new("save needs a name"))?
            .to_string();
        Ok(Monitor::Save { name })
    }
}

mod replay {
    use super::*;
    pub const SUMMARY: &str = "replay a recorded input log";
    pub const HELP: &str = "\
replay <name>

Replay the recording `<dir>/<name>.replay`, where `<dir>` is the `--dir` directory: load the
paired start state `<dir>/<name>.state` (checked against the replay's `state crc32=`), then run
the machine to each recorded change's cycle, apply its buttons, and carry on to the recording's
end. The name is a bare file name: no `/`, no `..`. Ends with a stop line.";
    pub const EXAMPLE: &str = "replay run";
    pub fn parse(args: &mut Args) -> Result<Monitor, Refusal> {
        let name = args
            .next_word()
            .ok_or_else(|| Refusal::new("replay needs a name"))?
            .to_string();
        Ok(Monitor::Replay { name })
    }
}

// ---------------------------------------------------------------------------------------------
// The command table
// ---------------------------------------------------------------------------------------------

/// One entry in the command table: how to name it, describe it, and parse it.
pub struct Spec {
    pub name: &'static str,
    pub summary: &'static str,
    pub help: &'static str,
    pub example: &'static str,
    pub parse: fn(&mut Args) -> Result<Monitor, Refusal>,
}

pub static COMMANDS: &[Spec] = &[
    Spec {
        name: "help",
        summary: help::SUMMARY,
        help: help::HELP,
        example: help::EXAMPLE,
        parse: help::parse,
    },
    Spec {
        name: "frame",
        summary: frame::SUMMARY,
        help: frame::HELP,
        example: frame::EXAMPLE,
        parse: frame::parse,
    },
    Spec {
        name: "until",
        summary: until::SUMMARY,
        help: until::HELP,
        example: until::EXAMPLE,
        parse: until::parse,
    },
    Spec {
        name: "keys",
        summary: keys::SUMMARY,
        help: keys::HELP,
        example: keys::EXAMPLE,
        parse: keys::parse,
    },
    Spec {
        name: "press",
        summary: press::SUMMARY,
        help: press::HELP,
        example: press::EXAMPLE,
        parse: press::parse,
    },
    Spec {
        name: "cpu",
        summary: cpu::SUMMARY,
        help: cpu::HELP,
        example: cpu::EXAMPLE,
        parse: cpu::parse,
    },
    Spec {
        name: "disasm",
        summary: disasm::SUMMARY,
        help: disasm::HELP,
        example: disasm::EXAMPLE,
        parse: disasm::parse,
    },
    Spec {
        name: "device",
        summary: device::SUMMARY,
        help: device::HELP,
        example: device::EXAMPLE,
        parse: device::parse,
    },
    Spec {
        name: "text",
        summary: text::SUMMARY,
        help: text::HELP,
        example: text::EXAMPLE,
        parse: text::parse,
    },
    Spec {
        name: "shot",
        summary: shot::SUMMARY,
        help: shot::HELP,
        example: shot::EXAMPLE,
        parse: shot::parse,
    },
    Spec {
        name: "wav",
        summary: wav::SUMMARY,
        help: wav::HELP,
        example: wav::EXAMPLE,
        parse: wav::parse,
    },
    Spec {
        name: "timeline",
        summary: timeline::SUMMARY,
        help: timeline::HELP,
        example: timeline::EXAMPLE,
        parse: timeline::parse,
    },
    Spec {
        name: "state",
        summary: state::SUMMARY,
        help: state::HELP,
        example: state::EXAMPLE,
        parse: state::parse,
    },
    Spec {
        name: "save",
        summary: save::SUMMARY,
        help: save::HELP,
        example: save::EXAMPLE,
        parse: save::parse,
    },
    Spec {
        name: "replay",
        summary: replay::SUMMARY,
        help: replay::HELP,
        example: replay::EXAMPLE,
        parse: replay::parse,
    },
];

fn find(name: &str) -> Option<&'static Spec> {
    COMMANDS.iter().find(|spec| spec.name == name)
}

/// Parse a monitor command line: the first word picks the `Spec`, which parses the rest.
pub fn parse(input: &str) -> Result<Monitor, Refusal> {
    let mut words = input.split_whitespace();
    let name = words.next().ok_or_else(|| Refusal::new("empty command"))?;
    let spec = find(name).ok_or_else(|| Refusal::new(format!("unknown command `{name}`")))?;
    let mut args = Args::new(words.collect());
    let command = (spec.parse)(&mut args)?;
    args.finish()?;
    Ok(command)
}

/// `help` with no command lists every command; with one, its full text.
pub fn help(command: Option<&str>) -> Result<String, Refusal> {
    match command {
        None => {
            let mut out = String::from("commands:\n");
            for spec in COMMANDS {
                out.push_str(&format!("  {:<10} {}\n", spec.name, spec.summary));
            }
            Ok(out)
        }
        Some(name) => {
            let spec = find(name).ok_or_else(|| Refusal::new(format!("unknown command `{name}`")))?;
            Ok(format!("{}\n\nexample: {}", spec.help, spec.example))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_has_help_and_example() {
        for spec in COMMANDS {
            assert!(!spec.summary.trim().is_empty(), "{}: no summary", spec.name);
            assert!(!spec.help.trim().is_empty(), "{}: no help", spec.name);
            assert!(!spec.example.trim().is_empty(), "{}: no example", spec.name);
        }
    }

    #[test]
    fn every_command_parses_its_example() {
        for spec in COMMANDS {
            if let Err(refusal) = parse(spec.example) {
                panic!("{}: example `{}` failed: {refusal}", spec.name, spec.example);
            }
        }
    }

    #[test]
    fn command_names_are_unique() {
        for (at, spec) in COMMANDS.iter().enumerate() {
            for other in &COMMANDS[at + 1..] {
                assert_ne!(spec.name, other.name, "duplicate command `{}`", spec.name);
            }
        }
    }

    #[test]
    fn help_lists_every_command() {
        let text = help(None).unwrap();
        for spec in COMMANDS {
            assert!(text.contains(spec.name), "help is missing `{}`", spec.name);
        }
    }

    #[test]
    fn help_for_one_command_is_its_own_text() {
        assert!(help(Some("frame")).unwrap().contains("frame [n]"));
    }

    #[test]
    fn unknown_command_is_refused() {
        assert!(parse("frobnicate").is_err());
        assert!(help(Some("frobnicate")).is_err());
    }

    #[test]
    fn leftovers_are_refused() {
        assert!(parse("frame 3 extra").is_err());
        assert!(parse("cpu 1").is_err());
    }

    #[test]
    fn until_conditions_and_max() {
        assert_eq!(
            parse("until read 0x04000004 count 2 max 10").unwrap(),
            Monitor::Until {
                condition: Condition::Read {
                    addr: 0x0400_0004,
                    count: 2,
                },
                max: 10,
            }
        );
        assert_eq!(
            parse("until mem16 0x04000208 == 0").unwrap(),
            Monitor::Until {
                condition: Condition::Mem {
                    size: Size::Half,
                    addr: 0x0400_0208,
                    equal: true,
                    value: 0,
                },
                max: 600,
            }
        );
        assert_eq!(
            parse("until irq").unwrap(),
            Monitor::Until {
                condition: Condition::Irq,
                max: 600,
            }
        );
    }

    #[test]
    fn device_and_state_names() {
        for name in ["ppu", "apu", "irq", "timers", "dma", "keypad", "sched", "waits", "backup"] {
            assert!(parse(&format!("device {name}")).is_ok(), "{name}");
        }
        assert_eq!(InstructionSet::from_name("arm"), Some(InstructionSet::Arm));
        assert_eq!(InstructionSet::from_name("thumb"), Some(InstructionSet::Thumb));
        assert_eq!(InstructionSet::from_name("x86"), None);
        assert_eq!(Device::from_name("gpu"), None);
    }

    #[test]
    fn input_commands() {
        assert_eq!(
            parse("keys A B").unwrap(),
            Monitor::Keys {
                buttons: vec![Button::A, Button::B],
            }
        );
        assert_eq!(
            parse("press Up+A 1").unwrap(),
            Monitor::Press {
                buttons: vec![Button::Up, Button::A],
                frames: 1,
            }
        );
    }

    #[test]
    fn wav_solo_names_a_source() {
        assert_eq!(
            parse("wav clip 120 solo ch1").unwrap(),
            Monitor::Wav { name: "clip".into(), frames: 120, solo: Some(Source::Psg(0)) }
        );
        assert_eq!(
            parse("wav clip solo b").unwrap(),
            Monitor::Wav { name: "clip".into(), frames: 60, solo: Some(Source::Fifo(1)) }
        );
        assert_eq!(
            parse("wav clip").unwrap(),
            Monitor::Wav { name: "clip".into(), frames: 60, solo: None }
        );
        assert!(parse("wav clip 120 solo ch9").is_err());
    }

    #[test]
    fn timeline_forms() {
        let mut capacity = TimelineCapacity::default();
        capacity.set(TimelineRing::Events, 1024);
        assert_eq!(
            parse("timeline on events=1024").unwrap(),
            Monitor::TimelineOn { capacity }
        );
        assert_eq!(parse("timeline off").unwrap(), Monitor::TimelineOff);
        assert_eq!(
            parse("timeline 8 events io").unwrap(),
            Monitor::TimelineTail {
                count: 8,
                rings: vec![TimelineRing::Events, TimelineRing::Io],
            }
        );
        assert_eq!(
            parse("timeline").unwrap(),
            Monitor::TimelineTail {
                count: 32,
                rings: vec![],
            }
        );
    }
}
