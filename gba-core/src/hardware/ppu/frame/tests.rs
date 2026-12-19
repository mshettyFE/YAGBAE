//! The frame buffer's primitives: size, reading and writing pixels and lines, bit 15, bounds.

use super::*;

const WHITE: u16 = 0x7FFF;
const RED: u16 = 0x001F;
const BLUE: u16 = 0x7C00;

#[test]
fn a_new_frame_is_240_by_160_and_black() {
    let frame = Frame::default();
    assert_eq!(frame.pixels().len(), 240 * 160);
    assert!(frame.pixels().iter().all(|&color| color == 0));
}

/// A pixel set reads back, at its own place only: the corners land where they should.
#[test]
fn set_pixels_read_back_at_their_place() {
    let mut frame = Frame::default();
    frame.set_pixel(0, 0, RED);
    frame.set_pixel(239, 0, BLUE);
    frame.set_pixel(0, 159, WHITE);
    frame.set_pixel(239, 159, RED | BLUE);
    assert_eq!([frame.pixel(0, 0), frame.pixel(239, 0), frame.pixel(0, 159), frame.pixel(239, 159)], [RED, BLUE, WHITE, RED | BLUE]);
    assert_eq!(frame.pixels()[239], BLUE, "row by row: (239, 0) is the first row's last");
    assert_eq!(frame.pixels()[240], 0, "(0, 1) starts the second row");
    assert_eq!(frame.pixels().iter().filter(|&&color| color != 0).count(), 4);
}

/// Bit 15 isn't colour: it's dropped, so frames that look the same are equal.
#[test]
fn bit_15_is_dropped() {
    let mut frame = Frame::default();
    frame.set_pixel(5, 5, 0x8000 | RED);
    assert_eq!(frame.pixel(5, 5), RED);
    let mut same = Frame::default();
    same.set_pixel(5, 5, RED);
    assert_eq!(frame, same);
}

#[test]
fn a_line_is_one_row_left_to_right() {
    let mut frame = Frame::default();
    for x in 0..WIDTH {
        frame.set_pixel(x, 7, x as u16);
    }
    assert_eq!(frame.line(7), (0..240).collect::<Vec<u16>>());
    assert!(frame.line(6).iter().chain(frame.line(8)).all(|&color| color == 0), "neighbours untouched");
}

/// Past the right edge panics, rather than landing on the next line.
#[test]
#[should_panic(expected = "outside")]
fn past_the_right_edge_panics() {
    Frame::default().set_pixel(240, 0, RED);
}

#[test]
#[should_panic(expected = "outside")]
fn past_the_last_line_panics() {
    Frame::default().pixel(0, 160);
}

/// Clones are equal and independent; one changed pixel makes them differ.
#[test]
fn frames_compare_pixel_for_pixel() {
    let mut frame = Frame::default();
    frame.set_pixel(100, 100, WHITE);
    let mut other = frame.clone();
    assert_eq!(frame, other);
    other.set_pixel(100, 101, WHITE);
    assert_ne!(frame, other);
    assert_eq!(frame.pixel(100, 101), 0, "the clone doesn't share pixels");
}

#[test]
fn debug_is_a_summary() {
    let mut frame = Frame::default();
    frame.set_pixel(1, 1, WHITE);
    assert_eq!(format!("{frame:?}"), "Frame(240 × 160, 1 pixels not black)");
}

#[test]
fn rgb8_widens_each_channel() {
    assert_eq!(Frame::rgb8(0x0000), [0, 0, 0]);
    assert_eq!(Frame::rgb8(0x7FFF), [255, 255, 255]);
    assert_eq!(Frame::rgb8(0x001F), [255, 0, 0], "red is bits 0–4");
    assert_eq!(Frame::rgb8(0x03E0), [0, 255, 0], "green is bits 5–9");
    assert_eq!(Frame::rgb8(0x7C00), [0, 0, 255], "blue is bits 10–14");
    assert_eq!(Frame::rgb8(0x0010), [132, 0, 0], "16 << 3 | 16 >> 2");
    assert_eq!(Frame::rgb8(0x8000), [0, 0, 0], "bit 15 isn't a colour");
}
