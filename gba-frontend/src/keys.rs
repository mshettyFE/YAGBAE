//! Key bindings: the host key for each GBA button (`[input.buttons]`), and the emulator's own
//! commands as **actions** bound to a **chord** (`[input.hotkeys]`). Part of the configuration.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use eframe::egui;
use gba_core::state::Button;
use serde::{Deserialize, Serialize};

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
        input.modifiers.matches_exact(self.modifiers()) && input.events.iter().any(|event| matches!(event, egui::Event::Key { key, pressed: true, repeat: false, .. } if *key == self.key))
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
/// an on-screen button (mobile, later). Everything but what it *does* lives in `ACTION_INFO`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Action {
    FastForward,
    FastForwardToggle,
    Pause,
    FrameAdvance,
    Screenshot,
    ReplayRecord,
    TimelineToggle,
    Dump,
    Overlay,
    Mute,
    VolumeUp,
    VolumeDown,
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

/// One action's fixed facts: what to call it, how its chord behaves, its suggested default.
struct ActionInfo {
    action: Action,
    name: &'static str,
    kind: ActionKind,
    default: Option<Chord>,
}

/// Every action, in the file's order.
const ACTION_INFO: &[ActionInfo] = &[
    ActionInfo { action: Action::FastForward, name: "fast_forward", kind: ActionKind::Hold, default: Some(Chord::key(egui::Key::Tab)) },
    ActionInfo { action: Action::FastForwardToggle, name: "fast_forward_toggle", kind: ActionKind::Toggle, default: Some(Chord::shift(egui::Key::Tab)) },
    ActionInfo { action: Action::Pause, name: "pause", kind: ActionKind::Toggle, default: Some(Chord::key(egui::Key::P)) },
    ActionInfo { action: Action::FrameAdvance, name: "frame_advance", kind: ActionKind::Repeat, default: Some(Chord::key(egui::Key::N)) },
    ActionInfo { action: Action::Screenshot, name: "screenshot", kind: ActionKind::Press, default: Some(Chord::key(egui::Key::F12)) },
    ActionInfo { action: Action::ReplayRecord, name: "replay", kind: ActionKind::Toggle, default: Some(Chord::key(egui::Key::F7)) },
    ActionInfo { action: Action::TimelineToggle, name: "timeline", kind: ActionKind::Toggle, default: Some(Chord::shift(egui::Key::T)) },
    ActionInfo { action: Action::Dump, name: "dump", kind: ActionKind::Press, default: Some(Chord::shift(egui::Key::D)) },
    ActionInfo { action: Action::Overlay, name: "overlay", kind: ActionKind::Toggle, default: Some(Chord::key(egui::Key::F10)) },
    ActionInfo { action: Action::Mute, name: "mute", kind: ActionKind::Toggle, default: Some(Chord::key(egui::Key::M)) },
    ActionInfo { action: Action::VolumeUp, name: "volume_up", kind: ActionKind::Repeat, default: Some(Chord::ctrl(egui::Key::ArrowUp)) },
    ActionInfo { action: Action::VolumeDown, name: "volume_down", kind: ActionKind::Repeat, default: Some(Chord::ctrl(egui::Key::ArrowDown)) },
];

impl Action {
    /// Every action, in the file's order. For a menu or touch layout .
    #[cfg_attr(not(test), expect(dead_code, reason = "no menu or touch layout yet"))]
    pub fn all() -> impl Iterator<Item = Action> {
        ACTION_INFO.iter().map(|info| info.action)
    }

    /// This action's row. Panics only if a variant is missing from `ACTION_INFO`.
    fn info(self) -> &'static ActionInfo {
        ACTION_INFO.iter().find(|info| info.action == self).expect("every action has a row")
    }

    /// The action's name in the file and in messages.
    pub fn name(self) -> &'static str {
        self.info().name
    }

    pub fn kind(self) -> ActionKind {
        self.info().kind
    }

    /// The action `name` names, if any.
    pub fn from_name(name: &str) -> Option<Action> {
        ACTION_INFO.iter().find(|info| info.name == name).map(|info| info.action)
    }
}

impl Serialize for Action {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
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
        Hotkeys(ACTION_INFO.iter().filter_map(|info| info.default.map(|chord| (info.action, chord))).collect())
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
