//! The fixed-point decoding and the per-pixel mapping, on plain values.

use super::*;

/// 1.0 in 8.8 fixed point, written out.
const ONE: i32 = 0x100;

#[test]
fn parameters_are_signed_8_8() {
    assert_eq!(parameter(0x0100), ONE, "1.0");
    assert_eq!(parameter(0x0080), ONE / 2, "0.5");
    assert_eq!(parameter(0xFF00), -ONE, "-1.0");
    assert_eq!(parameter(0x8000), -128 * ONE, "the most negative: -128.0");
    assert_eq!(parameter(0x7FFF), 0x7FFF, "the largest: 127 and 255/256");
}

/// 28 bits, sign at bit 27; the high half's top 4 bits are ignored.
#[test]
fn reference_points_are_signed_28_bit() {
    assert_eq!(reference_point(0x0A00, 0x0000), 10 * ONE, "10.0");
    assert_eq!(reference_point(0x0080, 0x0000), ONE / 2, "0.5");
    assert_eq!(reference_point(0xFF00, 0x0FFF), -ONE, "-1.0: all 28 bits set but the fraction");
    assert_eq!(reference_point(0x0000, 0x0800), -(1 << 27), "bit 27 alone: the most negative");
    assert_eq!(reference_point(0xFFFF, 0x07FF), (1 << 27) - 1, "the largest");
    assert_eq!(reference_point(0x0100, 0xF000), ONE, "bits 28-31 ignored");
    assert_eq!(reference_point(0xFF00, 0xFFFF), -ONE, "a plain signed 32-bit -1.0 works too");
}

fn line(origin: (i32, i32), step: (i32, i32)) -> AffineLine {
    AffineLine { origin, step }
}

#[test]
fn the_identity_maps_each_pixel_to_itself() {
    let identity = line((0, 7 * ONE), (ONE, 0));
    assert_eq!([identity.at(0), identity.at(1), identity.at(239)], [(0, 7), (1, 7), (239, 7)]);
}

#[test]
fn the_origin_scrolls() {
    let scrolled = line((10 * ONE, -3 * ONE), (ONE, 0));
    assert_eq!([scrolled.at(0), scrolled.at(5)], [(10, -3), (15, -3)]);
}

/// A step of 0.5: each background pixel covers two screen pixels (a 2× zoom).
#[test]
fn a_half_step_doubles_each_pixel() {
    let zoomed = line((0, 0), (ONE / 2, 0));
    assert_eq!([zoomed.at(0), zoomed.at(1), zoomed.at(2), zoomed.at(3)], [(0, 0), (0, 0), (1, 0), (1, 0)]);
}

/// A step in y per pixel: the line runs diagonally through the background (rotation).
#[test]
fn a_step_in_y_runs_diagonally() {
    let diagonal = line((0, 0), (ONE, ONE));
    assert_eq!([diagonal.at(0), diagonal.at(3)], [(0, 0), (3, 3)]);
}

/// Rounding is down, not toward zero: -0.5 is pixel -1, so a mirrored background doesn't get
/// pixel 0 twice.
#[test]
fn fractions_round_down() {
    let mirrored = line((0, 0), (-ONE / 2, 0));
    assert_eq!([mirrored.at(0), mirrored.at(1), mirrored.at(2), mirrored.at(3)], [(0, 0), (-1, 0), (-1, 0), (-2, 0)]);
}
