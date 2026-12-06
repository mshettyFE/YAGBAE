//! Key bindings: the host key for each GBA button, and the emulator's own keys. Part of the
//! configuration (`config.toml`'s `[input.buttons]` and `[input.hotkeys]`).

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

/// A rebind refused: `key` already has a use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyTaken {
    pub key: egui::Key,
    pub by: KeyUse,
}

/// What a key is bound to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyUse {
    Button(Button),
    /// By its name in the file.
    Hotkey(&'static str),
}

impl std::fmt::Display for KeyTaken {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self.by {
            KeyUse::Button(button) => write!(f, "{} is already {button:?}'s key", self.key.name()),
            KeyUse::Hotkey(hotkey) => write!(f, "{} is already the {hotkey} hotkey", self.key.name()),
        }
    }
}

/// The emulator's own keys (fast-forward, pause, ...), not GBA buttons. Each arrives with the
/// feature that uses it, so the file never accepts a key that does nothing.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Hotkeys {}

impl Hotkeys {
    /// Each bound hotkey's key with the hotkey (by its name in the file). None yet.
    pub fn bindings(&self) -> Vec<(egui::Key, &'static str)> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests;
