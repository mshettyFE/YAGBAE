//! The on-screen touch controls: where they sit (pure geometry) and which buttons a set of
//! fingers is pressing (a pure state machine). No window and no egui events here, so both are
//! unit-tested; `app.rs` converts `egui::Event::Touch` (and the desktop mouse) into [`Touch`]es
//! and draws the [`Pad`].

use std::collections::BTreeMap;

use yagbae_core::state::{Button, Keys};

use crate::session::without_opposites;

/// A finger update this frame, from a real touch or the desktop mouse standing in as one finger.
/// The phase is egui's own ([`egui::TouchPhase`]); no parallel enum.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touch {
    /// Stable for a finger from `Start` to `End`/`Cancel`.
    pub id: u64,
    pub phase: egui::TouchPhase,
    pub pos: egui::Pos2,
}

/// Which gutter a [`Pad::gutter`] is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// The control rectangles for one area (a bottom band, one side gutter, or an overlay). Recomputed
/// from the area each frame; hit-tested against incoming fingers.
#[derive(Clone, Debug, Default)]
pub struct Pad {
    pub buttons: Vec<(Button, egui::Rect)>,
}

impl Pad {
    /// A wide band (a portrait bottom band, or the whole screen as an overlay): the D-pad on the
    /// left, A/B on the right, L/R at the top corners, Start/Select in the middle.
    pub fn band(rect: egui::Rect) -> Pad {
        let r = (rect.height() * 0.22).clamp(14.0, 38.0);
        let mut buttons = Vec::with_capacity(10);
        buttons.extend(dpad(egui::pos2(rect.left() + rect.width() * 0.24, rect.center().y), r));
        let a = egui::pos2(rect.right() - rect.width() * 0.22, rect.center().y - r * 0.9);
        let b = egui::pos2(a.x - r * 2.6, a.y + r * 1.6);
        buttons.push((Button::A, square(a, r)));
        buttons.push((Button::B, square(b, r)));
        buttons.push((Button::L, pill(egui::pos2(rect.left() + rect.width() * 0.14, rect.top() + r * 0.9), r * 1.3, r * 0.6)));
        buttons.push((Button::R, pill(egui::pos2(rect.right() - rect.width() * 0.14, rect.top() + r * 0.9), r * 1.3, r * 0.6)));
        buttons.push((Button::Select, pill(egui::pos2(rect.center().x - r * 1.5, rect.center().y), r * 1.1, r * 0.55)));
        buttons.push((Button::Start, pill(egui::pos2(rect.center().x + r * 1.5, rect.center().y), r * 1.1, r * 0.55)));
        Pad { buttons }
    }

    /// A narrow side gutter: the left has the D-pad (and L), the right the face buttons, R and
    /// Start/Select.
    pub fn gutter(rect: egui::Rect, side: Side) -> Pad {
        let r = (rect.width() * 0.32).clamp(14.0, 38.0);
        let center = rect.center();
        let mut buttons = Vec::with_capacity(5);
        match side {
            Side::Left => {
                buttons.extend(dpad(egui::pos2(center.x, center.y + r * 0.5), r));
                buttons.push((Button::L, pill(egui::pos2(center.x, rect.top() + r), r * 1.3, r * 0.6)));
            }
            Side::Right => {
                buttons.push((Button::R, pill(egui::pos2(center.x, rect.top() + r), r * 1.3, r * 0.6)));
                buttons.push((Button::A, square(egui::pos2(center.x, center.y - r), r)));
                buttons.push((Button::B, square(egui::pos2(center.x, center.y + r * 1.6), r)));
                buttons.push((Button::Select, pill(egui::pos2(center.x, rect.bottom() - r * 1.7), r * 1.1, r * 0.55)));
                buttons.push((Button::Start, pill(egui::pos2(center.x, rect.bottom() - r * 0.6), r * 1.1, r * 0.55)));
            }
        }
        Pad { buttons }
    }

    /// The control under `pos`, if any.
    pub fn hit(&self, pos: egui::Pos2) -> Option<Button> {
        self.buttons.iter().find(|(_, rect)| rect.contains(pos)).map(|&(button, _)| button)
    }
}

/// The four D-pad rectangles around `center`, as a plus with a dead zone in the middle.
fn dpad(center: egui::Pos2, r: f32) -> [(Button, egui::Rect); 4] {
    [
        (Button::Up, egui::Rect::from_min_max(center + egui::vec2(-r, -2.0 * r), center + egui::vec2(r, -r))),
        (Button::Down, egui::Rect::from_min_max(center + egui::vec2(-r, r), center + egui::vec2(r, 2.0 * r))),
        (Button::Left, egui::Rect::from_min_max(center + egui::vec2(-2.0 * r, -r), center + egui::vec2(-r, r))),
        (Button::Right, egui::Rect::from_min_max(center + egui::vec2(r, -r), center + egui::vec2(2.0 * r, r))),
    ]
}

/// A square control centered on `center`.
fn square(center: egui::Pos2, r: f32) -> egui::Rect {
    egui::Rect::from_center_size(center, egui::vec2(r * 2.0, r * 2.0))
}

/// A rounded (pill) control of half-width `half_w` and half-height `half_h`.
fn pill(center: egui::Pos2, half_w: f32, half_h: f32) -> egui::Rect {
    egui::Rect::from_center_size(center, egui::vec2(half_w * 2.0, half_h * 2.0))
}

/// Which control each finger is on. A finger presses whatever it's over *now*, so sliding on the
/// D-pad moves the press and dragging off releases it; lifting or cancelling releases it. Multiple
/// fingers are independent (multi-touch).
#[derive(Debug, Default)]
pub struct Fingers {
    held: BTreeMap<u64, Button>,
}

impl Fingers {
    /// Apply this update's fingers against `pad`, returning the buttons held. The
    /// opposite-directions rule is applied last (`allow_opposite` disables it).
    pub fn update(&mut self, touches: &[Touch], pad: &Pad, allow_opposite: bool) -> Keys {
        for touch in touches {
            match touch.phase {
                egui::TouchPhase::Start | egui::TouchPhase::Move => match pad.hit(touch.pos) {
                    Some(button) => {
                        self.held.insert(touch.id, button);
                    }
                    None => {
                        self.held.remove(&touch.id);
                    }
                },
                egui::TouchPhase::End | egui::TouchPhase::Cancel => {
                    self.held.remove(&touch.id);
                }
            }
        }
        let keys: Keys = self.held.values().copied().collect();
        without_opposites(keys, allow_opposite)
    }

    /// Whether any finger is on `button` (for drawing a pressed control).
    pub fn is_down(&self, button: Button) -> bool {
        self.held.values().any(|&held| held == button)
    }
}

#[cfg(test)]
mod tests;
