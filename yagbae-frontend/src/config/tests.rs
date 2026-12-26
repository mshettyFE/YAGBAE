use super::*;
use crate::keys::{Action, Chord, KeyTaken, KeyUse};

/// The defaults round-trip: as a table, and as the file `--write-config` writes.
#[test]
fn the_defaults_round_trip() {
    assert_eq!(Config::from_table(Config::defaults()), Ok(Config::default()));
    assert_eq!(Config::parse(&Config::default_file()), Ok(Config::default()));
}

/// The generated file is exactly the defaults: every setting at its default value, and none
/// that's `None` by default (TOML has no null). Comparing tables, not a list of lines, so a new
/// setting doesn't have to be added here too.
#[test]
fn the_default_file() {
    let text = Config::default_file();
    let file: Table = text.parse().expect("the default file is valid TOML");
    assert_eq!(file, Config::defaults(), "the file names every setting at its default:\n{text}");
    assert!(!text.contains("bios") && !text.contains("directory"), "no null in TOML:\n{text}");
}

/// `video.fast_forward` and `fast_forward_toggle` take a whole number of frames per paced frame,
/// or the word `uncapped`; `0` is neither.
#[test]
fn video_speed_takes_a_multiple_or_uncapped() {
    let config = Config::parse("[video]\nfast_forward = 8\nfast_forward_toggle = \"uncapped\"").unwrap();
    assert_eq!(config.video.fast_forward, Speed::Multiple(8));
    assert_eq!(config.video.fast_forward_toggle, Speed::Uncapped);
    assert!(Config::parse("[video]\nfast_forward = 0").is_err(), "0 isn't a multiple or uncapped");
    assert!(Config::parse("[video]\nfast_forward = \"fast\"").is_err(), "only `uncapped` is a word");
}

#[test]
fn an_empty_file_is_the_defaults() {
    assert_eq!(Config::parse(""), Ok(Config::default()));
}

/// The browser defaults unbind exactly the web-meaningless actions, keep every other action's
/// default, leave the buttons alone, and stay valid.
#[test]
fn the_web_defaults() {
    let config = Config::web_default();
    for action in Action::all() {
        if action.web_unavailable() {
            assert_eq!(config.input.hotkeys.get(action), None, "{action:?} is unbound");
        } else {
            assert_eq!(config.input.hotkeys.get(action), Config::default().input.hotkeys.get(action), "{action:?} keeps its default");
        }
    }
    assert_eq!(config.input.buttons, Config::default().input.buttons, "the buttons are unchanged");
    assert_eq!(config.checked(), Ok(config.clone()));
}

/// A stored file parsed on the web keeps the web defaults: the actions that do nothing there stay
/// unbound, with the file's changes merged on top.
#[test]
fn the_web_parse_keeps_the_web_defaults() {
    assert_eq!(Config::parse_web(""), Ok(Config::web_default()));
    let config = Config::parse_web("[video]\nscale = 4\n").unwrap();
    assert_eq!(config.video.scale, 4);
    assert_eq!(config.input.hotkeys.get(Action::Quit), None, "Quit stays unbound on the web");
}

#[test]
fn the_debug_table_sets_the_timeline() {
    let config = Config::parse("[debug]\non = true\n\n[debug.timeline]\nevents = 8\n").unwrap();
    assert!(config.debug.on);
    assert_eq!(config.debug.timeline.events, 8);
    assert_eq!(config.debug.capacity().events, 8);
    assert_eq!(config.debug.timeline.io, TimelineCapacity::default().io, "the rest keep their defaults");
}

#[test]
fn a_zero_ring_is_refused() {
    let error = Config::parse("[debug.timeline]\nbackup = 0").unwrap_err();
    assert!(error.contains("debug.timeline.backup"), "{error}");
}

/// A file overrides only what it names, down to single keys in nested tables.
#[test]
fn a_file_overrides_only_what_it_names() {
    let config = Config::parse("[video]\nscale = 4\n\n[input.buttons]\na = \"K\"").unwrap();
    assert_eq!(config.video, Video { scale: 4, ..Video::default() }, "only scale changed");
    assert_eq!((config.input.buttons.a, config.input.buttons.b), (egui::Key::K, egui::Key::Z));
    assert_eq!(config.system, System::default());
}

