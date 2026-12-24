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
        timers.write(at(n, Control), 0xFFFF & !STARTED, ByteMask::Both, &mut Scheduler::default());
        assert_eq!(timers.read(at(n, Control), 0), 0x0047, "timer {n}");
    }
}

/// Writing `CNT_L` sets the reload, which reading doesn't show: it reads the counter. Starting
/// loads the reload into the counter.
#[test]
fn the_reload_reaches_the_counter_when_started() {
    let mut timers = Timers::new(Timing::Scheduling);
    timers.write(at(2, Counter), 0x1234, ByteMask::Both, &mut Scheduler::default());
    assert_eq!(timers.read(at(2, Counter), 0), 0, "the counter, not the reload");
    timers.write(at(2, Control), STARTED, ByteMask::Both, &mut Scheduler::default());
    assert_eq!(timers.read(at(2, Counter), 0), 0x1234);
}

/// Only start going 0 -> 1 loads the reload: a reload written while started waits (for the
/// overflow, once timers count), and restarting after a stop loads it again.
#[test]
fn only_starting_loads_the_reload() {
    let mut timers = Timers::new(Timing::Scheduling);
    timers.write(at(0, Counter), 0x1000, ByteMask::Both, &mut Scheduler::default());
    timers.write(at(0, Control), STARTED, ByteMask::Both, &mut Scheduler::default());
    timers.write(at(0, Counter), 0x2000, ByteMask::Both, &mut Scheduler::default());
    timers.write(at(0, Control), STARTED | 1, ByteMask::Both, &mut Scheduler::default()); // still started: no reload
    assert_eq!(timers.read(at(0, Counter), 0), 0x1000);
    timers.write(at(0, Control), 0, ByteMask::Both, &mut Scheduler::default());
    assert_eq!(timers.read(at(0, Counter), 0), 0x1000, "stopping keeps the counter");
    timers.write(at(0, Control), STARTED, ByteMask::Both, &mut Scheduler::default());
    assert_eq!(timers.read(at(0, Counter), 0), 0x2000, "restarting reloads");
}

/// Byte writes: one byte of the reload, and the start bit alone in the low byte of `CNT_H`.
#[test]
fn byte_writes_change_one_byte() {
    let mut timers = Timers::new(Timing::Scheduling);
    timers.write(at(1, Counter), 0x1234, ByteMask::Both, &mut Scheduler::default());
    timers.write(at(1, Counter), 0xAB00, ByteMask::High, &mut Scheduler::default());
    timers.write(at(1, Control), STARTED, ByteMask::Low, &mut Scheduler::default());
    assert_eq!(timers.read(at(1, Counter), 0), 0xAB34);
}

/// Counting cycles, through `Hardware` in both timing modes: scheduling computes the counter
/// from time, polling counts it every cycle, and each test checks both give the same values.
/// Timers are set up with `poke` and read with `peek`, which take no time.
mod counting {
    use super::*;
    use crate::bus::{Access, Bus};
    use crate::hardware::Hardware;

    pub(super) const MODES: [Timing; 2] = [Timing::Scheduling, Timing::Polling];

    /// Timer `n`'s `CNT_L` on the bus.
    pub(super) fn address(n: u32) -> u32 {
        0x0400_0000 + at(n, Counter)
    }

    /// Set timer `n`'s reload, then start it with `control` (start bit added).
    pub(super) fn start(hw: &mut Hardware, n: u32, reload: u16, control: u16) {
        hw.poke(address(n), reload);
        hw.poke(address(n) + 2, control | STARTED);
    }

    pub(super) fn counter(hw: &Hardware, n: u32) -> u16 {
        hw.peek(address(n))
    }

