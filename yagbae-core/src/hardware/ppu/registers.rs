//! The LCD registers' storage: everything from `DISPCNT` to `BLDY`, as written. Two parts are
//! worked out from the PPU's timing instead, by `ppu.rs`: `DISPSTAT`'s flags (bits 0–2, ORed
//! into the stored bits on a read) and `VCOUNT` (the current line).
//!
//! Mechanics only: where each register is kept, which bits a write changes, and whether a read
//! returns them. What the fields mean comes with rendering. See `design/ppu.md`, "Reads and
//! writes: the mechanics". Values from GBATEK ("GBA I/O Map", "LCD I/O ...").

use super::DISPSTAT_WRITABLE;
use super::affine::{AffineLine, parameter, reference_point};
use crate::field::Field;
use crate::hardware::io::ByteMask;

/// IO offsets of the first and last LCD register halfwords (`DISPCNT` .. the unused `0x056`).
pub const LCD_FIRST: u32 = 0x000;
pub const LCD_LAST: u32 = 0x056;
/// How many halfwords that is.
const HALFWORDS: usize = (LCD_LAST - LCD_FIRST) as usize / 2 + 1;

pub const DISPCNT: u32 = 0x000;
/// The window registers: the rectangles (window 0's and 1's horizontal edges, then their
/// vertical ones), then the controls.
pub const WIN0H: u32 = 0x040;
pub const WIN1H: u32 = 0x042;
pub const WIN0V: u32 = 0x044;
pub const WIN1V: u32 = 0x046;
pub const WININ: u32 = 0x048;
pub const WINOUT: u32 = 0x04A;
pub const MOSAIC: u32 = 0x04C;
/// The colour effect registers.
pub const BLDCNT: u32 = 0x050;
pub const BLDALPHA: u32 = 0x052;
pub const BLDY: u32 = 0x054;
/// Green swap (bit 0).
pub const GREEN_SWAP: u32 = 0x002;
/// `BG0CNT`; BG1CNT–BG3CNT follow, one halfword each (`bgcnt`).
const BG0CNT: u32 = 0x008;

/// IO offset of background `number`'s control register, `BGnCNT`.
pub const fn bgcnt(number: usize) -> u32 {
    BG0CNT + (number * size_of::<u16>()) as u32
}

/// `BG0HOFS`; each background has an X then a Y offset, BG0's first (`hofs`, `vofs`).
const BG0HOFS: u32 = 0x010;

/// IO offset of background `number`'s horizontal scroll, `BGnHOFS`.
pub const fn hofs(number: usize) -> u32 {
    BG0HOFS + (number * 2 * size_of::<u16>()) as u32
}

/// IO offset of background `number`'s vertical scroll, `BGnVOFS`: after its `BGnHOFS`.
pub const fn vofs(number: usize) -> u32 {
    hofs(number) + size_of::<u16>() as u32
}

/// The affine backgrounds, BG2 and BG3: their index in `LcdRegisters`' internal reference
/// points, and the IO offset of each one's register block (`BGnPA` first).
pub const AFFINE_BG2: usize = 0;
pub const AFFINE_BG3: usize = 1;
const AFFINE_BLOCKS: [u32; 2] = [0x020, 0x030];
/// Offsets within an affine block: the parameters (one halfword each), then the reference
/// points (two halfwords each, low then high).
const PA: u32 = 0x0;
const PB: u32 = 0x2;
const PC: u32 = 0x4;
const PD: u32 = 0x6;
const X: u32 = 0x8;
const Y: u32 = 0xC;
/// The high half of a reference point, after its low half.
const HIGH_HALF: u32 = 0x2;

/// `DISPCNT` bit 3, CGB mode: "can be set only by BIOS opcodes".
const CGB_MODE: Field<u16> = Field::bit(3);

