//! The real-time clock (Seiko S3511) behind the GPIO port: a serial chip on three pins.
//! GBATEK "GBA Cart Real-Time Clock (RTC)", and the DS RTC section it defers to ("almost the
//! same").
//!
//! A transfer: CS goes high, then the command byte, then the data bytes, all LSB first, a bit
//! per SCK pulse; CS low ends it. The game sets SIO with SCK low and the chip takes it on the
//! rising edge. Reading, the chip puts out a bit at each falling edge and the game samples it
//! with SCK high.
//!
//! The time is counted in emulated cycles from the host's start time (2^24 cycles a second),
//! so the same inputs read the same times. What the game sets is kept as `RtcSettings`, an
//! offset from that count, which the host stores and hands back.

use super::super::unpredictable;

/// The CPU clock: 16.78 MHz.
const CYCLES_PER_SECOND: u64 = 1 << 24;
const SECONDS_PER_MINUTE: u64 = 60;
const SECONDS_PER_HOUR: u64 = 60 * SECONDS_PER_MINUTE;
const SECONDS_PER_DAY: u64 = 24 * SECONDS_PER_HOUR;
/// The chip's years are two BCD digits: 2000–2099.
const FIRST_YEAR: u16 = 2000;
const YEARS: u16 = 100;
const DAYS_PER_WEEK: u64 = 7;
/// 2000-01-01 was a Saturday; weekdays count from Sunday (0) (*verify*: GBATEK says the
/// numbering is "custom", "usually 0=Monday?").
const FIRST_DAY_WEEKDAY: u64 = 6;

/// A command byte's low 4 bits, `0110` (LSB first: bits 1 and 2 set).
const COMMAND_PREFIX: u8 = 0b0110;
const PREFIX_BITS: u32 = 4;
const REGISTER_MASK: u8 = 0b111;
const READ_BIT: u32 = 7;

/// The registers, by number, and their data lengths in bytes.
const FORCE_RESET: u8 = 0;
const DATE_TIME: u8 = 2;
const FORCE_IRQ: u8 = 3;
const CONTROL: u8 = 4;
const TIME: u8 = 6;
/// Alarm 1, date and time, force IRQ, control, alarm 2, time, free. The alarms and the free
/// register "always" read `FF` on the GBA.
const LENGTHS: [usize; 8] = [0, 1, 7, 0, 1, 3, 3, 1];
const UNUSED: u8 = 0xFF;
/// The date and time's bytes: year, month, day, weekday, hour, minute, second. The time alone
/// is the last three.
const TIME_START: usize = 4;

/// The control register's bits a game can write: 1 and 5 (unknown), 3 (per-minute IRQ), 6
/// (24-hour mode). Bit 7, power lost, isn't modelled: it never sets.
const CONTROL_WRITABLE: u8 = 0b0110_1010;
const TWENTY_FOUR_HOUR: u8 = 1 << 6;
/// The hour's PM flag ("moved from hour.bit6 (NDS) to hour.bit7 (GBA)"): read-only and set
/// from 12:00 in 24-hour mode.
const PM: u8 = 1 << 7;
const HOUR_DIGITS: u8 = 0x3F;
const HOURS_HALF_DAY: u8 = 12;

/// A date and time, as the host gives it: year 2000–2099.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

/// What a game has set on the clock, to keep between runs: the host stores it with the save
/// file and hands it back (`Cartridge::with_rtc`). `default()` for a clock never set.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct RtcSettings {
    /// Seconds the game's clock is ahead of the host's time.
    pub offset: i64,
    /// Days the weekday counter is ahead of the date's weekday (0–6).
    pub weekday_offset: u8,
    /// The control register.
    pub control: u8,
}

/// A clock never set: the host's time, 24-hour mode (*verify*: GBATEK gives no power-on value
/// with a good battery; "usually 1").
impl Default for RtcSettings {
    fn default() -> RtcSettings {
        RtcSettings { offset: 0, weekday_offset: 0, control: TWENTY_FOUR_HOUR }
    }
}

