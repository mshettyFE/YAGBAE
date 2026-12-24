use super::*;

/// `value`'s low `count` bits, MSB first.
fn bits_of(value: u64, count: usize) -> Vec<bool> {
    (0..count).rev().map(|bit| value >> bit & 1 != 0).collect()
}

/// `1 1`, the address, `0`.
fn read_request(address_bits: usize, address: u64) -> Vec<bool> {
    [vec![true, true], bits_of(address, address_bits), vec![false]].concat()
}

/// `1 0`, the address, the 64 data bits, `0`.
fn write_request(address_bits: usize, address: u64, data: u64) -> Vec<bool> {
    [vec![true, false], bits_of(address, address_bits), bits_of(data, 64), vec![false]].concat()
}

fn send(eeprom: &mut Eeprom, bits: &[bool], now: u64) {
    for &bit in bits {
        eeprom.write_bit(bit, now);
    }
}

/// `count` reads at `now`.
fn read(eeprom: &mut Eeprom, count: usize, now: u64) -> Vec<bool> {
    (0..count)
        .map(|_| {
            let bit = eeprom.data_bit(now);
            eeprom.after_read();
            bit
        })
        .collect()
}

/// A read request for `address`, then its 68 bits: the 4 to ignore checked, the 64 returned.
fn read_block(eeprom: &mut Eeprom, address_bits: usize, address: u64) -> u64 {
    send(eeprom, &read_request(address_bits, address), 0);
    let bits = read(eeprom, 68, 0);
    assert_eq!(bits[..4], [false; 4], "the bits to ignore");
    bits[4..].iter().fold(0, |value, &bit| value << 1 | bit as u64)
}

/// The whole exchange written out: a 6-bit read request for block 5, and what comes back.
#[test]
fn a_read_bit_by_bit() {
    let mut save = vec![0; 512];
    save[5 * 8] = 0x80;
    save[5 * 8 + 7] = 0x01;
    let mut eeprom = Eeprom::new(Some(AddressWidth::Six), &save);
    send(&mut eeprom, &[true, true, false, false, false, true, false, true, false], 0);
    let mut expected = vec![false; 68];
    expected[4] = true; // the first data bit: byte 0's bit 7
    expected[67] = true; // the last: byte 7's bit 0
    assert_eq!(read(&mut eeprom, 68, 0), expected);
}

#[test]
fn a_new_chip_reads_ff() {
    let mut eeprom = Eeprom::new(Some(AddressWidth::Six), &[]);
    assert_eq!(read_block(&mut eeprom, 6, 3), u64::MAX);
}

#[test]
fn a_write_reads_back_and_is_in_the_save() {
    const DATA: u64 = 0x0123_4567_89AB_CDEF;
    let bytes = [0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF];
    // (address bits, address written, the block it is, the save's size)
    let cases = [(6, 63, 63, 512), (14, 0x3FF, 0x3FF, 8192), (14, 0x7FF, 0x3FF, 8192)];
    for (address_bits, address, block, size) in cases {
        let mut eeprom = Eeprom::new(None, &[]);
        send(&mut eeprom, &write_request(address_bits, address, DATA), 0);
        assert!(eeprom.after_read(), "the write runs at the first read");
        assert_eq!(read_block(&mut eeprom, address_bits, address), DATA, "{address:#x}");
        let save = eeprom.contents().unwrap();
        assert_eq!((save.len(), &save[block * 8..][..8]), (size, &bytes[..]), "{address:#x}");
    }
}

/// "only the lower 10 bits are used" of a 14-bit address.
#[test]
fn a_14_bit_address_uses_its_low_10_bits() {
    let mut eeprom = Eeprom::new(Some(AddressWidth::Fourteen), &[]);
    send(&mut eeprom, &write_request(14, 0x0401, 0x1234), 0);
    eeprom.after_read();
    assert_eq!(read_block(&mut eeprom, 14, 0x0001), 0x1234);
}

#[test]
fn the_first_command_fixes_the_width() {
    for (address_bits, size) in [(6, 512), (14, 8192)] {
        let mut eeprom = Eeprom::new(None, &[]);
        assert_eq!(eeprom.contents(), None, "unknown yet");
        read_block(&mut eeprom, address_bits, 0);
        assert_eq!(eeprom.contents().map(<[u8]>::len), Some(size));
    }
}

/// After a write, reads show 0 for `BUSY_CYCLES` from its last bit, then 1. With nothing to
/// read out, 1.
#[test]
fn busy_after_a_write() {
    const WRITTEN_AT: u64 = 1000;
    let mut eeprom = Eeprom::new(Some(AddressWidth::Six), &[]);
    assert!(eeprom.data_bit(0), "idle: ready");
    send(&mut eeprom, &write_request(6, 0, 0), WRITTEN_AT);
    assert!(!eeprom.data_bit(WRITTEN_AT), "busy, before it runs");
    eeprom.after_read();
    assert!(!eeprom.data_bit(WRITTEN_AT + BUSY_CYCLES - 1), "busy");
    assert!(eeprom.data_bit(WRITTEN_AT + BUSY_CYCLES), "ready");
}

