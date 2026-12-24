//! The registers: read-back, widths, byte writes, the copy into the internal registers on enable.

use super::*;
use Register::{Control, Count, Destination, Source};

/// IO offset of channel `n`'s `register`.
fn at(n: u32, register: Register) -> u32 {
    DMA_FIRST + CHANNEL_BYTES * n + register.offset()
}

/// Write a 32-bit register as the dispatch delivers it: two halfwords, low first.
fn write32(dma: &mut Dma, offset: u32, value: u32) {
    dma.write(offset, value as u16, ByteMask::Both);
    dma.write(offset + 2, (value >> 16) as u16, ByteMask::Both);
}

const IMMEDIATE: u16 = 0;
const VBLANK: u16 = 1 << 12;
const HBLANK_TIMING: u16 = 2 << 12;

const REGISTERS: [Register; 6] =
    [Source(Half::Low), Source(Half::High), Destination(Half::Low), Destination(Half::High), Count, Control];

/// `locate` and `offset` agree: every register of every channel maps back to itself.
#[test]
fn offsets_and_registers_round_trip() {
    for n in 0..CHANNELS as u32 {
        for register in REGISTERS {
            assert_eq!(locate(at(n, register)), (n as usize, register));
        }
    }
}

#[test]
fn the_offsets_cover_four_channels() {
    assert_eq!(at(3, Control) + 1, DMA_LAST);
    assert_eq!(locate(0x0BC), (1, Source(Half::Low)));
    assert_eq!(locate(0x0DE), (3, Control));
}

/// Only `CNT_H` reads back; bits 0–4 don't exist.
#[test]
fn only_control_reads_back() {
    let mut dma = Dma::default();
    write32(&mut dma, at(0, Source(Half::Low)), 0x0300_0000);
    write32(&mut dma, at(0, Destination(Half::Low)), 0x0200_0000);
    dma.write(at(0, Count), 4, ByteMask::Both);
    dma.write(at(0, Control), 0x7FFF, ByteMask::Both); // everything but enable
    let read = REGISTERS.map(|r| dma.read(at(0, r)));
    assert_eq!(read, [0, 0, 0, 0, 0, 0x77E0], "DMA0 has no DRQ bit");
    dma.write(at(3, Control), 0x7FFF, ByteMask::Both);
    assert_eq!(dma.read(at(3, Control)), 0x7FE0, "DMA3 does");
}

/// Addresses and counts are masked to each channel's width.
#[test]
fn widths_per_channel() {
    let mut dma = Dma::default();
    for n in 0..CHANNELS as u32 {
        write32(&mut dma, at(n, Source(Half::Low)), 0xFFFF_FFFF);
        write32(&mut dma, at(n, Destination(Half::Low)), 0xFFFF_FFFF);
        dma.write(at(n, Count), 0xFFFF, ByteMask::Both);
    }
    let written: Vec<(u32, u32, u16)> = dma.channels.iter().map(|c| (c.source, c.destination, c.count)).collect();
    assert_eq!(
        written,
        [
            (0x07FF_FFFF, 0x07FF_FFFF, 0x3FFF),
            (0x0FFF_FFFF, 0x07FF_FFFF, 0x3FFF),
            (0x0FFF_FFFF, 0x07FF_FFFF, 0x3FFF),
            (0x0FFF_FFFF, 0x0FFF_FFFF, 0xFFFF),
        ]
    );
}

/// A byte write changes only its byte, of whichever half of a word register.
#[test]
fn byte_writes_change_one_byte() {
    let mut dma = Dma::default();
    write32(&mut dma, at(1, Source(Half::Low)), 0x0123_4567);
    dma.write(at(1, Source(Half::High)), 0xAB00, ByteMask::High);
    dma.write(at(1, Source(Half::Low)), 0x00CD, ByteMask::Low);
    assert_eq!(dma.channels[1].source, 0x0B23_45CD, "then masked to 28 bits");
    dma.write(at(1, Control), 0x8000, ByteMask::High);
    dma.write(at(1, Control), 0x00FF, ByteMask::Low);
    assert_eq!(dma.read(at(1, Control)), 0x80E0);
}

