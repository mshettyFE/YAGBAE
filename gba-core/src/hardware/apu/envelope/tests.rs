//! The envelope: loading its fields and stepping the volume.

use super::*;

/// `restart` loads the volume and step time from the control register (bits 8–15), and the
/// volume changes after `period` ticks.
#[test]
fn restart_loads_the_fields() {
    // Step time 3 (bits 8–10), decrease (bit 11 = 0), initial volume 12 (bits 12–15).
    let mut envelope = Envelope::default();
    envelope.restart(0xC300);
    assert_eq!(envelope.volume(), 12);
    envelope.step();
    envelope.step();
    assert_eq!(envelope.volume(), 12, "still counting");
    envelope.step();
    assert_eq!(envelope.volume(), 11, "one step after three ticks");
}

/// Increasing raises the volume and stops at 15; decreasing stops at 0.
#[test]
fn the_volume_saturates() {
    let mut up = Envelope::default();
    up.restart(1 << 8 | 1 << 11 | 14 << 12); // step 1, increase, initial 14
    up.step();
    assert_eq!(up.volume(), 15);
    up.step();
    assert_eq!(up.volume(), 15, "clamped");

    let mut down = Envelope::default();
    down.restart(1 << 8 | 0 << 11 | 1 << 12); // step 1, decrease, initial 1
    down.step();
    assert_eq!(down.volume(), 0);
    down.step();
    assert_eq!(down.volume(), 0, "clamped");
}

/// A step time of 0 is no envelope: the volume stays where it started.
#[test]
fn step_time_0_is_off() {
    let mut envelope = Envelope::default();
    envelope.restart(13 << 12);
    for _ in 0..100 {
        envelope.step();
    }
    assert_eq!(envelope.volume(), 13);
}
