use super::*;

const SECOND: u64 = 1 << 24;
const DAY: u64 = 86_400 * SECOND;

/// The command bytes, LSB first on the wire: `0110`, the register, read (1) or write (0).
const READ_DATE_TIME: u8 = 0xA6;
const WRITE_DATE_TIME: u8 = 0x26;
const READ_TIME: u8 = 0xE6;
const WRITE_TIME: u8 = 0x66;
const READ_CONTROL: u8 = 0xC6;
const WRITE_CONTROL: u8 = 0x46;
const RESET: u8 = 0x06;
const READ_RESET: u8 = 0x86;
const READ_ALARM_1: u8 = 0x96;
const READ_FREE: u8 = 0xF6;

/// Thursday 2024-02-29, 13:45:30.
const LEAP_DAY: DateTime = DateTime { year: 2024, month: 2, day: 29, hour: 13, minute: 45, second: 30 };

fn rtc_at(start: DateTime) -> Rtc {
    Rtc::new(start, RtcSettings::default())
}

/// One SCK pulse as a game makes it: SCK low with SIO set (or released, `None`), then high.
/// Returns whether the settings changed.
fn pulse(rtc: &mut Rtc, sio: Option<bool>, now: u64) -> bool {
    let low = rtc.update(Pins { sck: false, sio, cs: true }, now);
    low | rtc.update(Pins { sck: true, sio, cs: true }, now)
}

/// A whole transfer at `now`: CS up, `command` and `write` sent LSB first, `read` bytes read
/// back (sampled with SCK high), CS down. Returns the bytes read, and whether the settings
/// changed.
fn transfer(rtc: &mut Rtc, command: u8, write: &[u8], read: usize, now: u64) -> (Vec<u8>, bool) {
    let mut changed = rtc.update(Pins { sck: true, sio: Some(false), cs: false }, now);
    changed |= rtc.update(Pins { sck: true, sio: Some(false), cs: true }, now);
    for byte in [command].iter().chain(write) {
        for bit in 0..8 {
            changed |= pulse(rtc, Some(byte >> bit & 1 != 0), now);
        }
    }
    let mut bytes = Vec::new();
    for _ in 0..read {
        let mut byte = 0;
        for bit in 0..8 {
            changed |= pulse(rtc, None, now);
            byte |= (rtc.sio() as u8) << bit;
        }
        bytes.push(byte);
    }
    changed |= rtc.update(Pins { sck: true, sio: None, cs: false }, now);
    (bytes, changed)
}

fn read(rtc: &mut Rtc, command: u8, bytes: usize, now: u64) -> Vec<u8> {
    transfer(rtc, command, &[], bytes, now).0
}

fn write(rtc: &mut Rtc, command: u8, data: &[u8], now: u64) -> bool {
    transfer(rtc, command, data, 0, now).1
}

mod calendar {
    use super::*;

    #[test]
    fn seconds_from_2000() {
        let cases = [
            (DateTime { year: 2000, month: 1, day: 1, hour: 0, minute: 0, second: 0 }, 0),
            (DateTime { year: 2000, month: 3, day: 1, hour: 0, minute: 0, second: 1 }, (31 + 29) * 86_400 + 1),
            (DateTime { year: 2001, month: 3, day: 1, hour: 1, minute: 2, second: 3 }, (366 + 31 + 28) * 86_400 + 3723),
        ];
        for (date_time, seconds) in cases {
            assert_eq!(date_time.seconds(), seconds, "{date_time:?}");
            assert_eq!(DateTime::from_seconds(seconds), date_time);
        }
    }

    #[test]
    fn weekdays_from_sunday() {
        assert_eq!(weekday_of(0), 6, "2000-01-01: Saturday");
        let monday = DateTime { year: 2024, month: 1, day: 1, hour: 0, minute: 0, second: 0 };
        assert_eq!(weekday_of(monday.seconds() / 86_400), 1, "2024-01-01: Monday");
    }

