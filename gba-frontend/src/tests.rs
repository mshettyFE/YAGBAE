use super::*;

fn args(text: &str) -> Vec<String> {
    text.split_whitespace().map(String::from).collect()
}

#[test]
fn command_lines() {
    let run = |rom: &str, config: Option<&str>| Ok(Command::Run { rom: rom.into(), config: config.map(PathBuf::from) });
    assert_eq!(parse_args(&args("game.gba")), run("game.gba", None));
    assert_eq!(parse_args(&args("game.gba --config my.toml")), run("game.gba", Some("my.toml")));
    assert_eq!(parse_args(&args("--config my.toml game.gba")), run("game.gba", Some("my.toml")));
    assert_eq!(parse_args(&args("--write-config")), Ok(Command::WriteConfig { config: None }));
    assert_eq!(parse_args(&args("--licenses")), Ok(Command::Licenses));
}

#[test]
fn bad_command_lines() {
    let cases = [("", "no ROM"), ("game.gba --config", "needs a file"), ("game.gba --scale 3", "unknown option --scale"), ("a.gba b.gba", "unexpected argument b.gba"), ("--write-config game.gba", "takes no ROM")];
    for (line, expected) in cases {
        let error = parse_args(&args(line)).expect_err(line);
        assert!(error.contains(expected), "{line:?}: {error:?}");
    }
}

/// The built-in BIOS is the one the core's tests use, with its licence.
#[test]
fn the_built_in_bios() {
    assert_eq!(BUILT_IN_BIOS.len(), 16 * 1024);
    assert!(BUILT_IN_BIOS_LICENSE.contains("DenSinH and fleroviux"));
}
