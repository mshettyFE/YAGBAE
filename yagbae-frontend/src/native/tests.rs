use super::*;

/// `Cli::try_parse_from`, with the program name prepended.
fn parse(text: &str) -> Result<Cli, clap::Error> {
    let mut argv = vec!["yagbae-frontend".to_string()];
    argv.extend(text.split_whitespace().map(String::from));
    Cli::try_parse_from(argv)
}

#[test]
fn command_lines() {
    let cli = parse("game.gba").unwrap();
    assert_eq!((cli.rom, cli.config, cli.write_config, cli.licenses), (Some(PathBuf::from("game.gba")), None, false, false));
    let cli = parse("game.gba --config my.toml").unwrap();
    assert_eq!((cli.rom, cli.config), (Some(PathBuf::from("game.gba")), Some(PathBuf::from("my.toml"))));
    let cli = parse("--config my.toml game.gba").unwrap();
    assert_eq!((cli.rom, cli.config), (Some(PathBuf::from("game.gba")), Some(PathBuf::from("my.toml"))));
    assert!(parse("--write-config").unwrap().write_config);
    assert!(parse("--licenses").unwrap().licenses);
}

#[test]
fn bad_command_lines() {
    let cases = ["", "game.gba --config", "game.gba --scale 3", "a.gba b.gba", "--write-config game.gba", "--licenses game.gba"];
    for line in cases {
        assert!(parse(line).is_err(), "{line:?} should be refused");
    }
}

/// The built-in BIOS is the one the core exposes, with its licence.
#[test]
fn the_built_in_bios() {
    assert_eq!(yagbae_core::BUILT_IN_BIOS.len(), 16 * 1024);
    assert!(yagbae_core::BUILT_IN_BIOS_LICENSE.contains("DenSinH and fleroviux"));
}
