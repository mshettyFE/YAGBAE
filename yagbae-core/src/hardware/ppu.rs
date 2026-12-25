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
pub use frame::Frame;
use frame::{CYCLES_PER_PIXEL, WIDTH};
use registers::LcdRegisters;
use sprite::SpriteLine;
pub use video_memory::Region;
use video_memory::VideoMemory;

mod affine;
mod affine_tiles;
mod bitmap;
mod compositor;
pub use self::compositor::{Layer, Layers};
mod effects;
mod frame;
mod mosaic;
mod registers;
mod render;
mod sprite;
#[cfg(test)]
mod test_support;
mod text;
mod video_memory;
mod window;
pub use registers::{LCD_FIRST, LCD_LAST};

/// Whether the LCD halfword register at IO `offset` drives a read (`bus.md`, the IO decoder).
pub(super) fn readable(offset: u32) -> bool {
    registers::readable(offset)
}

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

/// The PPU's events. Declared in the order same-time events run (see `Event`).
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PpuEvent {
    /// Per-pixel rendering only: the next pixel of the line has had its cycles (see
    /// `Rendering::PerPixel`). First: the last one (dot 960) must be drawn before
    /// `HBlankStart`, which may replace the sprite line buffer (`DISPCNT` bit 5).
    Pixel,
    /// The PPU reaches dot 960 of a line. Catch-up finishes drawing the line here: every
    /// pixel's time has come, and no write may come along to force it before the next line.
    HBlankStart,
    /// The PPU reaches the end of a line (dot 1232).
    LineEnd,
}

