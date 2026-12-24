//! The PPU's memory: palette RAM, VRAM and OAM, with the bus quirks each has.

use std::fmt;

use crate::bus::{Size, Width};
use crate::hardware::{KB, load, store, store_video};

/// Palette RAM: 256 background colours, then 256 object colours, 2 bytes each.
const PALETTE_SIZE: u32 = KB;
/// VRAM: 96 KB in a 128 KB period (see `vram_offset`).
const VRAM_SIZE: u32 = 96 * KB;
/// OAM: 128 sprites' attributes and the rotation/scaling parameters between them.
const OAM_SIZE: u32 = KB;
/// How much of VRAM's 128 KB period is past the end and mirrored back.
const VRAM_MIRRORED: u32 = 128 * KB - VRAM_SIZE;

/// VRAM offsets at or past this are object (sprite) tiles, where byte writes are ignored: 64 KB
/// in the tile modes, 80 KB in the bitmap modes, whose frames take OBJ VRAM's first 16 KB
/// (GBATEK, "LCD VRAM Overview").
const VRAM_OBJ_START: u32 = 0x1_0000;
const VRAM_OBJ_START_BITMAP: u32 = 0x1_4000;

/// Which of the three memories an access is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    Palette,
    Vram,
    Oam,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq, Eq)]
pub struct VideoMemory {
    #[serde(with = "crate::save::byte_slice")]
    palette: Box<[u8]>,
    #[serde(with = "crate::save::byte_slice")]
    vram: Box<[u8]>,
    #[serde(with = "crate::save::byte_slice")]
    oam: Box<[u8]>,
}

/// All zeros, as at power-on (and as the BIOS's `RegisterRamReset` leaves them).
impl Default for VideoMemory {
    fn default() -> VideoMemory {
        let zeroed = |size: u32| vec![0; size as usize].into_boxed_slice();
        VideoMemory { palette: zeroed(PALETTE_SIZE), vram: zeroed(VRAM_SIZE), oam: zeroed(OAM_SIZE) }
    }
}

impl VideoMemory {
    pub fn read<T: Width>(&self, region: Region, offset: u32) -> T {
        match region {
            Region::Palette => load(&self.palette, offset),
            Region::Vram => load(&self.vram, vram_offset(offset)),
            Region::Oam => load(&self.oam, offset),
        }
    }

    /// Store `data` at `offset` in `region` as the bus would:
    ///
    /// - palette RAM and background VRAM, on a 16-bit bus, can't write a single byte: a byte
    ///   write lands in both bytes of its halfword;
    /// - object VRAM and OAM ignore byte writes.
    /// `bitmap_mode`: `DISPCNT` is in a bitmap mode (3–5), so object VRAM starts later.
    pub fn write<T: Width>(&mut self, region: Region, offset: u32, data: T, bitmap_mode: bool) {
        match region {
            Region::Palette => store_video(&mut self.palette, offset, data),
            Region::Vram => {
                let offset = vram_offset(offset);
                let objects = if bitmap_mode { VRAM_OBJ_START_BITMAP } else { VRAM_OBJ_START };
                if T::SIZE != Size::Byte || offset < objects {
                    store_video(&mut self.vram, offset, data);
                }
            }
            Region::Oam if T::SIZE == Size::Byte => {}
            Region::Oam => store(&mut self.oam, offset, data),
        }
    }
}

/// VRAM's 128 KB period holds 96 KB: the last 32 KB mirrors the 32 KB before it.
fn vram_offset(offset: u32) -> u32 {
    if offset >= VRAM_SIZE { offset - VRAM_MIRRORED } else { offset }
}

/// Short: 98 KB of bytes helps no one in a failed comparison.
impl fmt::Debug for VideoMemory {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let used = |memory: &[u8]| memory.iter().filter(|&&byte| byte != 0).count();
        write!(
            f,
            "VideoMemory(palette {} / vram {} / oam {} bytes not zero)",
            used(&self.palette),
            used(&self.vram),
            used(&self.oam)
        )
    }
}