/// Enabling copies the registers; later writes change only what the next enable copies.
#[test]
fn enabling_copies_the_registers() {
    let mut dma = Dma::default();
    write32(&mut dma, at(0, Source(Half::Low)), 0x0300_0000);
    write32(&mut dma, at(0, Destination(Half::Low)), 0x0200_0000);
    dma.write(at(0, Count), 4, ByteMask::Both);
    dma.write(at(0, Control), ENABLE.mask() | VBLANK, ByteMask::Both);
    let internal = Internal { source: 0x0300_0000, destination: 0x0200_0000, count: 4 };
    assert_eq!(dma.channels[0].internal, internal);

    write32(&mut dma, at(0, Source(Half::Low)), 0x0300_1000);
    dma.write(at(0, Count), 8, ByteMask::Both);
    dma.write(at(0, Control), ENABLE.mask() | VBLANK, ByteMask::Both); // still enabled: no new copy
    assert_eq!(dma.channels[0].internal, internal);

    dma.write(at(0, Control), 0, ByteMask::Both);
    dma.write(at(0, Control), ENABLE.mask() | VBLANK, ByteMask::Both);
    assert_eq!(dma.channels[0].internal, Internal { source: 0x0300_1000, destination: 0x0200_0000, count: 8 }, "re-enabled");
}

/// A count of 0 means the most the channel can do.
#[test]
fn a_zero_count_copies_as_the_maximum() {
    let mut dma = Dma::default();
    for n in 0..CHANNELS as u32 {
        dma.write(at(n, Control), ENABLE.mask() | VBLANK, ByteMask::Both);
    }
    let counts = dma.channels.map(|c| c.internal.count);
    assert_eq!(counts, [0x4000, 0x4000, 0x4000, 0x1_0000]);
}

/// Immediate channels want the bus once enabled; triggered ones wait; disabling stops either.
#[test]
fn immediate_channels_are_active_when_enabled() {
    let mut dma = Dma::default();
    dma.write(at(2, Control), ENABLE.mask() | VBLANK, ByteMask::Both);
    assert!(!dma.active(), "waits for VBlank");
    dma.write(at(1, Control), ENABLE.mask() | IMMEDIATE, ByteMask::Both);
    assert!(dma.active());
    dma.write(at(1, Control), 0, ByteMask::Both);
    assert!(!dma.active(), "disabled");
}

/// The debugger's snapshot: visible registers, the internal copies, and decoded `CNT_H`.
#[test]
fn state_shows_registers_and_internal_copies() {
    let mut dma = Dma::default();
    write32(&mut dma, at(2, Source(Half::Low)), 0x0300_0000);
    write32(&mut dma, at(2, Destination(Half::Low)), 0x0400_0000);
    dma.write(at(2, Count), 4, ByteMask::Both);
    dma.write(at(2, Control), ENABLE.mask() | VBLANK | WORD_UNITS.mask() | IRQ_AT_END.mask(), ByteMask::Both);

    let channel = dma.state().channels[2];
    assert_eq!((channel.source, channel.destination, channel.count), (0x0300_0000, 0x0400_0000, 4));
    assert_eq!(
        (channel.internal.source, channel.internal.destination, channel.internal.count),
        (0x0300_0000, 0x0400_0000, 4),
        "latched on enable"
    );
    assert_eq!(channel.start_timing, StartTiming::VBlank);
    assert_eq!(channel.unit, crate::bus::Size::Word);
    assert!(channel.enabled && channel.irq && !channel.repeat);
    assert!(!channel.active, "waits for VBlank");
    assert!(channel.starting, "the first unit pays the startup cost");
    assert!(!channel.sequential);
}

/// Moving units: `next` / `done`, without memory. Triggers come later (step 4), so triggered
/// channels are made active by hand here.
mod transfers {
    use super::*;
    use crate::hardware::interrupts::IF;
    use Access::{NonSeq, Seq};

