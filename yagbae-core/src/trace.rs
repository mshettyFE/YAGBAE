//! Tracing: recent history, kept in bounded ring buffers that can be switched on and off at any
//! time.
//!
//! Each kind of history has its own ring, so a noisy kind (IO polling, DMA) can't push out a
//! quiet one (events). A sequence number shared across the rings records the order entries
//! actually happened in, and reading merges the rings by it. See `design/debugging.md`,
//! "Tracing".

use std::collections::VecDeque;
use std::fmt;

use crate::bits::bit;
use crate::cpu::disassemble;
use crate::state::{Event, Keys, Psr, Size};

/// A bounded history: once full, recording a new entry drops the oldest.
#[derive(Clone, Debug)]
pub(crate) struct Ring<T> {
    entries: VecDeque<T>,
    capacity: usize,
}

impl<T> Ring<T> {
    /// An empty ring holding at most `capacity` entries. Panics if `capacity` is 0.
    pub fn new(capacity: usize) -> Ring<T> {
        assert!(capacity > 0, "a trace needs room for at least one entry");
        Ring { entries: VecDeque::with_capacity(capacity), capacity }
    }

    pub fn record(&mut self, entry: T) {
        if self.entries.len() == self.capacity {
            self.entries.pop_front();
        }
        self.entries.push_back(entry);
    }

    /// The entries, oldest first.
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.entries.iter()
    }
}

/// Storage: one ring's entry, with that ring's own payload type `K` (each ring holds one kind,
/// so no tag is needed). `TimelineEntry` is the same shape for the merged view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Record<K> {
    /// place in shared order
    seq: u64,
    /// When it happened
    time: u64,
    /// What the data is
    what: K,
}

/// The hardware side's history: one ring per kind, and the counter they share.
#[derive(Clone, Debug)]
pub(crate) struct Timeline {
    /// effective shared uuid generator
    next_seq: u64,
    events: Ring<Record<Event>>,
    io: Ring<Record<IoAccess>>,
    /// What the CPU did each step.
    steps: Ring<Record<CpuStep>>,
    /// Each DMA unit.
    dma: Ring<Record<DmaStep>>,
    /// Each change in the keys held, as the host set them.
    input: Ring<Record<Keys>>,
    /// What the cartridge's backup chip was told to do.
    backup: Ring<Record<BackupCommand>>,
}

impl Timeline {
    /// Empty rings, each sized as `capacity` says.
    pub fn new(capacity: TimelineCapacity) -> Timeline {
        Timeline {
            next_seq: 0,
            events: Ring::new(capacity.events),
            io: Ring::new(capacity.io),
            steps: Ring::new(capacity.steps),
            dma: Ring::new(capacity.dma),
            input: Ring::new(capacity.input),
            backup: Ring::new(capacity.backup),
        }
    }

    /// A scheduler event was handled. `time` is when it was due.
    pub fn event(&mut self, time: u64, event: Event) {
        record(&mut self.next_seq, &mut self.events, time, event);
    }

    /// A bus master accessed an IO register. `time` is when the access started.
    pub fn io(&mut self, time: u64, access: IoAccess) {
        record(&mut self.next_seq, &mut self.io, time, access);
    }

    /// The CPU is about to run one step. Recorded before the step, so its IO accesses and the
    /// events after it follow it in the merged order.
    pub fn step(&mut self, time: u64, step: CpuStep) {
        record(&mut self.next_seq, &mut self.steps, time, step);
    }

    /// A DMA unit is about to move. Recorded before it, like a CPU step, so its IO accesses
    /// follow it.
    pub fn dma(&mut self, time: u64, step: DmaStep) {
        record(&mut self.next_seq, &mut self.dma, time, step);
    }

    /// The host changed the keys held: `held` from now on. Recorded only on a change, so a
    /// frontend setting the same keys every frame adds nothing.
    pub fn input(&mut self, time: u64, held: Keys) {
        record(&mut self.next_seq, &mut self.input, time, held);
    }

    /// The game's access completed a backup command (or one that went nowhere). `time` is when
    /// the access started.
    pub fn backup(&mut self, time: u64, command: BackupCommand) {
        record(&mut self.next_seq, &mut self.backup, time, command);
    }

