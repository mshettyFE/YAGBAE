//! The native entry: the command line (`yagbae-frontend <rom> [--config <file>]`), `std::fs` for the
//! ROM and BIOS, `cpal` audio, and `eframe::run_native`. Everything else is in the shared
//! library; the browser entry (`web`, wasm) stands in for this.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Parser;
use eframe::egui;
use yagbae_core::crc32;

use crate::app::{Emulator, Setup};
use crate::config::{Config, Platform};
use crate::games::Games;
use crate::session::{Build, Device, Paths, game_code};
use crate::store::{Files, Store};

/// Play a Game Boy Advance game.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// The ROM to run.
    #[arg(required_unless_present_any = ["write_config", "licenses"])]
    rom: Option<PathBuf>,

    /// The configuration file.
    #[arg(long, value_name = "FILE")]
    config: Option<PathBuf>,

    /// Write a default configuration file and exit.
    #[arg(long, conflicts_with = "rom")]
    write_config: bool,

    /// Show the built-in BIOS's licence and exit.
    #[arg(long, conflicts_with_all = ["rom", "write_config"])]
    licenses: bool,
}

/// Run the native frontend: parse the command line, then play, write a config, or print the
/// built-in BIOS's licence.
pub fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = if cli.licenses {
        println!("The built-in BIOS is the Cult-of-GBA BIOS (https://github.com/Cult-of-GBA/BIOS):\n\n{}", yagbae_core::BUILT_IN_BIOS_LICENSE);
        Ok(())
    } else if cli.write_config {
        write_config(&Files, cli.config)
    } else {
        run(cli.rom.as_ref().expect("clap requires a ROM"), cli.config)
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// The path in environment variable `name`, if it's set and not empty.
fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from)
}

/// The host platform, for `config::default_path`'s per-OS convention.
fn platform() -> Platform {
    if cfg!(target_os = "windows") {
        Platform::Windows
    } else if cfg!(target_os = "macos") {
        Platform::Macos
    } else {
        Platform::Linux
    }
}

/// The configuration file: `--config`'s, else the default place.
fn config_path(given: Option<PathBuf>) -> Result<PathBuf, String> {
    given
        .or_else(|| {
            crate::config::default_path(
                platform(),
                env_path("XDG_CONFIG_HOME").as_deref(),
                env_path("APPDATA").as_deref(),
                env_path("HOME").as_deref(),
            )
        })
        .ok_or_else(|| "no --config given, and no configuration directory (XDG_CONFIG_HOME, APPDATA or HOME) is set".into())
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
    let path = crate::games::path(config);
    match load_text(store, &path)? {
        Some(text) => Games::parse(&text).map_err(|error| format!("{}: {error}", path.display())),
        None => Ok(Games::default()),
    }
}

fn read(path: &Path, what: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|error| format!("couldn't read the {what} {}: {error}", path.display()))
}

/// The native "Open ROM" picker: a file dialog, then the chosen ROM's bytes. `Ok(None)` when the
/// user cancels; an unreadable file is an error to show.
fn rom_dialog() -> Result<Option<(PathBuf, Vec<u8>)>, String> {
    let Some(path) = rfd::FileDialog::new().add_filter("Game Boy Advance ROM", &["gba", "agb", "bin"]).pick_file() else {
        return Ok(None);
    };
    let bytes = std::fs::read(&path).map_err(|error| format!("couldn't read {}: {error}", path.display()))?;
    Ok(Some((path, bytes)))
}

fn run(rom_path: &Path, config: Option<PathBuf>) -> Result<(), String> {
    let store = Files;
    let (config, config_path) = load_config(&store, config)?;
    let games = load_games(&store, &config_path)?;
    let rom = read(rom_path, "ROM")?;
    let rom_crc32 = crc32(&rom);
    let code = game_code(&rom);
    let game = games.game(code.as_deref());

    let bios = match &config.system.bios {
        Some(path) => {
            println!("BIOS: {}", path.display());
            read(path, "BIOS")?
        }
        None => {
            println!("BIOS: built in (Cult-of-GBA; --licenses)");
            yagbae_core::BUILT_IN_BIOS.to_vec()
        }
    };

    let build = Build {
        rom,
        bios,
        skip_boot: config.system.skip_boot,
        backup_type: game.backup_type,
        rtc: game.rtc == Some(true),
    };
    let paths = Paths::new(rom_path, config.saves.directory.as_deref(), build.rtc);
    let save = store.load(&paths.save)?;
    // The RTC, if this game has one: frozen between sessions, so the clock resumes at what it
    // read last time; the user can edit `<rom>.clock` to set it.
    let rtc = match &paths.rtc {
        Some(rtc_path) => {
            let rtc = crate::rtc::load(&store, rtc_path)?.unwrap_or_default();
            println!("RTC: {}", rtc_path.display());
            Some(rtc.parts())
        }
        None => None,
    };
    let mut gba = build.console(save.as_deref(), rtc);
    println!("game: {}, save: {:?} at {}", code.as_deref().unwrap_or("(no code)"), gba.backup_state().kind, paths.save.display());
    if config.debug.on {
        gba.enable_timeline(config.debug.capacity());
        println!("timeline: on");
    }
    // Sound: the core queues mixed samples, the sink resamples and plays them.
    let audio = {
        let consumer = gba.enable_audio(crate::audio::QUEUE);
        match crate::audio::Audio::start(consumer, gba.audio_rate(), gba.audio_bias(), config.audio.volume) {
            Ok(audio) => {
                println!("audio: on");
                Some(audio)
            }
            Err(error) => {
                eprintln!("audio: {error}; running without sound");
                gba.disable_audio();
                None
            }
        }
    };
    let emulator = Emulator::new(Setup {
        gba,
        device: Device::Desktop,
        web: false,
        audio,
        config,
        config_path,
        store: Box::new(store),
        paths,
        build,
        rom_crc32,
        game_code: code,
        games,
        rom_dialog: Some(rom_dialog),
    });
    let title = rom_path.file_name().map_or("YAGBAE".into(), |name| name.to_string_lossy().into_owned());
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title(title).with_inner_size(crate::app::window_size(emulator.scale)).with_fullscreen(emulator.fullscreen),
        ..Default::default()
    };
    eframe::run_native("YAGBAE", options, Box::new(|_| Ok(Box::new(emulator)))).map_err(|error| format!("window: {error}"))
}

#[cfg(test)]
mod tests;