    const WORDS: u16 = 1 << 10;
    const REPEATS: u16 = 1 << 9;
    const IRQ: u16 = 1 << 14;
    /// `CNT_H` destination / source address control fields.
    const fn destination(control: u16) -> u16 {
        control << 5
    }
    const fn source(control: u16) -> u16 {
        control << 7
    }
    const INCREMENT: u16 = 0;
    const DECREMENT: u16 = 1;
    const FIXED: u16 = 2;
    const RELOAD: u16 = 3;

    /// Write channel `n`'s registers and enable it with `control` (enable bit added).
    fn start(dma: &mut Dma, n: u32, from: u32, to: u32, count: u16, control: u16) {
        write32(dma, at(n, Source(Half::Low)), from);
        write32(dma, at(n, Destination(Half::Low)), to);
        dma.write(at(n, Count), count, ByteMask::Both);
        dma.write(at(n, Control), ENABLE.mask() | control, ByteMask::Both);
    }

    /// Move units until no channel wants the bus; the units moved.
    fn run(dma: &mut Dma, interrupts: &mut Interrupts) -> Vec<Transfer> {
        let mut moved = Vec::new();
        while let Some(transfer) = dma.next() {
            dma.done(&transfer, interrupts);
            moved.push(transfer);
        }
        moved
    }

    fn addresses(moved: &[Transfer]) -> Vec<(u32, u32)> {
        moved.iter().map(|t| (t.source, t.destination)).collect()
    }

    #[test]
    fn nothing_to_move_when_idle() {
        assert_eq!(Dma::default().next(), None);
    }

    /// An immediate halfword transfer: `count` units, incrementing, the first non-sequential;
    /// then the channel stops and its enable bit reads back clear.
    #[test]
    fn an_immediate_transfer_moves_its_count_then_disables() {
        let (mut dma, mut interrupts) = (Dma::default(), Interrupts::default());
        start(&mut dma, 0, 0x0300_0000, 0x0200_0000, 3, IMMEDIATE);
        let moved = run(&mut dma, &mut interrupts);
        assert_eq!(addresses(&moved), [(0x0300_0000, 0x0200_0000), (0x0300_0002, 0x0200_0002), (0x0300_0004, 0x0200_0004)]);
        assert!(moved.iter().all(|t| t.size == Size::Half && t.channel == 0));
        assert_eq!(moved.iter().map(|t| t.access).collect::<Vec<_>>(), [NonSeq, Seq, Seq]);
        assert!(!dma.active());
        assert!(!ENABLE.flag(dma.read(at(0, Control))), "enable cleared at the end");
    }

    /// Word units step by 4, and addresses are forced down to word alignment.
    #[test]
    fn word_units_are_aligned() {
        let (mut dma, mut interrupts) = (Dma::default(), Interrupts::default());
        start(&mut dma, 3, 0x0300_0003, 0x0200_0006, 2, IMMEDIATE | WORDS);
        let moved = run(&mut dma, &mut interrupts);
        assert_eq!(addresses(&moved), [(0x0300_0000, 0x0200_0004), (0x0300_0004, 0x0200_0008)]);
        assert!(moved.iter().all(|t| t.size == Size::Word));
    }

    /// Each address control: decrement, fixed, and "increment and reload" (an increment within
    /// a transfer).
    #[test]
    fn address_controls_step_each_address() {
        let (mut dma, mut interrupts) = (Dma::default(), Interrupts::default());
        start(&mut dma, 1, 0x0300_0010, 0x0200_0010, 3, IMMEDIATE | source(FIXED) | destination(DECREMENT));
        assert_eq!(addresses(&run(&mut dma, &mut interrupts)), [(0x0300_0010, 0x0200_0010), (0x0300_0010, 0x0200_000E), (0x0300_0010, 0x0200_000C)]);
        start(&mut dma, 1, 0x0300_0010, 0x0200_0010, 2, IMMEDIATE | source(DECREMENT) | destination(RELOAD));
        assert_eq!(addresses(&run(&mut dma, &mut interrupts)), [(0x0300_0010, 0x0200_0010), (0x0300_000E, 0x0200_0012)]);
        start(&mut dma, 1, 0x0300_0010, 0x0200_0010, 2, IMMEDIATE | source(INCREMENT) | destination(FIXED));
        assert_eq!(addresses(&run(&mut dma, &mut interrupts)), [(0x0300_0010, 0x0200_0010), (0x0300_0012, 0x0200_0010)]);
    }

