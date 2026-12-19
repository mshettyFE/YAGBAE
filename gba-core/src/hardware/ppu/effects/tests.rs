//! Colour effects on plain values: the registers, the arithmetic, and when each effect applies.
//! Expected colours worked out by hand per channel (red bits 0–4, green 5–9, blue 10–14).

use super::*;
use crate::hardware::ppu::compositor::Layer::{self, Backdrop, Bg0, Bg1, Bg2, Obj};

/// A colour from its channels.
fn rgb(r: u16, g: u16, b: u16) -> u16 {
    r | g << 5 | b << 10
}

fn pixel(layer: Layer, color: u16) -> Opaque {
    Opaque { layer, color }
}

/// `BLDCNT` from its parts: 1st targets, effect (0–3), 2nd targets.
fn bldcnt(first: &[Layer], effect: u16, second: &[Layer]) -> u16 {
    let bits = |layers: &[Layer]| layers.iter().map(|&l| 1 << l as u16).sum::<u16>();
    bits(first) | effect << 6 | bits(second) << 8
}

#[test]
fn the_registers_decode() {
    let effects = Effects::new(bldcnt(&[Bg0, Obj], 1, &[Bg1, Backdrop]), 0x0A06, 0x0011);
    assert_eq!(effects.effect, Effect::Alpha);
    assert_eq!(effects.first, [Bg0, Obj].into_iter().collect());
    assert_eq!(effects.second, [Bg1, Backdrop].into_iter().collect());
    assert_eq!((effects.eva, effects.evb), (6, 10));
    assert_eq!(effects.evy, 16, "17 acts as 16");
    let modes: Vec<_> = (0..4).map(|e| Effects::new(e << 6, 0, 0).effect).collect();
    assert_eq!(modes, [Effect::None, Effect::Alpha, Effect::Brighten, Effect::Darken]);
}

/// Per channel, (a·EVA + b·EVB) / 16, rounded down, at most 31.
#[test]
fn blending_arithmetic() {
    assert_eq!(blend(rgb(31, 0, 10), rgb(1, 31, 20), 8, 8), rgb(16, 15, 15), "half and half");
    assert_eq!(blend(rgb(31, 31, 31), rgb(31, 31, 31), 16, 16), rgb(31, 31, 31), "clamped to 31");
    assert_eq!(blend(rgb(3, 0, 0), rgb(0, 0, 0), 5, 0), rgb(0, 0, 0), "15 / 16 rounds down to 0");
    assert_eq!(blend(rgb(20, 20, 20), rgb(5, 5, 5), 16, 0), rgb(20, 20, 20), "EVA 16: the top as is");
}

/// Brighten: c + (31 - c)·EVY / 16; darken: c - c·EVY / 16.
#[test]
fn brightness_arithmetic() {
    let top = pixel(Bg0, rgb(0, 15, 31));
    let brighten = Effects::new(bldcnt(&[Bg0], 2, &[]), 0, 8);
    assert_eq!(brighten.apply(top, None, false, true), rgb(15, 23, 31), "0 + 31·8/16, 15 + 16·8/16, 31");
    let darken = Effects::new(bldcnt(&[Bg0], 3, &[]), 0, 8);
    assert_eq!(darken.apply(top, None, false, true), rgb(0, 8, 16), "0, 15 - 7, 31 - 15");
    assert_eq!(Effects::new(bldcnt(&[Bg0], 2, &[]), 0, 16).apply(top, None, false, true), rgb(31, 31, 31), "EVY 16: white");
}

/// Alpha blending only when the top is a 1st target and the pixel under it a 2nd: "if so -
/// and only if so".
#[test]
fn alpha_needs_both_targets() {
    let effects = Effects::new(bldcnt(&[Bg0], 1, &[Bg1]), 0x0808, 0);
    let (top, under) = (pixel(Bg0, rgb(30, 0, 0)), pixel(Bg1, rgb(0, 30, 0)));
    assert_eq!(effects.apply(top, Some(under), false, true), rgb(15, 15, 0));
    assert_eq!(effects.apply(pixel(Bg2, rgb(30, 0, 0)), Some(under), false, true), rgb(30, 0, 0), "top not a 1st target");
    assert_eq!(effects.apply(top, Some(pixel(Bg2, 0)), false, true), rgb(30, 0, 0), "under not a 2nd target");
    assert_eq!(effects.apply(top, None, false, true), rgb(30, 0, 0), "nothing under");
}