/// Every bit of a halfword.
const ALL: u16 = u16::MAX;
/// `DISPCNT` from anywhere but the BIOS: all but CGB mode.
const DISPCNT_BITS: u16 = ALL & !CGB_MODE.mask();
/// Green swap: bit 0 only.
const GREEN_SWAP_BITS: u16 = Field::<u16>::bit(0).mask();
/// `BG0CNT` / `BG1CNT`: all but bit 13 (area overflow, which only BG2 and BG3 have).
const BG01CNT_BITS: u16 = ALL & !Field::<u16>::bit(13).mask();
/// A scroll offset: 0–511.
const SCROLL_BITS: u16 = Field::<u16>::new(0, 9).mask();
/// A reference point's high half: the 28-bit value's bits 16–27.
const REFERENCE_HIGH_BITS: u16 = Field::<u16>::new(0, 28 - u16::BITS).mask();
/// `WININ` / `WINOUT`: two sets of BG0–BG3, OBJ and colour effect, at bits 0–5 and 8–13.
const WINDOW_BITS: u16 = Field::<u16>::new(0, 6).mask() | Field::<u16>::new(8, 6).mask();
/// `BLDCNT`: the first target (0–5), the effect (6–7), the second target (8–13).
const BLDCNT_BITS: u16 = Field::<u16>::new(0, 14).mask();
/// A blending coefficient: 0–31 (17 and up act as 16).
const COEFFICIENT_BITS: u16 = Field::<u16>::new(0, 5).mask();
/// `BLDALPHA`: EVA at bits 0–4, EVB at 8–12.
const BLDALPHA_BITS: u16 = COEFFICIENT_BITS | COEFFICIENT_BITS << 8;

const _: () = assert!(DISPCNT_BITS == 0xFFF7 && BG01CNT_BITS == 0xDFFF && SCROLL_BITS == 0x01FF);
const _: () = assert!(REFERENCE_HIGH_BITS == 0x0FFF && WINDOW_BITS == 0x3F3F);
const _: () = assert!(BLDCNT_BITS == 0x3FFF && BLDALPHA_BITS == 0x1F1F && COEFFICIENT_BITS == 0x001F);

/// How one halfword behaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Register {
    /// Read and written; a write changes these bits.
    ReadWrite(u16),
    /// Written only; a write changes these bits, a read returns 0 (until IO open bus exists,
    /// `bus.md`).
    WriteOnly(u16),
    /// Nothing there: writes are dropped, reads return 0.
    Unused,
    /// Nothing stored, writes dropped; the PPU's timing gives what a read returns (`VCOUNT`:
    /// the current line), so a read never reaches here.
    Computed,
}

use Register::{Computed, ReadWrite, Unused, WriteOnly};

