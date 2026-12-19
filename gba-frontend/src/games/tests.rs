use super::*;

#[test]
fn an_empty_file_has_no_overrides() {
    assert_eq!(Games::parse(""), Ok(Games::default()));
    assert_eq!(Games::default().game(Some("BPEE")), Game::default());
}

#[test]
fn a_game_s_override() {
    let games = Games::parse("[BPEE]\nbackup_type = \"flash128k\"\nrtc = true\n\n[AXVE]").unwrap();
    assert_eq!(games.game(Some("BPEE")).backup_type, Some(BackupType::Flash128K));
    assert_eq!(games.game(Some("BPEE")).rtc, Some(true));
    assert_eq!(games.game(Some("AXVE")), Game::default(), "a table with nothing in it");
    assert_eq!(games.game(Some("ZZZZ")), Game::default(), "no table");
    assert_eq!(games.game(None), Game::default(), "no code in the header");
}

/// The overrides written out (as the application will, once it changes them) read back the same.
#[test]
fn a_change_round_trips() {
    let mut games = Games::default();
    games.0.insert("BPEE".into(), Game { backup_type: Some(BackupType::Flash128K), rtc: Some(true) });
    games.0.insert("A2ZE".into(), Game { backup_type: Some(BackupType::Eeprom8K), rtc: None });
    let file = toml::to_string_pretty(&games).unwrap();
    assert!(file.contains("[BPEE]") && file.contains("backup_type = \"flash128k\"") && file.contains("rtc = true"), "{file}");
    assert_eq!(Games::parse(&file), Ok(games));
}

#[test]
fn mistakes() {
    let cases = [
        ("[BPEE]\nsave_type = \"sram\"", "save_type"),
        ("[BPEE]\nbackup_type = \"flash\"", "flash"),
        ("[BPE]", "\"BPE\": a game code is 4 letters or digits"),
        ("[\"BP/E\"]", "\"BP/E\""),
        ("backup_type = \"sram\"", "backup_type"), // not in a game's table
        ("[BPEE\n", "line 1"),
    ];
    for (text, expected) in cases {
        let error = Games::parse(text).expect_err(text);
        assert!(error.contains(expected), "{text:?}: {error:?} should mention {expected:?}");
    }
}

#[test]
fn game_codes() {
    assert!(is_game_code("BPEE") && is_game_code("A2ZE"));
    assert!(!is_game_code("BPE") && !is_game_code("BPEEE") && !is_game_code("BP/E") && !is_game_code("BPÉ"));
}

#[test]
fn beside_the_configuration() {
    assert_eq!(path(Path::new("/home/someone/.config/gba-redux/config.toml")), Path::new("/home/someone/.config/gba-redux/games.toml"));
}
