//! Key bindings: the host key for each GBA button (`[input.buttons]`), and the emulator's own
//! commands as **actions** bound to a **chord** (`[input.hotkeys]`). Part of the configuration.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use eframe::egui;
use serde::{Deserialize, Serialize};
use yagbae_core::state::{Button, Layer};

/// The host key for each GBA button, by egui's name for it.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ButtonKeys {
    pub a: egui::Key,
    pub b: egui::Key,
    pub l: egui::Key,
    pub r: egui::Key,
    pub start: egui::Key,
    pub select: egui::Key,
    pub up: egui::Key,
    pub down: egui::Key,
    pub left: egui::Key,
    pub right: egui::Key,
}

impl Default for ButtonKeys {
    fn default() -> ButtonKeys {
        use egui::Key as K;
        ButtonKeys {
            a: K::X,
            b: K::Z,
            l: K::A,
            r: K::S,
            start: K::Enter,
            select: K::Backspace,
            up: K::ArrowUp,
            down: K::ArrowDown,
            left: K::ArrowLeft,
            right: K::ArrowRight,
        }
    }
}

impl ButtonKeys {
    /// Each host key with the GBA button it presses: how input reaches the console.
    pub fn bindings(&self) -> [(egui::Key, Button); 10] {
        [
            (self.a, Button::A),
            (self.b, Button::B),
            (self.l, Button::L),
            (self.r, Button::R),
            (self.start, Button::Start),
            (self.select, Button::Select),
            (self.up, Button::Up),
            (self.down, Button::Down),
            (self.left, Button::Left),
            (self.right, Button::Right),
        ]
    }

    /// Set `button`'s key, with no checks: rebind through `Input::rebind_button`, which keeps
    /// every key to one use.
    pub fn set(&mut self, button: Button, key: egui::Key) {
        *self.key_mut(button) = key;
    }

    /// `button`'s key, to change.
    fn key_mut(&mut self, button: Button) -> &mut egui::Key {
        match button {
            Button::A => &mut self.a,
            Button::B => &mut self.b,
            Button::L => &mut self.l,
            Button::R => &mut self.r,
            Button::Start => &mut self.start,
            Button::Select => &mut self.select,
            Button::Up => &mut self.up,
            Button::Down => &mut self.down,
            Button::Left => &mut self.left,
            Button::Right => &mut self.right,
        }
    }
}

/// A key with modifiers, as an action's binding: `"Ctrl+Shift+R"` in the file. Matching is
/// exact (extra Shift or Alt don't match), unlike egui's own `consume_shortcut`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Chord {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: egui::Key,
}

impl Chord {
    /// `key` with no modifiers.
    pub const fn key(key: egui::Key) -> Chord {
        Chord { ctrl: false, shift: false, alt: false, key }
    }

    pub const fn shift(key: egui::Key) -> Chord {
        Chord { ctrl: false, shift: true, alt: false, key }
    }

    pub const fn ctrl(key: egui::Key) -> Chord {
        Chord { ctrl: true, shift: false, alt: false, key }
    }

    /// Whether the chord has a modifier (a modified chord, rather than a bare key).
    pub const fn has_modifiers(self) -> bool {
        self.ctrl || self.shift || self.alt
    }

    /// The modifiers, as egui matches them: `Ctrl` means `command` too, so it's Cmd on macOS.
    fn modifiers(self) -> egui::Modifiers {
        egui::Modifiers { alt: self.alt, ctrl: self.ctrl, shift: self.shift, mac_cmd: false, command: self.ctrl }
    }

    /// Whether the chord was pressed this update, key-repeat excluded.
    pub fn pressed(self, input: &egui::InputState) -> bool {
        input.modifiers.matches_exact(self.modifiers())
            && input.events.iter().any(|event| matches!(event, egui::Event::Key { key, pressed: true, repeat: false, .. } if *key == self.key))
    }

    /// Whether the chord was pressed this update, key-repeat included (a held action that repeats).
    pub fn repeated(self, input: &egui::InputState) -> bool {
        input.modifiers.matches_exact(self.modifiers()) && input.key_pressed(self.key)
    }