/// The backdrop can be a target: under a 1st-target layer as the 2nd, or brightened itself.
#[test]
fn the_backdrop_as_a_target() {
    let alpha = Effects::new(bldcnt(&[Bg0], 1, &[Backdrop]), 0x0808, 0);
    assert_eq!(alpha.apply(pixel(Bg0, rgb(30, 0, 0)), Some(pixel(Backdrop, rgb(0, 0, 30))), false, true), rgb(15, 0, 15));
    let brighten = Effects::new(bldcnt(&[Backdrop], 2, &[]), 0, 16);
    assert_eq!(brighten.apply(pixel(Backdrop, 0), None, false, true), rgb(31, 31, 31));
}

/// A semi-transparent sprite over a 2nd target blends whatever `BLDCNT` says, and its
/// brightness effect doesn't happen; over anything else, the normal rules.
#[test]
fn semi_transparent_sprites() {
    let (sprite, under) = (pixel(Obj, rgb(30, 0, 0)), pixel(Bg1, rgb(0, 30, 0)));
    let darken_nothing_first = Effects::new(bldcnt(&[], 3, &[Bg1]), 0x0808, 16);
    assert_eq!(darken_nothing_first.apply(sprite, Some(under), true, true), rgb(15, 15, 0), "blends: not a 1st target, effect darken");
    let darken_obj = Effects::new(bldcnt(&[Obj], 3, &[]), 0x0808, 16);
    assert_eq!(darken_obj.apply(sprite, Some(under), true, true), 0, "under isn't a 2nd target: OBJ darkened as a 1st target");
    assert_eq!(darken_nothing_first.apply(sprite, Some(under), false, true), rgb(30, 0, 0), "not semi-transparent: nothing");
}

/// A window disabling effects: none at all.
#[test]
fn a_window_can_disable_effects() {
    let effects = Effects::new(bldcnt(&[Bg0], 2, &[]), 0, 16);
    assert_eq!(effects.apply(pixel(Bg0, rgb(1, 2, 3)), None, false, false), rgb(1, 2, 3));
    let alpha = Effects::new(bldcnt(&[], 0, &[Bg1]), 0x0808, 0);
    assert_eq!(alpha.apply(pixel(Obj, rgb(30, 0, 0)), Some(pixel(Bg1, 0)), true, false), rgb(30, 0, 0), "semi-transparent too (verify)");
}

/// Colour effects, forced blank and green swap through `Hardware`, both renderings. Two flat
/// text backgrounds, BG0 (palette entry 1, `TOP`) in front of BG1 (entry 2, `BELOW`).
mod drawing {
    use super::{blend, rgb};
    use crate::hardware::Hardware;
    use crate::hardware::clocked::Timing;
    use crate::hardware::ppu::Rendering;
    use crate::hardware::ppu::frame::{HEIGHT, WIDTH};
    use crate::hardware::ppu::test_support::{
        BACKDROP, BG0CNT, BG1CNT, BG2PA, BG2PD, BLDALPHA, BLDCNT, BLDY, DISPCNT, FRAME, GREEN_SWAP, MODE_0, MODE_3, ONE, RENDERINGS, SHOW_BG0, SHOW_BG1,
        SHOW_BG2, VRAM, WIN0_ON, WIN0H, WIN0V, WININ, WINOUT, run_to,
    };

    const TOP: u16 = 0x0C1E; // red 30, green 0, blue 3
    const BELOW: u16 = 0x03E2; // red 2, green 31, blue 0
    /// `BLDCNT`: BG0 1st target (bit 0), BG1 2nd (bit 9), OBJ 1st (bit 4); effects (bits 6–7).
    const BG0_FIRST: u16 = 1 << 0;
    const OBJ_FIRST: u16 = 1 << 4;
    const BG1_SECOND: u16 = 1 << 9;
    const ALPHA: u16 = 1 << 6;
    const BRIGHTEN: u16 = 2 << 6;

