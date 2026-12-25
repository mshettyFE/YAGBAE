//! Windows: up to four screen regions, each allowing its own set of layers and colour effects.
//! Values from GBATEK ("LCD I/O Window Feature").
//!
//! Pure decoding and lookup, on plain values.
//! Windows aren't layers and have no priority; the renderer leaves out the layers a
//! pixel's region hides, and the rest is compositing as usual.

use super::compositor::{Layer, Layers};
use super::frame::{HEIGHT, WIDTH};
use crate::field::Field;

/// `DISPCNT` bits 13–15: window 0, window 1 and the OBJ window enabled.
const WINDOW_0_ON: Field<u16> = Field::bit(13);
const WINDOW_1_ON: Field<u16> = Field::bit(14);
const OBJ_WINDOW_ON: Field<u16> = Field::bit(15);
/// A rectangle register (`WINnH`, `WINnV`): the end edge (right / bottom, plus 1) in bits 0–7,
/// the start edge (left / top) in bits 8–15.
const EDGE_END: Field<u16> = Field::new(0, 8);
const EDGE_START: Field<u16> = Field::new(8, 8);
/// `WININ` / `WINOUT`: two controls, in bits 0–5 and 8–13.
const FIRST_CONTROL: Field<u16> = Field::new(0, 6);
const SECOND_CONTROL: Field<u16> = Field::new(8, 6);
/// A control: bits 0–4 allow BG0–BG3 and OBJ (`Layer`'s bit order), bit 5 colour effects. Bit
/// 5 isn't `Layer::Backdrop`: the backdrop can't be hidden.
const CONTROL_LAYERS: Field<u16> = Field::new(0, 5);
const CONTROL_EFFECTS: Field<u16> = Field::bit(5);

/// What a pixel's region allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowControl {
    /// The layers that may show here (BG0–BG3, OBJ).
    pub layers: Layers,
    /// Whether colour effects may apply here.
    pub effects: bool,
}

impl WindowControl {
    /// From a 6-bit control.
    fn new(control: u16) -> WindowControl {
        WindowControl { layers: Layers::from_bits(CONTROL_LAYERS.get(control)), effects: CONTROL_EFFECTS.flag(control) }
    }

    /// No windows enabled: everything allowed everywhere.
    fn everything() -> WindowControl {
        WindowControl { layers: [Layer::Bg0, Layer::Bg1, Layer::Bg2, Layer::Bg3, Layer::Obj].into_iter().collect(), effects: true }
    }
}

/// One edge pair, `start..end`: the pixels from `start` up to, not including, `end`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Span {
    start: usize,
    end: usize,
}

impl Span {
    /// From a rectangle register, on an axis of `limit` pixels. GBATEK: "Garbage values of
    /// X2>240 or X1>X2 are interpreted as X2=240" (Y likewise with 160). *Verify*: hardware may
    /// wrap instead when X1 > X2.
    fn new(register: u16, limit: usize) -> Span {
        let (start, end) = (EDGE_START.get(register) as usize, EDGE_END.get(register) as usize);
        Span { start, end: if end > limit || start > end { limit } else { end } }
    }

    fn contains(self, at: usize) -> bool {
        (self.start..self.end).contains(&at)
    }
}

/// A rectangular window: its edges, and what it allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rectangle {
    x: Span,
    y: Span,
    control: WindowControl,
}

impl Rectangle {
    fn contains(&self, x: usize, y: usize) -> bool {
        self.x.contains(x) && self.y.contains(y)
    }
}

/// The windows as one stretch sees them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Windows {
    /// The regions, or `None` when no window is enabled: no regions, nothing hidden.
    regions: Option<Regions>,
}

/// At least one window enabled, and "outside" with them. A disabled window is `None`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Regions {
    window_0: Option<Rectangle>,
    window_1: Option<Rectangle>,
    obj_window: Option<WindowControl>,
    outside: WindowControl,
}

/// The x positions where a pixel's window control can change on a line: window 0's left and
/// right edges then window 1's, at most four. A window that's disabled, or whose y span doesn't
/// cover the line, contributes none. Order doesn't matter to the caller, which takes the nearest
/// edge after the pixel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Edges {
    /// The first `len` are the edges; the rest are filler, never read.
    at: [usize; 4],
    len: usize,
}

impl Edges {
    /// The edges, window 0's pair then window 1's.
    pub fn as_slice(&self) -> &[usize] {
        &self.at[..self.len]
    }
}

impl Windows {
    /// The x positions where a pixel's control can change on line `y`: the windows' left and
    /// right edges (when their y span covers `y`). The OBJ window is a per-pixel flag, not an x
    /// span: the caller breaks runs on the sprite line for it.
    pub(super) fn x_edges(&self, y: usize) -> Edges {
        let mut edges = Edges { at: [0; 4], len: 0 };
        let Some(Regions { window_0, window_1, .. }) = &self.regions else {
            return edges;
        };
        for rectangle in [window_0, window_1].into_iter().flatten() {
            if rectangle.y.contains(y) {
                edges.at[edges.len] = rectangle.x.start;
                edges.at[edges.len + 1] = rectangle.x.end;
                edges.len += 2;
            }
        }
        edges
    }

    /// Decode `DISPCNT`'s window enables, the rectangles and the controls.
    pub fn new(dispcnt: u16, [win0h, win1h, win0v, win1v]: [u16; 4], winin: u16, winout: u16) -> Windows {
        if !(WINDOW_0_ON.flag(dispcnt) || WINDOW_1_ON.flag(dispcnt) || OBJ_WINDOW_ON.flag(dispcnt)) {
            return Windows { regions: None };
        }
        let rectangle = |on: Field<u16>, h, v, control| {
            on.flag(dispcnt).then(|| Rectangle { x: Span::new(h, WIDTH), y: Span::new(v, HEIGHT), control: WindowControl::new(control) })
        };
        Windows {
            regions: Some(Regions {
                window_0: rectangle(WINDOW_0_ON, win0h, win0v, FIRST_CONTROL.get(winin)),
                window_1: rectangle(WINDOW_1_ON, win1h, win1v, SECOND_CONTROL.get(winin)),
                obj_window: OBJ_WINDOW_ON.flag(dispcnt).then(|| WindowControl::new(SECOND_CONTROL.get(winout))),
                outside: WindowControl::new(FIRST_CONTROL.get(winout)),
            }),
        }
    }

    /// What pixel `x`, `y` may show: its region's control. `in_obj_window`: the sprite stage
    /// marks this pixel as OBJ window (always false until sprites exist). Window 0 first, then
    /// window 1, the OBJ window, outside.
    pub fn at(&self, x: usize, y: usize, in_obj_window: bool) -> WindowControl {
        let Some(Regions { window_0, window_1, obj_window, outside }) = &self.regions else {
            return WindowControl::everything();
        };
        let inside = |window: &Option<Rectangle>| window.filter(|w| w.contains(x, y)).map(|w| w.control);
        inside(window_0).or_else(|| inside(window_1)).or_else(|| obj_window.filter(|_| in_obj_window)).unwrap_or(*outside)
    }
}

#[cfg(test)]
mod tests;
