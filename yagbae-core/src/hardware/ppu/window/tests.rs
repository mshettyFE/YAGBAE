//! Windows on plain values: no window, one, their priority, the edges, the out-of-range edges,
//! the controls' layout. Register values written out from GBATEK's layouts.

use super::*;
use Layer::{Bg0, Bg1, Bg2, Bg3, Obj};

/// `DISPCNT` bits 13, 14, 15.
const WIN0_ON: u16 = 1 << 13;
const WIN1_ON: u16 = 1 << 14;
const OBJWIN_ON: u16 = 1 << 15;

/// A rectangle register: `start` in the high byte, `end` (exclusive) in the low.
fn edges(start: u16, end: u16) -> u16 {
    start << 8 | end
}

fn allows(layers: &[Layer], effects: bool) -> WindowControl {
    WindowControl { layers: layers.iter().copied().collect(), effects }
}

/// Controls, each region its own: window 0 BG0 only, window 1 BG1 + effects, outside BG2,
/// OBJ window BG3 + OBJ. `WININ`: window 0 in bits 0–5, window 1 in 8–13; `WINOUT`: outside
/// in 0–5, OBJ window in 8–13.
const WININ: u16 = 0b00_0001 | 0b10_0010 << 8;
const WINOUT: u16 = 0b00_0100 | 0b01_1000 << 8;
const WINDOW_0: [Layer; 1] = [Bg0];
const WINDOW_1: [Layer; 1] = [Bg1];
const OUTSIDE: [Layer; 1] = [Bg2];
const OBJ_WINDOW: [Layer; 2] = [Bg3, Obj];

/// Window 0 at x 10..20, y 30..40; window 1 at x 15..25, y 35..45 (overlapping window 0).
fn windows(dispcnt: u16) -> Windows {
    Windows::new(dispcnt, [edges(10, 20), edges(15, 25), edges(30, 40), edges(35, 45)], WININ, WINOUT)
}

/// No window enabled: every layer and effects everywhere, whatever the controls say.
#[test]
fn no_window_allows_everything() {
    let off = windows(0);
    assert_eq!(off.regions, None);
    assert_eq!(off.at(12, 32, true), allows(&[Bg0, Bg1, Bg2, Bg3, Obj], true));
}

/// Window 0 alone: its control inside, outside's elsewhere.
#[test]
fn inside_and_outside_window_0() {
    let w = windows(WIN0_ON);
    assert_eq!(w.at(12, 32, false), allows(&WINDOW_0, false));
    assert_eq!(w.at(5, 32, false), allows(&OUTSIDE, false));
    assert_eq!(w.at(12, 50, false), allows(&OUTSIDE, false));
}

/// The start edges are inside, the end edges (right + 1, bottom + 1) outside.
#[test]
fn start_edges_inside_end_edges_outside() {
    let w = windows(WIN0_ON);
    assert_eq!([w.at(10, 30, false), w.at(19, 39, false)], [allows(&WINDOW_0, false); 2]);
    assert_eq!([w.at(9, 30, false), w.at(20, 30, false), w.at(10, 29, false), w.at(10, 40, false)], [allows(&OUTSIDE, false); 4]);
}

/// `x_edges`: the enabled windows' left and right edges on a line their y span covers, ascending;
/// none for a disabled window, or a line outside its y span.
#[test]
fn edges_are_the_windows_sides_on_covered_lines() {
    assert!(windows(0).x_edges(35).as_slice().is_empty());
    assert_eq!(windows(WIN0_ON).x_edges(35).as_slice(), [10, 20]);
    assert!(windows(WIN0_ON).x_edges(50).as_slice().is_empty());
    // Both windows: window 0's sides, then window 1's.
    assert_eq!(windows(WIN0_ON | WIN1_ON).x_edges(35).as_slice(), [10, 20, 15, 25]);
    assert_eq!(windows(WIN0_ON | WIN1_ON).x_edges(30).as_slice(), [10, 20]);
    assert_eq!(windows(WIN0_ON | WIN1_ON).x_edges(40).as_slice(), [15, 25]);
}

/// Overlaps: window 0 over window 1 over the OBJ window over outside.
#[test]
fn window_priority() {
    let all = windows(WIN0_ON | WIN1_ON | OBJWIN_ON);
    assert_eq!(all.at(17, 37, true), allows(&WINDOW_0, false), "in all three: window 0");
    assert_eq!(all.at(22, 42, true), allows(&WINDOW_1, true), "in window 1 and the OBJ window: window 1");
    assert_eq!(all.at(100, 100, true), allows(&OBJ_WINDOW, false), "only the OBJ window");
    assert_eq!(all.at(100, 100, false), allows(&OUTSIDE, false), "none");
}

