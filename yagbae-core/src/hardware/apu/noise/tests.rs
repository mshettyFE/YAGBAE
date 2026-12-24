//! The polynomial counter: its seed, output and period.

use super::*;

/// Start/restart seeds the counter per the width.
#[test]
fn restart_seeds_the_counter() {
    let mut noise = Noise::default();
    noise.restart(false, 0);
    assert_eq!(noise.lfsr, SEED_15);
    noise.restart(true, 0);
    assert_eq!(noise.lfsr, SEED_7);
}

/// The first eight outputs from each seed.
#[test]
fn first_outputs() {
    // 15-bit from 0x4000: the seeded bit 14 walks down, so the first eight are low.
    let mut noise = Noise::default();
    noise.restart(false, 0);
    let outputs: Vec<bool> = (0..8).map(|_| noise.step(false)).collect();
    assert_eq!(outputs, [false; 8], "15-bit");

    // 7-bit from 0x40: bit 6 walks down to bit 0 and out on the seventh step.
    let mut noise = Noise::default();
    noise.restart(true, 0);
    let outputs: Vec<bool> = (0..8).map(|_| noise.step(true)).collect();
    assert_eq!(outputs, [false, false, false, false, false, false, true, false], "7-bit");
}

/// The counter is maximal: it returns to its seed after one full period.
#[test]
fn periods() {
    for (width7, period) in [(false, 32767), (true, 127)] {
        let mut noise = Noise::default();
        noise.restart(width7, 0);
        let seeded = noise.clone();
        for _ in 0..period {
            noise.step(width7);
        }
        assert_eq!(noise, seeded, "width7={width7}");
    }
}