#[test]
fn every_setting() {
    let text = r#"
        [system]
        bios = "~/gba/bios.bin"
        skip_boot = false

        [video]
        scale = 4
        pacing = "vsync"

        [audio]
        volume = 50

        [input]
        allow_opposite_directions = true

        [input.buttons]
        start = "Space"

        [saves]
        directory = "/saves"
        write_after_ms = 250
    "#;
    let config = Config::parse(text).unwrap();
    assert_eq!(config.system, System { bios: Some("~/gba/bios.bin".into()), skip_boot: false });
    assert_eq!(config.video, Video { scale: 4, pacing: Pacing::Vsync, ..Video::default() });
    assert_eq!(config.audio, Audio { volume: 50 });
    assert!(config.input.allow_opposite_directions);
    assert_eq!(config.input.buttons.start, egui::Key::Space);
    assert_eq!(config.saves, Saves { directory: Some("/saves".into()), write_after_ms: 250 });
}

/// At run time the table can be changed and checked again.
#[test]
fn changing_the_table_at_run_time() {
    let mut table = Config::defaults();
    let video = table.get_mut("video").and_then(Value::as_table_mut).unwrap();
    video.insert("scale".into(), Value::Integer(3));
    assert_eq!(Config::from_table(table).unwrap().video.scale, 3);
}

/// What the application writes after changing a setting (a rebind, say) reads back the same.
#[test]
fn a_change_round_trips() {
    let mut config = Config::default();
    config.input.buttons.start = egui::Key::Space;
    config.input.buttons.a = egui::Key::Num1;
    config.video.scale = 3;
    config.system.bios = Some("/gba/bios.bin".into());
    assert_eq!(Config::parse(&config.file()), Ok(config));
}

/// Tables merge key by key; anything else is replaced, even a table by a value.
#[test]
fn merging() {
    let mut base: Table = "a = 1\n[t]\nx = 1\ny = 2".parse().unwrap();
    merge(&mut base, "b = 2\n[t]\ny = 3\nz = 4".parse().unwrap());
    assert_eq!(base, "a = 1\nb = 2\n[t]\nx = 1\ny = 3\nz = 4".parse().unwrap());
    merge(&mut base, "t = 5".parse().unwrap());
    assert_eq!(base.get("t"), Some(&Value::Integer(5)));
}

/// A hotkey override reads as a chord, and only what it names changes.
#[test]
fn a_hotkey_override() {
    let config = Config::parse("[input.hotkeys]\nfast_forward = \"Ctrl+F\"").unwrap();
    assert_eq!(config.input.hotkeys.get(Action::FastForward), Some(Chord { ctrl: true, shift: false, alt: false, key: egui::Key::F }));
    assert_eq!(config.input.hotkeys.get(Action::Pause), Hotkeys::default().get(Action::Pause), "the rest unchanged");
}

/// Mistakes are errors that say what's wrong: the key, or for syntax, the line.
/// The default bindings pass the consistency check, and so do bindings after a rebind.
#[test]
fn the_default_input_is_consistent() {
    assert_eq!(Input::default().check(), Ok(()));
    let mut input = Input::default();
    assert_eq!(input.rebind_button(Button::A, egui::Key::K), Ok(()));
    assert_eq!(input.check(), Ok(()));
}

#[test]
fn mistakes() {
    let cases = [
        ("[video]\nscael = 3", "scael"),
        ("[sytem]", "sytem"),
        ("[input.keyboard]\na = \"X\"", "keyboard"), // the buttons are [input.buttons]
        ("[input.buttons]\nb = \"X\"", "input.buttons: X is both A's and B's"),
        ("[input.buttons]\na = \"Kay\"", "unknown variant `Kay`"),
        ("[input.hotkeys]\npause = \"Tab\"", "input.hotkeys.pause"), // Tab is fast_forward's
        ("[input.hotkeys]\npause = \"S\"", "input.hotkeys.pause"),   // S is button R's
        ("[video]\npacing = \"fast\"", "fast"),
        ("[video]\nscale = 17", "video.scale is 17"),
        ("[video]\nslow_motion = 0", "video.slow_motion"),
        ("[video]\nrender_every = 0", "video.render_every"),
        ("[audio]\nvolume = 200", "audio.volume is 200"),
        ("[rewind]\ninterval = 0", "rewind.interval"),
        ("[rewind]\nsize = 0", "rewind.size"),
        ("[games.BPEE]\nbackup_type = \"sram\"", "games"), // per-game overrides are in games.toml
        ("[video\n", "line 1"),
    ];
    for (text, expected) in cases {
        let error = Config::parse(text).expect_err(text);
        assert!(error.contains(expected), "{text:?}: {error:?} should mention {expected:?}");
    }
}