    /// Mode 0 with BG0 (priority 0) over BG1 (priority 1), flat, shown with `dispcnt`; then
    /// `setup`; one frame (two when sprites are drawn: they're a line ahead).
    fn flat_frame(rendering: Rendering, dispcnt: u16, frames: u64, setup: impl Fn(&mut Hardware)) -> Hardware {
        let mut hw = Hardware::with_rendering(Timing::Scheduling, rendering);
        hw.poke(BACKDROP + 2, TOP);
        hw.poke(BACKDROP + 4, BELOW);
        for offset in (0..32).step_by(2) {
            hw.poke(VRAM + 0x4000 + offset, 0x1111u16);
            hw.poke(VRAM + 0x8000 + offset, 0x2222u16);
        }
        hw.poke(BG0CNT, 1u16 << 2 | 24 << 8);
        hw.poke(BG1CNT, 1u16 | 2 << 2 | 25 << 8);
        hw.poke(DISPCNT, MODE_0 | SHOW_BG0 | SHOW_BG1 | dispcnt);
        setup(&mut hw);
        run_to(&mut hw, frames * FRAME);
        hw
    }

    fn assert_screen(hw: &Hardware, what: &str, pixel: impl Fn(usize, usize) -> u16) {
        for y in 0..HEIGHT {
            let expected: Vec<u16> = (0..WIDTH).map(|x| pixel(x, y)).collect();
            assert_eq!(hw.state.ppu.frame.line(y), expected, "{what}: line {y}");
        }
    }

    /// BG0 over BG1, alpha EVA 6, EVB 10: every pixel the blend.
    #[test]
    fn alpha_blending() {
        for rendering in RENDERINGS {
            let hw = flat_frame(rendering, 0, 1, |hw| {
                hw.poke(BLDCNT, BG0_FIRST | ALPHA | BG1_SECOND);
                hw.poke(BLDALPHA, 6u16 | 10 << 8);
            });
            assert_screen(&hw, &format!("{rendering:?}"), |_, _| blend(TOP, BELOW, 6, 10));
        }
    }

    /// Brightening BG0 by 8/16: red 30 + 1·8/16 = 30, green 0 + 31/2 = 15, blue 3 + 28/2 = 17.
    #[test]
    fn brightening() {
        for rendering in RENDERINGS {
            let hw = flat_frame(rendering, 0, 1, |hw| {
                hw.poke(BLDCNT, BG0_FIRST | BRIGHTEN);
                hw.poke(BLDY, 8u16);
            });
            assert_screen(&hw, &format!("{rendering:?}"), |_, _| rgb(30, 15, 17));
        }
    }

