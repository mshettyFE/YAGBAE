//! The configuration file: Global settings only: what the emulator
//! produces as it runs (save files, the RTC's settings) lives beside the ROM, not here.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use toml::{Table, Value};

use eframe::egui;
use yagbae_core::state::Button;
use yagbae_core::trace::TimelineCapacity;

use crate::keys::{Action, ButtonKeys, Chord, Hotkeys, KeyTaken, KeyUse};

/// The largest integer scale accepted.
pub const MAX_SCALE: u32 = 16;

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub system: System,
    pub audio: Audio,
    pub video: Video,
    pub input: Input,
    pub saves: Saves,
    pub debug: Debug,
    /// The recent-frame snapshots the `rewind` action walks back through.
    pub rewind: Rewind,
    /// What a bug report falls back to: the recent machine snapshots and input history.
    pub report: Report,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct System {
    /// The BIOS image to use. `None`: the built-in Cult-of-GBA BIOS.
    pub bios: Option<PathBuf>,
    /// Start at the game, as the BIOS leaves things after its start-up screen; false shows the
    /// screen.
    pub skip_boot: bool,
}

impl Default for System {
    fn default() -> System {
        System { bios: None, skip_boot: true }
    }
}

/// Sound output: the host's, not the machine's.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Audio {
    /// Output volume, 0-100 (%). The `mute` action is separate.
    pub volume: u8,
}

impl Default for Audio {
    fn default() -> Audio {
        Audio { volume: 100 }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Video {
    /// Integer scaling of the 240 × 160 picture; 0: the largest that fits the window.
    pub scale: u32,
    /// Start fullscreen; the `fullscreen` action flips it and writes it back.
    pub fullscreen: bool,
    pub pacing: Pacing,
    /// Frames per paced frame while fast-forward is *held* (`Tab`); `uncapped` is as fast as the
    /// host can run.
    pub fast_forward: Speed,
    /// Frames per paced frame for the fast-forward *toggle* (`Shift+Tab`): its own speed,
    /// `uncapped` for as fast as the host can run.
    pub fast_forward_toggle: Speed,
    /// Run one frame every this many paced frames while slow motion is on (2 is half speed).
    pub slow_motion: u32,
    /// Draw every this many displayed frames (1 = every frame); the others keep the previous
    /// picture. Emulation is unaffected. Raise it on a slow host (phone, WebAssembly).
    pub render_every: u32,
    /// Pause emulation while the window/tab is hidden (a backgrounded page, a minimized window),
    /// and don't run the hidden time as catch-up when it returns.
    pub pause_when_hidden: bool,
}

impl Default for Video {
    fn default() -> Video {
        Video {
            scale: 0,
            fullscreen: false,
            pacing: Pacing::Timer,
            fast_forward: Speed::Uncapped,
            fast_forward_toggle: Speed::Uncapped,
            slow_motion: 2,
            render_every: 1,
            pause_when_hidden: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Pacing {
    /// The GBA's own rate, by the clock: 59.73 frames a second.
    Timer,
    /// A frame per display refresh: smoother, but slightly fast on a 60 Hz display, and wrong on
    /// faster ones.
    Vsync,
}

/// How fast fast-forward runs: a multiple of the paced rate, or uncapped (as fast as the host
/// can run). In the file, `uncapped` or a whole number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speed {
    /// As fast as the host can run.
    Uncapped,
    /// Frames per paced frame (at least 1).
    Multiple(u32),
}

impl Speed {
    /// The faster of two: `Uncapped` beats any multiple.
    pub fn faster(self, other: Speed) -> Speed {
        match (self, other) {
            (Speed::Multiple(a), Speed::Multiple(b)) => Speed::Multiple(a.max(b)),
            _ => Speed::Uncapped,
        }
    }
}

impl serde::Serialize for Speed {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Speed::Uncapped => serializer.serialize_str("uncapped"),
            Speed::Multiple(multiple) => serializer.serialize_u32(*multiple),
        }
    }
}

impl<'de> serde::Deserialize<'de> for Speed {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct SpeedVisitor;
        impl serde::de::Visitor<'_> for SpeedVisitor {
            type Value = Speed;
            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("a frame multiple, or `uncapped`")
            }
            fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<Speed, E> {
                Ok(Speed::Multiple(value as u32))
            }
            fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<Speed, E> {
                u32::try_from(value).map(Speed::Multiple).map_err(|_| E::custom("a fast-forward multiple can't be negative"))
            }
            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Speed, E> {
                if value == "uncapped" { Ok(Speed::Uncapped) } else { Err(E::custom(format!("`{value}` isn't `uncapped`"))) }
            }
        }
        deserializer.deserialize_any(SpeedVisitor)
    }
}

