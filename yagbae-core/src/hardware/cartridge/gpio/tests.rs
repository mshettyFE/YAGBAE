use super::*;
use super::super::rtc::{DateTime, RtcSettings};

const START: DateTime = DateTime { year: 2024, month: 2, day: 29, hour: 13, minute: 45, second: 30 };

fn gpio() -> Gpio {
    Gpio::new(Rtc::new(START, RtcSettings::default()))
}

#[test]
fn write_only_until_made_readable() {
    let mut gpio = gpio();
    gpio.write(0xC6, 0b0101, 0);
    assert_eq!(gpio.read_byte(0xC6), None, "write-only: the ROM shows");
    gpio.write(0xC8, 1, 0);
    let read = [0xC4, 0xC5, 0xC6, 0xC7, 0xC8, 0xC9].map(|offset| gpio.read_byte(offset));
    assert_eq!(read, [Some(0), Some(0), Some(0b0101), Some(0), Some(1), Some(0)]);
    assert_eq!((gpio.read_byte(0xC3), gpio.read_byte(0xCA)), (None, None), "not the port's");
}

/// Output pins read as written; input pins as driven, and nothing drives bit 3.
#[test]
fn pins_read_by_direction() {
    let mut gpio = gpio();
    gpio.write(0xC8, 1, 0);
    gpio.write(0xC6, 0b0101, 0);
    gpio.write(0xC4, 0b1111, 0);
    assert_eq!(gpio.read_byte(0xC4), Some(0b0101));
}

/// The RTC through the port, as a game drives it: read the control register (`0x40`).
#[test]
fn the_rtc_through_the_port() {
    const SCK: u16 = 1;
    const SIO: u16 = 2;
    const CS: u16 = 4;
    let mut gpio = gpio();
    gpio.write(0xC8, 1, 0);
    gpio.write(0xC6, (SCK | SIO | CS) as u16, 0);
    gpio.write(0xC4, SCK, 0);
    gpio.write(0xC4, SCK | CS, 0);
    for bit in 0..8 {
        let sio = if 0xC6 >> bit & 1 != 0 { SIO } else { 0 };
        gpio.write(0xC4, CS | sio, 0);
        gpio.write(0xC4, CS | SCK | sio, 0);
    }
    gpio.write(0xC6, SCK | CS, 0); // SIO in: the RTC drives it
    let mut control = 0;
    for bit in 0..8 {
        gpio.write(0xC4, CS, 0);
        gpio.write(0xC4, CS | SCK, 0);
        let pins = gpio.read_byte(0xC4).unwrap() as u16;
        control |= ((pins & SIO != 0) as u8) << bit;
    }
    assert_eq!(control, 0x40);
}

/// While SIO is an input, the chip gets no bits from the game: pulses then don't build a
/// command.
#[test]
fn no_bits_from_the_game_while_sio_is_an_input() {
    const SCK: u16 = 1;
    const SIO: u16 = 2;
    const CS: u16 = 4;
    let mut gpio = gpio();
    gpio.write(0xC8, 1, 0);
    gpio.write(0xC6, SCK | CS, 0);
    gpio.write(0xC4, SCK, 0);
    gpio.write(0xC4, SCK | CS, 0);
    for _ in 0..8 {
        gpio.write(0xC4, CS | SIO, 0); // SIO latched high, but it's an input
        gpio.write(0xC4, CS | SCK | SIO, 0);
    }
    gpio.write(0xC6, SCK | SIO | CS, 0);
    for bit in 0..8 {
        let sio = if 0xC6 >> bit & 1 != 0 { SIO } else { 0 };
        gpio.write(0xC4, CS | sio, 0);
        gpio.write(0xC4, CS | SCK | sio, 0);
    }
    gpio.write(0xC6, SCK | CS, 0);
    let mut control = 0;
    for bit in 0..8 {
        gpio.write(0xC4, CS, 0);
        gpio.write(0xC4, CS | SCK, 0);
        control |= ((gpio.read_byte(0xC4).unwrap() as u16 & SIO != 0) as u8) << bit;
    }
    assert_eq!(control, 0x40, "the command sent after the pulses");
}
