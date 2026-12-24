//! The RSP transport: the byte level. It frames and unframes packets (`$…#<checksum>`, with
//! `}`-escaping), classifies the out-of-band bytes (`+`, `-`, `0x03`), and turns the outbound
//! data model (`Response`, `Reply`) back into packet data. It never parses a request's meaning
//! (`rsp::parse` does that) or decides what to answer (the dispatcher does).
//!
//! The loop (`run`) sits on top of the pure pieces below. Still to come: the reader thread that
//! lets an `0x03` reach the machine while `c` is running; today the interrupt only sets the
//! session flag when the reader happens to be between reads.
#![allow(dead_code)]

use std::io::{self, Read, Write};
use std::sync::atomic::Ordering;

use yagbae_core::profile::AccessKind;

use crate::dispatch::dispatch;
use crate::rsp::{self, PACKET_SIZE, Reply, Request, Response, StopReply};
use crate::session::Session;

/// The RSP escape character: a reserved byte is sent as this, followed by the byte XOR
/// `ESCAPE_MASK`.
const ESCAPE: u8 = b'}';

/// The mask an escaped byte is XORed with (bit 5). The same operation recovers it.
const ESCAPE_MASK: u8 = 0x20;

/// The interrupt byte: sent on its own, not framed, to stop a running command.
const INTERRUPT: u8 = 0x03;

/// What a byte (or a completed frame) turned out to be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A complete packet whose checksum matched: its data, unescaped.
    Packet(Vec<u8>),
    /// `+`: the client acknowledged our last packet.
    Ack,
    /// `-`: the client rejected it; send it again.
    Nak,
    /// `0x03`: interrupt the running command.
    Interrupt,
    /// A frame whose checksum (or checksum digits) was wrong; answer `-`.
    BadChecksum,
    /// A frame longer than `PACKET_SIZE`; answer `E01` and drop it.
    TooLong,
}

/// The byte-at-a-time unframer. Feed it bytes as they arrive; a byte may complete an `Event` or
/// not.
#[derive(Default)]
pub struct Decoder {
    state: State,
    data: Vec<u8>,
    /// The running checksum, over the bytes as transmitted (escapes included).
    sum: u8,
    /// The high nibble of the checksum, between `#` and the second digit.
    high: u8,
    /// Whether the current frame has run past `PACKET_SIZE` (extra bytes are dropped).
    over: bool,
}

#[derive(Default, Clone, Copy)]
enum State {
    #[default]
    Idle,
    Data,
    /// Inside a `}` escape: the next byte is data XOR `0x20`.
    Escaped,
    /// After `#`, reading the checksum's high nibble.
    High,
    /// Reading the checksum's low nibble.
    Low,
}

impl Decoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// One received byte. Most return `None`; a byte that finishes a frame (or is itself an
    /// out-of-band one) returns its `Event`.
    pub fn push(&mut self, byte: u8) -> Option<Event> {
        match self.state {
            State::Idle => match byte {
                b'$' => {
                    self.data.clear();
                    self.sum = 0;
                    self.over = false;
                    self.state = State::Data;
                    None
                }
                b'+' => Some(Event::Ack),
                b'-' => Some(Event::Nak),
                INTERRUPT => Some(Event::Interrupt),
                _ => None,
            },
            State::Data => {
                if byte == b'#' {
                    self.state = State::High;
                } else {
                    self.sum = self.sum.wrapping_add(byte);
                    if byte == b'}' {
                        self.state = State::Escaped;
                    } else if self.data.len() < PACKET_SIZE {
                        self.data.push(byte);
                    } else {
                        self.over = true;
                    }
                }
                None
            }
            State::Escaped => {
                self.sum = self.sum.wrapping_add(byte);
                if self.data.len() < PACKET_SIZE {
                    self.data.push(byte ^ ESCAPE_MASK);
                } else {
                    self.over = true;
                }
                self.state = State::Data;
                None
            }
            State::High => match hex_digit(byte) {
                Some(high) => {
                    self.high = high;
                    self.state = State::Low;
                    None
                }
                None => {
                    self.state = State::Idle;
                    Some(Event::BadChecksum)
                }
            },
            State::Low => {
                let event = match hex_digit(byte) {
                    Some(low) if (self.high << 4) | low == self.sum => {
                        if self.over {
                            self.data.clear();
                            Event::TooLong
                        } else {
                            Event::Packet(std::mem::take(&mut self.data))
                        }
                    }
                    _ => Event::BadChecksum,
                };
                self.over = false;
                self.state = State::Idle;
                Some(event)
            }
        }
    }
}