    #[test]
    fn validity() {
        let valid = |year, month, day| DateTime { year, month, day, hour: 0, minute: 0, second: 0 }.is_valid();
        assert!(valid(2024, 2, 29) && valid(2099, 12, 31));
        assert!(!valid(2023, 2, 29) && !valid(2024, 4, 31) && !valid(1999, 12, 31) && !valid(2100, 1, 1));
    }

    #[test]
    #[should_panic(expected = "from 2000 to 2099")]
    fn an_invalid_start_panics() {
        rtc_at(DateTime { year: 2024, month: 2, day: 30, hour: 0, minute: 0, second: 0 });
    }
}

#[test]
fn reads_the_start_time() {
    // BCD; Thursday is 4; 13 o'clock with the PM flag (bit 7).
    assert_eq!(read(&mut rtc_at(LEAP_DAY), READ_DATE_TIME, 7, 0), [0x24, 0x02, 0x29, 0x04, 0x93, 0x45, 0x30]);
}

#[test]
fn time_passes_with_cycles() {
    let mut rtc = rtc_at(LEAP_DAY);
    assert_eq!(read(&mut rtc, READ_TIME, 3, 30 * SECOND - 1), [0x93, 0x45, 0x59]);
    assert_eq!(read(&mut rtc, READ_TIME, 3, 30 * SECOND), [0x93, 0x46, 0x00]);
}

#[test]
fn days_months_and_years_roll_over() {
    let at = |year, month, day| DateTime { year, month, day, hour: 23, minute: 59, second: 59 };
    let cases = [
        (at(2024, 2, 28), [0x24, 0x02, 0x29]),
        (at(2023, 2, 28), [0x23, 0x03, 0x01]),
        (at(2024, 12, 31), [0x25, 0x01, 0x01]),
        (at(2099, 12, 31), [0x00, 0x01, 0x01]), // the two digits wrap
    ];
    for (start, date) in cases {
        let bytes = read(&mut rtc_at(start), READ_DATE_TIME, 7, SECOND);
        assert_eq!((&bytes[..3], &bytes[4..]), (&date[..], &[0x00, 0x00, 0x00][..]), "{start:?}");
    }
}

/// 12-hour mode: hours 0–11 with the PM flag; 12 o'clock reads 0.
#[test]
fn twelve_hour_mode() {
    let at = |hour| DateTime { hour, ..LEAP_DAY };
    for (hour, expected) in [(13, 0x81), (0, 0x00), (12, 0x80), (11, 0x11), (23, 0x91)] {
        let mut rtc = rtc_at(at(hour));
        write(&mut rtc, WRITE_CONTROL, &[0x00], 0);
        assert_eq!(read(&mut rtc, READ_TIME, 3, 0)[0], expected, "{hour}");
    }
}

#[test]
fn the_control_register() {
    let mut rtc = rtc_at(LEAP_DAY);
    assert_eq!(read(&mut rtc, READ_CONTROL, 1, 0), [0x40], "24-hour mode at power-on");
    assert!(write(&mut rtc, WRITE_CONTROL, &[0xFF], 0));
    assert_eq!(read(&mut rtc, READ_CONTROL, 1, 0), [0x6A], "only bits 1, 3, 5 and 6 written");
}

/// A game sets the clock: it reads back as set, runs on from there, and keeps the weekday the
/// game gave (2030-12-25 is a Wednesday, 3; the game says 2).
#[test]
fn a_game_sets_the_date_and_time() {
    const SET_AT: u64 = 1000 * SECOND;
    let mut rtc = rtc_at(LEAP_DAY);
    assert!(write(&mut rtc, WRITE_DATE_TIME, &[0x30, 0x12, 0x25, 0x02, 0x08, 0x00, 0x00], SET_AT));
    assert_eq!(read(&mut rtc, READ_DATE_TIME, 7, SET_AT), [0x30, 0x12, 0x25, 0x02, 0x08, 0x00, 0x00]);
    assert_eq!(read(&mut rtc, READ_DATE_TIME, 7, SET_AT + 61 * SECOND), [0x30, 0x12, 0x25, 0x02, 0x08, 0x01, 0x01]);
    assert_eq!(read(&mut rtc, READ_DATE_TIME, 7, SET_AT + DAY)[2..4], [0x26, 0x03], "the next day");
}

