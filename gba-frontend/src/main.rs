//! The GBA frontend: `gba-frontend <rom> [--config <file>]`. Everything else is in the
//! configuration file (`config.rs`); `--write-config` writes one with every default, and
//! `--licenses` shows the built-in BIOS's licence.

mod app;
mod audio;
mod config;
mod games;
mod keys;
mod rtc;
mod session;
mod store;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Parser;
use eframe::egui;
use gba_core::{Cartridge, Gba, crc32};

use app::Emulator;
use config::Config;
use games::Games;
use session::{game_code, replay_path, save_path, screenshot_path, state_path, timeline_path};
use store::{Files, Store};
use web_time::Instant;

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

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = if cli.licenses {
        println!("The built-in BIOS is the Cult-of-GBA BIOS (https://github.com/Cult-of-GBA/BIOS):\n\n{}", gba_core::BUILT_IN_BIOS_LICENSE);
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
            gba_core::BUILT_IN_BIOS.to_vec()
        }
    };

    let mut cartridge = Cartridge::new(rom);
    if let Some(backup_type) = game.backup_type {
        cartridge = cartridge.with_backup_type(backup_type);
    }
    let save_path = save_path(rom_path, config.saves.directory.as_deref());
    let replay_path = replay_path(rom_path, config.saves.directory.as_deref());
    let state_path = state_path(rom_path, config.saves.directory.as_deref());
    let screenshot_path = screenshot_path(rom_path, config.saves.directory.as_deref());
    let timeline_path = timeline_path(rom_path, config.saves.directory.as_deref());
    if let Some(save) = store.load(&save_path)? {
        cartridge = cartridge.with_save(&save);
    }
    println!("game: {}, save: {:?} at {}", code.as_deref().unwrap_or("(no code)"), cartridge.backup_type(), save_path.display());

    // The RTC, if this game has one: frozen between sessions, so the clock resumes at what it
    // read last time; the user can edit `<rom>.clock` to set it.
    let rtc_path = rtc::path(rom_path, config.saves.directory.as_deref());
    let rtc_path = match game.rtc {
        Some(true) => {
            let rtc = rtc::load(&store, &rtc_path)?.unwrap_or_default();
            let (start, settings) = rtc.parts();
            cartridge = cartridge.with_rtc(start, settings);
            println!("RTC: {}", rtc_path.display());
            Some(rtc_path)
        }
        _ => None,
    };

    let mut gba = if config.system.skip_boot { Gba::with_bios(cartridge, &bios) } else { Gba::boot(cartridge, &bios) };
    if config.debug.on {
        gba.enable_timeline(config.debug.capacity());
        println!("timeline: on");
    }
    // Sound: the core queues mixed samples, the sink resamples and plays them.
    let audio = {
        let consumer = gba.enable_audio(audio::QUEUE);
        match audio::Audio::start(consumer, gba.audio_rate(), gba.audio_bias(), config.audio.volume) {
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
    let emulator = Emulator {
        gba,
        audio,
        volume: config.audio.volume,
        config: config.clone(),
        config_path: config_path.clone(),
        bindings: config.input.buttons.bindings(),
        hotkeys: config.input.hotkeys.clone(),
        allow_opposite: config.input.allow_opposite_directions,
        pacing: config.video.pacing,
        fast_forward: config.video.fast_forward,
        scale: config.video.scale,
        fullscreen: config.video.fullscreen,
        save_path,
        rtc_path,
        store: Box::new(store),
        save_timer: app::save_timer(config.saves.write_after_ms),
        screenshot_path,
        controls: app::Controls::default(),
        notice: None,
        remap: app::Remap::default(),
        menu_actions: Vec::new(),
        recording: None,
        rom_crc32,
        game_code: code,
        replay_path,
        state_path,
        timeline_path,
        timeline_capacity: config.debug.capacity(),
        started: Instant::now(),
        frames: 0,
        texture: None,
    };
    let title = rom_path.file_name().map_or("gba-redux".into(), |name| name.to_string_lossy().into_owned());
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title(title).with_inner_size(app::window_size(config.video.scale)).with_fullscreen(config.video.fullscreen),
        ..Default::default()
    };
    eframe::run_native("gba-redux", options, Box::new(|_| Ok(Box::new(emulator)))).map_err(|error| format!("window: {error}"))
}

#[cfg(test)]
mod tests;
