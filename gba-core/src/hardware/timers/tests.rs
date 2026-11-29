//! The registers, no time yet: read-back, the reload written apart from the counter, start
//! loading the reload, byte writes.

use super::*;
use Register::{Control, Counter};

/// IO offset of timer `n`'s `register`.
fn at(n: u32, register: Register) -> u32 {
    TIMERS_FIRST + TIMER_BYTES * n + register.offset()
}

const STARTED: u16 = 1 << 7;

/// `locate` and `offset` agree: every register of every timer maps back to itself.
#[test]
fn offsets_and_registers_round_trip() {
    for n in 0..TIMERS as u32 {
        for register in [Counter, Control] {
            assert_eq!(locate(at(n, register)), (n as usize, register));
        }
    }
    assert_eq!(at(3, Control) + 1, TIMERS_LAST);
    assert_eq!(locate(0x104), (1, Counter));
}

/// `CNT_H` reads back the bits that exist (0–2, 6, 7), on every timer, timer 0's count-up bit
/// included.
#[test]
fn control_reads_back_the_bits_that_exist() {
    let mut timers = Timers::new(Timing::Scheduling);
    for n in 0..TIMERS as u32 {
        timers.write(at(n, Control), 0xFFFF & !STARTED, ByteMask::Both, 0);
        assert_eq!(timers.read(at(n, Control), 0), 0x0047, "timer {n}");
    }
}

/// Writing `CNT_L` sets the reload, which reading doesn't show: it reads the counter. Starting
/// loads the reload into the counter.
#[test]
fn the_reload_reaches_the_counter_when_started() {
    let mut timers = Timers::new(Timing::Scheduling);
    timers.write(at(2, Counter), 0x1234, ByteMask::Both, 0);
    assert_eq!(timers.read(at(2, Counter), 0), 0, "the counter, not the reload");
    timers.write(at(2, Control), STARTED, ByteMask::Both, 0);
    assert_eq!(timers.read(at(2, Counter), 0), 0x1234);
}

/// Only start going 0 -> 1 loads the reload: a reload written while started waits (for the
/// overflow, once timers count), and restarting after a stop loads it again.
#[test]
fn only_starting_loads_the_reload() {
    let mut timers = Timers::new(Timing::Scheduling);
    timers.write(at(0, Counter), 0x1000, ByteMask::Both, 0);
    timers.write(at(0, Control), STARTED, ByteMask::Both, 0);
    timers.write(at(0, Counter), 0x2000, ByteMask::Both, 0);
    timers.write(at(0, Control), STARTED | 1, ByteMask::Both, 0); // still started: no reload
    assert_eq!(timers.read(at(0, Counter), 0), 0x1000);
    timers.write(at(0, Control), 0, ByteMask::Both, 0);
    assert_eq!(timers.read(at(0, Counter), 0), 0x1000, "stopping keeps the counter");
    timers.write(at(0, Control), STARTED, ByteMask::Both, 0);
    assert_eq!(timers.read(at(0, Counter), 0), 0x2000, "restarting reloads");
}

/// Byte writes: one byte of the reload, and the start bit alone in the low byte of `CNT_H`.
#[test]
fn byte_writes_change_one_byte() {
    let mut timers = Timers::new(Timing::Scheduling);
    timers.write(at(1, Counter), 0x1234, ByteMask::Both, 0);
    timers.write(at(1, Counter), 0xAB00, ByteMask::High, 0);
    timers.write(at(1, Control), STARTED, ByteMask::Low, 0);
    assert_eq!(timers.read(at(1, Counter), 0), 0xAB34);
}

/// Counting cycles, through `Hardware` in both timing modes: scheduling computes the counter
/// from time, polling counts it every cycle, and each test checks both give the same values.
/// Timers are set up with `poke` and read with `peek`, which take no time.
mod counting {
    use super::*;
    use crate::bus::{Access, Bus};
    use crate::hardware::Hardware;

    const MODES: [Timing; 2] = [Timing::Scheduling, Timing::Polling];

    /// Timer `n`'s `CNT_L` on the bus.
    fn address(n: u32) -> u32 {
        0x0400_0000 + at(n, Counter)
    }