/// A disabled window is no region, even where its rectangle is; the OBJ window bit is ignored
/// unless the OBJ window is on.
#[test]
fn disabled_windows_are_no_region() {
    let only_1 = windows(WIN1_ON);
    assert_eq!(only_1.at(12, 37, false), allows(&OUTSIDE, false), "window 0's rectangle, window 0 off");
    assert_eq!(only_1.at(17, 37, false), allows(&WINDOW_1, true));
    assert_eq!(only_1.at(100, 100, true), allows(&OUTSIDE, false), "OBJ window off");
    assert_eq!(windows(OBJWIN_ON).at(12, 32, true), allows(&OBJ_WINDOW, false), "the OBJ window alone");
}

/// GBATEK: "X2>240 or X1>X2 are interpreted as X2=240", "Y2>160 or Y1>Y2 ... as Y2=160".
#[test]
fn out_of_range_ends_mean_the_screen_edge() {
    let w = |h, v| Windows::new(WIN0_ON, [h, 0, v, 0], WININ, WINOUT);
    let past = w(edges(200, 250), edges(0, 10));
    assert_eq!([past.at(239, 5, false), past.at(199, 5, false)], [allows(&WINDOW_0, false), allows(&OUTSIDE, false)], "X2 250: to 240");
    let backwards = w(edges(200, 100), edges(0, 10));
    assert_eq!([backwards.at(239, 5, false), backwards.at(150, 5, false)], [allows(&WINDOW_0, false), allows(&OUTSIDE, false)], "X1 > X2: X1 to 240");
    let tall = w(edges(0, 10), edges(150, 200));
    assert_eq!([tall.at(5, 159, false), tall.at(5, 149, false)], [allows(&WINDOW_0, false), allows(&OUTSIDE, false)], "Y2 200: to 160");
    let upside_down = w(edges(0, 10), edges(150, 20));
    assert_eq!(upside_down.at(5, 155, false), allows(&WINDOW_0, false), "Y1 > Y2: Y1 to 160");
}

/// An empty rectangle (start = end) contains nothing.
#[test]
fn an_empty_rectangle_is_never_inside() {
    let empty = Windows::new(WIN0_ON, [edges(50, 50), 0, edges(0, 160), 0], WININ, WINOUT);
    assert_eq!(empty.at(50, 10, false), allows(&OUTSIDE, false));
}

/// A control's bit 5 is effects, not the backdrop; bits 0–4 the layers in order.
#[test]
fn controls_decode() {
    assert_eq!(WindowControl::new(0b11_1111), allows(&[Bg0, Bg1, Bg2, Bg3, Obj], true));
    assert_eq!(WindowControl::new(0b01_0000), allows(&[Obj], false));
    assert!(!WindowControl::new(0b10_0000).layers.contains(Layer::Backdrop));
}

/// Windows through `Hardware`, both renderings: two flat text backgrounds, BG0 (palette entry
/// 1 everywhere) in front of BG1 (entry 2), so each pixel's colour says which layer the window
/// let through. Window 0 at x 40..100, y 30..90; window 1 at x 80..160, y 60..120.
mod drawing {
    use super::edges;
    use crate::hardware::Hardware;
    use crate::hardware::clocked::Timing;
    use crate::hardware::ppu::Rendering;
    use crate::hardware::ppu::frame::{HEIGHT, WIDTH};
    use crate::hardware::ppu::test_support::{
        BACKDROP, BG0CNT, BG1CNT, DISPCNT, FRAME, MODE_0, RENDERINGS, SHOW_BG0, SHOW_BG1, VRAM, WIN0_ON, WIN0H, WIN0V, WIN1_ON, WIN1H, WIN1V, WININ, WINOUT,
        run_to,
    };

    const BACKDROP_COLOR: u16 = 0x7C00;
    const BG0_COLOR: u16 = 0x001F;
    const BG1_COLOR: u16 = 0x03E0;
    /// Controls (bits 0–4: BG0–BG3, OBJ).
    const ALLOW_BG0: u16 = 1 << 0;
    const ALLOW_BG1: u16 = 1 << 1;