/// How host input reaches the emulator: the GBA buttons' keys and the emulator's own.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Input {
    /// Let Left+Right or Up+Down be held at once, which a real pad can't do.
    pub allow_opposite_directions: bool,
    pub buttons: ButtonKeys,
    pub hotkeys: Hotkeys,
}

impl Input {
    /// Whether the bindings are consistent: no key drives two buttons; no two actions share a
    /// chord; and no *bare* action chord uses a button's key (a modified one is fine: button
    /// input is suppressed while its modifiers are held). In the application the rebind methods
    /// refuse a taken binding; this catches a file that has one.
    pub fn check(&self) -> Result<(), String> {
        let buttons = self.buttons.bindings();
        let mut by_key = HashMap::new();
        for &(key, button) in &buttons {
            if let Some(&earlier) = by_key.get(&key) {
                return Err(format!("input.buttons: {key:?} is both {earlier:?}'s and {button:?}'s"));
            }
            by_key.insert(key, button);
        }
        let hotkeys = self.hotkeys.bindings();
        let mut by_chord: HashMap<Chord, Action> = HashMap::new();
        for &(chord, action) in &hotkeys {
            if let Some(&earlier) = by_chord.get(&chord) {
                return Err(format!("input.hotkeys.{}: {chord} is already {}'s", action.name(), earlier.name()));
            }
            by_chord.insert(chord, action);
        }
        for &(chord, action) in &hotkeys {
            if chord.has_modifiers() {
                continue;
            }
            if let Some(&(_, button)) = buttons.iter().find(|&(key, _)| *key == chord.key) {
                return Err(format!("input.hotkeys.{}: {chord} is already {button:?}'s key", action.name()));
            }
        }
        Ok(())
    }

    /// Bind `button` to `key`, unless the key has another use (another button, or a bare action
    /// chord): then `Err` saying which, and nothing changes. `button`'s own key is fine.
    pub fn rebind_button(&mut self, button: Button, key: egui::Key) -> Result<(), KeyTaken> {
        let chord = Chord::key(key);
        if let Some((_, other)) = self.buttons.bindings().into_iter().find(|&(bound, other)| bound == key && other != button) {
            return Err(KeyTaken { chord, by: KeyUse::Button(other) });
        }
        if let Some((_, action)) = self.hotkeys.bindings().into_iter().find(|&(bound, _)| bound == chord) {
            return Err(KeyTaken { chord, by: KeyUse::Action(action) });
        }
        self.buttons.set(button, key);
        Ok(())
    }