    /// Every ring's entries, merged into the order they happened in, oldest first.
    pub fn merged(&self) -> Vec<TimelineEntry> {
        let mut entries: Vec<TimelineEntry> = public(&self.events)
            .chain(public(&self.io))
            .chain(public(&self.steps))
            .chain(public(&self.dma))
            .chain(public(&self.input))
            .chain(public(&self.backup))
            .collect();
        entries.sort_by_key(|entry| entry.seq);
        entries
    }

    /// The merged history as text: a header naming each ring's coverage (the cycle its oldest
    /// entry reaches back to), then one `Display` line per entry, oldest first by the shared
    /// sequence number. For a failure report or a dump file.
    pub fn dump(&self) -> String {
        let entries = self.merged();
        if entries.is_empty() {
            return "# timeline: empty\n".to_string();
        }
        let (first, last) = (entries[0].time, entries[entries.len() - 1].time);
        let coverage: Vec<String> =
            TimelineRing::ALL.iter().filter_map(|ring| self.coverage(*ring).map(|time| format!("{} from {time}", ring.name()))).collect();
        let mut out = format!("# timeline: {} entries, cycles {first}..{last}\n", entries.len());
        out.push_str(&format!("# coverage: {}\n", coverage.join(", ")));
        for entry in &entries {
            out.push_str(&format!("{entry}\n"));
        }
        out
    }

    /// The cycle `ring`'s oldest entry reaches back to, or `None` when the ring is empty. Rings
    /// cover different spans, so a merged dump has to say where each one starts.
    fn coverage(&self, ring: TimelineRing) -> Option<u64> {
        let oldest = match ring {
            TimelineRing::Events => oldest(&self.events),
            TimelineRing::Io => oldest(&self.io),
            TimelineRing::Steps => oldest(&self.steps),
            TimelineRing::Dma => oldest(&self.dma),
            TimelineRing::Input => oldest(&self.input),
            TimelineRing::Backup => oldest(&self.backup),
        };
        oldest.map(|(_, time)| time)
    }
}

/// How many entries each of the timeline's rings keeps. Separate because the kinds differ so
/// much in volume: events are ~2 per scanline, a game polling `DISPSTAT` makes an IO access
/// every ~10 cycles, the CPU steps every few cycles, and a DMA moves a unit every few cycles
/// while it runs (up to 64K units in one transfer), the keys held change a few times a
/// second at most, and the backup chip sees a burst when the game saves (a byte at a time for
/// SRAM and Flash) and nothing otherwise. Each must be at least 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimelineCapacity {
    pub events: usize,
    pub io: usize,
    pub steps: usize,
    pub dma: usize,
    pub input: usize,
    pub backup: usize,
}

impl TimelineCapacity {
    /// The same capacity for every ring.
    pub const fn all(capacity: usize) -> TimelineCapacity {
        TimelineCapacity { events: capacity, io: capacity, steps: capacity, dma: capacity, input: capacity, backup: capacity }
    }

    /// This ring's capacity.
    pub fn get(self, ring: TimelineRing) -> usize {
        match ring {
            TimelineRing::Events => self.events,
            TimelineRing::Io => self.io,
            TimelineRing::Steps => self.steps,
            TimelineRing::Dma => self.dma,
            TimelineRing::Input => self.input,
            TimelineRing::Backup => self.backup,
        }
    }

    /// Set one ring's capacity.
    pub fn set(&mut self, ring: TimelineRing, capacity: usize) {
        match ring {
            TimelineRing::Events => self.events = capacity,
            TimelineRing::Io => self.io = capacity,
            TimelineRing::Steps => self.steps = capacity,
            TimelineRing::Dma => self.dma = capacity,
            TimelineRing::Input => self.input = capacity,
            TimelineRing::Backup => self.backup = capacity,
        }
    }
}