/// What the game set comes back with the settings, on a clock started at the same time.
#[test]
fn the_settings_carry_the_clock_to_the_next_run() {
    let mut rtc = rtc_at(LEAP_DAY);
    write(&mut rtc, WRITE_DATE_TIME, &[0x30, 0x12, 0x25, 0x02, 0x08, 0x00, 0x00], 0);
    write(&mut rtc, WRITE_CONTROL, &[0x00], 0);
    let mut next_run = Rtc::new(LEAP_DAY, rtc.settings());
    assert_eq!(read(&mut next_run, READ_DATE_TIME, 7, 5 * SECOND), read(&mut rtc, READ_DATE_TIME, 7, 5 * SECOND));
}

#[test]
fn a_game_sets_the_time_only() {
    let mut rtc = rtc_at(LEAP_DAY);
    assert!(write(&mut rtc, WRITE_TIME, &[0x09, 0x30, 0x15], 0));
    assert_eq!(read(&mut rtc, READ_DATE_TIME, 7, 0), [0x24, 0x02, 0x29, 0x04, 0x09, 0x30, 0x15]);
}

/// In 12-hour mode, a written hour is 0–11 plus the PM flag.
#[test]
fn a_game_sets_a_12_hour_time() {
    let mut rtc = rtc_at(LEAP_DAY);
    write(&mut rtc, WRITE_CONTROL, &[0x00], 0);
    write(&mut rtc, WRITE_TIME, &[0x82, 0x00, 0x00], 0);
    write(&mut rtc, WRITE_CONTROL, &[0x40], 0);
    assert_eq!(read(&mut rtc, READ_TIME, 3, 0), [0x94, 0x00, 0x00], "2 PM is 14:00");
}

/// "all used registers to 00h, except day and month, which become 01h", by any access.
#[test]
fn force_reset() {
    for command in [RESET, READ_RESET] {
        let mut rtc = rtc_at(LEAP_DAY);
        assert!(transfer(&mut rtc, command, &[], 0, 0).1);
        assert_eq!(read(&mut rtc, READ_CONTROL, 1, 0), [0x00], "{command:#x}");
        // 12-hour mode now: midnight reads 0, AM.
        assert_eq!(read(&mut rtc, READ_DATE_TIME, 7, 0), [0x00, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00], "{command:#x}");
    }
}

/// The alarms and the free register "always FFh" on the GBA.
#[test]
fn unused_registers_read_ff() {
    let mut rtc = rtc_at(LEAP_DAY);
    assert_eq!(read(&mut rtc, READ_ALARM_1, 1, 0), [0xFF]);
    assert_eq!(read(&mut rtc, READ_FREE, 1, 0), [0xFF]);
}

/// CS low ends a transfer wherever it is; the next starts afresh.
#[test]
fn cs_low_abandons_a_transfer() {
    let mut rtc = rtc_at(LEAP_DAY);
    rtc.update(Pins { sck: true, sio: Some(false), cs: true }, 0);
    for _ in 0..5 {
        pulse(&mut rtc, Some(true), 0);
    }
    rtc.update(Pins { sck: true, sio: Some(false), cs: false }, 0);
    assert_eq!(read(&mut rtc, READ_CONTROL, 1, 0), [0x40]);
}

#[test]
fn sio_is_low_outside_a_read() {
    let mut rtc = rtc_at(LEAP_DAY);
    assert!(!rtc.sio());
    read(&mut rtc, READ_CONTROL, 1, 0);
    assert!(!rtc.sio());
}