/// The three pins as the game drives them. `sio` is `None` when the game reads it (the chip
/// drives it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pins {
    pub sck: bool,
    pub sio: Option<bool>,
    pub cs: bool,
}

/// Where the chip is in a transfer.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
enum Transfer {
    /// CS low.
    Idle,
    /// Taking the command byte: `bits` of it so far.
    Command { byte: u8, bits: u32 },
    /// Taking `register`'s data.
    Write { register: u8, data: Vec<u8>, byte: u8, bits: u32 },
    /// Putting out `data`: `sent` bits so far (one per falling edge).
    Read { data: Vec<u8>, sent: usize },
    /// Finished, or not a command: nothing until CS goes low.
    Done,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct Rtc {
    /// The host's start time, in seconds from 2000-01-01.
    start: u64,
    settings: RtcSettings,
    transfer: Transfer,
    sck: bool,
    cs: bool,
}

impl Rtc {
    /// A clock reading `start` at power-on, plus what a game set (`settings`). Panics if
    /// `start` isn't a valid date and time from 2000 to 2099.
    pub fn new(start: DateTime, settings: RtcSettings) -> Rtc {
        assert!(start.is_valid(), "{start:?} isn't a date and time from 2000 to 2099");
        let settings = RtcSettings { control: settings.control & CONTROL_WRITABLE, ..settings };
        Rtc { start: start.seconds(), settings, transfer: Transfer::Idle, sck: false, cs: false }
    }

    pub fn settings(&self) -> RtcSettings {
        self.settings
    }

    /// The clock's time now, with the game's offset applied: what the host keeps for the next
    /// run .
    pub fn now(&self, now: u64) -> DateTime {
        DateTime::from_seconds(self.seconds(now))
    }

    /// What the chip drives on SIO: the bit being read out, otherwise 0 (*verify*).
    pub fn sio(&self) -> bool {
        match &self.transfer {
            Transfer::Read { data, sent } if (1..=data.len() * 8).contains(sent) => data[(sent - 1) / 8] >> ((sent - 1) % 8) & 1 != 0,
            _ => false,
        }
    }

    /// The game set the pins to `pins` at `now`. Returns whether the settings changed.
    pub fn update(&mut self, pins: Pins, now: u64) -> bool {
        let (was_sck, was_cs) = (self.sck, self.cs);
        (self.sck, self.cs) = (pins.sck, pins.cs);
        if !pins.cs {
            self.transfer = Transfer::Idle;
            return false;
        }
        if !was_cs {
            self.transfer = Transfer::Command { byte: 0, bits: 0 };
            return false;
        }
        if was_sck
            && !pins.sck
            && let Transfer::Read { sent, .. } = &mut self.transfer
        {
            *sent += 1;
        }
        match pins.sio {
            Some(bit) if !was_sck && pins.sck => self.take(bit, now),
            _ => false,
        }
    }

    /// A bit the game sent. Returns whether the settings changed.
    fn take(&mut self, bit: bool, now: u64) -> bool {
        match &mut self.transfer {
            Transfer::Command { byte, bits } => {
                *byte |= (bit as u8) << *bits;
                *bits += 1;
                if *bits < u8::BITS {
                    return false;
                }
                let command = *byte;
                self.command(command, now)
            }
            Transfer::Write { register, data, byte, bits } => {
                *byte |= (bit as u8) << *bits;
                *bits += 1;
                if *bits < u8::BITS {
                    return false;
                }
                data.push(*byte);
                (*byte, *bits) = (0, 0);
                if data.len() < LENGTHS[*register as usize] {
                    return false;
                }
                let (register, data) = (*register, std::mem::take(data));
                self.transfer = Transfer::Done;
                self.write(register, &data, now)
            }
            Transfer::Idle | Transfer::Read { .. } | Transfer::Done => false,
        }
    }