/// About 9 frames of events (456 per frame), 64K IO accesses (a couple of frames of a polling
/// loop, much longer for most code), 64K CPU steps (a fraction of a frame: the last stretch of
/// code, which is what "how did it get here?" needs), 64K DMA units (the largest transfer),
/// 1024 input changes (minutes of play), and 256K backup commands (a whole 128 KB Flash save
/// written byte by byte, twice).
impl Default for TimelineCapacity {
    fn default() -> TimelineCapacity {
        TimelineCapacity { events: 4096, io: 65536, steps: 65536, dma: 65536, input: 1024, backup: 262_144 }
    }
}

/// Stamp `what` with the next sequence number and `time`, into `ring`. Takes the counter and
/// the ring separately (not `&mut Timeline`) so it works for any of the timeline's rings.
fn record<K>(next_seq: &mut u64, ring: &mut Ring<Record<K>>, time: u64, what: K) {
    ring.record(Record { seq: *next_seq, time, what });
    *next_seq += 1;
}

/// The ring's oldest record (its front), as `(seq, time)`.
fn oldest<K>(ring: &Ring<Record<K>>) -> Option<(u64, u64)> {
    ring.iter().next().map(|record| (record.seq, record.time))
}

/// A ring's entries as public timeline entries.
fn public<K: Copy + Into<TimelineKind>>(ring: &Ring<Record<K>>) -> impl Iterator<Item = TimelineEntry> + '_ {
    ring.iter().map(|record| TimelineEntry { seq: record.seq, time: record.time, kind: record.what.into() })
}

/// One thing that happened on the hardware side: an entry of the merged view. Unlike a ring's
/// `Record<K>`, one type for every kind (the payload is the `TimelineKind` enum), so entries from
/// different rings can share one ordered list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimelineEntry {
    /// Its place in the order things happened, across every kind. Counts from when tracing was
    /// switched on.
    pub seq: u64,
    /// When it happened, in cycles since power-on. For events, the time they were due (they're
    /// handled at the next sync point, at or after it).
    pub time: u64,
    pub kind: TimelineKind,
}

/// A timeline ring, without the payload: which of the six histories an entry belongs to, and
/// which `TimelineCapacity` field sizes it. `TimelineKind` says what happened (and carries the
/// payload); this says only where it goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TimelineRing {
    Events,
    Io,
    Steps,
    Dma,
    Input,
    Backup,
}

impl TimelineRing {
    /// Every ring, in the order the monitor's `events io steps dma input backup` names them.
    pub const ALL: [TimelineRing; 6] =
        [TimelineRing::Events, TimelineRing::Io, TimelineRing::Steps, TimelineRing::Dma, TimelineRing::Input, TimelineRing::Backup];

