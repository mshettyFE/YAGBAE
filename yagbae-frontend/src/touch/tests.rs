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

/// The D-pad is deliberately larger than the face buttons (a bigger thumb target).
#[test]
fn the_dpad_is_larger_than_a_face_button() {
    let pad = band();
    let up = pad.buttons.iter().find(|(b, _)| *b == Button::Up).expect("Up").1;
    let a = pad.buttons.iter().find(|(b, _)| *b == Button::A).expect("A").1;
    assert!(up.width() > a.width(), "the D-pad arm ({}) is wider than A ({})", up.width(), a.width());
}

/// Whether `inner` lies within `outer` (a hair of tolerance for float rounding).
fn inside(outer: egui::Rect, inner: egui::Rect) -> bool {
    const E: f32 = 0.02;
    inner.min.x >= outer.min.x - E && inner.min.y >= outer.min.y - E && inner.max.x <= outer.max.x + E && inner.max.y <= outer.max.y + E
}

/// Whether `a` and `b` overlap with positive area (touching edges, like the D-pad's dead-zone
/// boundary, don't count).
fn overlaps(a: egui::Rect, b: egui::Rect) -> bool {
    const E: f32 = 0.02;
    a.min.x + E < b.max.x && b.min.x + E < a.max.x && a.min.y + E < b.max.y && b.min.y + E < a.max.y
}

/// Every control in `pad` is inside `rect`, and no two overlap.
fn assert_no_overlap(pad: &Pad, rect: egui::Rect, what: &str) {
    for (i, &(button, control)) in pad.buttons.iter().enumerate() {
        assert!(inside(rect, control), "{what}: {button:?} stays inside {rect:?}");
        for &(other, other_control) in &pad.buttons[i + 1..] {
            assert!(!overlaps(control, other_control), "{what}: {button:?} and {other:?} don't overlap");
        }
    }
}

/// The band (a portrait bottom band, or the whole screen as a landscape overlay) must place every
/// control inside its rect, with no overlaps, at the aspect ratios the screenshots hit.
#[test]
fn the_band_layout_fits_and_never_overlaps() {
    let sizes = [egui::vec2(415.0, 461.0), egui::vec2(690.0, 393.0), egui::vec2(360.0, 180.0), egui::vec2(320.0, 200.0), egui::vec2(200.0, 200.0)];
    for size in sizes {
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), size);
        let pad = Pad::band(rect);
        assert_eq!(pad.buttons.len(), 10, "band {size:?}");
        assert_no_overlap(&pad, rect, &format!("band {size:?}"));
    }
}

/// Each gutter must fit its width (the D-pad is the widest control) without overlapping.
#[test]
fn the_gutter_layout_fits_and_never_overlaps() {
    for width in [90.0, 120.0, 150.0, 190.0] {
        for height in [320.0, 420.0, 520.0] {
            let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(width, height));
            for side in [Side::Left, Side::Right] {
                let pad = Pad::gutter(rect, side);
                assert_eq!(pad.buttons.len(), 5, "gutter {side:?} {width}x{height}");
                assert_no_overlap(&pad, rect, &format!("gutter {side:?} {width}x{height}"));
            }
        }
    }
}