/// `data_bit` (what `peek` calls) shows the next bit without taking it.
#[test]
fn looking_takes_nothing() {
    let mut eeprom = Eeprom::new(Some(AddressWidth::Six), &[0x80]);
    send(&mut eeprom, &read_request(6, 0), 0);
    assert_eq!([eeprom.data_bit(0), eeprom.data_bit(0)], [false, false], "a bit to ignore");
    read(&mut eeprom, 4, 0);
    assert_eq!([eeprom.data_bit(0), eeprom.data_bit(0)], [true, true], "the first data bit");
}

/// A command started before a read is finished drops what's left of it: after a write, reads
/// show busy, not the read's remaining bits.
#[test]
fn a_new_command_drops_an_unfinished_read() {
    let mut eeprom = Eeprom::new(Some(AddressWidth::Six), &[0xFF; 512]);
    send(&mut eeprom, &read_request(6, 0), 0);
    read(&mut eeprom, 10, 0);
    send(&mut eeprom, &write_request(6, 1, 0), 0);
    assert_eq!(read(&mut eeprom, 2, 0), [false, false], "busy");
}

#[test]
fn only_a_write_changes_the_contents() {
    let mut eeprom = Eeprom::new(Some(AddressWidth::Six), &[]);
    send(&mut eeprom, &read_request(6, 0), 0);
    assert!(!eeprom.after_read(), "a read request");
    send(&mut eeprom, &write_request(6, 0, 0), 0);
    assert!(eeprom.after_read(), "a write");
    assert!(!eeprom.after_read(), "nothing pending");
}

#[test]
fn a_save_is_padded_or_cut_to_the_size() {
    let short = Eeprom::new(Some(AddressWidth::Six), &[1, 2]);
    assert_eq!(short.contents().unwrap()[..3], [1, 2, 0xFF]);
    let long = Eeprom::new(Some(AddressWidth::Six), &[7; 8192]);
    assert_eq!(long.contents(), Some(&[7; 512][..]));
}

/// With the width unknown, the whole save is kept until the first command says which.
#[test]
fn a_save_waits_for_the_width() {
    let mut eeprom = Eeprom::new(None, &[7; 8192]);
    read_block(&mut eeprom, 14, 0);
    assert_eq!(eeprom.contents(), Some(&[7; 8192][..]));
}

/// Not a command: ignored, and reads show the ready line.
#[cfg(not(feature = "strict"))]
#[test]
fn a_command_that_isnt_one_is_ignored() {
    let not_commands = [
        vec![true; 10],                                            // no command is 10 bits
        [vec![false], read_request(6, 0)[1..].to_vec()].concat(),  // start bit 0
        [vec![true, false], vec![false; 6], vec![false]].concat(), // a read's length, a write's bit
        read_request(14, 0),                                       // after a 6-bit command
    ];
    for bits in not_commands {
        let mut eeprom = Eeprom::new(Some(AddressWidth::Six), &[]);
        send(&mut eeprom, &bits, 0);
        assert_eq!(read(&mut eeprom, 2, 0), [true, true], "{bits:?}");
        assert_eq!(read_block(&mut eeprom, 6, 0), u64::MAX, "still works after");
    }
}

#[cfg(feature = "strict")]
#[test]
#[should_panic(expected = "EEPROM command")]
fn a_command_that_isnt_one_is_a_strict_violation() {
    let mut eeprom = Eeprom::new(Some(AddressWidth::Six), &[]);
    send(&mut eeprom, &[true; 10], 0);
    eeprom.after_read();
}

/// The snapshot shows a command being sent, the bits still to read out, and busy after a write.
#[test]
fn the_state_shows_the_queues_and_busy() {
    let mut eeprom = Eeprom::new(None, &[]);
    send(&mut eeprom, &[true, true, false], 0);
    let state = eeprom.state(0);
    assert_eq!((state.width, state.input, state.output), (None, vec![true, true, false], vec![]));

    let mut eeprom = Eeprom::new(None, &[]);
    send(&mut eeprom, &read_request(6, 0), 0);
    read(&mut eeprom, 1, 0);
    let state = eeprom.state(0);
    assert_eq!((state.width, state.input.len(), state.output.len()), (Some(AddressWidth::Six), 0, 67), "one of 68 read");
    assert_eq!(state.output[..4], [false, false, false, true], "3 bits to ignore left, then data");

    send(&mut eeprom, &write_request(6, 0, 0), 100);
    eeprom.after_read();
    let state = eeprom.state(100 + BUSY_CYCLES - 1);
    assert_eq!((state.ready_at, state.busy), (100 + BUSY_CYCLES, true));
    assert!(!eeprom.state(100 + BUSY_CYCLES).busy);
}