    /// Set timer `n`'s reload, then start it with `control` (start bit added).
    fn start(hw: &mut Hardware, n: u32, reload: u16, control: u16) {
        hw.poke(address(n), reload);
        hw.poke(address(n) + 2, control | STARTED);
    }

    fn counter(hw: &Hardware, n: u32) -> u16 {
        hw.peek(address(n))
    }

    /// Let `cycles` pass, as internal cycles (no bus access).
    fn wait(hw: &mut Hardware, cycles: u32) {
        hw.internal_cycles(cycles);
    }

    /// One count every 1, 64, 256 or 1024 cycles, from the reload.
    #[test]
    fn counts_at_each_prescaler() {
        for timing in MODES {
            for (prescaler, period) in [(0, 1), (1, 64), (2, 256), (3, 1024)] {
                let mut hw = Hardware::new(timing);
                start(&mut hw, 0, 100, prescaler);
                wait(&mut hw, period - 1);
                assert_eq!(counter(&hw, 0), 100, "{timing:?}, prescaler {prescaler}: not yet");
                wait(&mut hw, 1);
                assert_eq!(counter(&hw, 0), 101, "{timing:?}, prescaler {prescaler}: one period");
                wait(&mut hw, 4 * period);
                assert_eq!(counter(&hw, 0), 105, "{timing:?}, prescaler {prescaler}: five periods");
            }
        }
    }

    /// Past 0xFFFF the counter loads the reload, not 0, and counts on from there.
    #[test]
    fn an_overflow_loads_the_reload() {
        for timing in MODES {
            let mut hw = Hardware::new(timing);
            start(&mut hw, 0, 0xFFF0, 0);
            wait(&mut hw, 15);
            assert_eq!(counter(&hw, 0), 0xFFFF, "{timing:?}");
            wait(&mut hw, 1);
            assert_eq!(counter(&hw, 0), 0xFFF0, "{timing:?}: overflowed");
            wait(&mut hw, 16 * 3 + 4);
            assert_eq!(counter(&hw, 0), 0xFFF4, "{timing:?}: three more overflows, and 4");
        }
    }

    /// Stopping freezes the counter; starting again reloads it rather than resuming.
    #[test]
    fn stopping_freezes_and_restarting_reloads() {
        for timing in MODES {
            let mut hw = Hardware::new(timing);
            start(&mut hw, 2, 10, 0);
            wait(&mut hw, 5);
            hw.poke(address(2) + 2, 0_u16);
            wait(&mut hw, 100);
            assert_eq!(counter(&hw, 2), 15, "{timing:?}: frozen");
            hw.poke(address(2) + 2, STARTED);
            assert_eq!(counter(&hw, 2), 10, "{timing:?}: reloaded");
            wait(&mut hw, 3);
            assert_eq!(counter(&hw, 2), 13, "{timing:?}");
        }
    }

    /// A count-up timer doesn't count cycles (it counts the overflows of the timer below, not
    /// done yet); timer 0, with nothing below, ignores the bit and counts cycles.
    #[test]
    fn count_up_timers_do_not_count_cycles() {
        const COUNT_UP_BIT: u16 = 1 << 2;
        for timing in MODES {
            let mut hw = Hardware::new(timing);
            start(&mut hw, 0, 0, COUNT_UP_BIT);
            start(&mut hw, 1, 0, COUNT_UP_BIT);
            wait(&mut hw, 100);
            assert_eq!((counter(&hw, 0), counter(&hw, 1)), (100, 0), "{timing:?}");
        }
    }

    /// A bus read sees the counter at the access's start; the access's cycle then counts.
    #[test]
    fn a_read_sees_the_counter_when_it_starts() {
        for timing in MODES {
            let mut hw = Hardware::new(timing);
            start(&mut hw, 3, 0, 0);
            let reads: Vec<u16> = (0..3).map(|_| hw.read16(address(3), Access::NonSeq).value).collect();
            assert_eq!(reads, [0, 1, 2], "{timing:?}: IO accesses take 1 cycle");
        }
    }
}
