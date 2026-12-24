//! The real-time clock kept beside a game (`<rom name>.clock`): the time it reads and its control
//! bits. It is **frozen between sessions** — the clock advances in emulated cycles only while
//! playing, never re-synced to the host clock — so the file is what it read last time, and the
//! user can edit `time` to set it. The battery is never reported dead. 
//!
use std::path::{Path, PathBuf};

use yagbae_core::{DateTime, RtcSettings};
use serde::{Deserialize, Serialize};

use crate::store::Store;

/// The clock as kept for the next run.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Rtc {
    /// The time the clock reads.
    pub time: DateTime,
    /// The control register: bit 6 24-hour mode, bit 3 per-minute IRQ.
    pub control: u8,
    /// Days the weekday counter is ahead of the date's weekday (0–6).
    pub weekday_offset: u8,
}

impl Rtc {
    /// What `Cartridge::with_rtc` takes: the time is the base, and the game's offset starts at 0
    /// (any offset is already folded into `time`).
    pub fn parts(self) -> (DateTime, RtcSettings) {
        (self.time, RtcSettings { offset: 0, weekday_offset: self.weekday_offset, control: self.control })
    }
}

impl Default for Rtc {
    /// A clock reading the host's clock, 24-hour, the week where the date says.
    fn default() -> Rtc {
        Rtc { time: crate::session::now(), control: RtcSettings::default().control, weekday_offset: 0 }
    }
}

/// Where a game's RTC goes: `<rom name>.clock`, in `directory`, or else beside the ROM.
pub fn path(rom: &Path, directory: Option<&Path>) -> PathBuf {
    let name = rom.file_stem().map(|stem| stem.to_os_string()).unwrap_or_else(|| "game".into());
    let directory = directory.or_else(|| rom.parent()).unwrap_or(Path::new(""));
    directory.join(name).with_extension("clock")
}

/// The RTC stored under `path`, or `None` if there's nothing there.
pub fn load(store: &dyn Store, path: &Path) -> Result<Option<Rtc>, String> {
    let Some(bytes) = store.load(path)? else { return Ok(None) };
    let text = String::from_utf8(bytes).map_err(|_| format!("{} isn't text (UTF-8)", path.display()))?;
    let rtc: Rtc = toml::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
    if !rtc.time.is_valid() {
        return Err(format!("{}: {:?} isn't a date and time from 2000 to 2099", path.display(), rtc.time));
    }
    Ok(Some(rtc))
}

/// Store `rtc` under `path`.
pub fn save(store: &dyn Store, path: &Path, rtc: Rtc) -> Result<(), String> {
    let text = toml::to_string(&rtc).map_err(|error| format!("couldn't write {}: {error}", path.display()))?;
    store.save(path, text.as_bytes())
}

#[cfg(test)]
mod tests;
