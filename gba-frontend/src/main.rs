//! The GBA frontend: `gba-frontend <rom> [--config <file>]`. Everything else is in the
//! configuration file (`config.rs`); `--write-config` writes one with every default, and
//! `--licenses` shows the built-in BIOS's licence.

mod app;
mod config;
mod games;
mod keys;
mod session;
mod store;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use eframe::egui;
use gba_core::{Cartridge, Gba};

use app::Emulator;
use config::Config;
use games::Games;
use session::{game_code, save_path};
use store::{Files, Store};
use web_time::Instant;

/// The built-in BIOS, used without `system.bios`: the Cult-of-GBA BIOS, an open-source
/// replacement (MIT). Its licence travels with it (`--licenses`).
const BUILT_IN_BIOS: &[u8] = include_bytes!("../../gba-core/tests/bios/cult-of-gba-bios.bin");
const BUILT_IN_BIOS_LICENSE: &str = include_str!("../../gba-core/tests/bios/LICENSE-cult-of-gba-bios");

const USAGE: &str = "usage: gba-frontend <rom> [--config <file>]
       gba-frontend --write-config [--config <file>]
       gba-frontend --licenses";

/// What the command line asks for.
#[derive(Debug, PartialEq)]
enum Command {
    Run { rom: PathBuf, config: Option<PathBuf> },
    WriteConfig { config: Option<PathBuf> },
    Licenses,
}

fn parse_args(args: &[String]) -> Result<Command, String> {
    let mut rom = None;
    let mut config = None;
    let mut write_config = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--config" => config = Some(PathBuf::from(args.next().ok_or("--config needs a file")?)),
            "--write-config" => write_config = true,
            "--licenses" => return Ok(Command::Licenses),
            flag if flag.starts_with("--") => return Err(format!("unknown option {flag}")),
            path if rom.is_none() => rom = Some(PathBuf::from(path)),
            extra => return Err(format!("unexpected argument {extra}")),
        }
    }
    match (write_config, rom) {
        (true, None) => Ok(Command::WriteConfig { config }),
        (true, Some(_)) => Err("--write-config takes no ROM".into()),
        (false, Some(rom)) => Ok(Command::Run { rom, config }),
        (false, None) => Err("no ROM given".into()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = parse_args(&args).and_then(|command| match command {
        Command::Licenses => {
            println!("The built-in BIOS is the Cult-of-GBA BIOS (https://github.com/Cult-of-GBA/BIOS):\n\n{BUILT_IN_BIOS_LICENSE}");
            Ok(())
        }
        Command::WriteConfig { config } => write_config(&Files, config),
        Command::Run { rom, config } => run(&rom, config),
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}\n\n{USAGE}");
            ExitCode::FAILURE
        }
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// The configuration file: `--config`'s, else the default place.
fn config_path(given: Option<PathBuf>) -> Result<PathBuf, String> {
    given
        .or_else(|| config::default_path(std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).as_deref(), home().as_deref()))
        .ok_or_else(|| "no --config given, and neither XDG_CONFIG_HOME nor HOME is set".into())
}

/// Write the default configuration to `given` (or the default place), unless one is there.
fn write_config(store: &dyn Store, given: Option<PathBuf>) -> Result<(), String> {
    let path = config_path(given)?;
    if store.load(&path)?.is_some() {
        return Err(format!("{} already exists; not overwriting it", path.display()));
    }
    store.save(&path, Config::default_file().as_bytes())?;
    println!("wrote {}", path.display());
    Ok(())
}

/// What's stored under `key`, as text, or `None` if nothing is.
fn load_text(store: &dyn Store, key: &Path) -> Result<Option<String>, String> {
    let Some(bytes) = store.load(key)? else { return Ok(None) };
    String::from_utf8(bytes).map(Some).map_err(|_| format!("{} isn't text (UTF-8)", key.display()))
}

/// Load the configuration, and say where it is (the games' overrides are beside it): a file
/// given with `--config` must exist; the default one may not (then everything is at its default).
fn load_config(store: &dyn Store, given: Option<PathBuf>) -> Result<(Config, PathBuf), String> {
    let required = given.is_some();
    let path = config_path(given)?;
    match load_text(store, &path)? {
        Some(text) => {
            println!("config: {}", path.display());
            let config = Config::parse(&text).map_err(|error| format!("{}: {error}", path.display()))?;
            Ok((config, path))
        }
        None if required => Err(format!("{} doesn't exist", path.display())),
        None => {
            println!("config: none at {}; using the defaults (--write-config writes them there)", path.display());
            Ok((Config::default(), path))
        }
    }
}

/// Load the games' overrides beside the configuration file at `config`. None there: none.
fn load_games(store: &dyn Store, config: &Path) -> Result<Games, String> {
    let path = games::path(config);
    match load_text(store, &path)? {
        Some(text) => Games::parse(&text).map_err(|error| format!("{}: {error}", path.display())),
        None => Ok(Games::default()),
    }
}

fn read(path: &Path, what: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|error| format!("couldn't read the {what} {}: {error}", path.display()))
}

fn run(rom_path: &Path, config: Option<PathBuf>) -> Result<(), String> {
    let store = Files;
    let (config, config_path) = load_config(&store, config)?;
    let games = load_games(&store, &config_path)?;
    let rom = read(rom_path, "ROM")?;
    let code = game_code(&rom);
    let game = games.game(code.as_deref());

    let bios = match &config.system.bios {
        Some(path) => {
            println!("BIOS: {}", path.display());
            read(path, "BIOS")?
        }
        None => {
            println!("BIOS: built in (Cult-of-GBA; --licenses)");
            BUILT_IN_BIOS.to_vec()
        }
    };

    let mut cartridge = Cartridge::new(rom);
    if let Some(backup_type) = game.backup_type {
        cartridge = cartridge.with_backup_type(backup_type);
    }
    let save_path = save_path(rom_path, config.saves.directory.as_deref());
    if let Some(save) = store.load(&save_path)? {
        cartridge = cartridge.with_save(&save);
    }
    println!("game: {}, save: {:?} at {}", code.as_deref().unwrap_or("(no code)"), cartridge.backup_type(), save_path.display());

    let gba = if config.system.skip_boot { Gba::with_bios(cartridge, &bios) } else { Gba::boot(cartridge, &bios) };
    let emulator = Emulator {
        gba,
        bindings: config.input.buttons.bindings(),
        allow_opposite: config.input.allow_opposite_directions,
        pacing: config.video.pacing,
        scale: config.video.scale,
        save_path,
        store: Box::new(store),
        save_timer: app::save_timer(config.saves.write_after_ms),
        started: Instant::now(),
        frames: 0,
        texture: None,
    };
    let title = rom_path.file_name().map_or("gba-redux".into(), |name| name.to_string_lossy().into_owned());
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title(title).with_inner_size(app::window_size(config.video.scale)),
        ..Default::default()
    };
    eframe::run_native("gba-redux", options, Box::new(|_| Ok(Box::new(emulator)))).map_err(|error| format!("window: {error}"))
}

#[cfg(test)]
mod tests;
