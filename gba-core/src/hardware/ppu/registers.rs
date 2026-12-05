//! The LCD registers' storage: everything from `DISPCNT` to `BLDY`, as written. Two parts are
//! worked out from the PPU's timing instead, by `ppu.rs`: `DISPSTAT`'s flags (bits 0–2, ORed
//! into the stored bits on a read) and `VCOUNT` (the current line).
//!
//! Mechanics only: where each register is kept, which bits a write changes, and whether a read
//! returns them. What the fields mean comes with rendering. See `design/ppu.md`, "Reads and
//! writes: the mechanics". Values from GBATEK ("GBA I/O Map", "LCD I/O ...").

use super::DISPSTAT_WRITABLE;
use crate::field::Field;
use crate::hardware::io::ByteMask;

/// IO offsets of the first and last LCD register halfwords (`DISPCNT` .. the unused `0x056`).
pub const LCD_FIRST: u32 = 0x000;
pub const LCD_LAST: u32 = 0x056;
/// How many halfwords that is.
const HALFWORDS: usize = (LCD_LAST - LCD_FIRST) as usize / 2 + 1;

pub const DISPCNT: u32 = 0x000;
/// `BG0CNT`; BG1CNT–BG3CNT follow, one halfword each (`bgcnt`).
const BG0CNT: u32 = 0x008;

/// IO offset of background `number`'s control register, `BGnCNT`.
pub const fn bgcnt(number: usize) -> u32 {
    BG0CNT + (number * size_of::<u16>()) as u32
}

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LcdRegisters {
    /// Each halfword as written (only its writable bits), readable or not. `VCOUNT`'s stays 0.
    stored: [u16; HALFWORDS],
    /// The affine reference points the PPU draws from (BG2X, BG2Y, BG3X, BG3Y): a copy apart
    /// from the registers. Not updated yet: when the copy is reloaded (each VBlank, on a
    /// write) and advanced (each line) comes with rendering (`design/ppu.md`).
    internal_reference: [i32; 4],
}

/// Written by hand: `Default` isn't derived for arrays longer than 32.
impl Default for LcdRegisters {
    fn default() -> LcdRegisters {
        LcdRegisters { stored: [0; HALFWORDS], internal_reference: [0; 4] }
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
    }
}

#[cfg(test)]
mod tests;