    /// Whether the chord is held now.
    pub fn held(self, input: &egui::InputState) -> bool {
        input.modifiers.matches_exact(self.modifiers()) && input.key_down(self.key)
    }
}

impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.ctrl {
            f.write_str("Ctrl+")?;
        }
        if self.shift {
            f.write_str("Shift+")?;
        }
        if self.alt {
            f.write_str("Alt+")?;
        }
        f.write_str(self.key.name())
    }
}

impl FromStr for Chord {
    type Err = String;

    fn from_str(text: &str) -> Result<Chord, String> {
        let mut parts: Vec<&str> = text.split('+').collect();
        let key = parts.pop().ok_or_else(|| format!("`{text}` is empty"))?;
        let (mut ctrl, mut shift, mut alt) = (false, false, false);
        for modifier in parts {
            match modifier.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => ctrl = true,
                "shift" => shift = true,
                "alt" => alt = true,
                other => return Err(format!("unknown modifier `{other}` in `{text}`")),
            }
        }
        let key = egui::Key::from_name(key).ok_or_else(|| format!("unknown key `{key}` in `{text}`"))?;
        Ok(Chord { ctrl, shift, alt, key })
    }
}

impl Serialize for Chord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Chord {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Chord, D::Error> {
        String::deserialize(deserializer)?.parse().map_err(serde::de::Error::custom)
    }
}

/// An emulator command, not a key: the same action can be triggered by a chord, a menu item or
/// an on-screen button (mobile, later). A fixed action's facts are in `FIXED`; the nine
/// save-state slots (`SaveState`/`LoadState`) compute theirs from the slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Action {
    FastForward,
    FastForwardToggle,
    Pause,
    FrameAdvance,
    Reset,
    /// Open another ROM at run time (a file picker natively; a dropped file works everywhere).
    OpenRom,
    /// Run below the GBA's rate (`video.slow_motion`).
    SlowMotion,
    Fullscreen,
    /// One integer scale up / down the picture (`video.scale`).
    ScaleUp,
    ScaleDown,
    /// Step back through the recent-frame snapshots while held.
    Rewind,
    /// Turn rewind's snapshot-taking on or off at run time (`[rewind] enabled`).
    RewindToggle,
    Screenshot,
    /// Package the recent past (an anchor + the input log) into a bug report (`design/report.md`).
    Report,
    ReplayRecord,
    TimelineToggle,
    Dump,
    Overlay,
    Mute,
    VolumeUp,
    VolumeDown,
    Quit,
    /// Hide or show one rendering layer (BG0–BG3, OBJ): a debug view, not the game.
    ToggleLayer(Layer),
    /// Save / load a save-state slot (1-9).
    SaveState(u8),
    LoadState(u8),
    /// Save / load the **most recently used** slot, without opening the slot panel (a phone's
    /// one-tap access). Unbound by default; the touch sheet and menu offer it.
    QuickSave,
    QuickLoad,
}

/// The layers the debug toggles can hide: the four backgrounds and OBJ, in bit order.
pub const TOGGLE_LAYERS: [Layer; 5] = [Layer::Bg0, Layer::Bg1, Layer::Bg2, Layer::Bg3, Layer::Obj];

/// A layer's short name (for the action name `toggle_bg0`) and its label (`BG0`).
fn layer_names(layer: Layer) -> (&'static str, &'static str) {
    match layer {
        Layer::Bg0 => ("bg0", "BG0"),
        Layer::Bg1 => ("bg1", "BG1"),
        Layer::Bg2 => ("bg2", "BG2"),
        Layer::Bg3 => ("bg3", "BG3"),
        Layer::Obj => ("obj", "OBJ"),
        Layer::Backdrop => ("backdrop", "Backdrop"),
    }
}