    /// A count of 0 moves the channel's maximum.
    #[test]
    fn a_zero_count_moves_the_maximum() {
        let (mut dma, mut interrupts) = (Dma::default(), Interrupts::default());
        start(&mut dma, 0, 0x0300_0000, 0x0200_0000, 0, IMMEDIATE | destination(FIXED));
        assert_eq!(run(&mut dma, &mut interrupts).len(), 0x4000);
    }

    /// Addresses wrap within the channel's width: DMA0's 27 bits.
    #[test]
    fn addresses_wrap_within_the_channels_width() {
        let (mut dma, mut interrupts) = (Dma::default(), Interrupts::default());
        start(&mut dma, 0, 0x07FF_FFFE, 0x0200_0000, 2, IMMEDIATE);
        assert_eq!(addresses(&run(&mut dma, &mut interrupts)), [(0x07FF_FFFE, 0x0200_0000), (0x0000_0000, 0x0200_0002)]);
    }

    /// The end-of-transfer interrupt is requested only when `CNT_H` bit 14 asks.
    #[test]
    fn the_interrupt_is_requested_only_if_asked() {
        let (mut dma, mut interrupts) = (Dma::default(), Interrupts::default());
        start(&mut dma, 2, 0x0300_0000, 0x0200_0000, 1, IMMEDIATE);
        run(&mut dma, &mut interrupts);
        assert_eq!(interrupts.read(IF), 0);
        start(&mut dma, 2, 0x0300_0000, 0x0200_0000, 1, IMMEDIATE | IRQ);
        run(&mut dma, &mut interrupts);
        assert_eq!(interrupts.read(IF), Interrupt::Dma2.bit());
    }

    /// A repeating triggered channel stays enabled and waits: the count reloads, the
    /// destination reloads only with control 3, the source carries on. The next trigger starts
    /// it again, non-sequentially.
    #[test]
    fn a_repeating_channel_reloads_and_waits() {
        let (mut dma, mut interrupts) = (Dma::default(), Interrupts::default());
        start(&mut dma, 0, 0x0300_0000, 0x0200_0000, 2, VBLANK | REPEATS | destination(RELOAD));
        dma.trigger(StartTiming::VBlank);
        run(&mut dma, &mut interrupts);
        assert!(ENABLE.flag(dma.read(at(0, Control))), "still enabled");
        assert!(!dma.active(), "waiting for the next trigger");
        dma.trigger(StartTiming::VBlank);
        let again = run(&mut dma, &mut interrupts);
        assert_eq!(addresses(&again), [(0x0300_0004, 0x0200_0000), (0x0300_0006, 0x0200_0002)], "source carried on, destination reloaded");
        assert_eq!(again[0].access, NonSeq);

        let mut dma = Dma::default();
        start(&mut dma, 1, 0x0300_0000, 0x0200_0000, 1, VBLANK | REPEATS); // destination increments
        dma.trigger(StartTiming::VBlank);
        run(&mut dma, &mut interrupts);
        dma.trigger(StartTiming::VBlank);
        assert_eq!(addresses(&run(&mut dma, &mut interrupts)), [(0x0300_0002, 0x0200_0002)], "both carried on");
    }

    /// Repeat means nothing for an immediate channel: it ends disabled.
    #[test]
    fn an_immediate_channel_does_not_repeat() {
        let (mut dma, mut interrupts) = (Dma::default(), Interrupts::default());
        start(&mut dma, 0, 0x0300_0000, 0x0200_0000, 1, IMMEDIATE | REPEATS);
        run(&mut dma, &mut interrupts);
        assert!(!ENABLE.flag(dma.read(at(0, Control))));
    }

