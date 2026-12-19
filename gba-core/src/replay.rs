//! Replays: the start state's identity (the header) and the input log, as one text file, paired
//! with the start state (`<name>.state`). The frontend writes the pair when a player turns
//! recording on; the runner loads the state and replays.
//!

use std::fmt;

use crate::input_log::InputLog;

/// A replay's header: which game, and which paired start state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub rom_crc32: u32,
    /// The ROM header's four-character game code (`BPEE`), or none.
    pub game_code: Option<String>,
    /// The paired `<name>.state`'s CRC-32: the state this replay was recorded from.
    pub state_crc32: u32,
}

/// A replay file: the header and the input log. Paired with the start state it names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Replay {
    pub header: Header,
    pub log: InputLog,
}

impl fmt::Display for Replay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut lines = vec![
            format!("rom crc32={:08x} code={}", self.header.rom_crc32, self.header.game_code.as_deref().unwrap_or("-")),
            format!("state crc32={:08x}", self.header.state_crc32),
            "---".to_string(),
        ];
        if !self.log.changes().is_empty() {
            lines.push(self.log.to_string());
        }
        f.write_str(&lines.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{Button, Keys};

    fn keys(buttons: &[Button]) -> Keys {
        buttons.iter().copied().collect()
    }

    #[test]
    fn a_replay_writes_its_header_and_body() {
        let mut log = InputLog::new();
        log.record(1000, Keys::default());
        log.record(281_896, keys(&[Button::A]));
        let replay = Replay { header: Header { rom_crc32: 0x1234_5678, game_code: Some("BPEE".to_string()), state_crc32: 0x9abc_def0 }, log };
        assert_eq!(
            replay.to_string(),
            "rom crc32=12345678 code=BPEE\n\
             state crc32=9abcdef0\n\
             ---\n\
             1000 -\n+280896 A"
        );
    }

    /// No game code: `-` where it would be, so the line always parses the same way.
    #[test]
    fn a_missing_game_code_is_a_dash() {
        let replay = Replay { header: Header { rom_crc32: 0, game_code: None, state_crc32: 0 }, log: InputLog::new() };
        assert_eq!(replay.to_string(), "rom crc32=00000000 code=-\nstate crc32=00000000\n---");
    }
}