/// The key a layer's toggle defaults to: `Ctrl+1`..`Ctrl+5` for BG0..OBJ.
fn layer_key(layer: Layer) -> egui::Key {
    const KEYS: [egui::Key; 5] = [egui::Key::Num1, egui::Key::Num2, egui::Key::Num3, egui::Key::Num4, egui::Key::Num5];
    KEYS.get(layer as usize).copied().unwrap_or(egui::Key::Num5)
}

/// How an action reacts to its chord.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionKind {
    /// Active while the chord is held.
    Hold,
    /// Fires on the press alone; holding doesn't repeat.
    Press,
    /// Fires on the press and on key-repeat while held.
    Repeat,
    /// Flips a setting on the press.
    Toggle,
}

/// One fixed action's facts: what to call it, how its chord behaves, its suggested default.
struct Fixed {
    action: Action,
    name: &'static str,
    /// The human label, for the menu and messages (the `name` is the config key).
    label: &'static str,
    kind: ActionKind,
    default: Option<Chord>,
}

/// The fixed actions, in the file's order; the nine state slots follow (computed).
const FIXED: &[Fixed] = &[
    Fixed { action: Action::FastForward, name: "fast_forward", label: "Fast-forward", kind: ActionKind::Hold, default: Some(Chord::key(egui::Key::Tab)) },
    Fixed {
        action: Action::FastForwardToggle,
        name: "fast_forward_toggle",
        label: "Fast-forward",
        kind: ActionKind::Toggle,
        default: Some(Chord::shift(egui::Key::Tab)),
    },
    Fixed { action: Action::Pause, name: "pause", label: "Pause", kind: ActionKind::Toggle, default: Some(Chord::key(egui::Key::P)) },
    Fixed { action: Action::FrameAdvance, name: "frame_advance", label: "Frame advance", kind: ActionKind::Repeat, default: Some(Chord::key(egui::Key::N)) },
    Fixed { action: Action::Reset, name: "reset", label: "Reset", kind: ActionKind::Press, default: Some(Chord::ctrl(egui::Key::R)) },
    Fixed { action: Action::OpenRom, name: "open_rom", label: "Open ROM", kind: ActionKind::Press, default: Some(Chord::ctrl(egui::Key::O)) },
    Fixed { action: Action::SlowMotion, name: "slow_motion", label: "Slow motion", kind: ActionKind::Toggle, default: Some(Chord::shift(egui::Key::S)) },
    Fixed { action: Action::Fullscreen, name: "fullscreen", label: "Fullscreen", kind: ActionKind::Toggle, default: Some(Chord::key(egui::Key::F11)) },
    Fixed { action: Action::ScaleUp, name: "scale_up", label: "Scale up", kind: ActionKind::Press, default: Some(Chord::ctrl(egui::Key::Equals)) },
    Fixed { action: Action::ScaleDown, name: "scale_down", label: "Scale down", kind: ActionKind::Press, default: Some(Chord::ctrl(egui::Key::Minus)) },
    Fixed { action: Action::Rewind, name: "rewind", label: "Rewind", kind: ActionKind::Hold, default: Some(Chord::key(egui::Key::Backtick)) },
    Fixed { action: Action::RewindToggle, name: "rewind_toggle", label: "Rewind on/off", kind: ActionKind::Toggle, default: Some(Chord::shift(egui::Key::W)) },
    Fixed { action: Action::Screenshot, name: "screenshot", label: "Screenshot", kind: ActionKind::Press, default: Some(Chord::key(egui::Key::F12)) },
    Fixed { action: Action::Report, name: "report", label: "Report a bug", kind: ActionKind::Press, default: Some(Chord::shift(egui::Key::B)) },
    Fixed { action: Action::QuickSave, name: "quick_save", label: "Quick save", kind: ActionKind::Press, default: Some(Chord::ctrl(egui::Key::S)) },
    Fixed { action: Action::QuickLoad, name: "quick_load", label: "Quick load", kind: ActionKind::Press, default: Some(Chord::ctrl(egui::Key::L)) },
    Fixed { action: Action::ReplayRecord, name: "replay", label: "Replay", kind: ActionKind::Toggle, default: Some(Chord::shift(egui::Key::R)) },
    Fixed { action: Action::TimelineToggle, name: "timeline", label: "Timeline", kind: ActionKind::Toggle, default: Some(Chord::shift(egui::Key::T)) },
    Fixed { action: Action::Dump, name: "dump", label: "Dump", kind: ActionKind::Press, default: Some(Chord::shift(egui::Key::D)) },
    Fixed { action: Action::Overlay, name: "overlay", label: "Overlay", kind: ActionKind::Toggle, default: Some(Chord::key(egui::Key::F10)) },
    Fixed { action: Action::Mute, name: "mute", label: "Mute", kind: ActionKind::Toggle, default: Some(Chord::key(egui::Key::M)) },
    Fixed { action: Action::VolumeUp, name: "volume_up", label: "Volume up", kind: ActionKind::Repeat, default: Some(Chord::ctrl(egui::Key::ArrowUp)) },
    Fixed { action: Action::VolumeDown, name: "volume_down", label: "Volume down", kind: ActionKind::Repeat, default: Some(Chord::ctrl(egui::Key::ArrowDown)) },
    Fixed { action: Action::Quit, name: "quit", label: "Quit", kind: ActionKind::Press, default: Some(Chord::ctrl(egui::Key::Q)) },
];