/// Every halfword from `LCD_FIRST`, in address order.
const LAYOUT: [Register; HALFWORDS] = [
    ReadWrite(DISPCNT_BITS),                    // 0x000 DISPCNT
    ReadWrite(GREEN_SWAP_BITS),                 // 0x002 green swap
    ReadWrite(DISPSTAT_WRITABLE),               // 0x004 DISPSTAT (the flags, 0–2, from the timing)
    Computed,                                   // 0x006 VCOUNT
    ReadWrite(BG01CNT_BITS),                    // 0x008 BG0CNT
    ReadWrite(BG01CNT_BITS),                    // 0x00A BG1CNT
    ReadWrite(ALL),                             // 0x00C BG2CNT
    ReadWrite(ALL),                             // 0x00E BG3CNT
    WriteOnly(SCROLL_BITS),                     // 0x010 BG0HOFS
    WriteOnly(SCROLL_BITS),                     // 0x012 BG0VOFS
    WriteOnly(SCROLL_BITS),                     // 0x014 BG1HOFS
    WriteOnly(SCROLL_BITS),                     // 0x016 BG1VOFS
    WriteOnly(SCROLL_BITS),                     // 0x018 BG2HOFS
    WriteOnly(SCROLL_BITS),                     // 0x01A BG2VOFS
    WriteOnly(SCROLL_BITS),                     // 0x01C BG3HOFS
    WriteOnly(SCROLL_BITS),                     // 0x01E BG3VOFS
    WriteOnly(ALL),                             // 0x020 BG2PA
    WriteOnly(ALL),                             // 0x022 BG2PB
    WriteOnly(ALL),                             // 0x024 BG2PC
    WriteOnly(ALL),                             // 0x026 BG2PD
    WriteOnly(ALL),                             // 0x028 BG2X_L
    WriteOnly(REFERENCE_HIGH_BITS),             // 0x02A BG2X_H
    WriteOnly(ALL),                             // 0x02C BG2Y_L
    WriteOnly(REFERENCE_HIGH_BITS),             // 0x02E BG2Y_H
    WriteOnly(ALL),                             // 0x030 BG3PA
    WriteOnly(ALL),                             // 0x032 BG3PB
    WriteOnly(ALL),                             // 0x034 BG3PC
    WriteOnly(ALL),                             // 0x036 BG3PD
    WriteOnly(ALL),                             // 0x038 BG3X_L
    WriteOnly(REFERENCE_HIGH_BITS),             // 0x03A BG3X_H
    WriteOnly(ALL),                             // 0x03C BG3Y_L
    WriteOnly(REFERENCE_HIGH_BITS),             // 0x03E BG3Y_H
    WriteOnly(ALL),                             // 0x040 WIN0H
    WriteOnly(ALL),                             // 0x042 WIN1H
    WriteOnly(ALL),                             // 0x044 WIN0V
    WriteOnly(ALL),                             // 0x046 WIN1V
    ReadWrite(WINDOW_BITS),                     // 0x048 WININ
    ReadWrite(WINDOW_BITS),                     // 0x04A WINOUT
    WriteOnly(ALL),                             // 0x04C MOSAIC
    Unused,                                     // 0x04E
    ReadWrite(BLDCNT_BITS),                     // 0x050 BLDCNT
    ReadWrite(BLDALPHA_BITS),                   // 0x052 BLDALPHA
    WriteOnly(COEFFICIENT_BITS),                // 0x054 BLDY
    Unused,                                     // 0x056
];

/// The halfword at IO `offset`: its index in the storage and its behaviour.
fn register(offset: u32) -> (usize, Register) {
    let index = ((offset - LCD_FIRST) / 2) as usize;
    (index, LAYOUT[index])
}