/// "Rendering: one renderer, three ways to drive it".
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rendering {
    /// The real one: draw only when something forces it (a write to video state, HBlank
    /// starting): every pixel the beam has passed since the last time, in one go.
    #[default]
    CatchUp,
    /// The reference: a `Pixel` event every `CYCLES_PER_PIXEL` cycles draws one pixel from
    /// the state as it is then.
    PerPixel,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct Ppu {
    /// The current line, 0..228 (what `VCOUNT` will read).
    vcount: u16,
    hblank: bool,
    vblank: bool,
    /// Set on entering VBlank; taken by the frame loop.
    frame_done: bool,
    /// Frames completed since power-on: how many times the PPU has entered VBlank.
    frames: u64,
    /// Polling mode's clock: the cycle within the line, counted by `poll` and used only to
    /// decide which events to push. Stays 0 in scheduling mode
    /// and nothing else may read it: not a beam position.
    poll_dot: u32,
    /// When the current line started (cycles since power-on): where the beam is, in both
    /// timing modes, is `now - line_start`.
    line_start: u64,
    /// The LCD registers as written, `DISPSTAT`'s enables and LYC included.
    lcd: LcdRegisters,
    /// Palette RAM, VRAM and OAM.
    video: VideoMemory,
    rendering: Rendering,
    /// Skip drawing this frame. A host policy, not machine state (`#[serde(skip)]`): off, the
    /// timing still runs but `draw` and `catch_up` do nothing.
    #[serde(skip)]
    render_off: bool,
    /// The renderer's progress: how many pixels of the current line have been drawn, 0 at the
    /// line's start, `WIDTH` from HBlank on. Counted on every line, in both timing modes, by
    /// the handlers. Per pixel it keeps pace with the beam; catch-up lets it lag, then draws
    /// `pixels_drawn..beam`.
    pixels_drawn: usize,
    /// The picture being drawn.
    frame: Frame,
    /// The current line's sprites, drawn at the end of the line before (or at its HBlank
    /// start, with `DISPCNT` bit 5).
    sprite_line: SpriteLine,
    /// The decoded OAM, kept across lines until an OAM write (see `SpriteCache`). Derived, so
    /// not serialized and not part of equality.
    #[serde(skip)]
    decoded_oam: sprite::SpriteCache,
    /// Layers the debug toggles hide (rendering only): `Layer::BACKGROUNDS` or `Layer::Obj`.
    /// Empty means everything `DISPCNT` shows is drawn. A view setting, but kept in the state
    /// so a save state records what was on screen.
    #[serde(default)]
    hidden: Layers,
}

impl Ppu {
    pub fn new(rendering: Rendering) -> Ppu {
        Ppu { rendering, ..Ppu::default() }
    }

    #[cfg(test)]
    pub fn vcount(&self) -> u16 {
        self.vcount
    }

    /// Frames completed since power-on (VBlank entries).
    pub fn frames(&self) -> u64 {
        self.frames
    }

    #[cfg(test)]
    pub fn in_hblank(&self) -> bool {
        self.hblank
    }

    #[cfg(test)]
    pub fn in_vblank(&self) -> bool {
        self.vblank
    }

    /// Whether the debug toggles hide `layer` (rendering only).
    pub fn layer_hidden(&self, layer: Layer) -> bool {
        self.hidden.contains(layer)
    }

    /// Hide or show `layer` (rendering only; the registers are untouched). Catches up first, at
    /// `now`, so the pixels already drawn keep the state before the change: the same rule as a
    /// write to video state, and what keeps the two drivers in agreement.
    pub fn set_layer_hidden(&mut self, layer: Layer, hidden: bool, now: u64) {
        self.catch_up(now);
        if hidden {
            self.hidden.insert(layer);
        } else {
            self.hidden.remove_all(Layers::from_bits(1u16 << layer as u16));
        }
    }

    /// Whether the current line is the one `DISPSTAT` asks to match.
    pub fn vcount_matches(&self) -> bool {
        self.vcount == LYC.get(self.dispstat_control())
    }

    /// The PPU's timing and `DISPSTAT`, for snapshots.
    pub fn state(&self) -> PpuState {
        PpuState {
            line: self.vcount,
            frames: self.frames,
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
                self.lcd.read(DISPSTAT) | VBLANK_FLAG.put_flag(self.vblank) | HBLANK_FLAG.put_flag(self.hblank) | VCOUNT_FLAG.put_flag(self.vcount_matches())
            }
            VCOUNT => self.vcount,
            _ => self.lcd.read(offset),
        }
    }

    /// Write the LCD register at IO `offset`, at time `now`. `DISPSTAT`'s flags and `VCOUNT`
    /// are read-only (`registers`' layout says so). `from_bios`: the CPU is running BIOS code
    /// (see `registers`, `DISPCNT`).
    pub fn write(&mut self, offset: u32, value: u16, mask: ByteMask, from_bios: bool, now: u64) {
        // Catches up first, whichever register it is.
        self.catch_up(now);
        self.lcd.write(offset, value, mask, from_bios);
    }

    /// The value at `offset` in palette RAM, VRAM or OAM. No side effects.
    pub fn read_video<T: Width>(&self, region: Region, offset: u32) -> T {
        self.video.read(region, offset)
    }

    /// Write palette RAM, VRAM or OAM at time `now`, with their byte-write quirks (see
    /// `video_memory`).
    pub fn write_video<T: Width>(&mut self, region: Region, offset: u32, data: T, now: u64) {
        // Catches up first, whichever register it is.
        self.catch_up(now);
        // Any OAM write can change the sprites, so the decoded copy is stale.
        if region == Region::Oam {
            self.decoded_oam.invalidate();
        }
        let bitmap_mode = render::bitmap_mode(self.lcd.stored(registers::DISPCNT));
        self.video.write(region, offset, data, bitmap_mode);
    }

    /// `DISPSTAT`'s writable bits, as stored: the interrupt enables and LYC.
    fn dispstat_control(&self) -> u16 {
        self.lcd.stored(DISPSTAT)
    }

    fn irq_enabled(&self, irq: Field<u16>) -> bool {
        irq.flag(self.dispstat_control())
    }

    /// The picture up to the beam at `now` (see `Gba::frame`):  Safe to call
    /// any time: nothing has changed since the last catch-up, so drawing those pixels now
    /// gives what drawing them later would.
    pub fn frame(&mut self, now: u64) -> &Frame {
        // catches up first, so the pixels the beam has passed are drawn even if nothing has forced it yet.
        self.catch_up(now);
        &self.frame
    }

    /// Whether a frame has finished (VBlank started) since the last call.
    pub fn take_frame_done(&mut self) -> bool {
        std::mem::take(&mut self.frame_done)
    }

    /// Whether pixels are drawn this frame.
    pub fn render_enabled(&self) -> bool {
        !self.render_off
    }

    /// Draw pixels this frame, or only run the timing. Set between frames.
    pub fn set_render_enabled(&mut self, render: bool) {
        self.render_off = !render;
    }
}