/// The chip takes SIO at SCK's rising edge: a bit changed after SCK went low counts.
#[test]
fn sio_is_taken_at_the_rising_edge() {
    let mut rtc = rtc_at(LEAP_DAY);
    rtc.update(Pins { sck: true, sio: Some(false), cs: true }, 0);
    for bit in 0..8 {
        let bit = READ_CONTROL >> bit & 1 != 0;
        rtc.update(Pins { sck: false, sio: Some(!bit), cs: true }, 0);
        rtc.update(Pins { sck: false, sio: Some(bit), cs: true }, 0);
        rtc.update(Pins { sck: true, sio: Some(bit), cs: true }, 0);
    }
    let mut control = 0;
    for bit in 0..8 {
        pulse(&mut rtc, None, 0);
        control |= (rtc.sio() as u8) << bit;
    }
    assert_eq!(control, 0x40);
}

/// Settings from the host keep only the control bits a game could have written.
#[test]
fn host_settings_are_masked() {
    let mut rtc = Rtc::new(LEAP_DAY, RtcSettings { control: 0xFF, ..RtcSettings::default() });
    assert_eq!(read(&mut rtc, READ_CONTROL, 1, 0), [0x6A]);
}

/// Writes that aren't a valid date or time, with the control register they're written under.
fn invalid_writes() -> [(&'static str, u8, u8, Vec<u8>); 5] {
    [
        ("month 13", 0x40, WRITE_DATE_TIME, vec![0x30, 0x13, 0x01, 0x00, 0x00, 0x00, 0x00]),
        ("April 31st", 0x40, WRITE_DATE_TIME, vec![0x30, 0x04, 0x31, 0x00, 0x00, 0x00, 0x00]),
        ("a digit past 9", 0x40, WRITE_DATE_TIME, vec![0x3A, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00]),
        ("weekday 7", 0x40, WRITE_DATE_TIME, vec![0x30, 0x01, 0x01, 0x07, 0x00, 0x00, 0x00]),
        ("hour 12 in 12-hour mode", 0x00, WRITE_TIME, vec![0x12, 0x00, 0x00]),
    ]
}

/// Not a command, or not a valid date or time: ignored.
#[cfg(not(feature = "strict"))]
#[test]
fn invalid_commands_and_values_are_ignored() {
    let mut rtc = rtc_at(LEAP_DAY);
    assert_eq!(read(&mut rtc, 0xA7, 1, 0), [0x00], "no 0110 prefix: nothing read out");
    for (name, control, command, data) in invalid_writes() {
        let mut rtc = Rtc::new(LEAP_DAY, RtcSettings { control, ..RtcSettings::default() });
        let before = read(&mut rtc, READ_DATE_TIME, 7, 0);
        assert!(!write(&mut rtc, command, &data, 0), "{name}");
        assert_eq!(read(&mut rtc, READ_DATE_TIME, 7, 0), before, "{name}: unchanged");
    }
}

#[cfg(feature = "strict")]
#[test]
#[should_panic(expected = "without the 0110 prefix")]
fn an_invalid_command_is_a_strict_violation() {
    read(&mut rtc_at(LEAP_DAY), 0xA7, 1, 0);
}

#[cfg(feature = "strict")]
#[test]
fn an_invalid_value_is_a_strict_violation() {
    for (name, control, command, data) in invalid_writes() {
        let mut rtc = Rtc::new(LEAP_DAY, RtcSettings { control, ..RtcSettings::default() });
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| write(&mut rtc, command, &data, 0)));
        assert!(result.is_err(), "{name}");
    }
}

/// `Rtc::now` gives the time the registers read, so the host can keep it for next run.
#[test]
fn now_gives_the_time_the_registers_read() {
    let rtc = rtc_at(LEAP_DAY);
    assert_eq!(rtc.now(0), LEAP_DAY);
    assert_eq!(rtc.now(SECOND), DateTime { second: LEAP_DAY.second + 1, ..LEAP_DAY }, "a second of emulated time on");
}
