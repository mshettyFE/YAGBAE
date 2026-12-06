use super::*;

/// Each GBA button with its key, in `Button`'s order: A first, Right last.
#[test]
fn the_default_bindings() {
    let bindings = ButtonKeys::default().bindings();
    assert_eq!(bindings[0], (egui::Key::X, Button::A));
    assert_eq!(bindings[9], (egui::Key::ArrowRight, Button::Right));
}

/// The button's key, from `bindings()`.
fn key_of(keys: &ButtonKeys, button: Button) -> egui::Key {
    keys.bindings().into_iter().find(|&(_, each)| each == button).unwrap().0
}

/// `set` changes one button's key and nothing else, with no checks.
#[test]
fn setting_a_key() {
    let mut keys = ButtonKeys::default();
    keys.set(Button::Start, egui::Key::Space);
    assert_eq!((key_of(&keys, Button::Start), key_of(&keys, Button::A)), (egui::Key::Space, egui::Key::X));
    keys.set(Button::B, egui::Key::X); // A's too: `set` doesn't check
    assert_eq!(key_of(&keys, Button::B), egui::Key::X);
}

/// A refusal's message names the key's use, for the application to show.
#[test]
fn a_refusal_says_what_has_the_key() {
    let button = KeyTaken { key: egui::Key::Z, by: KeyUse::Button(Button::B) };
    let hotkey = KeyTaken { key: egui::Key::Tab, by: KeyUse::Hotkey("fast_forward") };
    assert_eq!((button.to_string(), hotkey.to_string()), ("Z is already B's key".into(), "Tab is already the fast_forward hotkey".into()));
}