    /// Bind `action` to `chord` (or unbind it with `None`), unless the chord has another use:
    /// another action, or a button's key when the chord is bare. Then `Err`, nothing changes.
    pub fn rebind_action(&mut self, action: Action, chord: Option<Chord>) -> Result<(), KeyTaken> {
        if let Some(chord) = chord {
            if let Some((_, other)) = self.hotkeys.bindings().into_iter().find(|&(bound, other)| bound == chord && other != action) {
                return Err(KeyTaken { chord, by: KeyUse::Action(other) });
            }
            if !(chord.ctrl || chord.shift || chord.alt)
                && let Some((_, button)) = self.buttons.bindings().into_iter().find(|&(bound, _)| bound == chord.key)
            {
                return Err(KeyTaken { chord, by: KeyUse::Button(button) });
            }
        }
        self.hotkeys.set(action, chord);
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Saves {
    /// Where save files go. `None`: beside the ROM, as `<rom name>.sav`.
    pub directory: Option<PathBuf>,
    /// How long a save must be left unchanged before it's written.
    pub write_after_ms: u64,
}

impl Default for Saves {
    fn default() -> Saves {
        Saves { directory: None, write_after_ms: 1000 }
    }
}

/// The debugger's recording: the timeline, and whether it starts on.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Debug {
    /// Record the timeline from start-up. The `timeline` action switches it while running.
    pub on: bool,
    /// Each ring's size.
    pub timeline: Timeline,
}

impl Debug {
    /// The timeline's ring sizes, as the core's capacity (all at least 1).
    pub fn capacity(&self) -> TimelineCapacity {
        self.timeline.capacity()
    }
}

impl Default for Debug {
    fn default() -> Debug {
        Debug { on: false, timeline: TimelineCapacity::default().into() }
    }
}

/// What the `rewind` action walks back through: in-memory `Gba::machine` snapshots, taken every
/// few frames, the newest replacing the oldest once `size` are kept (`design/frontend.md`).
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Rewind {
    /// Whether to keep snapshots at all. **Off by default**: a snapshot is a full machine (about
    /// half a megabyte) taken every `interval` frames, so the memory and the clone are paid every
    /// frame whether or not rewind is ever used.
    pub enabled: bool,
    /// Frames between snapshots (1 is every frame; higher is coarser and cheaper).
    pub interval: u64,
    /// How many snapshots the ring keeps (each is a full machine, about half a megabyte).
    pub size: usize,
}

impl Default for Rewind {
    fn default() -> Rewind {
        Rewind { enabled: false, interval: 2, size: 60 }
    }
}

/// What a bug report captures (`design/report.md`): the recent machine snapshots
/// (`session::Anchors`) and input history a report replays from. **On by default**, unlike rewind:
/// coarse (every `anchor` seconds) and cheap, so a bug seen once can still be reported.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Report {
    /// Whether to keep snapshots at all.
    pub enabled: bool,
    /// Seconds of history the ring keeps (with `anchor`, how many snapshots).
    pub window: u64,
    /// Seconds between snapshots.
    pub anchor: u64,
}

impl Default for Report {
    fn default() -> Report {
        Report { enabled: true, window: 30, anchor: 5 }
    }
}

/// The timeline's ring sizes (`[debug.timeline]`): the most entries each kind of history keeps.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Timeline {
    pub events: usize,
    pub io: usize,
    pub steps: usize,
    pub dma: usize,
    pub input: usize,
    pub backup: usize,
}

impl Timeline {
    pub fn capacity(self) -> TimelineCapacity {
        TimelineCapacity { events: self.events, io: self.io, steps: self.steps, dma: self.dma, input: self.input, backup: self.backup }
    }

    /// Each ring's name and size, for validation and messages.
    pub fn sizes(self) -> [(&'static str, usize); 6] {
        [("events", self.events), ("io", self.io), ("steps", self.steps), ("dma", self.dma), ("input", self.input), ("backup", self.backup)]
    }
}

impl From<TimelineCapacity> for Timeline {
    fn from(capacity: TimelineCapacity) -> Timeline {
        Timeline { events: capacity.events, io: capacity.io, steps: capacity.steps, dma: capacity.dma, input: capacity.input, backup: capacity.backup }
    }
}

impl Config {
    /// The defaults as a table: what a file is merged onto.
    pub fn defaults() -> Table {
        table_of(&Config::default())
    }

    /// The browser's defaults as a table (see `parse_web`).
    pub fn web_defaults() -> Table {
        table_of(&Config::web_default())
    }

    /// The defaults as a file (what `--write-config` writes). Settings that are `None` by
    /// default (`system.bios`, `saves.directory`) aren't in it: TOML has no null.
    pub fn default_file() -> String {
        Config::default().file()
    }

    /// The browser build's defaults: [`Config::default`] with every action that has no place on
    /// the web unbound ([`Action::web_unavailable`]). The rebind path refuses those too, so a web
    /// session can't accidentally take a binding it can't use.
    pub fn web_default() -> Config {
        let mut config = Config::default();
        // The browser has no filesystem and no BIOS picker: the built-in Cult-of-GBA BIOS is
        // always the one used (`open_rom` ignores `system.bios` on the web).
        config.system.bios = None;
        for action in Action::all().filter(|action| action.web_unavailable()) {
            config.input.hotkeys.set(action, None);
        }
        config
    }

    /// This configuration as a file: what the application writes when a setting changes.
    pub fn file(&self) -> String {
        toml::to_string_pretty(self).expect("plain settings serialize")
    }

    /// This configuration re-checked, for a change made at run time (the design's "edit the
    /// table and check it again"): what `file` should write. `Err` is why it can't be.
    pub fn checked(&self) -> Result<Config, String> {
        match Value::try_from(self.clone()) {
            Ok(Value::Table(table)) => Config::from_table(table),
            other => Err(format!("the settings aren't a table: {other:?}")),
        }
    }

