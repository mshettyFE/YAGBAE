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

/// A chord reads and writes as the file writes it: `Ctrl+Shift+R`, `Shift+Tab`, `F12`.
#[test]
fn chords_round_trip() {
    let cases = [
        ("Tab", Chord::key(egui::Key::Tab)),
        ("Shift+Tab", Chord::shift(egui::Key::Tab)),
        ("F12", Chord::key(egui::Key::F12)),
        ("Ctrl+Shift+R", Chord { ctrl: true, shift: true, alt: false, key: egui::Key::R }),
        ("Alt+P", Chord { ctrl: false, shift: false, alt: true, key: egui::Key::P }),
    ];
    for (text, chord) in cases {
        assert_eq!(text.parse::<Chord>(), Ok(chord), "reading {text}");
        assert_eq!(chord.to_string(), text, "writing {chord}");
    }
    for bad in ["Kay", "Ctrl+", "Meta+Q", "Ctrl+Shift+"] {
        assert!(bad.parse::<Chord>().is_err(), "{bad} should be refused");
    }
}

/// The default chords don't clash with the default buttons or each other.
#[test]
fn the_default_hotkeys_are_distinct() {
    let hotkeys = Hotkeys::default();
    let mut chords: Vec<Chord> = hotkeys.bindings().into_iter().map(|(chord, _)| chord).collect();
    chords.sort_by_key(|chord| chord.to_string());
    chords.dedup();
    assert_eq!(chords.len(), hotkeys.bindings().len(), "no two actions share a chord");
    let with_default = Action::all().filter(|action| action.info().default.is_some()).count();
    assert_eq!(hotkeys.bindings().len(), with_default, "every action with a default is bound");
}

/// Fullscreen is a toggle on `F11` by default: the chord doesn't clash with the state slots
/// (F1-F9) or the buttons.
#[test]
fn fullscreen_is_a_toggle_on_f11() {
    assert_eq!(Action::Fullscreen.kind(), ActionKind::Toggle);
    assert_eq!(Hotkeys::default().get(Action::Fullscreen), Some(Chord::key(egui::Key::F11)));
}

/// The run-control defaults: rewind is a hold, slow motion and rewind on/off toggles, scale
/// presses.
#[test]
fn the_run_control_defaults() {
    let hotkeys = Hotkeys::default();
    assert_eq!(hotkeys.get(Action::Rewind), Some(Chord::key(egui::Key::Backtick)));
    assert_eq!(Action::Rewind.kind(), ActionKind::Hold);
    assert_eq!(hotkeys.get(Action::RewindToggle), Some(Chord::shift(egui::Key::W)));
    assert_eq!(Action::RewindToggle.kind(), ActionKind::Toggle);
    assert_eq!(hotkeys.get(Action::SlowMotion), Some(Chord::shift(egui::Key::S)));
    assert_eq!(Action::SlowMotion.kind(), ActionKind::Toggle);
    assert_eq!(hotkeys.get(Action::ScaleUp), Some(Chord::ctrl(egui::Key::Equals)));
    assert_eq!(hotkeys.get(Action::ScaleDown), Some(Chord::ctrl(egui::Key::Minus)));
}

/// Every action has a human label for the menu, and it isn't the config key.
#[test]
fn every_action_has_a_label() {
    for action in Action::all() {
        let label = action.label();
        assert!(!label.is_empty(), "{action:?} has a label");
        assert_ne!(label, action.name(), "{action:?}'s label isn't its config key");
    }
}

/// The layer toggles are `toggle_bg0`..`toggle_obj`, on `Ctrl+1`..`Ctrl+5`, each reading back
/// from its name.
#[test]
fn layer_toggles_round_trip() {
    let cases = [(Action::ToggleLayer(Layer::Bg0), "toggle_bg0", egui::Key::Num1), (Action::ToggleLayer(Layer::Obj), "toggle_obj", egui::Key::Num5)];
    for (action, name, key) in cases {
        assert_eq!(action.name(), name);
        assert_eq!(Action::from_name(name), Some(action), "`{name}` reads back");
        assert_eq!(Hotkeys::default().get(action), Some(Chord::ctrl(key)));
        assert_eq!(action.kind(), ActionKind::Toggle);
    }
}

/// Every action's name is unique, and reads back to its action (`from_name`): two rows can't
/// share a name, and a name can't point at the wrong action.
#[test]
fn every_action_has_one_unique_name() {
    let mut names: Vec<String> = Action::all().map(Action::name).collect();
    let rows = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), rows, "no two actions share a name");
    for action in Action::all() {
        let name = action.name();
        assert_eq!(Action::from_name(&name), Some(action), "`{name}` reads back to its action");
    }
}

/// The browser build has no place for the window commands, the native scaling, the host-file
/// writes, the debug tooling and the Open ROM menu/hotkey (the browser's own picker stands in);
/// gameplay and run-control actions do make sense.
#[test]
fn web_unavailable_actions() {
    let unavailable = [
        Action::Quit,
        Action::Fullscreen,
        Action::ScaleUp,
        Action::ScaleDown,
        Action::Screenshot,
        Action::Report,
        Action::ReplayRecord,
        Action::TimelineToggle,
        Action::Dump,
        Action::Overlay,
        Action::FrameAdvance,
        Action::ToggleLayer(Layer::Bg0),
        Action::SaveState(1),
        Action::LoadState(9),
        Action::OpenRom,
    ];
    for action in unavailable {
        assert!(action.web_unavailable(), "{action:?}");
    }
    let available = [
        Action::FastForward,
        Action::FastForwardToggle,
        Action::Pause,
        Action::Reset,
        Action::SlowMotion,
        Action::Rewind,
        Action::RewindToggle,
        Action::Mute,
        Action::VolumeUp,
        Action::VolumeDown,
    ];
    for action in available {
        assert!(!action.web_unavailable(), "{action:?}");
    }
}

/// A refusal's message names the binding's use, for the application to show.
#[test]
fn a_refusal_says_what_has_the_key() {
    let button = KeyTaken { chord: Chord::key(egui::Key::Z), by: KeyUse::Button(Button::B) };
    let action = KeyTaken { chord: Chord::key(egui::Key::Tab), by: KeyUse::Action(Action::FastForward) };
    assert_eq!((button.to_string(), action.to_string()), ("Z is already B's key".into(), "Tab is already the fast_forward action".into()));
}