    /// A higher-priority channel that becomes active mid-transfer takes over after the current
    /// unit; the lower one resumes where it stopped, non-sequentially.
    #[test]
    fn a_higher_channel_preempts_and_the_lower_resumes() {
        let (mut dma, mut interrupts) = (Dma::default(), Interrupts::default());
        start(&mut dma, 3, 0x0300_0000, 0x0200_0000, 4, IMMEDIATE);
        start(&mut dma, 0, 0x0300_1000, 0x0200_1000, 2, HBLANK_TIMING);
        let mut moved = Vec::new();
        for _ in 0..2 {
            let t = dma.next().unwrap();
            dma.done(&t, &mut interrupts);
            moved.push(t);
        }
        dma.trigger(StartTiming::HBlank); // arrives mid-copy
        moved.extend(run(&mut dma, &mut interrupts));
        let order: Vec<(usize, u32, Access)> = moved.iter().map(|t| (t.channel, t.source, t.access)).collect();
        assert_eq!(
            order,
            [
                (3, 0x0300_0000, NonSeq),
                (3, 0x0300_0002, Seq),
                (0, 0x0300_1000, NonSeq),
                (0, 0x0300_1002, Seq),
                (3, 0x0300_0004, NonSeq),
                (3, 0x0300_0006, Seq),
            ]
        );
    }

    /// A unit that disables its own channel (a DMA writing its `CNT_H`; the write itself is
    /// `Hardware`'s) on its last unit: `done` leaves the channel stopped, with no IRQ.
    #[test]
    fn a_channel_disabled_by_its_own_unit_stops() {
        let (mut dma, mut interrupts) = (Dma::default(), Interrupts::default());
        start(&mut dma, 3, 0x0300_0000, 0x0400_00DE, 1, IMMEDIATE | destination(FIXED) | IRQ);
        let t = dma.next().unwrap();
        dma.write(at(3, Control), IRQ, ByteMask::Both); // what the unit wrote: disabled, IRQ bit still set
        dma.done(&t, &mut interrupts);
        assert!(!dma.active());
        assert_eq!(dma.next(), None);
        assert!(interrupts.read(IF) == 0, "no end-of-transfer IRQ");
    }

    /// A trigger activates exactly the enabled channels waiting for it.
    #[test]
    fn a_trigger_activates_only_matching_enabled_channels() {
        let mut dma = Dma::default();
        start(&mut dma, 0, 0x0300_0000, 0x0200_0000, 1, HBLANK_TIMING);
        start(&mut dma, 1, 0x0300_0000, 0x0200_0000, 1, VBLANK);
        dma.write(at(2, Control), HBLANK_TIMING, ByteMask::Both); // HBlank, but not enabled
        assert!(!dma.active(), "triggered channels wait");
        dma.trigger(StartTiming::HBlank);
        let active = |dma: &Dma| dma.channels.map(|c| c.active);
        assert_eq!(active(&dma), [true, false, false, false]);
        dma.trigger(StartTiming::VBlank);
        assert_eq!(active(&dma), [true, true, false, false]);
    }

    /// Without repeat, a triggered channel runs once: it ends disabled, so later triggers
    /// don't start it again.
    #[test]
    fn a_channel_without_repeat_runs_on_one_trigger_only() {
        let (mut dma, mut interrupts) = (Dma::default(), Interrupts::default());
        start(&mut dma, 0, 0x0300_0000, 0x0200_0000, 2, HBLANK_TIMING);
        dma.trigger(StartTiming::HBlank);
        assert_eq!(run(&mut dma, &mut interrupts).len(), 2);
        dma.trigger(StartTiming::HBlank);
        assert_eq!(dma.next(), None);
    }

