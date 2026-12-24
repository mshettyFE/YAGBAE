//! The browser entry: the same `Emulator` `App`, run in a canvas by `eframe`'s `WebRunner`.
//! Gives a browser `Store` (IndexedDB, hydrated at start) and a session to start.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

use crate::app::{Emulator, PendingRom, Setup};
use crate::config::Config;
use crate::games::Games;
use crate::session::{Build, Device, Paths, device_override, game_code};
use crate::store::{Store, WebStore};

/// The handle JavaScript uses to start the app: `new WebHandle().start(canvas)`.
#[wasm_bindgen]
pub struct WebHandle {
    runner: eframe::WebRunner,
    /// ROMs the JS picker hands over, opened by the app on its next `logic`.
    pending: PendingRom,
}

#[wasm_bindgen]
impl WebHandle {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        // Send `log` to the browser console, and catch panics.
        eframe::WebLogger::init(log::LevelFilter::Debug).ok();
        Self { runner: eframe::WebRunner::new(), pending: Default::default() }
    }

    /// Start the app on `canvas`. Call once, from JavaScript (after a user gesture, for audio).
    #[wasm_bindgen]
    pub async fn start(&self, canvas: HtmlCanvasElement) -> Result<(), JsValue> {
        // Hydrate browser storage before the app is built: `Store` is synchronous, so the app
        // reads its files from memory (written back in the background).
        let files = crate::store::hydrate().await;
        // glow (plain WebGL), not wgpu's WebGL fallback: the latter hard-crashes Firefox on
        // this build. Native keeps the wgpu default.
        let options = eframe::WebOptions { renderer: eframe::Renderer::Glow, ..Default::default() };
        let pending = self.pending.clone();
        self.runner
            .start(
                canvas,
                options,
                Box::new(move |_cc| {
                    let mut emulator = emulator(&files);
                    emulator.web_rom = Some(pending.clone());
                    Ok(Box::new(emulator))
                }),
            )
            .await
    }

    /// JavaScript hands the picked ROM here (its bytes and name). The app opens it on its next
    /// `logic`; the browser's picker is asynchronous, so it can't call the app directly.
    #[wasm_bindgen]
    pub fn open_rom(&self, name: String, bytes: Vec<u8>) {
        *self.pending.borrow_mut() = Some((name, bytes));
    }

    /// Shut the app down and free the canvas.
    pub fn destroy(&self) {
        self.runner.destroy();
    }
}

/// Whether this is a touch device: a coarse pointer (`matchMedia`) or any touch points. Cheap
/// enough to compute on the fly; never stored. A trackpad is a fine pointer, so a touchscreen
/// laptop stays `Desktop`. A `?touch` URL override (below) wins, for testing on a desktop.
fn device() -> Device {
    let Some(window) = web_sys::window() else { return Device::Desktop };
    if let Some(forced) = window.location().search().ok().and_then(|search| device_override(&search)) {
        return forced;
    }
    let coarse = window.match_media("(pointer: coarse)").ok().flatten().is_some_and(|query| query.matches());
    let touch = window.navigator().max_touch_points() > 0;
    if coarse || touch { Device::Touch } else { Device::Desktop }
}

/// A stored file's text, or `None` (missing, or not UTF-8).
fn text(store: &WebStore, key: &Path) -> Option<String> {
    store.load(key).ok().flatten().and_then(|bytes| String::from_utf8(bytes).ok())
}

/// A session to start with: the browser store, the configuration and per-game overrides read from
/// it, the built-in BIOS, and a tiny placeholder ROM. `main.js` swaps in `default.gba` (fetched)
/// or a picked ROM; with neither, the placeholder runs.
fn emulator(files: &Rc<RefCell<HashMap<String, Vec<u8>>>>) -> Emulator {
    let store = WebStore::new(files.clone());
    let config_path = PathBuf::from("config.toml");
    let config = match text(&store, &config_path) {
        Some(text) => Config::parse_web(&text).unwrap_or_else(|error| {
            log::error!("config: {error}; using the defaults");
            Config::web_default()
        }),
        None => Config::web_default(),
    };
    let games = match text(&store, &crate::games::path(&config_path)) {
        Some(text) => Games::parse(&text).unwrap_or_else(|error| {
            log::error!("games: {error}; using none");
            Games::default()
        }),
        None => Games::default(),
    };

    // A real (tiny) placeholder, not an empty ROM: with `skip_boot`, an empty Game Pak reads open
    // bus and the CPU executes into the BIOS.
    let rom = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../yagbae-core/tests/roms/ppu-hello.gba")).to_vec();
    let build = Build { rom: rom.clone(), bios: yagbae_core::BUILT_IN_BIOS.to_vec(), skip_boot: true, backup_type: None, rtc: false };
    Emulator::new(Setup {
        gba: build.console(None, None),
        device: device(),
        web: true,
        audio: None,
        config,
        config_path,
        store: Box::new(store),
        paths: Paths::new(Path::new("game.gba"), None, false),
        build,
        rom_crc32: yagbae_core::crc32(&rom),
        game_code: game_code(&rom),
        games,
        rom_dialog: None,
    })
}
