//! The reload functions and the divider.

use super::*;

/// A fresh divider counts a whole reload, then fires and reloads.
#[test]
fn a_divider_counts_a_reload() {
    let mut divider = Divider::new(3);
    assert!(!divider.tick());
    assert!(!divider.tick());
    assert!(divider.tick(), "the third tick fires");
    assert!(!divider.tick(), "and it starts over");
}

/// A frequency write sets the reload; the count in flight keeps running.
#[test]
fn a_new_reload_waits_for_the_reset() {
    let mut divider = Divider::new(5);
    assert!(!divider.tick()); // count 5 -> 4
    divider.set_reload(2);
    assert_eq!(divider.reload(), 2);
    for _ in 0..3 {
        assert!(!divider.tick()); // 4 -> 3 -> 2 -> 1
    }
    assert!(divider.tick(), "the old count runs out"); // 1 -> 0 fires, reload 2
    assert!(!divider.tick()); // 2 -> 1
    assert!(divider.tick()); // 1 -> 0 fires
}

/// A restart resets the count, so the full reload runs again.
#[test]
fn restart_resets_the_count() {
    let mut divider = Divider::new(4);
    assert!(!divider.tick());
    divider.restart();
    for _ in 0..3 {
        assert!(!divider.tick());
    }
    assert!(divider.tick());
}

/// `advance(cycles)` is exactly `cycles` ticks: the same number of fires, the same phase. The
/// reference is the per-cycle `tick`, which shares no arithmetic with the division.
#[test]
fn advance_matches_ticking() {
    for reload in [1u32, 2, 3, 7, 16, 32768] {
        for cycles in [0u64, 1, reload as u64 - 1, reload as u64, reload as u64 + 1, 3 * reload as u64, 1000 + reload as u64] {
            let mut ticking = Divider::new(reload);
            let mut advanced = Divider::new(reload);
            let fired = (0..cycles).filter(|_| ticking.tick()).count() as u64;
            assert_eq!(advanced.advance(cycles), fired, "reload {reload}, cycles {cycles}");
            assert_eq!(advanced, ticking, "reload {reload}, cycles {cycles}: same phase");
        }
    }
}

/// The reloads match the frequencies: `131072/(2048-n)` (square), `2097152/(2048-n)` (wave) and
/// `524288/r/2^(s+1)` (noise), against a 2^24 Hz master clock.
#[test]
fn reloads_match_the_frequencies() {
    assert_eq!(square_reload(0), 32768);
    assert_eq!(square_reload(2047), 16);
    assert_eq!(wave_reload(0), 16384);
    assert_eq!(wave_reload(2047), 8);
    assert_eq!(noise_reload(1, 0), 64);
    assert_eq!(noise_reload(0, 0), 32);
    assert_eq!(noise_reload(7, 15), 7 << 21);
    // Only the 11-bit frequency field matters.
    assert_eq!(square_reload(0xFFFF), square_reload(2047));
    assert_eq!(wave_reload(0xFFFF), wave_reload(2047));
}

/// The clocks' setters update each divider's reload.
#[test]
fn clock_setters() {
    let mut clocks = SampleClocks::default();
    clocks.set_square(1, 100);
    assert_eq!(clocks.square(1).reload(), square_reload(100));
    clocks.set_wave(200);
    assert_eq!(clocks.wave().reload(), wave_reload(200));
    clocks.set_noise(3, 4);
    assert_eq!(clocks.noise().reload(), noise_reload(3, 4));
}
