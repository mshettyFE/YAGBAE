//! The per-channel conversions and their gains: every channel spans ±`FULL`.

use super::*;

/// The full-scale magnitude as a signed `Level`, for comparisons.
const MAX: Level = FULL as Level;

/// A square or noise bit spans ±`FULL` at full envelope volume, and 0 at silence.
#[test]
fn psg_levels() {
    assert_eq!(psg_level(true, psg_gain(15)), MAX);
    assert_eq!(psg_level(false, psg_gain(15)), -MAX);
    assert_eq!(psg_level(true, psg_gain(0)), 0);
    assert_eq!(psg_level(false, psg_gain(0)), 0);
}

/// The wave digit is centered at 8 and spans ±`FULL` at 100%; the gain is mute/100/50/25%, or
/// 75% when forced.
#[test]
fn wave_levels() {
    assert_eq!(wave_level(8, wave_gain(1, false)), 0);
    assert_eq!(wave_level(0, wave_gain(1, false)), -MAX);
    assert_eq!(wave_level(15, wave_gain(1, false)), MAX * 7 / 8);
    assert_eq!(wave_level(0, wave_gain(2, false)), -MAX / 2, "50%");
    assert_eq!(wave_level(0, wave_gain(3, false)), -MAX / 4, "25%");
    assert_eq!(wave_level(0, wave_gain(0, true)), -MAX * 3 / 4, "forced 75%");
    assert_eq!(wave_level(0, wave_gain(0, false)), 0, "mute");
}

/// A FIFO's signed sample spans ±`FULL` at 100%, half that at 50%. (The mixer weights a FIFO
/// ×4 for its share of the mix; that isn't here.)
#[test]
fn fifo_levels() {
    assert_eq!(fifo_level(0x80, fifo_gain(true)), -MAX, "-128 at 100%");
    assert_eq!(fifo_level(127, fifo_gain(true)), 127);
    assert_eq!(fifo_level(127, fifo_gain(false)), 63, "50%");
}

/// The envelope gain scales the whole envelope, not just its maximum.
#[test]
fn envelope_gain_spans_zero_to_full() {
    assert_eq!(psg_level(true, psg_gain(7)), MAX * 7 / 15);
    assert_eq!(psg_level(true, psg_gain(8)), MAX * 8 / 15);
    assert_eq!(psg_level(false, psg_gain(8)), -(MAX * 8 / 15));
}

/// The global volumes: master 0-7 and the `SOUNDCNT_H` PSG volume, composed with `then`.
#[test]
fn global_gains() {
    assert_eq!(master_gain(0), Gain(0));
    assert_eq!(master_gain(7), Gain(GAIN_FULL));
    assert_eq!(master_gain(4), Gain(GAIN_FULL * 4 / 7));
    assert_eq!(psg_volume_gain(0), Gain(GAIN_FULL * 25 / 100));
    assert_eq!(psg_volume_gain(1), Gain(GAIN_FULL * 50 / 100));
    assert_eq!(psg_volume_gain(2), Gain(GAIN_FULL));
    assert_eq!(psg_volume_gain(3), Gain(GAIN_FULL), "3 is Prohibited; 100%");
    assert_eq!(master_gain(7).then(psg_volume_gain(1)), psg_volume_gain(1));
    assert_eq!(psg_volume_gain(1).scale_level(FULL as Level), FULL as Level / 2);
    assert_eq!(master_gain(0).scale_level(FULL as Level), 0);
}
