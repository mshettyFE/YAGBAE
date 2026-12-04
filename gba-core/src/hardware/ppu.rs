//! The PPU's timing: scanlines and the blanking periods, driven by the scheduler.
//!
//! Two events per line, scheduled at line start: `HBlankStart` at dot 960 and `LineEnd` at dot 1232.
//! They also trigger DMA: HBlank start on the visible lines, and VBlank start.
//!
//! `DISPSTAT` bits: 0 VBlank flag, 1 HBlank flag, 2 VCount match flag (read-only, from the
//! PPU's state); 3–5 interrupt enables for those three; 8–15 the line to match (LYC).
//! `VCOUNT` (read-only) is the current line.
//!
//! Every LCD register is stored by `registers` (`DISPSTAT`'s writable bits included): reads and
//! writes only, nothing drawn yet. This file adds what comes from the timing: `DISPSTAT`'s
//! flags and `VCOUNT`.
//!
//! Values from GBATEK ("LCD I/O Display Status"). TODO: rendering.

use super::clocked::{Clocked, Signals};
use super::dma::StartTiming;
use super::interrupts::Interrupt;
use super::io::ByteMask;
use super::scheduler::Scheduler;
use crate::bus::Width;
use crate::field::Field;
use crate::state::PpuState;
use registers::LcdRegisters;
use video_memory::VideoMemory;
pub use video_memory::Region;

mod compositor;
mod frame;
mod registers;
mod video_memory;
pub use registers::{LCD_FIRST, LCD_LAST};

/// IO offsets of the PPU's registers.
pub const DISPSTAT: u32 = 0x004;
pub const VCOUNT: u32 = 0x006;

/// `DISPSTAT` bits.
const VBLANK_FLAG: Field<u16> = Field::bit(0);
const HBLANK_FLAG: Field<u16> = Field::bit(1);
const VCOUNT_FLAG: Field<u16> = Field::bit(2);
const VBLANK_IRQ: Field<u16> = Field::bit(3);
const HBLANK_IRQ: Field<u16> = Field::bit(4);
const VCOUNT_IRQ: Field<u16> = Field::bit(5);
/// The line to match (LYC).
const LYC: Field<u16> = Field::new(8, 8);
/// The bits software can write: the interrupt enables and LYC.
const DISPSTAT_WRITABLE: u16 = VBLANK_IRQ.mask() | HBLANK_IRQ.mask() | VCOUNT_IRQ.mask() | LYC.mask();

pub const DOTS_PER_LINE: u32 = 1232;
pub const HBLANK_START_DOT: u32 = 960;
pub const LINES_PER_FRAME: u16 = 228;
pub const VBLANK_START_LINE: u16 = 160;
/// VBlank's last line: VBlank is over again on line 227.
pub const VBLANK_END_LINE: u16 = 226;

/// The PPU's events.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PpuEvent {
    /// The PPU reaches dot 960 of a line.
    HBlankStart,
    /// The PPU reaches the end of a line (dot 1232).
    LineEnd,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ppu {
    /// The current line, 0..228 (what `VCOUNT` will read).
    vcount: u16,
    hblank: bool,
    vblank: bool,
    /// Set on entering VBlank; taken by the frame loop.
    frame_done: bool,
    /// Polling mode only: the dot within the line, counted cycle by cycle.
    dot: u32,
    /// The LCD registers as written, `DISPSTAT`'s enables and LYC included.
    lcd: LcdRegisters,
    /// Palette RAM, VRAM and OAM.
    video: VideoMemory,
}

impl Ppu {
    pub fn vcount(&self) -> u16 {
        self.vcount
    }

    pub fn in_hblank(&self) -> bool {
        self.hblank
    }

    pub fn in_vblank(&self) -> bool {
        self.vblank
    }

    /// Whether the current line is the one `DISPSTAT` asks to match.
    pub fn vcount_matches(&self) -> bool {
        self.vcount == LYC.get(self.dispstat_control())
    }

    /// The PPU's timing and `DISPSTAT`, for snapshots.
    pub fn state(&self) -> PpuState {
        PpuState {
            line: self.vcount,
            hblank: self.hblank,
            vblank: self.vblank,
            dispstat: self.read(DISPSTAT),
            vblank_irq: self.irq_enabled(VBLANK_IRQ),
            hblank_irq: self.irq_enabled(HBLANK_IRQ),
            vcount_irq: self.irq_enabled(VCOUNT_IRQ),
            match_line: LYC.get(self.dispstat_control()),
            line_matches: self.vcount_matches(),
        }
    }

