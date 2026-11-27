//! The PPU's timing: scanlines and the blanking periods, driven by the scheduler.
//!
//! Two events per line, scheduled at line start: `HBlankStart` at dot 960 and `LineEnd` at dot 1232.
//!
//! Values from GBATEK ("LCD I/O Display Status"). TODO: the registers (`DISPCNT`, `DISPSTAT`,
//! `VCOUNT`), the interrupts they enable, and rendering.

use super::clocked::{Clocked, Signals};
use super::scheduler::Scheduler;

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

    fn on_event(&mut self, event: PpuEvent, _signals: &mut Signals) {
        match event {
            PpuEvent::HBlankStart => self.hblank = true,
            PpuEvent::LineEnd => {
                self.hblank = false;
                self.vcount = (self.vcount + 1) % LINES_PER_FRAME;
                self.vblank = (VBLANK_START_LINE..=VBLANK_END_LINE).contains(&self.vcount);
                if self.vcount == VBLANK_START_LINE {
                    self.frame_done = true;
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