    /// A complete command byte. Returns whether the settings changed.
    fn command(&mut self, command: u8, now: u64) -> bool {
        self.transfer = Transfer::Done;
        if command & ((1 << PREFIX_BITS) - 1) != COMMAND_PREFIX {
            unpredictable::rtc_invalid_command(command);
            return false;
        }
        let register = command >> PREFIX_BITS & REGISTER_MASK;
        let reading = command >> READ_BIT & 1 != 0;
        // "strobed by ANY access to them".
        match register {
            FORCE_RESET => {
                self.reset(now);
                return true;
            }
            FORCE_IRQ => return false, // interrupts aren't modelled
            _ => {}
        }
        if reading {
            self.transfer = Transfer::Read { data: self.read(register, now), sent: 0 };
        } else {
            self.transfer = Transfer::Write { register, data: Vec::new(), byte: 0, bits: 0 };
        }
        false
    }

    /// `register`'s bytes now.
    fn read(&self, register: u8, now: u64) -> Vec<u8> {
        match register {
            DATE_TIME => self.date_time_bytes(now).to_vec(),
            TIME => self.date_time_bytes(now)[TIME_START..].to_vec(),
            CONTROL => vec![self.settings.control],
            _ => vec![UNUSED; LENGTHS[register as usize]],
        }
    }

    /// `data` written to `register`. Returns whether the settings changed.
    fn write(&mut self, register: u8, data: &[u8], now: u64) -> bool {
        let set = match register {
            DATE_TIME => self.decode(data, None),
            TIME => {
                let today = DateTime::from_seconds(self.seconds(now));
                self.decode(data, Some((today, self.weekday(now))))
            }
            CONTROL => {
                self.settings.control = data[0] & CONTROL_WRITABLE;
                return true;
            }
            _ => return false,
        };
        let Some((date_time, weekday)) = set else {
            unpredictable::rtc_invalid_value(register, data);
            return false;
        };
        self.set(date_time, weekday, now);
        true
    }

    /// The date and time `data` holds (with `today`, only the time: the date and weekday are
    /// kept), or `None` if it isn't valid.
    fn decode(&self, data: &[u8], today: Option<(DateTime, u8)>) -> Option<(DateTime, u8)> {
        let (date, weekday, time) = match today {
            Some((today, weekday)) => (today, weekday, data),
            None => {
                let date = DateTime { year: FIRST_YEAR + from_bcd(data[0])? as u16, month: from_bcd(data[1])?, day: from_bcd(data[2])?, ..DateTime::MIDNIGHT };
                (date, data[3], &data[TIME_START..])
            }
        };
        let digits = from_bcd(time[0] & HOUR_DIGITS)?;
        let hour = match self.twenty_four_hour() {
            true => digits,
            false if digits < HOURS_HALF_DAY => digits + if time[0] & PM != 0 { HOURS_HALF_DAY } else { 0 },
            false => return None,
        };
        let date_time = DateTime { hour, minute: from_bcd(time[1])?, second: from_bcd(time[2])?, ..date };
        (date_time.is_valid() && u64::from(weekday) < DAYS_PER_WEEK).then_some((date_time, weekday))
    }

    /// Set the clock to `date_time`, on weekday `weekday`, at `now`.
    fn set(&mut self, date_time: DateTime, weekday: u8, now: u64) {
        let target = date_time.seconds();
        self.settings.offset = target as i64 - self.counted(now) as i64;
        let natural = weekday_of(target / SECONDS_PER_DAY);
        self.settings.weekday_offset = ((u64::from(weekday) + DAYS_PER_WEEK - natural) % DAYS_PER_WEEK) as u8;
    }

    /// "all used registers to 00h, except day and month, which become 01h".
    fn reset(&mut self, now: u64) {
        self.settings.control = 0;
        let first = DateTime { year: FIRST_YEAR, month: 1, day: 1, ..DateTime::MIDNIGHT };
        self.set(first, 0, now);
    }

    /// The date and time registers' bytes now.
    fn date_time_bytes(&self, now: u64) -> [u8; 7] {
        let t = DateTime::from_seconds(self.seconds(now));
        let pm = if t.hour >= HOURS_HALF_DAY { PM } else { 0 };
        let hour = if self.twenty_four_hour() { t.hour } else { t.hour % HOURS_HALF_DAY };
        [bcd((t.year - FIRST_YEAR) as u8), bcd(t.month), bcd(t.day), self.weekday(now), bcd(hour) | pm, bcd(t.minute), bcd(t.second)]
    }

