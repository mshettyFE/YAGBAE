//! Per-game overrides (`games.toml`, beside `config.toml`): one table per game, keyed by the
//! four-character game code in the ROM's header, for what detection gets wrong. Overrides only:
//! detected values are never stored, so the file grows only with games that need one. Owned by
//! the application, like the configuration.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use yagbae_core::BackupType;

/// The file's name, in the configuration file's directory.
pub const FILE_NAME: &str = "games.toml";
/// A game code's length: four characters at header offset `0xAC`.
pub const GAME_CODE_LENGTH: usize = 4;

/// Every game's overrides, by game code.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(transparent)]
pub struct Games(pub BTreeMap<String, Game>);

/// One game's overrides; what's left out is detected.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Game {
    /// The backup chip, whatever the ROM's ID string says: `"none"`, `"sram"`, `"flash64k"`,
    /// `"flash128k"`, `"eeprom512"`, `"eeprom8k"`, or `"eeprom"` (its size inferred).
    pub backup_type: Option<BackupType>,
    /// Whether the cart has a real-time clock. The ROM doesn't say; the host does (Boktai,
    /// Pokemon RSE, ...).
    pub rtc: Option<bool>,
}

impl Games {
    /// The overrides a file's `text` gives, checked: errors name the key (syntax errors, the
    /// line), and every code is four letters or digits.
    pub fn parse(text: &str) -> Result<Games, String> {
        let games: Games = toml::from_str(text).map_err(|error| error.to_string())?;
        match games.0.keys().find(|code| !is_game_code(code)) {
            Some(code) => Err(format!("{code:?}: a game code is {GAME_CODE_LENGTH} letters or digits")),
            None => Ok(games),
        }
    }

    /// The overrides for the game with header code `code`; none if it has no table, or no code.
    pub fn game(&self, code: Option<&str>) -> Game {
        code.and_then(|code| self.0.get(code)).cloned().unwrap_or_default()
    }
}

/// Whether `code` is a game code: four ASCII letters or digits.
pub fn is_game_code(code: &str) -> bool {
    code.len() == GAME_CODE_LENGTH && code.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

/// Where the overrides are kept: beside the configuration file at `config`.
pub fn path(config: &Path) -> PathBuf {
    config.with_file_name(FILE_NAME)
}

#[cfg(test)]
mod tests;