    /// The ring's name: `events`, `io`, `steps`, `dma`, `input`, `backup`.
    pub const fn name(self) -> &'static str {
        match self {
            TimelineRing::Events => "events",
            TimelineRing::Io => "io",
            TimelineRing::Steps => "steps",
            TimelineRing::Dma => "dma",
            TimelineRing::Input => "input",
            TimelineRing::Backup => "backup",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimelineKind {
    /// A scheduler event was handled.
    Event(Event),
    /// A bus master read or wrote an IO register.
    Io(IoAccess),
    /// The CPU ran one step.
    Cpu(CpuStep),
    /// A DMA channel moved one unit.
    Dma(DmaStep),
    /// The host changed the keys held (`Gba::set_keys`): these, from now on.
    Input(Keys),
    /// The game's access to the backup chip completed a command (or went nowhere).
    Backup(BackupCommand),
}

impl TimelineKind {
    /// Which ring this entry came from (and so which `TimelineCapacity` field sizes it).
    pub fn ring(self) -> TimelineRing {
        match self {
            TimelineKind::Event(_) => TimelineRing::Events,
            TimelineKind::Io(_) => TimelineRing::Io,
            TimelineKind::Cpu(_) => TimelineRing::Steps,
            TimelineKind::Dma(_) => TimelineRing::Dma,
            TimelineKind::Input(_) => TimelineRing::Input,
            TimelineKind::Backup(_) => TimelineRing::Backup,
        }
    }
}

impl From<Event> for TimelineKind {
    fn from(event: Event) -> TimelineKind {
        TimelineKind::Event(event)
    }
}

impl From<IoAccess> for TimelineKind {
    fn from(access: IoAccess) -> TimelineKind {
        TimelineKind::Io(access)
    }
}

impl From<CpuStep> for TimelineKind {
    fn from(step: CpuStep) -> TimelineKind {
        TimelineKind::Cpu(step)
    }
}

impl From<DmaStep> for TimelineKind {
    fn from(step: DmaStep) -> TimelineKind {
        TimelineKind::Dma(step)
    }
}

impl From<BackupCommand> for TimelineKind {
    fn from(command: BackupCommand) -> TimelineKind {
        TimelineKind::Backup(command)
    }
}

impl From<Keys> for TimelineKind {
    fn from(held: Keys) -> TimelineKind {
        TimelineKind::Input(held)
    }
}

/// One CPU step, as it began. The opcode is kept raw and decoded only when looked at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CpuStep {
    pub kind: StepKind,
    /// Where the instruction is.
    pub address: u32,
    /// The instruction's raw bits (a THUMB opcode in the low halfword).
    pub opcode: u32,
    /// The CPSR before the step: ARM or THUMB (needed to decode the opcode), the flags (whether a
    /// conditional instruction ran), the mode.
    pub cpsr: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepKind {
    /// The instruction at `address` ran (or failed its condition).
    Instruction,
    /// The step took an IRQ instead: the instruction at `address` didn't run; it's where the
    /// handler returns to.
    Interrupt,
    /// The CPU is halted (`HALTCNT`): time passed to the next event, and nothing ran.
    /// `address` is the instruction it will run on waking.
    Halted,
}

/// One DMA unit, as it began: a read at `source`, then a write at `destination`. The value moved
/// isn't kept (it's only known mid-unit); an IO entry shows it when either end is a register.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DmaStep {
    /// 0–3.
    pub channel: usize,
    /// Aligned to `size`, as the bus is reached.
    pub source: u32,
    /// Aligned to `size`.
    pub destination: u32,
    /// Halfword or word.
    pub size: Size,
}

/// One access to the IO block, as the program made it: one entry per byte, halfword or word
/// access (not per register touched). Debugger peeks and pokes aren't recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IoAccess {
    pub direction: IoDirection,
    /// Offset into the IO block (`0x0400_0000`), aligned to `size`.
    pub offset: u32,
    pub size: Size,
    /// What was read, or written.
    pub value: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IoDirection {
    Read,
    Write,
}

/// What a game's access to the backup chip did: a command completed, or a write that went
/// nowhere. The steps on the way (Flash's unlock writes, EEPROM's bits) aren't entries; the
/// command they make is. Offsets are in the chip (Flash: across its banks).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackupCommand {
    /// A write to the save area (`0x0E00_0000`) with no chip to take it: no backup detected
    /// (no ID string in the ROM), and none given. The usual reason saves don't work.
    NoChip {
        offset: u32,
        value: u8,
    },
    /// A byte written to SRAM.
    SramWrite {
        offset: u32,
        value: u8,
    },
    /// Flash's ID mode switched on (reads at 0 and 1 show the chip's ID) or off.
    FlashIdMode {
        on: bool,
    },
    /// A byte written to Flash: `value` written, `stored` what the byte holds after (a write
    /// can only clear bits, so they differ if the byte wasn't erased first).
    FlashWrite {
        offset: u32,
        value: u8,
        stored: u8,
    },
    /// A 4 KB sector erased: `offset` its first byte.
    FlashEraseSector {
        offset: u32,
    },
    FlashEraseChip,
    /// The 64 KB bank the save area shows (128 KB chips).
    FlashBank {
        bank: u8,
    },
    /// A write to Flash that no command expects (a broken unlock sequence, data written as if to
    /// SRAM): ignored.
    FlashUnexpected {
        offset: u32,
        value: u8,
    },
    /// An EEPROM read request ran: the block's 64 bits are being read out.
    EepromRead {
        block: u16,
    },
    /// An EEPROM write ran: the block's 8 bytes stored.
    EepromWrite {
        block: u16,
    },
    /// Bits written to EEPROM that weren't a command (the length, the start bits, or the other
    /// address width than the first command's): ignored.
    EepromInvalid {
        bits: u16,
    },
}