    fn twenty_four_hour(&self) -> bool {
        self.settings.control & TWENTY_FOUR_HOUR != 0
    }

    /// The host's start time plus the time emulated, in seconds from 2000.
    fn counted(&self, now: u64) -> u64 {
        self.start + now / CYCLES_PER_SECOND
    }

    /// The clock's time, in seconds from 2000, wrapped to the century.
    fn seconds(&self, now: u64) -> u64 {
        (self.counted(now) as i64 + self.settings.offset).rem_euclid(century_seconds() as i64) as u64
    }

    fn weekday(&self, now: u64) -> u8 {
        let natural = weekday_of(self.seconds(now) / SECONDS_PER_DAY);
        ((natural + u64::from(self.settings.weekday_offset)) % DAYS_PER_WEEK) as u8
    }
}

impl DateTime {
    const MIDNIGHT: DateTime = DateTime { year: FIRST_YEAR, month: 1, day: 1, hour: 0, minute: 0, second: 0 };

    pub fn is_valid(&self) -> bool {
        (FIRST_YEAR..FIRST_YEAR + YEARS).contains(&self.year)
            && (1..=12).contains(&self.month)
            && (1..=days_in_month(self.year, self.month)).contains(&self.day)
            && self.hour < 24
            && self.minute < 60
            && self.second < 60
    }

    /// Seconds from 2000-01-01 00:00:00.
    fn seconds(&self) -> u64 {
        let years: u64 = (FIRST_YEAR..self.year).map(days_in_year).sum();
        let months: u64 = (1..self.month).map(|month| u64::from(days_in_month(self.year, month))).sum();
        let days = years + months + u64::from(self.day) - 1;
        days * SECONDS_PER_DAY + u64::from(self.hour) * SECONDS_PER_HOUR + u64::from(self.minute) * SECONDS_PER_MINUTE + u64::from(self.second)
    }

    /// The date and time `seconds` after 2000-01-01 00:00:00 (within the century).
    fn from_seconds(seconds: u64) -> DateTime {
        let mut days = seconds / SECONDS_PER_DAY;
        let mut year = FIRST_YEAR;
        while days >= days_in_year(year) {
            days -= days_in_year(year);
            year += 1;
        }
        let mut month = 1;
        while days >= u64::from(days_in_month(year, month)) {
            days -= u64::from(days_in_month(year, month));
            month += 1;
        }
        let time = seconds % SECONDS_PER_DAY;
        DateTime {
            year,
            month,
            day: days as u8 + 1,
            hour: (time / SECONDS_PER_HOUR) as u8,
            minute: (time % SECONDS_PER_HOUR / SECONDS_PER_MINUTE) as u8,
            second: (time % SECONDS_PER_MINUTE) as u8,
        }
    }
}

fn is_leap(year: u16) -> bool {
    year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
}

fn days_in_year(year: u16) -> u64 {
    if is_leap(year) { 366 } else { 365 }
}

fn days_in_month(year: u16, month: u8) -> u8 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Seconds in the clock's century, 2000–2099.
fn century_seconds() -> u64 {
    (FIRST_YEAR..FIRST_YEAR + YEARS).map(days_in_year).sum::<u64>() * SECONDS_PER_DAY
}

/// The weekday (0 = Sunday) `days` after 2000-01-01.
fn weekday_of(days: u64) -> u64 {
    (days + FIRST_DAY_WEEKDAY) % DAYS_PER_WEEK
}

/// `value` (0–99) as two BCD digits.
fn bcd(value: u8) -> u8 {
    ((value / 10) << 4) | (value % 10)
}

/// Two BCD digits as their value, or `None` if a digit isn't 0–9.
fn from_bcd(digits: u8) -> Option<u8> {
    let (tens, ones) = (digits >> 4, digits & 0xF);
    (tens < 10 && ones < 10).then_some(tens * 10 + ones)
}

#[cfg(test)]
mod tests;