/// One action's facts, as `info` builds them: a fixed action's row, or a state slot's computed
/// name, label and default.
pub struct ActionInfo {
    pub name: String,
    pub label: String,
    pub kind: ActionKind,
    pub default: Option<Chord>,
}

impl Action {
    /// Every action, in the file's order: the fixed ones, the layer toggles, then the nine slots
    /// (save then load).
    pub fn all() -> impl Iterator<Item = Action> {
        FIXED
            .iter()
            .map(|fixed| fixed.action)
            .chain(TOGGLE_LAYERS.map(Action::ToggleLayer))
            .chain((1..=9).flat_map(|slot| [Action::SaveState(slot), Action::LoadState(slot)]))
    }

    /// This action's facts.
    fn info(self) -> ActionInfo {
        match self {
            Action::ToggleLayer(layer) => {
                let (name, label) = layer_names(layer);
                ActionInfo { name: format!("toggle_{name}"), label: label.to_string(), kind: ActionKind::Toggle, default: Some(Chord::ctrl(layer_key(layer))) }
            }
            Action::SaveState(slot) => ActionInfo {
                name: format!("save_state_{slot}"),
                label: format!("Slot {slot}"),
                kind: ActionKind::Press,
                default: slot_key(slot).map(Chord::shift),
            },
            Action::LoadState(slot) => ActionInfo {
                name: format!("load_state_{slot}"),
                label: format!("Slot {slot}"),
                kind: ActionKind::Press,
                default: slot_key(slot).map(Chord::key),
            },
            fixed => {
                let row = FIXED.iter().find(|row| row.action == fixed).expect("every fixed action has a row");
                ActionInfo { name: row.name.to_string(), label: row.label.to_string(), kind: row.kind, default: row.default }
            }
        }
    }

    /// The action's name in the file and in messages.
    pub fn name(self) -> String {
        self.info().name
    }

    /// The action's human label, for the menu.
    pub fn label(self) -> String {
        self.info().label
    }

    pub fn kind(self) -> ActionKind {
        self.info().kind
    }

    /// The action `name` names, if any.
    pub fn from_name(name: &str) -> Option<Action> {
        if let Some(row) = FIXED.iter().find(|row| row.name == name) {
            return Some(row.action);
        }
        let slot = |name: &str, prefix: &str| name.strip_prefix(prefix)?.parse::<u8>().ok().filter(|slot| (1..=9).contains(slot));
        if let Some(slot) = slot(name, "save_state_") {
            return Some(Action::SaveState(slot));
        }
        if let Some(slot) = slot(name, "load_state_") {
            return Some(Action::LoadState(slot));
        }
        if let Some(name) = name.strip_prefix("toggle_") {
            if let Some(&layer) = TOGGLE_LAYERS.iter().find(|&&layer| layer_names(layer).0 == name) {
                return Some(Action::ToggleLayer(layer));
            }
        }
        None
    }