/// A complete packet's bytes, ready to write: `$<escaped data>#<two hex checksum digits>`. The
/// checksum is over the bytes as transmitted (escapes included).
pub fn encode_frame(data: &[u8]) -> Vec<u8> {
    let escaped = escape(data);
    let sum = escaped.iter().fold(0u8, |sum, &byte| sum.wrapping_add(byte));
    let mut out = Vec::with_capacity(escaped.len() + 4);
    out.push(b'$');
    out.extend_from_slice(&escaped);
    out.push(b'#');
    out.push(hex_nibble(sum >> 4));
    out.push(hex_nibble(sum & 0xF));
    out
}

/// The framed packets for one response, in order, ready to write.
pub fn encode_response(response: &Response) -> Vec<Vec<u8>> {
    response
        .packets
        .iter()
        .map(|reply| encode_frame(&encode_reply(reply)))
        .collect()
}

/// One `Reply` as packet data (before framing).
pub fn encode_reply(reply: &Reply) -> Vec<u8> {
    match reply {
        Reply::Ok => b"OK".to_vec(),
        Reply::Error(code) => format!("E{code:02X}").into_bytes(),
        Reply::Data(bytes) => hex(bytes),
        Reply::Raw(bytes) => bytes.clone(),
        Reply::Console(line) => {
            let mut out = vec![b'O'];
            out.extend(hex(line.as_bytes()));
            out
        }
        Reply::Stop(stop) => encode_stop(stop).into_bytes(),
        Reply::Xfer { more, bytes } => {
            let mut out = vec![if *more { b'm' } else { b'l' }];
            out.extend_from_slice(bytes);
            out
        }
        Reply::Empty => Vec::new(),
    }
}

/// A `T` stop reply: `T05`/`T02` plus a reason pair.
fn encode_stop(stop: &StopReply) -> String {
    match stop {
        StopReply::Trap => "T05".to_string(),
        StopReply::Break => "T05swbreak:;".to_string(),
        StopReply::Watch(hit) => {
            // The hit carries the access, not the watchpoint's kind (`awatch` vs `watch`/
            // `rwatch`), so pick by direction, which is what GDB needs to report it.
            let annotation = match hit.access.kind {
                AccessKind::Read => "rwatch",
                _ => "watch",
            };
            format!("T05{annotation}:{:x};", hit.access.address)
        }
        StopReply::Interrupt => "T02".to_string(),
    }
}

/// Escape `$`, `#`, `}` and `*` as `ESCAPE` followed by the byte XOR `ESCAPE_MASK`.
fn escape(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    for &byte in data {
        if matches!(byte, b'$' | b'#' | b'}' | b'*') {
            out.push(ESCAPE);
            out.push(byte ^ ESCAPE_MASK);
        } else {
            out.push(byte);
        }
    }
    out
}

/// Lowercase hex, for the reply payloads.
fn hex(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(hex_nibble(byte >> 4));
        out.push(hex_nibble(byte & 0xF));
    }
    out
}

/// Lowercase hex digits, indexed by nibble.
const HEX_DIGITS: [u8; 16] = *b"0123456789abcdef";

