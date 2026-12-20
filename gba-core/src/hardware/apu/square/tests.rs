//! The duty patterns: their duty fractions and period. The exact phase is a choice (`square.rs`,
//! *verify*), so it isn't asserted here.

use super::*;

/// One period is 8 steps, returning to the start, and each pattern is as many high steps as its
/// duty says: 1, 2, 4, 6 of 8 (12.5%, 25%, 50%, 75%).
#[test]
fn duty_fractions() {
    for (duty, high) in [(0u16, 1), (1, 2), (2, 4), (3, 6)] {
        let mut square = Square::default();
        let steps: Vec<bool> = (0..8).map(|_| square.step(duty)).collect();
        assert_eq!(steps.iter().filter(|&&b| b).count(), high, "duty {duty}");
        assert_eq!(square, Square::default(), "one period is 8 steps");
    }
}

/// The duty field is 2 bits: a higher value wraps.
#[test]
fn the_duty_field_wraps() {
    let mut a = Square::default();
    let mut b = Square::default();
    for _ in 0..8 {
        assert_eq!(a.step(0), b.step(4), "duty 4 behaves as duty 0");
    }
}

/// A restart returns the phase to the first step.
#[test]
fn restart_returns_to_the_first_step() {
    let mut square = Square::default();
    for _ in 0..3 {
        square.step(2);
    }
    square.restart(0);
    assert_eq!(square, Square::default(), "back at step 0");
}
