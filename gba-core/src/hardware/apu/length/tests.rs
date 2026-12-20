//! The length counter: loading, the flag, expiry, and the reload-only-at-zero rule.

use super::*;

/// A trigger takes the complement of the data: `max - data`, so 0 gives `max` and `max - 1`
/// gives 1.
#[test]
fn load_takes_the_complement() {
    let cases = [(0, 64, 64), (63, 64, 1), (0, 256, 256), (255, 256, 1), (0x20, 64, 32)];
    for (data, max, expected) in cases {
        let mut length = Length::default();
        length.load(data, 0, max);
        assert_eq!(length.counter(), expected, "data {data}, max {max}");
    }
}

/// With the flag clear the counter never steps, and so never expires.
#[test]
fn without_the_flag_it_never_counts() {
    let mut length = Length::default();
    length.load(0, 0, 64); // flag bit 14 clear
    for _ in 0..100 {
        assert!(!length.step());
    }
    assert_eq!(length.counter(), 64);
}

/// With the flag set it counts down and reports expiry exactly at 0.
#[test]
fn expires_at_zero() {
    let mut length = Length::default();
    length.load(62, 1 << 14, 64); // data 62 -> counter 2
    assert_eq!(length.counter(), 2);
    assert!(!length.step(), "one left");
    assert!(length.step(), "expired");
    assert!(!length.step(), "already run out");
}

/// A trigger reloads only once the counter has run out; while it's counting, the counter keeps
/// its value.
#[test]
fn reloads_only_at_zero() {
    let mut length = Length::default();
    length.load(0, 1 << 14, 64); // 64
    length.step(); // 63
    length.load(63, 1 << 14, 64); // running: data 63 would be 1, but it's ignored
    assert_eq!(length.counter(), 63);

    let mut length = Length::default();
    length.load(63, 1 << 14, 64); // counter 1
    assert!(length.step(), "run out");
    length.load(63, 1 << 14, 64); // 0: reload
    assert_eq!(length.counter(), 1);
}