    /// Let `cycles` pass, as internal cycles (no bus access).
    pub(super) fn wait(hw: &mut Hardware, cycles: u32) {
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

/// Overflows, as events: when they happen (from the timeline), the IRQ, and a reload or a stop
/// changing the next one. Both timing modes; then the two checks on the whole: the counter
/// against a formula at random times, and the two modes against each other.
mod overflow {
    use super::counting::{address, counter, start, wait, MODES};
    use super::*;
    use crate::bus::{Access, Bus};
    use crate::hardware::Hardware;
    use crate::state::{Event, Interrupt};
    use crate::test_rng::{seeded, RngExt};
    use crate::trace::{TimelineCapacity, TimelineKind};

    const COUNT_UP_BIT: u16 = 1 << 2;
    pub(super) const IRQ: u16 = 1 << 6;

    /// A machine with the timeline on, to see the events.
    pub(super) fn traced(timing: Timing) -> Hardware {
        let mut hw = Hardware::new(timing);
        hw.enable_timeline(TimelineCapacity::all(1 << 16));
        hw
    }

    /// Move time on to `t`, then run what's due, as at a sync point.
    pub(super) fn sync_at(hw: &mut Hardware, t: u64) {
        wait(hw, (t - hw.now()) as u32);
        hw.run_due_events();
    }

    /// When each of timer `n`'s overflows happened, from the timeline.
    pub(super) fn overflows(hw: &Hardware, n: usize) -> Vec<u64> {
        hw.timeline().iter().filter(|e| e.kind == TimelineKind::Event(Event::Timer(TimerEvent::Overflow(n)))).map(|e| e.time).collect()
    }

    /// The first overflow `OVERFLOW - reload` counts after the start, then one every period.
    /// A reload of 0xFFF0 is 16 counts.
    #[test]
    fn overflows_once_a_period() {
        for timing in MODES {
            for (prescaler, cycles_per_count) in [(0, 1), (1, 64), (3, 1024)] {
                let mut hw = traced(timing);
                start(&mut hw, 0, 0xFFF0, prescaler);
                let period = 16 * cycles_per_count;
                sync_at(&mut hw, 3 * period + 5);
                assert_eq!(overflows(&hw, 0), [period, 2 * period, 3 * period], "{timing:?}, prescaler {prescaler}");
            }
        }
    }

    /// A reload of 0xFFFF at F/1: an overflow every cycle, the counter always 0xFFFF.
    #[test]
    fn a_reload_of_ffff_overflows_every_cycle() {
        for timing in MODES {
            let mut hw = traced(timing);
            start(&mut hw, 1, 0xFFFF, 0);
            sync_at(&mut hw, 10);
            assert_eq!(overflows(&hw, 1), (1..=10).collect::<Vec<u64>>(), "{timing:?}");
            assert_eq!(counter(&hw, 1), 0xFFFF, "{timing:?}");
        }
    }

    /// An overflow requests its timer's interrupt only with `CNT_H` bit 6.
    #[test]
    fn the_irq_is_requested_only_if_enabled() {
        for timing in MODES {
            let mut hw = Hardware::new(timing);
            start(&mut hw, 0, 0xFFF0, 0);
            start(&mut hw, 2, 0xFFF0, IRQ);
            sync_at(&mut hw, 15);
            assert_eq!(hw.interrupt_state().requested, 0, "{timing:?}: not yet");
            sync_at(&mut hw, 16);
            assert_eq!(hw.interrupt_state().requested, Interrupt::Timer2.bit(), "{timing:?}: timer 2 only");
        }
    }

    /// A reload written while the timer runs leaves the current period alone; the overflow
    /// loads it, and the periods after it are its length.
    #[test]
    fn a_reload_written_mid_period_applies_from_the_next_overflow() {
        for timing in MODES {
            let mut hw = traced(timing);
            start(&mut hw, 0, 0xFF00, 0); // 256 counts
            sync_at(&mut hw, 100);
            hw.poke(address(0), 0xFFF0_u16); // 16 counts
            sync_at(&mut hw, 200);
            assert_eq!(counter(&hw, 0), 0xFF00 + 200, "{timing:?}: the current period carries on");
            sync_at(&mut hw, 256 + 2 * 16 + 1);
            assert_eq!(overflows(&hw, 0), [256, 256 + 16, 256 + 32], "{timing:?}");
            assert_eq!(counter(&hw, 0), 0xFFF1, "{timing:?}");
        }
    }

    /// Stopping cancels the pending overflow; starting again schedules a whole period from then.
    #[test]
    fn stopping_cancels_the_overflow() {
        for timing in MODES {
            let mut hw = traced(timing);
            start(&mut hw, 3, 0xFFF0, 0);
            sync_at(&mut hw, 8);
            hw.poke(address(3) + 2, 0_u16);
            sync_at(&mut hw, 100);
            assert_eq!(overflows(&hw, 3), [], "{timing:?}: none while stopped");
            hw.poke(address(3) + 2, STARTED);
            sync_at(&mut hw, 200);
            assert_eq!(overflows(&hw, 3), [116, 132, 148, 164, 180, 196], "{timing:?}");
        }
    }

    /// Random times over `cycles`: mostly short gaps, sometimes long ones (up to `long`).
    pub(super) fn sync_times(seed: u64, cycles: u64, long: u64) -> Vec<u64> {
        let mut rng = seeded(seed);
        let mut times = Vec::new();
        let mut t = 0;
        while t < cycles {
            t += if rng.random_range(0..10) == 0 { rng.random_range(1..long) } else { rng.random_range(1..2000) };
            times.push(t);
        }
        times
    }

    /// A free-running timer read through the bus at random times matches the formula:
    /// `reload + (elapsed counts % period)`. Long gaps cross many overflows between reads, so
    /// an overflow predicted from the wrong time would drift and fail.
    #[test]
    fn the_counter_matches_the_closed_form() {
        const RELOAD: u16 = 0xFF00; // 256 counts, at F/64: an overflow every 16384 cycles
        for timing in MODES {
            let mut hw = Hardware::new(timing);
            start(&mut hw, 0, RELOAD, 1);
            for t in sync_times(0x7133_0001, 2_000_000, 100_000) {
                let gap = (t - hw.now()) as u32;
                wait(&mut hw, gap);
                let expected = RELOAD + ((t >> 6) % 256) as u16;
                assert_eq!(hw.read16(address(0), Access::NonSeq).value, expected, "{timing:?}, t = {t}");
            }
        }
    }

    /// The scheduler equivalence check with timers: all four running (different reloads and
    /// prescalers, two counting up, IRQs on), read through the bus at random times. The two modes' timelines
    /// match: every overflow at the same time, every read with the same value.
    #[test]
    fn both_modes_agree() {
        let run = |timing| {
            let mut hw = traced(timing);
            start(&mut hw, 0, 0xFFC0, IRQ); // every 64 cycles
            start(&mut hw, 1, 0xFFF0, COUNT_UP_BIT | IRQ); // every 16 of timer 0's
            start(&mut hw, 2, 0xF000, 1 | IRQ); // every 4096 * 64 cycles
            start(&mut hw, 3, 0xFFFE, COUNT_UP_BIT | IRQ); // every 2 of timer 2's
            for t in sync_times(0x7133_0002, 1_000_000, 50_000) {
                let gap = (t - hw.now()) as u32;
                wait(&mut hw, gap);
                for n in 0..TIMERS as u32 {
                    hw.read16(address(n), Access::NonSeq);
                }
            }
            (hw.timeline(), hw.interrupt_state())
        };
        let ((scheduling, irqs), (polling, polled_irqs)) = (run(Timing::Scheduling), run(Timing::Polling));
        let first_difference = scheduling.iter().zip(&polling).position(|(a, b)| a != b);
        assert_eq!(first_difference, None, "first differing entry");
        assert_eq!(scheduling.len(), polling.len());
        assert_eq!(irqs, polled_irqs);
        let overflows = scheduling.iter().filter(|e| matches!(e.kind, TimelineKind::Event(Event::Timer(_)))).count();
        assert!(overflows > 1000, "covers many overflows: {overflows}");
    }
}

/// Count-up timers, counting the overflows of the timer below, in both timing modes.
mod cascade {
    use super::counting::{counter, start, MODES};
    use super::overflow::{overflows, sync_at, traced, IRQ};
    use super::*;
    use crate::state::Interrupt;

    const COUNT_UP_BIT: u16 = 1 << 2;

    /// Timer 1 counts timer 0's overflows (one every 16 cycles), its own prescaler ignored.
    #[test]
    fn counts_the_overflows_of_the_timer_below() {
        for timing in MODES {
            let mut hw = traced(timing);
            start(&mut hw, 0, 0xFFF0, 0);
            start(&mut hw, 1, 100, COUNT_UP_BIT | 3); // prescaler F/1024, ignored
            sync_at(&mut hw, 16 * 5 + 3);
            assert_eq!(counter(&hw, 1), 105, "{timing:?}");
        }
    }

    /// A chain up to timer 3: timer 0 overflows every cycle; timers 1–3 count up with a reload
    /// of 0xFFFE, so each overflows on every second overflow below. At cycle 7 all three are at
    /// 0xFFFF, so timer 0's overflow at 8 carries all the way up: all three reload, and timer
    /// 3's IRQ arrives. Each count-up overflow is an event of its own, at the time of the one
    /// that caused it, recorded right after it.
    #[test]
    fn overflows_carry_up_a_chain() {
        use crate::state::Event;
        use crate::trace::TimelineKind;
        for timing in MODES {
            let mut hw = traced(timing);
            start(&mut hw, 0, 0xFFFF, 0);
            start(&mut hw, 1, 0xFFFE, COUNT_UP_BIT);
            start(&mut hw, 2, 0xFFFE, COUNT_UP_BIT);
            start(&mut hw, 3, 0xFFFE, COUNT_UP_BIT | IRQ);
            sync_at(&mut hw, 7);
            assert_eq!([1, 2, 3].map(|n| counter(&hw, n)), [0xFFFF; 3], "{timing:?}");
            assert_eq!(hw.interrupt_state().requested, 0, "{timing:?}: not yet");
            sync_at(&mut hw, 8);
            assert_eq!([1, 2, 3].map(|n| counter(&hw, n)), [0xFFFE; 3], "{timing:?}: all reloaded");
            assert_eq!(hw.interrupt_state().requested, Interrupt::Timer3.bit(), "{timing:?}");
            let every: Vec<Vec<u64>> = (0..TIMERS).map(|n| overflows(&hw, n)).collect();
            assert_eq!(every, [(1..=8).collect(), vec![2, 4, 6, 8], vec![4, 8], vec![8]], "{timing:?}");
            let at_8: Vec<TimelineKind> = hw.timeline().iter().filter(|e| e.time == 8).map(|e| e.kind).collect();
            let chain: Vec<TimelineKind> = (0..TIMERS).map(|n| TimelineKind::Event(Event::Timer(TimerEvent::Overflow(n)))).collect();
            assert_eq!(at_8, chain, "{timing:?}: in the order they carried");
        }
    }

    /// A count-up timer counts only while started, and only if the timer below runs.
    #[test]
    fn counts_only_while_started_and_fed() {
        for timing in MODES {
            let mut hw = traced(timing);
            start(&mut hw, 0, 0xFFF0, 0);
            hw.poke(0x0400_0104, 50_u16); // timer 1: reload, count-up, not started
            hw.poke(0x0400_0106, COUNT_UP_BIT);
            start(&mut hw, 3, 50, COUNT_UP_BIT); // started, but timer 2 is stopped
            sync_at(&mut hw, 100);
            assert_eq!((counter(&hw, 1), counter(&hw, 3)), (0, 50), "{timing:?}");
        }
    }

    /// Without count-up, the timer above ignores the overflows below (it counts cycles).
    #[test]
    fn only_count_up_timers_count_overflows() {
        for timing in MODES {
            let mut hw = traced(timing);
            start(&mut hw, 0, 0xFFFF, 0);
            start(&mut hw, 1, 0, 3); // F/1024
            sync_at(&mut hw, 100);
            assert_eq!(counter(&hw, 1), 0, "{timing:?}: not a cycle-1024 yet, overflows ignored");
        }
    }
}

/// `CNT_H` writes while a timer runs, in both timing modes; then the equivalence check driven
/// by random register writes, which is what exercises rescheduling.
mod writes_while_running {
    use super::counting::{address, counter, start, wait, MODES};
    use super::overflow::{overflows, sync_at, sync_times, traced, IRQ};
    use super::*;
    use crate::bus::{Access, Bus};
    use crate::hardware::Hardware;
    use crate::state::Event;
    use crate::test_rng::{seeded, RngExt};
    use crate::trace::TimelineKind;

    const COUNT_UP_BIT: u16 = 1 << 2;

    /// Write timer `n`'s control, keeping it started.
    fn control(hw: &mut Hardware, n: u32, control: u16) {
        hw.poke(address(n) + 2, control | STARTED);
    }

    /// A prescaler change rebases: the counter keeps its value and counts on at the new rate
    /// from the write; the overflow moves accordingly.
    #[test]
    fn a_prescaler_change_counts_on_from_the_write() {
        for timing in MODES {
            let mut hw = traced(timing);
            start(&mut hw, 0, 0xFFF0, 0); // F/1
            sync_at(&mut hw, 8);
            control(&mut hw, 0, 1); // F/64, at 0xFFF8
            sync_at(&mut hw, 8 + 63);
            assert_eq!(counter(&hw, 0), 0xFFF8, "{timing:?}: no count yet at the new rate");
            sync_at(&mut hw, 8 + 64);
            assert_eq!(counter(&hw, 0), 0xFFF9, "{timing:?}");
            sync_at(&mut hw, 8 + 8 * 64 + 1);
            assert_eq!(overflows(&hw, 0), [8 + 8 * 64], "{timing:?}: 8 counts at F/64 after the write");
        }
    }

    /// Changing only the IRQ bit doesn't rebase: progress towards the next count is kept.
    #[test]
    fn an_irq_bit_change_keeps_prescaler_progress() {
        for timing in MODES {
            let mut hw = traced(timing);
            start(&mut hw, 0, 0, 1); // F/64
            sync_at(&mut hw, 40);
            control(&mut hw, 0, 1 | IRQ);
            sync_at(&mut hw, 64);
            assert_eq!(counter(&hw, 0), 1, "{timing:?}: counted at 64, not 104");
        }
    }

    /// Switching to count-up mid-run freezes the counter at its value (nothing below to
    /// count) and cancels its overflow; switching back counts cycles on from there.
    #[test]
    fn switching_count_up_on_and_off() {
        for timing in MODES {
            let mut hw = traced(timing);
            start(&mut hw, 1, 0xFF00, 0);
            sync_at(&mut hw, 50);
            control(&mut hw, 1, COUNT_UP_BIT);
            sync_at(&mut hw, 300);
            assert_eq!(counter(&hw, 1), 0xFF00 + 50, "{timing:?}: frozen while counting up");
            assert_eq!(overflows(&hw, 1), [], "{timing:?}: its overflow (due at 256) cancelled");
            control(&mut hw, 1, 0);
            sync_at(&mut hw, 310);
            assert_eq!(counter(&hw, 1), 0xFF00 + 60, "{timing:?}: counting cycles again");
            sync_at(&mut hw, 300 + 206 + 1);
            assert_eq!(overflows(&hw, 1), [300 + 206], "{timing:?}: the rest of the period");
        }
    }

    /// The scheduler equivalence check driven by the program: at random times, random writes
    /// to any timer's reload or control (any prescaler, count-up, IRQ, start), and reads of any
    /// counter, all through the bus. Both modes' timelines (every overflow, every access with
    /// its value) and interrupts match.
    /// Biased so that plenty happens: reloads of at most 256 counts (so timers overflow often),
    /// and the start bit set 3 writes in 4 (so they mostly run).
    #[test]
    fn both_modes_agree_under_random_writes() {
        let run = |timing| {
            let mut hw = traced(timing);
            let mut rng = seeded(0x7133_0005);
            for t in sync_times(0x7133_0006, 1_000_000, 20_000) {
                let gap = (t - hw.now()) as u32;
                wait(&mut hw, gap);
                let n = rng.random_range(0..TIMERS as u32);
                match rng.random_range(0..4) {
                    0 => {
                        hw.write16(address(n), rng.random_range(0xFF00..=u16::MAX), Access::NonSeq);
                    }
                    1 => {
                        let started = if rng.random_range(0..4) == 0 { 0 } else { STARTED };
                        let control = rng.random_range(0..=u16::MAX) & CONTROL_BITS & !STARTED | started;
                        hw.write16(address(n) + 2, control, Access::NonSeq);
                    }
                    _ => {
                        hw.read16(address(n), Access::NonSeq); // its value lands in the timeline
                    }
                }
            }
            (hw.timeline(), hw.interrupt_state())
        };
        let ((scheduling, irqs), (polling, polled_irqs)) = (run(Timing::Scheduling), run(Timing::Polling));
        let first_difference = scheduling.iter().zip(&polling).position(|(a, b)| a != b);
        assert_eq!(first_difference, None, "first differing entry");
        assert_eq!(scheduling.len(), polling.len());
        assert_eq!(irqs, polled_irqs);
        let overflows = scheduling.iter().filter(|e| matches!(e.kind, TimelineKind::Event(Event::Timer(_)))).count();
        assert!(overflows > 1000, "covers many overflows: {overflows}");
        assert!(scheduling.len() < 1 << 16, "nothing dropped from the timeline");
    }
}

/// The snapshot: each timer's counter now (computed or counted, as the mode keeps it) and its
/// setup, decoded.
#[test]
fn a_snapshot_shows_the_counter_now_and_the_setup() {
    use crate::state::TimerState;
    use counting::{start, wait, MODES};
    for timing in MODES {
        let mut hw = crate::hardware::Hardware::new(timing);
        start(&mut hw, 0, 0xF000, 1 | 1 << 6); // F/64, IRQ
        start(&mut hw, 1, 7, 1 << 2); // counting up
        wait(&mut hw, 640);
        let [timer0, timer1, timer2, _] = hw.timer_state();
        assert_eq!(
            timer0,
            TimerState { counter: 0xF00A, reload: 0xF000, control: 0x00C1, running: true, count_up: false, cycles_per_count: 64, irq: true },
            "{timing:?}"
        );
        assert_eq!((timer1.counter, timer1.count_up, timer1.running), (7, true, true), "{timing:?}");
        assert_eq!((timer2.running, timer2.counter, timer2.cycles_per_count), (false, 0, 1), "{timing:?}: power-on");
    }
}