    /// Mode 0, BG0 (priority 0) and BG1 (priority 1) set up flat and shown, plus `dispcnt`'s
    /// window bits, the rectangles, and `winin` / `winout`; run one frame. BG0: tile 0 at
    /// character base 1, all index 1, map at screen base 24; BG1: tile 0 at character base 2,
    /// all index 2, map at screen base 25; maps all zeros (tile 0, palette 0).
    fn window_frame(rendering: Rendering, dispcnt: u16, winin: u16, winout: u16) -> Hardware {
        let mut hw = Hardware::with_rendering(Timing::Scheduling, rendering);
        hw.poke(BACKDROP, BACKDROP_COLOR);
        hw.poke(BACKDROP + 2, BG0_COLOR);
        hw.poke(BACKDROP + 4, BG1_COLOR);
        for offset in (0..32).step_by(2) {
            hw.poke(VRAM + 0x4000 + offset, 0x1111u16);
            hw.poke(VRAM + 0x8000 + offset, 0x2222u16);
        }
        hw.poke(BG0CNT, 1u16 << 2 | 24 << 8);
        hw.poke(BG1CNT, 1u16 | 2 << 2 | 25 << 8);
        hw.poke(WIN0H, edges(40, 100));
        hw.poke(WIN0V, edges(30, 90));
        hw.poke(WIN1H, edges(80, 160));
        hw.poke(WIN1V, edges(60, 120));
        hw.poke(WININ, winin);
        hw.poke(WINOUT, winout);
        hw.poke(DISPCNT, MODE_0 | SHOW_BG0 | SHOW_BG1 | dispcnt);
        run_to(&mut hw, FRAME);
        hw
    }

    fn in_window_0(x: usize, y: usize) -> bool {
        (40..100).contains(&x) && (30..90).contains(&y)
    }

    fn in_window_1(x: usize, y: usize) -> bool {
        (80..160).contains(&x) && (60..120).contains(&y)
    }

    fn assert_screen(hw: &Hardware, what: &str, pixel: impl Fn(usize, usize) -> u16) {
        for y in 0..HEIGHT {
            let expected: Vec<u16> = (0..WIDTH).map(|x| pixel(x, y)).collect();
            assert_eq!(hw.state.ppu.frame.line(y), expected, "{what}: line {y}");
        }
    }

    /// Window 0 allows only BG1: inside it BG0 is absent and BG1 behind shows; outside both
    /// are allowed and BG0 is in front.
    #[test]
    fn hiding_the_front_layer_shows_the_one_behind() {
        for rendering in RENDERINGS {
            let hw = window_frame(rendering, WIN0_ON, ALLOW_BG1, ALLOW_BG0 | ALLOW_BG1);
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| if in_window_0(x, y) { BG1_COLOR } else { BG0_COLOR });
        }
    }

    /// A region allowing no layer shows the backdrop: it can't be hidden.
    #[test]
    fn hiding_every_layer_shows_the_backdrop() {
        for rendering in RENDERINGS {
            let hw = window_frame(rendering, WIN0_ON, 0, ALLOW_BG0 | ALLOW_BG1);
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| if in_window_0(x, y) { BACKDROP_COLOR } else { BG0_COLOR });
        }
    }

    /// No window enabled: the controls hide nothing, even ones allowing nothing.
    #[test]
    fn no_window_enabled_hides_nothing() {
        for rendering in RENDERINGS {
            let hw = window_frame(rendering, 0, 0, 0);
            assert_screen(&hw, &format!("{rendering:?}"), |_, _| BG0_COLOR);
        }
    }

    /// Both must allow a layer: `DISPCNT` with BG0 off, window 0 allowing only BG0, shows the
    /// backdrop inside; outside, BG1.
    #[test]
    fn dispcnt_and_the_window_must_both_allow() {
        for rendering in RENDERINGS {
            let mut hw = window_frame(rendering, WIN0_ON, ALLOW_BG0, ALLOW_BG0 | ALLOW_BG1);
            // BG0 off from the start of the next frame.
            hw.poke(DISPCNT, MODE_0 | SHOW_BG1 | WIN0_ON);
            run_to(&mut hw, 2 * FRAME);
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| if in_window_0(x, y) { BACKDROP_COLOR } else { BG1_COLOR });
        }
    }

    /// Window 0 over window 1 where they overlap: window 0 allows only BG1, window 1 nothing,
    /// outside both.
    #[test]
    fn window_0_over_window_1() {
        for rendering in RENDERINGS {
            let hw = window_frame(rendering, WIN0_ON | WIN1_ON, ALLOW_BG1, ALLOW_BG0 | ALLOW_BG1);
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| match (in_window_0(x, y), in_window_1(x, y)) {
                (true, _) => BG1_COLOR,
                (false, true) => BACKDROP_COLOR,
                (false, false) => BG0_COLOR,
            });
        }
    }
}
