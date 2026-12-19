//! What the PPU's tests share: time in cycles, the timing and rendering combinations, the bus
//! addresses and register values they write, and moving time.
//!
//! Addresses and register values are written out here, not imported from the code under
//! test, so a wrong value there can't agree with itself.

use super::frame::CYCLES_PER_PIXEL;
use super::{DOTS_PER_LINE, LINES_PER_FRAME, Rendering};
use crate::bus::{Access, Bus};
use crate::hardware::Hardware;
use crate::hardware::clocked::Timing;

/// One line, one pixel and one frame, in cycles.
pub const LINE: u64 = DOTS_PER_LINE as u64;
pub const PIXEL: u64 = CYCLES_PER_PIXEL as u64;
pub const FRAME: u64 = LINE * LINES_PER_FRAME as u64;

pub const TIMINGS: [Timing; 2] = [Timing::Scheduling, Timing::Polling];
pub const RENDERINGS: [Rendering; 2] = [Rendering::PerPixel, Rendering::CatchUp];

/// Every combination of timing and rendering.
pub fn combinations() -> impl Iterator<Item = (Timing, Rendering)> {
    TIMINGS.into_iter().flat_map(|timing| RENDERINGS.map(|rendering| (timing, rendering)))
}

/// The IO registers' base address.
pub const IO: u32 = 0x0400_0000;
pub const DISPCNT: u32 = IO;
pub const BG0CNT: u32 = IO + 0x008;
pub const BG2CNT: u32 = IO + 0x00C;
pub const BG3CNT: u32 = IO + 0x00E;
/// BG0's scroll: X, then Y.
pub const BG0HOFS: u32 = IO + 0x010;
pub const BG0VOFS: u32 = IO + 0x012;
pub const BG1CNT: u32 = IO + 0x00A;
/// The window registers: rectangles, then controls.
pub const WIN0H: u32 = IO + 0x040;
pub const WIN1H: u32 = IO + 0x042;
pub const WIN0V: u32 = IO + 0x044;
pub const WIN1V: u32 = IO + 0x046;
pub const WININ: u32 = IO + 0x048;
pub const WINOUT: u32 = IO + 0x04A;
pub const MOSAIC: u32 = IO + 0x04C;
/// The colour effect registers; green swap.
pub const BLDCNT: u32 = IO + 0x050;
pub const BLDALPHA: u32 = IO + 0x052;
pub const BLDY: u32 = IO + 0x054;
pub const GREEN_SWAP: u32 = IO + 0x002;
/// BG2's scroll (ignored by affine and bitmap backgrounds).
pub const BG2HOFS: u32 = IO + 0x018;
pub const BG2VOFS: u32 = IO + 0x01A;
/// BG2's affine registers: the parameters, then the reference points (low half, high half).
pub const BG2PA: u32 = IO + 0x020;
pub const BG2PB: u32 = IO + 0x022;
pub const BG2PC: u32 = IO + 0x024;
pub const BG2PD: u32 = IO + 0x026;
pub const BG2X: u32 = IO + 0x028;
pub const BG2Y: u32 = IO + 0x02C;
/// BG3's: the same block, 0x10 on.
pub const BG3PA: u32 = IO + 0x030;
pub const BG3PD: u32 = IO + 0x036;
pub const BG3X: u32 = IO + 0x038;
pub const BG3Y: u32 = IO + 0x03C;
/// Palette RAM, entry 0: the backdrop.
pub const BACKDROP: u32 = 0x0500_0000;
pub const VRAM: u32 = 0x0600_0000;

/// `DISPCNT`: mode 3, and BG2 shown (bit 10).
pub const MODE_0: u16 = 0;
pub const MODE_1: u16 = 1;
pub const MODE_2: u16 = 2;
pub const MODE_3: u16 = 3;
pub const MODE_4: u16 = 4;
pub const MODE_5: u16 = 5;
/// `DISPCNT` bit 4: frame 1 of modes 4 and 5.
pub const FRAME_1: u16 = 1 << 4;
pub const SHOW_BG0: u16 = 1 << 8;
pub const SHOW_BG1: u16 = 1 << 9;
pub const SHOW_BG2: u16 = 1 << 10;
pub const SHOW_BG3: u16 = 1 << 11;
/// `DISPCNT` bits 13–15: window 0, window 1, the OBJ window.
pub const WIN0_ON: u16 = 1 << 13;
pub const WIN1_ON: u16 = 1 << 14;
pub const OBJWIN_ON: u16 = 1 << 15;
/// Where frame 1 of modes 4 and 5 starts.
pub const VRAM_FRAME_1: u32 = VRAM + 0xA000;
/// 1.0 in the affine registers' 8.8 fixed point.
pub const ONE: u16 = 0x100;

/// Move time to `t` (from power-on) without running anything: events due by then wait for
/// the next sync point.
pub fn advance_to(hw: &mut Hardware, t: u64) {
    let mut cycles = t - hw.state.scheduler.now;
    while cycles > 0 {
        let step = cycles.min(u32::MAX as u64);
        hw.internal_cycles(step as u32);
        cycles -= step;
    }
}

/// Move time to `t` and run what's due, as at a sync point.
pub fn run_to(hw: &mut Hardware, t: u64) {
    advance_to(hw, t);
    hw.run_due_events();
}

/// Write `value` at `addr` at time `t` exactly (the write lands before its own cost is
/// charged). Events due by then are left pending, so the write's own sync point has to run
/// them first, as when a CPU instruction's write lands partway through a line.
pub fn write_at(hw: &mut Hardware, t: u64, addr: u32, value: u16) {
    advance_to(hw, t);
    hw.write16(addr, value, Access::NonSeq);
}