impl BackupCommand {
    /// Whether it changed what the chip holds (what a save file would).
    pub fn changes_save(self) -> bool {
        matches!(
            self,
            BackupCommand::SramWrite { .. }
                | BackupCommand::FlashWrite { .. }
                | BackupCommand::FlashEraseSector { .. }
                | BackupCommand::FlashEraseChip
                | BackupCommand::EepromWrite { .. }
        )
    }
}

impl fmt::Display for BackupCommand {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match *self {
            BackupCommand::NoChip { offset, value } => write!(f, "no chip: write {value:#04x} at {offset:#07x} ignored"),
            BackupCommand::SramWrite { offset, value } => write!(f, "sram write {offset:#07x} = {value:#04x}"),
            BackupCommand::FlashIdMode { on } => write!(f, "flash id mode {}", if on { "on" } else { "off" }),
            BackupCommand::FlashWrite { offset, value, stored } if value == stored => write!(f, "flash write {offset:#07x} = {value:#04x}"),
            BackupCommand::FlashWrite { offset, value, stored } => {
                write!(f, "flash write {offset:#07x} = {value:#04x}, stored {stored:#04x} (not erased first)")
            }
            BackupCommand::FlashEraseSector { offset } => write!(f, "flash erase sector {offset:#07x}"),
            BackupCommand::FlashEraseChip => write!(f, "flash erase chip"),
            BackupCommand::FlashBank { bank } => write!(f, "flash bank {bank}"),
            BackupCommand::FlashUnexpected { offset, value } => write!(f, "flash: write {value:#04x} at {offset:#06x} no command expects, ignored"),
            BackupCommand::EepromRead { block } => write!(f, "eeprom read block {block:#05x}"),
            BackupCommand::EepromWrite { block } => write!(f, "eeprom write block {block:#05x}"),
            BackupCommand::EepromInvalid { bits } => write!(f, "eeprom: {bits} bits that aren't a command, ignored"),
        }
    }
}

/// One line per entry: the time, then what happened.
impl fmt::Display for TimelineEntry {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self.kind {
            TimelineKind::Event(event) => write!(f, "{:>12}  event {event:?}", self.time),
            TimelineKind::Io(IoAccess { direction, offset, size, value }) => {
                let digits = 2 * size.bytes() as usize;
                let verb = match direction {
                    IoDirection::Read => "read ",
                    IoDirection::Write => "write",
                };
                write!(f, "{:>12}  io {verb} {:#010x} = {value:#0width$x}", self.time, 0x0400_0000 + offset, width = digits + 2)
            }
            TimelineKind::Cpu(CpuStep { kind, address, opcode, cpsr }) => {
                let thumb = bit(cpsr, 5); // the T bit
                let (state, hex) = if thumb { ("thumb", format!("    {:04x}", opcode & 0xFFFF)) } else { ("arm  ", format!("{opcode:08x}")) };
                let text = disassemble(address, opcode, thumb);
                let note = match kind {
                    StepKind::Instruction => "",
                    StepKind::Interrupt => "  IRQ taken instead",
                    StepKind::Halted => "  halted until the next event",
                };
                // Decoded (`nZCv Ift sys`); raw if the mode bits aren't a mode.
                let psr = Psr::try_from_bits(cpsr).map_or_else(|| format!("{cpsr:08x}"), |psr| psr.to_string());
                write!(f, "{:>12}  cpu {state} {address:#010x}  {hex}  {text:<40} cpsr {psr}{note}", self.time)
            }
            TimelineKind::Dma(DmaStep { channel, source, destination, size }) => {
                let unit = match size {
                    Size::Word => "word",
                    _ => "half",
                };
                write!(f, "{:>12}  dma{channel} {unit} {source:#010x} -> {destination:#010x}", self.time)
            }
            TimelineKind::Input(held) => write!(f, "{:>12}  input held {held}", self.time),
            TimelineKind::Backup(command) => write!(f, "{:>12}  backup {command}", self.time),
        }
    }
}

#[cfg(test)]
mod tests;