/// Whether the halfword at IO `offset` drives a read: everything but the write-only and unused
/// halfwords (`bus.md`, the IO decoder).
pub(super) fn readable(offset: u32) -> bool {
    matches!(register(offset).1, ReadWrite(_) | Computed)
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LcdRegisters {
    /// Each halfword as written (only its writable bits), readable or not. `VCOUNT`'s stays 0.
    #[serde(with = "crate::save::array")]
    stored: [u16; HALFWORDS],
    /// The affine reference points the PPU draws from.
    /// GBATEK: copied from the registers "during each vblank" (`reload_
    /// references`), "incremented by dmx and dmy after each scanline" (`advance_references`),
    /// and a write outside VBlank "does immediately copy the new value to the corresponding
    /// internal register" (`write`).
    internal_reference: [(i32, i32); 2],
}

/// Written by hand: `Default` isn't derived for arrays longer than 32.
impl Default for LcdRegisters {
    fn default() -> LcdRegisters {
        LcdRegisters { stored: [0; HALFWORDS], internal_reference: [(0, 0); 2] }
    }
}

impl LcdRegisters {
    /// Read the halfword at IO `offset`. Write-only and unused ones read 0.
    pub fn read(&self, offset: u32) -> u16 {
        match register(offset) {
            (index, ReadWrite(_)) => self.stored[index],
            (_, WriteOnly(_) | Unused) => 0,
            (_, Computed) => unreachable!("the PPU's timing answers reads at {offset:#x}"),
        }
    }

    /// What's stored at IO `offset`, readable or not: for the PPU itself, which uses the
    /// write-only registers as much as the others.
    pub fn stored(&self, offset: u32) -> u16 {
        let (index, _) = register(offset);
        self.stored[index]
    }

    /// Write the halfword at IO `offset`: the bytes `mask` selects, of the bits that exist.
    /// `from_bios`: the CPU is running BIOS code, which alone can change `DISPCNT`'s CGB bit.
    pub fn write(&mut self, offset: u32, value: u16, mask: ByteMask, from_bios: bool) {
        let (index, writable) = match register(offset) {
            (index, ReadWrite(bits) | WriteOnly(bits)) => (index, bits),
            (_, Unused | Computed) => return,
        };
        let writable = if offset == DISPCNT && from_bios { writable | CGB_MODE.mask() } else { writable };
        self.stored[index] = mask.merge_writable(self.stored[index], value, writable);
        self.copy_written_reference(offset);
    }

    /// A write to a reference point (either half) copies that coordinate, whole, to its
    /// internal register at once. (Copying the whole register
    /// when one half is written: *verify*; emulators do.)
    fn copy_written_reference(&mut self, offset: u32) {
        for (background, block) in AFFINE_BLOCKS.into_iter().enumerate() {
            let (x, y) = self.reference_registers(background);
            if (block + X..=block + X + HIGH_HALF).contains(&offset) {
                self.internal_reference[background].0 = x;
            }
            if (block + Y..=block + Y + HIGH_HALF).contains(&offset) {
                self.internal_reference[background].1 = y;
            }
        }
    }

    /// Affine `background`'s reference point registers, `BGnX` and `BGnY`, as numbers.
    fn reference_registers(&self, background: usize) -> (i32, i32) {
        let block = AFFINE_BLOCKS[background];
        let point = |at: u32| reference_point(self.stored(block + at), self.stored(block + at + HIGH_HALF));
        (point(X), point(Y))
    }

    /// Affine `background`'s parameter at `offset` in its block (`PA`–`PD`), as a number.
    fn parameter(&self, background: usize, offset: u32) -> i32 {
        parameter(self.stored(AFFINE_BLOCKS[background] + offset))
    }

    /// Every internal reference point from its registers: at VBlank, so the next frame's first
    /// line starts from `BGnX` / `BGnY`.
    pub fn reload_references(&mut self) {
        for background in [AFFINE_BG2, AFFINE_BG3] {
            self.internal_reference[background] = self.reference_registers(background);
        }
    }

    /// After a line: each internal reference point moves by `PB` (x) and `PD` (y), the step
    /// from one line's origin to the next.
    pub fn advance_references(&mut self) {
        for background in [AFFINE_BG2, AFFINE_BG3] {
            let (x, y) = self.internal_reference[background];
            self.internal_reference[background] = (x + self.parameter(background, PB), y + self.parameter(background, PD));
        }
    }

    /// Affine `background`'s line `lines` before the current one, as far as the parameters
    /// go: the current origin moved back by `lines` · (`PB`, `PD`). For vertical mosaic, the
    /// block's first line. *Verify*: hardware may latch that line's origin instead (they
    /// differ only if the registers change within a block).
    pub fn affine_line_back(&self, background: usize, lines: usize) -> AffineLine {
        let mut line = self.affine_line(background);
        let lines = lines as i32;
        line.origin.0 -= lines * self.parameter(background, PB);
        line.origin.1 -= lines * self.parameter(background, PD);
        line
    }

    /// Affine `background`'s current line: its internal reference point, and `PA` / `PC`.
    pub fn affine_line(&self, background: usize) -> AffineLine {
        AffineLine { origin: self.internal_reference[background], step: (self.parameter(background, PA), self.parameter(background, PC)) }
    }
}

#[cfg(test)]
mod tests;
