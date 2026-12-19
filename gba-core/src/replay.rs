//! Replays: the start state's identity (the header), where the recording ends, and the input log,
//! as one text file, paired with the start state (`<name>.state`). The frontend writes the pair
//! when a player turns recording on; the runner loads the state and replays .
//!
//! The start state pins everything the run began from — the ROM, BIOS, backup, RTC and save — by
//! construction: `save_state()` embeds the ROM and BIOS identity and the whole machine, and
//! `load_state` checks them. So the replay file says only which state it was made against
//! (`state crc32=`) and, for a human, which game (`rom code=`). `end` is the cycle recording
//! stopped at, so a replay runs the whole recorded window, not just up to the last input.

use std::fmt;
use std::str::FromStr;

use crate::input_log::{InputLog, InputLogError};

/// A replay's header: which game, and which paired start state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub rom_crc32: u32,
    /// The ROM header's four-character game code (`BPEE`), or none.
    pub game_code: Option<String>,
    /// The paired `<name>.state`'s CRC-32: the state this replay was recorded from.
    pub state_crc32: u32,
}

/// A replay file: the header, the recording's end, and the input log. Paired with the start state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Replay {
    pub header: Header,
    /// The cycle recording stopped at. `None`: run to the last change's cycle.
    pub end: Option<u64>,
    pub log: InputLog,
}

impl fmt::Display for Replay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut lines = vec![
            format!("rom crc32={:08x} code={}", self.header.rom_crc32, self.header.game_code.as_deref().unwrap_or("-")),
            format!("state crc32={:08x}", self.header.state_crc32),
        ];
        if let Some(end) = self.end {
            lines.push(format!("end {end}"));
        }
        lines.push("---".to_string());
        if !self.log.changes().is_empty() {
            lines.push(self.log.to_string());
        }
        f.write_str(&lines.join("\n"))
    }
}

/// Why a replay file couldn't be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplayError {
    /// No `---` line separates the header from the input log.
    NoSeparator,
    /// A header line is missing, unknown, or malformed.
    Header(String),
    /// The input-log body is malformed.
    Log(InputLogError),
}

impl fmt::Display for ReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReplayError::NoSeparator => f.write_str("no `---` between the header and the input log"),
            ReplayError::Header(message) => f.write_str(message),
            ReplayError::Log(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for ReplayError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ReplayError::Log(error) => Some(error),
            _ => None,
        }
    }
}

impl FromStr for Replay {
    type Err = ReplayError;

    fn from_str(text: &str) -> Result<Replay, ReplayError> {
        let (header, _) = text.split_once("---").ok_or(ReplayError::NoSeparator)?;
        let (header, end) = header_of(header)?;
        let log = text.parse::<InputLog>().map_err(ReplayError::Log)?;
        Ok(Replay { header, end, log })
    }
}

/// The header lines: `rom crc32=… code=…`, `state crc32=…`, and an optional `end <cycle>`.
fn header_of(text: &str) -> Result<(Header, Option<u64>), ReplayError> {
    let (mut rom_crc32, mut game_code, mut state_crc32, mut end) = (None, None, None, None);
    for line in text.lines() {
        let mut words = line.split_whitespace();
        let Some(key) = words.next() else { continue };
        match key {
            "rom" => {
                for field in words {
                    if let Some(value) = field.strip_prefix("crc32=") {
                        rom_crc32 = Some(hex(value)?);
                    } else if let Some(value) = field.strip_prefix("code=") {
                        game_code = (value != "-").then(|| value.to_string());
                    } else {
                        return Err(ReplayError::Header(format!("`{field}` isn't a rom field")));
                    }
                }
            }
            "state" => {
                for field in words {
                    let value = field.strip_prefix("crc32=").ok_or_else(|| ReplayError::Header(format!("`{field}` isn't a state field")))?;
                    state_crc32 = Some(hex(value)?);
                }
            }
            "end" => {
                let value = words.next().ok_or_else(|| ReplayError::Header("`end` needs a cycle".to_string()))?;
                end = Some(value.parse().map_err(|_| ReplayError::Header(format!("`{value}` isn't a cycle")))?);
                if words.next().is_some() {
                    return Err(ReplayError::Header("`end` takes one cycle".to_string()));
                }
            }
            other => return Err(ReplayError::Header(format!("unknown header line `{other}`"))),
        }
    }
    let header = Header {
        rom_crc32: rom_crc32.ok_or_else(|| ReplayError::Header("no `rom crc32=` line".to_string()))?,
        game_code,
        state_crc32: state_crc32.ok_or_else(|| ReplayError::Header("no `state crc32=` line".to_string()))?,
    };
    Ok((header, end))
}

fn hex(text: &str) -> Result<u32, ReplayError> {
    u32::from_str_radix(text, 16).map_err(|_| ReplayError::Header(format!("`{text}` isn't a CRC-32")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{Button, Keys};

    fn keys(buttons: &[Button]) -> Keys {
        buttons.iter().copied().collect()
    }

    fn replay() -> Replay {
        let mut log = InputLog::new();
        log.record(1000, Keys::default());
        log.record(281_896, keys(&[Button::A]));
        Replay { header: Header { rom_crc32: 0x1234_5678, game_code: Some("BPEE".to_string()), state_crc32: 0x9abc_def0 }, end: Some(842_688), log }
    }

    #[test]
    fn a_replay_writes_and_reads_back() {
        let text = replay().to_string();
        assert_eq!(
            text,
            "rom crc32=12345678 code=BPEE\n\
             state crc32=9abcdef0\n\
             end 842688\n\
             ---\n\
             1000 -\n+280896 A"
        );
        assert_eq!(text.parse::<Replay>().unwrap(), replay(), "round-trips");
    }

    /// No `end`: the replay runs to the last change; a missing game code is `-`.
    #[test]
    fn optional_lines_round_trip() {
        let replay = Replay { header: Header { rom_crc32: 0, game_code: None, state_crc32: 1 }, end: None, log: InputLog::new() };
        assert_eq!(replay.to_string(), "rom crc32=00000000 code=-\nstate crc32=00000001\n---");
        assert_eq!(replay.to_string().parse::<Replay>().unwrap(), replay);
    }

    #[test]
    fn broken_files_are_refused() {
        let good = replay().to_string();
        assert_eq!("no separator".parse::<Replay>(), Err(ReplayError::NoSeparator));
        assert!(matches!(good.replace("state crc32=9abcdef0\n", "").parse::<Replay>(), Err(ReplayError::Header(_))), "no state line");
        assert!(matches!(good.replace("crc32=12345678", "crc32=zzz").parse::<Replay>(), Err(ReplayError::Header(_))), "bad hex");
        assert!(matches!("rom crc32=00000000\n---\n0 -\n".parse::<Replay>(), Err(ReplayError::Header(_))), "no state line");
        assert!(matches!("rom crc32=00000000\nstate crc32=1\n---\nnot a change\n".parse::<Replay>(), Err(ReplayError::Log(_))), "bad body");
    }
}
