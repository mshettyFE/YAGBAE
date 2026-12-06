use super::*;
use crate::keys::{KeyTaken, KeyUse};

/// The defaults round-trip: as a table, and as the file `--write-config` writes.
#[test]
fn the_defaults_round_trip() {
    assert_eq!(Config::from_table(Config::defaults()), Ok(Config::default()));
    assert_eq!(Config::parse(&Config::default_file()), Ok(Config::default()));
}

/// The generated file has every setting with a value, and none that's `None` by default.
#[test]
fn the_default_file() {
    let file = Config::default_file();
    for line in [
        "[system]",
        "skip_boot = true",
        "[video]",
        "scale = 0",
        "pacing = \"timer\"",
        "[input]",
        "allow_opposite_directions = false",
        "[input.buttons]",
        "a = \"X\"",
        "up = \"ArrowUp\"",
        "[input.hotkeys]",
        "write_after_ms = 1000",
    ] {
        assert!(file.contains(line), "{line:?} missing from:\n{file}");
    }
    assert!(!file.contains("bios") && !file.contains("directory"), "no null in TOML:\n{file}");
}

#[test]
fn an_empty_file_is_the_defaults() {
    assert_eq!(Config::parse(""), Ok(Config::default()));
}

/// A file overrides only what it names, down to single keys in nested tables.
#[test]
fn a_file_overrides_only_what_it_names() {
    let config = Config::parse("[video]\nscale = 4\n\n[input.buttons]\na = \"K\"").unwrap();
    assert_eq!(config.video, Video { scale: 4, pacing: Pacing::Timer });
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
    assert_eq!(config.video, Video { scale: 4, pacing: Pacing::Vsync });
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
        ("[input.hotkeys]\nfast_forward = \"Tab\"", "fast_forward"), // not built yet
        ("[video]\npacing = \"fast\"", "fast"),
        ("[video]\nscale = 17", "video.scale is 17"),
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
    assert_eq!(default_path(Some(Path::new("/xdg")), Some(home)), Some("/xdg/gba-redux/config.toml".into()));
    assert_eq!(default_path(None, Some(home)), Some("/home/someone/.config/gba-redux/config.toml".into()));
    assert_eq!(default_path(None, None), None);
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
        assert_eq!(input.rebind_button(Button::A, egui::Key::Z), Err(KeyTaken { key: egui::Key::Z, by: KeyUse::Button(Button::B) }));
        assert_eq!(input, Input::default());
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
        let asked = [(Button::A, egui::Key::Z), (Button::Up, egui::Key::Q), (Button::Start, egui::Key::Q), (Button::L, egui::Key::W), (Button::Right, egui::Key::X)];
        for (button, key) in asked {
            let _ = input.rebind_button(button, key);
            assert_eq!(input.check(), Ok(()), "after {button:?} -> {key:?}");
        }
    }
}