impl Clocked for Ppu {
    type Event = PpuEvent;

    /// Power-on is the start of line 0.
    fn start(&mut self, scheduler: &mut Scheduler) {
        self.schedule_line(scheduler.now, scheduler);
    }

    fn on_event(&mut self, event: PpuEvent, signals: &mut Signals) {
        match event {
            PpuEvent::Pixel => self.draw_next_pixel(),
            PpuEvent::HBlankStart => {
                self.catch_up(signals.at);
                if sprite::HBLANK_FREE.flag(self.lcd.stored(registers::DISPCNT)) {
                    self.draw_next_sprite_line();
                }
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
                self.pixels_drawn = 0;
                self.line_start = signals.at;
                // The affine reference points move on after each visible line.
                // *verify*: whether hardware advances at the line's end or at HBlank start
                // (it matters only to a `PB` / `PD` write during HBlank).
                if self.vcount < VBLANK_START_LINE {
                    self.lcd.advance_references();
                }
                self.vcount = (self.vcount + 1) % LINES_PER_FRAME;
                self.vblank = (VBLANK_START_LINE..=VBLANK_END_LINE).contains(&self.vcount);
                if self.vcount == VBLANK_START_LINE {
                    self.lcd.reload_references();
                    self.frame_done = true;
                    self.frames += 1;
                    if self.irq_enabled(VBLANK_IRQ) {
                        signals.interrupts.request(Interrupt::VBlank);
                    }
                    signals.dma.trigger(StartTiming::VBlank);
                }
                if self.vcount_matches() && self.irq_enabled(VCOUNT_IRQ) {
                    signals.interrupts.request(Interrupt::VCount);
                }
                // The new line's sprites, unless bit 5 drew them at the last HBlank start.
                if !sprite::HBLANK_FREE.flag(self.lcd.stored(registers::DISPCNT)) {
                    self.sprite_line_for(self.vcount as usize);
                }
            }
        }
    }

    /// `LineEnd` at `at` is the next line's start, which schedules that line's events; a
    /// `Pixel` schedules the next one until the line's pixels are done; `HBlankStart`
    /// schedules nothing.
    fn schedule_next(&mut self, event: PpuEvent, at: u64, scheduler: &mut Scheduler) {
        match event {
            PpuEvent::LineEnd => self.schedule_line(at, scheduler),
            PpuEvent::Pixel if self.pixels_drawn < WIDTH => scheduler.schedule(PpuEvent::Pixel.into(), at + CYCLES_PER_PIXEL as u64),
            PpuEvent::Pixel | PpuEvent::HBlankStart => {}
        }
    }

    fn poll(&mut self, scheduler: &mut Scheduler) {
        self.poll_dot += 1;
        // Pixel x's time is the end of its cycles: dots 4, 8, ..., 960.
        if self.rendering == Rendering::PerPixel && self.poll_dot.is_multiple_of(CYCLES_PER_PIXEL) && self.poll_dot <= HBLANK_START_DOT {
            scheduler.push(PpuEvent::Pixel.into(), scheduler.now);
        }
        if self.poll_dot == HBLANK_START_DOT {
            scheduler.push(PpuEvent::HBlankStart.into(), scheduler.now);
        }
        if self.poll_dot == DOTS_PER_LINE {
            self.poll_dot = 0;
            scheduler.push(PpuEvent::LineEnd.into(), scheduler.now);
        }
    }
}

impl Ppu {
    /// Schedule the events of the line starting at `line_start`: `HBlankStart`, `LineEnd`, and
    /// when rendering per pixel, its first `Pixel` (the end of pixel 0's cycles; each `Pixel`
    /// schedules the next).
    fn schedule_line(&self, line_start: u64, scheduler: &mut Scheduler) {
        scheduler.schedule(PpuEvent::HBlankStart.into(), line_start + HBLANK_START_DOT as u64);
        scheduler.schedule(PpuEvent::LineEnd.into(), line_start + DOTS_PER_LINE as u64);
        if self.rendering == Rendering::PerPixel {
            scheduler.schedule(PpuEvent::Pixel.into(), line_start + CYCLES_PER_PIXEL as u64);
        }
    }
}

#[cfg(test)]
mod tests;