    /// The configuration a file's `text` gives: its tables merged onto the defaults, then
    /// checked. Syntax errors have their line; the rest name the key.
    pub fn parse(text: &str) -> Result<Config, String> {
        Config::parse_onto(text, Config::defaults())
    }

    /// Like `parse`, but onto the **web** defaults: the browser unbinds the actions that do
    /// nothing there, so a stored file doesn't silently re-bind them.
    pub fn parse_web(text: &str) -> Result<Config, String> {
        Config::parse_onto(text, Config::web_defaults())
    }

    /// `text` merged onto `table`, then checked.
    fn parse_onto(text: &str, mut table: Table) -> Result<Config, String> {
        let file: Table = text.parse().map_err(|error: toml::de::Error| error.to_string())?;
        merge(&mut table, file);
        Config::from_table(table)
    }

    /// The configuration `table` holds (a merged one: every key there), checked and typed.
    pub fn from_table(table: Table) -> Result<Config, String> {
        let config: Config = Value::Table(table).try_into().map_err(|error: toml::de::Error| error.to_string())?;
        if config.video.scale > MAX_SCALE {
            return Err(format!("video.scale is {}; at most {MAX_SCALE} (0 = the largest that fits)", config.video.scale));
        }
        if config.audio.volume > 100 {
            return Err(format!("audio.volume is {}; at most 100", config.audio.volume));
        }
        if config.video.slow_motion == 0 {
            return Err("video.slow_motion must be at least 1 (2 is half speed)".to_string());
        }
        if matches!(config.video.fast_forward, Speed::Multiple(0)) {
            return Err("video.fast_forward must be at least 1, or `uncapped`".to_string());
        }
        if matches!(config.video.fast_forward_toggle, Speed::Multiple(0)) {
            return Err("video.fast_forward_toggle must be at least 1, or `uncapped`".to_string());
        }
        if config.video.render_every == 0 {
            return Err("video.render_every must be at least 1 (1 draws every frame)".to_string());
        }
        if config.rewind.interval == 0 {
            return Err("rewind.interval must be at least 1".to_string());
        }
        if config.rewind.size == 0 {
            return Err("rewind.size must be at least 1".to_string());
        }
        if config.report.anchor == 0 {
            return Err("report.anchor must be at least 1 second".to_string());
        }
        if config.report.window == 0 {
            return Err("report.window must be at least 1 second".to_string());
        }
        for (name, size) in config.debug.timeline.sizes() {
            if size == 0 {
                return Err(format!("debug.timeline.{name} must be at least 1"));
            }
        }
        config.input.check()?;
        Ok(config)
    }
}

/// A configuration as a table (the defaults are what a file is merged onto).
fn table_of(config: &Config) -> Table {
    match Value::try_from(config.clone()) {
        Ok(Value::Table(table)) => table,
        other => unreachable!("a configuration serializes to a table, not {other:?}"),
    }
}

/// `overlay`'s keys into `base`: tables merged key by key, anything else replaced.
pub fn merge(base: &mut Table, overlay: Table) {
    for (key, value) in overlay {
        match (base.get_mut(&key), value) {
            (Some(Value::Table(base)), Value::Table(overlay)) => merge(base, overlay),
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

/// The host platform, for the per-OS convention of where a configuration file is looked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    /// `$XDG_CONFIG_HOME`, else `~/.config`.
    Linux,
    /// `~/Library/Application Support`.
    Macos,
    /// `%APPDATA%`.
    Windows,
}

/// Where the configuration file is looked for without `--config`: the platform's per-user config
/// directory (`$XDG_CONFIG_HOME`/`~/.config`, `~/Library/Application Support`, `%APPDATA%`), then
/// `yagbae/config.toml`.
pub fn default_path(platform: Platform, xdg_config_home: Option<&Path>, appdata: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    let base = match platform {
        Platform::Linux => xdg_config_home.map(Path::to_path_buf).or_else(|| home.map(|home| home.join(".config"))),
        Platform::Macos => home.map(|home| home.join("Library/Application Support")),
        Platform::Windows => appdata.map(Path::to_path_buf),
    }?;
    Some(base.join("yagbae").join("config.toml"))
}

#[cfg(test)]
mod tests;
