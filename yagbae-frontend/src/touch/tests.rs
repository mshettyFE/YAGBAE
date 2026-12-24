use super::*;

/// The band used by most tests: wide enough for the full layout.
fn band() -> Pad {
    Pad::band(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 200.0)))
}

/// The center of `button`'s control in `pad`.
fn center(pad: &Pad, button: Button) -> egui::Pos2 {
    pad.buttons.iter().find(|(b, _)| *b == button).unwrap_or_else(|| panic!("{button:?} has a control")).1.center()
}

fn touch(id: u64, phase: egui::TouchPhase, pos: egui::Pos2) -> Touch {
    Touch { id, phase, pos }
}

fn keys(buttons: &[Button]) -> Keys {
    buttons.iter().copied().collect()
}

#[test]
fn one_finger_presses_a_button() {
    let pad = band();
    let mut fingers = Fingers::default();
    assert_eq!(fingers.update(&[touch(1, egui::TouchPhase::Start, center(&pad, Button::A))], &pad, false), keys(&[Button::A]));
}

#[test]
fn two_fingers_press_two_buttons() {
    let pad = band();
    let mut fingers = Fingers::default();
    let touches = [touch(1, egui::TouchPhase::Start, center(&pad, Button::A)), touch(2, egui::TouchPhase::Start, center(&pad, Button::Left))];
    assert_eq!(fingers.update(&touches, &pad, false), keys(&[Button::A, Button::Left]));
}

#[test]
fn sliding_moves_the_press() {
    let pad = band();
    let mut fingers = Fingers::default();
    assert_eq!(fingers.update(&[touch(1, egui::TouchPhase::Start, center(&pad, Button::Left))], &pad, false), keys(&[Button::Left]));
    assert_eq!(
        fingers.update(&[touch(1, egui::TouchPhase::Move, center(&pad, Button::Right))], &pad, false),
        keys(&[Button::Right]),
        "the finger slid from Left to Right"
    );
}

#[test]
fn sliding_off_the_controls_releases() {
    let pad = band();
    let mut fingers = Fingers::default();
    assert_eq!(fingers.update(&[touch(1, egui::TouchPhase::Start, center(&pad, Button::Up))], &pad, false), keys(&[Button::Up]));
    assert_eq!(fingers.update(&[touch(1, egui::TouchPhase::Move, egui::pos2(-10.0, -10.0))], &pad, false), Keys::default(), "dragging off releases");
}

#[test]
fn lifting_and_cancelling_release() {
    let pad = band();
    let mut fingers = Fingers::default();
    for phase in [egui::TouchPhase::End, egui::TouchPhase::Cancel] {
        assert_eq!(fingers.update(&[touch(1, egui::TouchPhase::Start, center(&pad, Button::B))], &pad, false), keys(&[Button::B]));
        assert_eq!(fingers.update(&[touch(1, phase, center(&pad, Button::B))], &pad, false), Keys::default(), "{phase:?} releases");
    }
}

#[test]
fn opposite_directions_are_refused_unless_allowed() {
    let pad = band();
    let mut fingers = Fingers::default();
    let both = [touch(1, egui::TouchPhase::Start, center(&pad, Button::Left)), touch(2, egui::TouchPhase::Start, center(&pad, Button::Right))];
    assert_eq!(fingers.update(&both, &pad, false), Keys::default(), "Left+Right count as neither");
    assert_eq!(fingers.update(&both, &pad, true), keys(&[Button::Left, Button::Right]), "unless allowed");
}

#[test]
fn a_touch_off_the_controls_presses_nothing() {
    let pad = band();
    assert_eq!(pad.hit(egui::pos2(-10.0, -10.0)), None);
    let mut fingers = Fingers::default();
    assert_eq!(fingers.update(&[touch(1, egui::TouchPhase::Start, egui::pos2(-10.0, -10.0))], &pad, false), Keys::default());
}

#[test]
fn the_geometry_covers_every_button() {
    let pad = band();
    assert_eq!(pad.buttons.len(), 10, "all ten controls");
    for button in Button::ALL {
        assert!(pad.buttons.iter().any(|(b, _)| *b == button), "{button:?} is placed");
    }
    // The two gutters together also cover all ten.
    let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 500.0));
    let mut gutters = Pad::gutter(rect, Side::Left).buttons;
    gutters.extend(Pad::gutter(rect, Side::Right).buttons);
    assert_eq!(gutters.len(), 10);
    for button in Button::ALL {
        assert!(gutters.iter().any(|(b, _)| *b == button), "{button:?} is placed in a gutter");
    }
}