#[test]
fn the_default_path() {
    let home = Path::new("/home/someone");
    assert_eq!(default_path(Platform::Linux, Some(Path::new("/xdg")), None, Some(home)), Some("/xdg/yagbae/config.toml".into()));
    assert_eq!(default_path(Platform::Linux, None, None, Some(home)), Some("/home/someone/.config/yagbae/config.toml".into()));
    assert_eq!(default_path(Platform::Linux, None, None, None), None, "no base at all");

    assert_eq!(default_path(Platform::Macos, None, None, Some(home)), Some("/home/someone/Library/Application Support/yagbae/config.toml".into()));
    assert_eq!(default_path(Platform::Macos, Some(Path::new("/xdg")), None, None), None, "macOS ignores XDG_CONFIG_HOME");

    assert_eq!(default_path(Platform::Windows, None, Some(Path::new("/appdata")), Some(home)), Some("/appdata/yagbae/config.toml".into()));
    assert_eq!(default_path(Platform::Windows, None, None, Some(home)), None, "Windows ignores HOME");
}

/// Rebinding a button, through `Input`, which sees both buttons and hotkeys.
mod rebinding {
    use super::*;

    fn key_of(input: &Input, button: Button) -> egui::Key {
        input.buttons.bindings().into_iter().find(|&(_, each)| each == button).unwrap().0
    }

    #[test]
    fn to_a_free_key() {
        let mut input = Input::default();
        assert_eq!(input.rebind_button(Button::A, egui::Key::K), Ok(()));
        assert_eq!((key_of(&input, Button::A), key_of(&input, Button::B)), (egui::Key::K, egui::Key::Z), "the rest unchanged");
    }

    /// Onto another button's key: refused, saying whose, and nothing changes.
    #[test]
    fn to_a_taken_key_is_refused() {
        let mut input = Input::default();
        assert_eq!(input.rebind_button(Button::A, egui::Key::Z), Err(KeyTaken { chord: Chord::key(egui::Key::Z), by: KeyUse::Button(Button::B) }));
        assert_eq!(input, Input::default());
    }

    #[test]
    fn an_action_to_a_free_chord() {
        let mut input = Input::default();
        let ctrl_p = Chord { ctrl: true, shift: false, alt: false, key: egui::Key::P };
        assert_eq!(input.rebind_action(Action::Pause, Some(ctrl_p)), Ok(()));
        assert_eq!((input.hotkeys.get(Action::Pause), input.check()), (Some(ctrl_p), Ok(())));
    }

    /// Onto another action's chord, or a bare button key: refused, and nothing changes.
    #[test]
    fn an_action_to_a_taken_binding_is_refused() {
        let mut input = Input::default();
        let taken = Chord::key(egui::Key::Tab);
        assert_eq!(input.rebind_action(Action::Pause, Some(taken)), Err(KeyTaken { chord: taken, by: KeyUse::Action(Action::FastForward) }));
        let button = Chord::key(egui::Key::S); // button R's key
        assert_eq!(input.rebind_action(Action::Pause, Some(button)), Err(KeyTaken { chord: button, by: KeyUse::Button(Button::R) }));
        assert_eq!(input, Input::default());
    }

    /// A *modified* chord on a button's key is fine: the button is suppressed while it's held.
    /// An action can be unbound with `None`.
    #[test]
    fn a_modified_chord_on_a_button_key_is_fine() {
        let mut input = Input::default();
        let modified = Chord { ctrl: true, shift: false, alt: false, key: egui::Key::X };
        assert_eq!(input.rebind_action(Action::Pause, Some(modified)), Ok(()));
        assert_eq!(input.rebind_action(Action::FastForward, None), Ok(()));
        assert_eq!((input.hotkeys.get(Action::Pause), input.hotkeys.get(Action::FastForward)), (Some(modified), None));
        assert_eq!(input.check(), Ok(()));
    }

    #[test]
    fn to_its_own_key_changes_nothing() {
        let mut input = Input::default();
        assert_eq!(input.rebind_button(Button::Start, egui::Key::Enter), Ok(()));
        assert_eq!(input, Input::default());
    }

    /// Whatever is asked, the bindings stay consistent.
    #[test]
    fn keeps_every_key_to_one_use() {
        let mut input = Input::default();
        let asked =
            [(Button::A, egui::Key::Z), (Button::Up, egui::Key::Q), (Button::Start, egui::Key::Q), (Button::L, egui::Key::W), (Button::Right, egui::Key::X)];
        for (button, key) in asked {
            let _ = input.rebind_button(button, key);
            assert_eq!(input.check(), Ok(()), "after {button:?} -> {key:?}");
        }
    }
}