    /// Window 0 allows both layers but not effects; outside allows everything: unblended
    /// inside, blended outside.
    #[test]
    fn a_window_without_effects() {
        for rendering in RENDERINGS {
            let hw = flat_frame(rendering, WIN0_ON, 1, |hw| {
                hw.poke(BLDCNT, BG0_FIRST | ALPHA | BG1_SECOND);
                hw.poke(BLDALPHA, 8u16 | 8 << 8);
                hw.poke(WIN0H, 40u16 << 8 | 100);
                hw.poke(WIN0V, 30u16 << 8 | 90);
                hw.poke(WININ, 0b00_0011u16); // BG0, BG1, no effects
                hw.poke(WINOUT, 0b11_1111u16);
            });
            let inside = |x, y| (40..100).contains(&x) && (30..90).contains(&y);
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| if inside(x, y) { TOP } else { blend(TOP, BELOW, 8, 8) });
        }
    }

    /// A semi-transparent sprite (priority 0, colour entry 1 of the OBJ palette) over BG0, with
    /// BG0 a 2nd target and no effect selected: the sprite blends with BG0 anyway; elsewhere
    /// BG0 as is. And with OBJ a 1st target for brightening, the blend still wins over it.
    #[test]
    fn semi_transparent_sprites_blend() {
        const OAM: u32 = 0x0700_0000;
        const SPRITE: u16 = 0x7C1F; // magenta
        const SHOW_OBJ: u16 = 1 << 12;
        const BG0_SECOND: u16 = 1 << 8;
        for rendering in RENDERINGS {
            for bldcnt in [BG0_SECOND, BG0_SECOND | OBJ_FIRST | BRIGHTEN] {
                let hw = flat_frame(rendering, SHOW_OBJ, 2, |hw| {
                    hw.poke(BACKDROP + 0x202, SPRITE);
                    for offset in (0..32).step_by(2) {
                        hw.poke(VRAM + 0x1_0020 + offset, 0x1111u16); // OBJ tile 1, all index 1
                    }
                    for sprite in 1..128 {
                        hw.poke(OAM + sprite * 8, 1u16 << 9); // disabled
                    }
                    hw.poke(OAM, 20u16 | 1 << 10); // y 20, semi-transparent
                    hw.poke(OAM + 2, 50u16);
                    hw.poke(OAM + 4, 1u16);
                    hw.poke(BLDCNT, bldcnt);
                    hw.poke(BLDALPHA, 8u16 | 8 << 8);
                    hw.poke(BLDY, 16u16);
                });
                assert_screen(&hw, &format!("{rendering:?}, BLDCNT {bldcnt:#x}"), |x, y| {
                    if (50..58).contains(&x) && (20..28).contains(&y) { blend(SPRITE, TOP, 8, 8) } else { TOP }
                });
            }
        }
    }

    /// A semi-transparent sprite *behind* BG0 (priority 2, BG1 moved to 3 so the sprite is
    /// right under BG0): the top pixel is BG0's, which isn't semi-transparent and isn't a 1st
    /// target, so nothing blends, even with OBJ a 2nd target.
    #[test]
    fn a_semi_transparent_sprite_behind_a_background_changes_nothing() {
        const OAM: u32 = 0x0700_0000;
        const SHOW_OBJ: u16 = 1 << 12;
        const OBJ_SECOND: u16 = 1 << 12;
        for rendering in RENDERINGS {
            let hw = flat_frame(rendering, SHOW_OBJ, 2, |hw| {
                hw.poke(BACKDROP + 0x202, 0x7C1Fu16);
                for offset in (0..32).step_by(2) {
                    hw.poke(VRAM + 0x1_0020 + offset, 0x1111u16);
                }
                for sprite in 1..128 {
                    hw.poke(OAM + sprite * 8, 1u16 << 9);
                }
                hw.poke(OAM, 20u16 | 1 << 10); // semi-transparent
                hw.poke(OAM + 2, 50u16);
                hw.poke(OAM + 4, 1u16 | 2 << 10); // tile 1, priority 2: behind BG0 (0)
                hw.poke(BG1CNT, 3u16 | 2 << 2 | 25 << 8);
                hw.poke(BLDCNT, OBJ_SECOND);
                hw.poke(BLDALPHA, 8u16 | 8 << 8);
            });
            assert_screen(&hw, &format!("{rendering:?}"), |_, _| TOP);
        }
    }

    /// Forced blank: white lines, whatever the layers.
    #[test]
    fn forced_blank_is_white() {
        const FORCED_BLANK: u16 = 1 << 7;
        for rendering in RENDERINGS {
            let hw = flat_frame(rendering, FORCED_BLANK, 1, |_| {});
            assert_screen(&hw, &format!("{rendering:?}"), |_, _| 0x7FFF);
        }
    }

    /// Green swap: each pair of pixels (even x, odd x) exchanges its green channels. A mode 3
    /// bitmap of distinct colours.
    #[test]
    fn green_swap_exchanges_each_pairs_green() {
        let pattern = |x: usize, y: usize| ((x * 37 + y * 101) % 0x7FFF) as u16;
        let green = |color: u16| color & 0x03E0;
        for rendering in RENDERINGS {
            let mut hw = Hardware::with_rendering(Timing::Scheduling, rendering);
            for y in 0..HEIGHT {
                for x in 0..WIDTH {
                    hw.poke(VRAM + 2 * (y * WIDTH + x) as u32, pattern(x, y));
                }
            }
            hw.poke(BG2PA, ONE);
            hw.poke(BG2PD, ONE);
            hw.poke(GREEN_SWAP, 1u16);
            hw.poke(DISPCNT, MODE_3 | SHOW_BG2);
            run_to(&mut hw, FRAME);
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| green(pattern(x ^ 1, y)) | pattern(x, y) & !0x03E0);
        }
    }
}