    /// Read the LCD register at IO `offset`.
    pub fn read(&self, offset: u32) -> u16 {
        match offset {
            DISPSTAT => {
                self.lcd.read(DISPSTAT)
                    | VBLANK_FLAG.put_flag(self.vblank)
                    | HBLANK_FLAG.put_flag(self.hblank)
                    | VCOUNT_FLAG.put_flag(self.vcount_matches())
            }
            VCOUNT => self.vcount,
            _ => self.lcd.read(offset),
        }
    }

    /// Write the LCD register at IO `offset`. `DISPSTAT`'s flags and `VCOUNT` are read-only
    /// (`registers`' layout says so). `from_bios`: the CPU is running BIOS code (see
    /// `registers`, `DISPCNT`).
    pub fn write(&mut self, offset: u32, value: u16, mask: ByteMask, from_bios: bool) {
        self.lcd.write(offset, value, mask, from_bios);
    }

    /// The value at `offset` in palette RAM, VRAM or OAM. No side effects.
    pub fn read_video<T: Width>(&self, region: Region, offset: u32) -> T {
        self.video.read(region, offset)
    }

    /// Write palette RAM, VRAM or OAM, with their byte-write quirks (see `video_memory`).
    pub fn write_video<T: Width>(&mut self, region: Region, offset: u32, data: T) {
        self.video.write(region, offset, data);
    }

    /// `DISPSTAT`'s writable bits, as stored: the interrupt enables and LYC.
    fn dispstat_control(&self) -> u16 {
        self.lcd.stored(DISPSTAT)
    }

    fn irq_enabled(&self, irq: Field<u16>) -> bool {
        irq.flag(self.dispstat_control())
    }

    /// Whether a frame has finished (VBlank started) since the last call.
    pub fn take_frame_done(&mut self) -> bool {
        std::mem::take(&mut self.frame_done)
    }
}

impl Clocked for Ppu {
    type Event = PpuEvent;

    /// Power-on is the start of line 0.
    fn start(&mut self, scheduler: &mut Scheduler) {
        schedule_line(scheduler.now, scheduler);
    }

    fn on_event(&mut self, event: PpuEvent, signals: &mut Signals) {
        match event {
            PpuEvent::HBlankStart => {
                self.hblank = true;
                // Every line, VBlank included.
                if self.irq_enabled(HBLANK_IRQ) {
                    signals.interrupts.request(Interrupt::HBlank);
                }
                // HBlank DMA only on the visible lines (*verify*: GBATEK's GBA section doesn't
                // say; its NDS section says HBlank DMA is paused during VBlank).
                if self.vcount < VBLANK_START_LINE {
                    signals.dma.trigger(StartTiming::HBlank);
                }
            }
            PpuEvent::LineEnd => {
                self.hblank = false;
                self.vcount = (self.vcount + 1) % LINES_PER_FRAME;
                self.vblank = (VBLANK_START_LINE..=VBLANK_END_LINE).contains(&self.vcount);
                if self.vcount == VBLANK_START_LINE {
                    self.frame_done = true;
                    if self.irq_enabled(VBLANK_IRQ) {
                        signals.interrupts.request(Interrupt::VBlank);
                    }
                    signals.dma.trigger(StartTiming::VBlank);
                }
                if self.vcount_matches() && self.irq_enabled(VCOUNT_IRQ) {
                    signals.interrupts.request(Interrupt::VCount);
                }
            }
        }
    }

    /// `LineEnd` at `at` is the next line's start, which schedules both of that line's events;
    /// `HBlankStart` schedules nothing.
    fn schedule_next(&mut self, event: PpuEvent, at: u64, scheduler: &mut Scheduler) {
        if event == PpuEvent::LineEnd {
            schedule_line(at, scheduler);
        }
    }

    fn poll(&mut self, scheduler: &mut Scheduler) {
        self.dot += 1;
        if self.dot == HBLANK_START_DOT {
            scheduler.push(PpuEvent::HBlankStart.into(), scheduler.now);
        }
        if self.dot == DOTS_PER_LINE {
            self.dot = 0;
            scheduler.push(PpuEvent::LineEnd.into(), scheduler.now);
        }
    }
}

/// Schedule both events of the line starting at `line_start`.
fn schedule_line(line_start: u64, scheduler: &mut Scheduler) {
    scheduler.schedule(PpuEvent::HBlankStart.into(), line_start + HBLANK_START_DOT as u64);
    scheduler.schedule(PpuEvent::LineEnd.into(), line_start + DOTS_PER_LINE as u64);
}

#[cfg(test)]
mod tests;