    /// Whether this action has no place in the browser build:
    ///
    /// - window commands eframe's web backend ignores — `Quit` (a page can't close its tab) and
    ///   `Fullscreen` (as written; a real web fullscreen would call the Fullscreen API);
    /// - the native fixed-window scaling (`ScaleUp`/`ScaleDown`), where the browser owns zoom;
    /// - actions that write host files with no web file model (`Screenshot`, `Dump`, the replay
    ///   pair, and the save-state slots);
    /// - debug tooling when the web build is for playing (`TimelineToggle`, the layer toggles,
    ///   the overlay, frame advance);
    /// - actions whose entry point is the browser's own UI rather than the app's (`OpenRom`: the
    ///   corner **Open ROM** `<label>`, so the menu item and hotkey have no place).
    ///
    /// `Config::web_default` unbinds these, and the rebind path refuses them. Remove an entry
    /// once the web side supports it (e.g. save states once browser storage and export exist).
    pub fn web_unavailable(self) -> bool {
        matches!(
            self,
            Action::Quit
                | Action::Fullscreen
                | Action::ScaleUp
                | Action::ScaleDown
                | Action::OpenRom
                | Action::Screenshot
                | Action::Report
                | Action::ReplayRecord
                | Action::TimelineToggle
                | Action::Dump
                | Action::Overlay
                | Action::FrameAdvance
                | Action::ToggleLayer(_)
                | Action::SaveState(_)
                | Action::LoadState(_)
        )
    }
}

/// The function key a state slot (1-9) defaults to.
fn slot_key(slot: u8) -> Option<egui::Key> {
    const KEYS: [egui::Key; 9] =
        [egui::Key::F1, egui::Key::F2, egui::Key::F3, egui::Key::F4, egui::Key::F5, egui::Key::F6, egui::Key::F7, egui::Key::F8, egui::Key::F9];
    KEYS.get(usize::from(slot).checked_sub(1)?).copied()
}

impl Serialize for Action {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.name())
    }
}

impl<'de> Deserialize<'de> for Action {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Action, D::Error> {
        let name = String::deserialize(deserializer)?;
        Action::from_name(&name).ok_or_else(|| serde::de::Error::custom(format!("unknown action `{name}`")))
    }
}

/// The emulator's own commands, each bound (or not: an action with no entry is unbound, unlike
/// a button) to a chord. The file keys it by action name: `fast_forward = "Tab"`.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(transparent)]
pub struct Hotkeys(BTreeMap<Action, Chord>);

impl Default for Hotkeys {
    fn default() -> Hotkeys {
        Hotkeys(Action::all().filter_map(|action| action.info().default.map(|chord| (action, chord))).collect())
    }
}

impl Hotkeys {
    /// Each bound action's chord, with the action.
    pub fn bindings(&self) -> Vec<(Chord, Action)> {
        self.0.iter().map(|(&action, &chord)| (chord, action)).collect()
    }

    pub fn get(&self, action: Action) -> Option<Chord> {
        self.0.get(&action).copied()
    }

    /// Set `action`'s chord (`None` unbinds it), with no checks: rebind through
    /// `Input::rebind_action`.
    pub fn set(&mut self, action: Action, chord: Option<Chord>) {
        match chord {
            Some(chord) => {
                self.0.insert(action, chord);
            }
            None => {
                self.0.remove(&action);
            }
        }
    }
}

/// A rebind refused: `chord` already has a use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyTaken {
    pub chord: Chord,
    pub by: KeyUse,
}

/// What a key or chord is bound to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyUse {
    Button(Button),
    Action(Action),
}

impl fmt::Display for KeyTaken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} is already {}", self.chord, self.by)
    }
}

impl fmt::Display for KeyUse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyUse::Button(button) => write!(f, "{button:?}'s key"),
            KeyUse::Action(action) => write!(f, "the {} action", action.name()),
        }
    }
}

#[cfg(test)]
mod tests;