    /// A trigger arriving while the channel still runs from the last one changes nothing: it
    /// carries on where it is, with the count it has.
    #[test]
    fn a_trigger_while_running_carries_on() {
        let (mut dma, mut interrupts) = (Dma::default(), Interrupts::default());
        start(&mut dma, 0, 0x0300_0000, 0x0200_0000, 3, HBLANK_TIMING | REPEATS);
        dma.trigger(StartTiming::HBlank);
        let first = dma.next().unwrap();
        dma.done(&first, &mut interrupts);
        dma.trigger(StartTiming::HBlank);
        let rest = run(&mut dma, &mut interrupts);
        assert_eq!(addresses(&rest), [(0x0300_0002, 0x0200_0002), (0x0300_0004, 0x0200_0004)], "the two units left");
        assert_eq!(rest[0].access, Seq, "not restarted");
    }

    /// Only a transfer's first unit is `first` (it pays the startup cost): a preempted channel
    /// resuming isn't, though it's non-sequential; a repeat's next transfer is.
    #[test]
    fn only_a_transfers_first_unit_is_first() {
        let (mut dma, mut interrupts) = (Dma::default(), Interrupts::default());
        start(&mut dma, 3, 0x0300_0000, 0x0200_0000, 3, IMMEDIATE);
        start(&mut dma, 0, 0x0300_1000, 0x0200_1000, 1, HBLANK_TIMING | REPEATS);
        let t = dma.next().unwrap();
        dma.done(&t, &mut interrupts);
        let mut moved = vec![t];
        dma.trigger(StartTiming::HBlank);
        moved.extend(run(&mut dma, &mut interrupts));
        dma.trigger(StartTiming::HBlank);
        moved.extend(run(&mut dma, &mut interrupts));
        let order: Vec<(usize, bool, Access)> = moved.iter().map(|t| (t.channel, t.first, t.access)).collect();
        assert_eq!(
            order,
            [(3, true, NonSeq), (0, true, NonSeq), (3, false, NonSeq), (3, false, Seq), (0, true, NonSeq)]
        );
    }

    /// A sound FIFO request runs one 4-word burst to the fixed destination, then waits — enabled,
    /// not ended — for the next request. The count and transfer-type bit are ignored.
    #[test]
    fn a_fifo_request_bursts_four_words() {
        let (mut dma, mut interrupts) = (Dma::default(), Interrupts::default());
        // DMA1 -> FIFO_A, Special + Repeat. `start` adds the enable bit; the transfer-type bit is
        // deliberately 16-bit to show it's ignored.
        start(&mut dma, 1, 0x0300_0000, 0x0400_00A0, 1, REPEATS | (3 << 12));
        assert!(dma.next().is_none(), "waits for the sound request");

        dma.request_fifo(false);
        let moved = run(&mut dma, &mut interrupts);
        let burst: Vec<(u32, u32, Size)> = moved.iter().map(|t| (t.source, t.destination, t.size)).collect();
        assert_eq!(
            burst,
            [
                (0x0300_0000, 0x0400_00A0, Size::Word),
                (0x0300_0004, 0x0400_00A0, Size::Word),
                (0x0300_0008, 0x0400_00A0, Size::Word),
                (0x0300_000C, 0x0400_00A0, Size::Word),
            ],
            "four 32-bit units, the source walking, the destination fixed"
        );
        assert!(dma.next().is_none(), "the burst ended");
        assert!(ENABLE.flag(dma.channels[1].control), "still enabled");
        assert_eq!(dma.channels[1].internal.count, 1, "the count was ignored");

        // The next request refills again, from where the source stopped.
        dma.request_fifo(false);
        let again = run(&mut dma, &mut interrupts);
        assert_eq!(again.len(), 4);
        assert_eq!(again[0].source, 0x0300_0010);
    }

    /// A request only reaches a channel set up for `Special` timing.
    #[test]
    fn a_fifo_request_needs_special_timing() {
        let (mut dma, mut interrupts) = (Dma::default(), Interrupts::default());
        start(&mut dma, 1, 0x0300_0000, 0x0400_00A0, 16, REPEATS | HBLANK_TIMING); // not special
        dma.request_fifo(false);
        assert!(run(&mut dma, &mut interrupts).is_empty(), "no burst");
    }
}