fn hex_nibble(nibble: u8) -> u8 {
    HEX_DIGITS[usize::from(nibble)]
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Serve RSP over `input`/`output` until the client detaches (`D`/`k`) or `input` ends.
/// Acknowledgements (and `QStartNoAckMode`) are honoured.
pub fn run(
    session: &mut Session,
    mut input: impl Read,
    mut output: impl Write,
) -> io::Result<()> {
    let mut decoder = Decoder::new();
    let mut no_ack = false;
    let mut chunk = [0u8; PACKET_SIZE];
    loop {
        let read = input.read(&mut chunk)?;
        if read == 0 {
            return Ok(());
        }
        for &byte in &chunk[..read] {
            let event = match decoder.push(byte) {
                Some(event) => event,
                None => continue,
            };
            match event {
                Event::Packet(data) => {
                    if !no_ack {
                        output.write_all(b"+")?;
                        output.flush()?;
                    }
                    let Some(request) = rsp::parse(&data) else {
                        // Not supported: the empty reply.
                        output.write_all(&encode_frame(&[]))?;
                        output.flush()?;
                        continue;
                    };
                    let start_no_ack = matches!(request, Request::StartNoAckMode);
                    let Some(response) = dispatch(session, request) else {
                        return Ok(());
                    };
                    for frame in encode_response(&response) {
                        output.write_all(&frame)?;
                    }
                    output.flush()?;
                    // The `OK` for `QStartNoAckMode` goes out acknowledged; acking stops after.
                    if start_no_ack {
                        no_ack = true;
                    }
                }
                Event::BadChecksum => {
                    if !no_ack {
                        output.write_all(b"-")?;
                        output.flush()?;
                    }
                }
                Event::TooLong => {
                    if !no_ack {
                        output.write_all(b"+")?;
                        output.flush()?;
                    }
                    output.write_all(&encode_frame(b"E01"))?;
                    output.flush()?;
                }
                Event::Interrupt => session.interrupted.store(true, Ordering::Relaxed),
                Event::Ack | Event::Nak => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yagbae_core::profile::{AccessKey, AccessKind};
    use yagbae_core::state::Size;
    use yagbae_core::test_rng::{seeded, RngExt};
    use yagbae_core::watch::{Master, WatchHit};

    /// Feed `bytes` and collect every event.
    fn decode(bytes: &[u8]) -> Vec<Event> {
        let mut decoder = Decoder::new();
        bytes.iter().filter_map(|&byte| decoder.push(byte)).collect()
    }

    #[test]
    fn checksum_of_qsupported() {
        assert_eq!(encode_frame(b"qSupported"), b"$qSupported#37");
    }

    #[test]
    fn decoder_reads_a_packet() {
        assert_eq!(decode(b"$qSupported#37"), [Event::Packet(b"qSupported".to_vec())]);
    }

    #[test]
    fn out_of_band_bytes() {
        assert_eq!(decode(b"+-"), [Event::Ack, Event::Nak]);
        assert_eq!(decode(&[0x03]), [Event::Interrupt]);
    }

    #[test]
    fn an_over_long_frame_is_refused() {
        let data = vec![b'a'; PACKET_SIZE + 1];
        assert_eq!(decode(&encode_frame(&data)), [Event::TooLong]);
    }

    #[test]
    fn bad_checksum_is_reported() {
        assert_eq!(decode(b"$qSupported#00"), [Event::BadChecksum]);
        assert_eq!(decode(b"$qSupported#zz"), [Event::BadChecksum]);
    }

    /// Escaped bytes survive a round trip, and the checksum covers them as transmitted.
    #[test]
    fn escaping_round_trips() {
        let data = b"a$#}*\xff".to_vec();
        assert_eq!(decode(&encode_frame(&data)), [Event::Packet(data)]);
        assert!(encode_frame(b"$#}*").windows(2).any(|pair| pair[0] == b'}'));
    }

    #[test]
    fn decoder_survives_a_split_frame() {
        let mut decoder = Decoder::new();
        let mut events = Vec::new();
        for &byte in b"$qSupported#37" {
            if let Some(event) = decoder.push(byte) {
                events.push(event);
            }
        }
        assert_eq!(events, [Event::Packet(b"qSupported".to_vec())]);
    }

    #[test]
    fn reply_bodies() {
        assert_eq!(encode_reply(&Reply::Ok), b"OK");
        assert_eq!(encode_reply(&Reply::Error(1)), b"E01");
        assert_eq!(encode_reply(&Reply::Empty), b"");
        assert_eq!(encode_reply(&Reply::Data(vec![0xAB, 0xCD])), b"abcd");
        assert_eq!(encode_reply(&Reply::Console("hi".into())), b"O6869");
        assert_eq!(encode_reply(&Reply::Raw(b"QC1".to_vec())), b"QC1");
        assert_eq!(
            encode_reply(&Reply::Xfer { more: true, bytes: vec![0x01] }),
            b"m\x01"
        );
        assert_eq!(
            encode_reply(&Reply::Xfer { more: false, bytes: vec![0x01] }),
            b"l\x01"
        );
    }

    #[test]
    fn stop_replies() {
        assert_eq!(encode_reply(&Reply::Stop(StopReply::Trap)), b"T05");
        assert_eq!(encode_reply(&Reply::Stop(StopReply::Break)), b"T05swbreak:;");
        assert_eq!(encode_reply(&Reply::Stop(StopReply::Interrupt)), b"T02");
        let hit = WatchHit {
            by: Master::Cpu { pc: 0x0800_0000 },
            access: AccessKey {
                address: 0x0400_0004,
                size: Size::Half,
                kind: AccessKind::Write,
            },
            value: 0,
        };
        assert_eq!(
            encode_reply(&Reply::Stop(StopReply::Watch(hit))),
            b"T05watch:4000004;"
        );
    }

    /// A whole response frames each packet, and the `Data` packet round-trips through the
    /// decoder.
    #[test]
    fn response_frames_each_packet() {
        let response = Response {
            packets: vec![Reply::Data(vec![0x00, 0xFF]), Reply::Ok],
        };
        let framed = encode_response(&response);
        assert_eq!(framed.len(), 2);
        assert_eq!(decode(&framed[0]), [Event::Packet(b"00ff".to_vec())]);
        assert_eq!(decode(&framed[1]), [Event::Packet(b"OK".to_vec())]);
    }

    /// The I/O loop frames and answers real requests, and acks in ack mode.
    #[test]
    fn loop_answers_qsupported_and_why_stopped() {
        let mut session = Session::new(yagbae_core::Gba::new(vec![0u8; 0x100]), std::path::PathBuf::from("headless-out"));
        let mut input = Vec::new();
        input.extend(encode_frame(b"qSupported"));
        input.extend(encode_frame(b"?"));
        let mut output = Vec::new();
        run(&mut session, std::io::Cursor::new(input), &mut output).unwrap();

        let mut decoder = Decoder::new();
        let packets: Vec<Vec<u8>> = output
            .into_iter()
            .filter_map(|byte| match decoder.push(byte) {
                Some(Event::Packet(data)) => Some(data),
                _ => None,
            })
            .collect();
        assert!(packets[0].starts_with(b"PacketSize="), "{:?}", packets[0]);
        assert_eq!(packets[1], b"T05");
    }

    /// How many fuzz iterations to run; `YAGBAE_HEADLESS_FUZZ` raises it (like the core's fuzzers).
    fn iterations(default: usize) -> usize {
        std::env::var("YAGBAE_HEADLESS_FUZZ").ok().and_then(|value| value.parse().ok()).unwrap_or(default)
    }

    /// `encode_frame` and `Decoder` are inverses over arbitrary data: escape, checksum and
    /// unframing agree on every byte value and on random runs.
    #[test]
    fn frames_round_trip() {
        let every_byte: Vec<u8> = (0..=255u8).collect();
        assert_eq!(decode(&encode_frame(&every_byte)), [Event::Packet(every_byte)]);

        let mut rng = seeded(0x9E37_79B9_7F4A_7C15);
        for _ in 0..iterations(20_000) {
            let length = rng.random_range(0..96usize);
            let data: Vec<u8> = (0..length).map(|_| rng.random()).collect();
            assert_eq!(decode(&encode_frame(&data)), [Event::Packet(data.clone())], "{data:?}");
        }
    }

    /// Neither the unframer nor the parser panics on arbitrary bytes.
    #[test]
    fn arbitrary_bytes_never_panic() {
        let mut rng = seeded(0xDEAD_BEEF_CAFE_F00D);
        for _ in 0..iterations(20_000) {
            let length = rng.random_range(0..256usize);
            let bytes: Vec<u8> = (0..length).map(|_| rng.random()).collect();
            let mut decoder = Decoder::new();
            for &byte in &bytes {
                let _ = decoder.push(byte);
            }
            let _ = crate::rsp::parse(&bytes);
        }
    }
}
