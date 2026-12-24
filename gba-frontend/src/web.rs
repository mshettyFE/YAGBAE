//! The browser entry: the same `Emulator` `App`, run in a canvas by `eframe`'s `WebRunner`.
//! Gives a browser `Store` and a session to start 

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

use crate::app::{Emulator, PendingRom, Setup};
use crate::config::Config;
use crate::games::Games;
use crate::session::{Build, Device, Paths, device_override, game_code};
use crate::store::Store;

/// The browser's store: in memory for now 
#[derive(Default)]
struct Memory(RefCell<HashMap<PathBuf, Vec<u8>>>);

impl Store for Memory {
    fn load(&self, key: &Path) -> Result<Option<Vec<u8>>, String> {
        Ok(self.0.borrow().get(key).cloned())
    }

    fn save(&self, key: &Path, bytes: &[u8]) -> Result<(), String> {
        self.0.borrow_mut().insert(key.to_path_buf(), bytes.to_vec());
        Ok(())
    }
}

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
        // glow (plain WebGL), not wgpu's WebGL fallback: the latter hard-crashes Firefox on
        // this build. Native keeps the wgpu default.
        let options = eframe::WebOptions { renderer: eframe::Renderer::Glow, ..Default::default() };
        let pending = self.pending.clone();
        self.runner.start(canvas, options, Box::new(move |_cc| {
            let mut emulator = emulator();
            emulator.web_rom = Some(pending.clone());
            Ok(Box::new(emulator))
        })).await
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

/// A session to show before a ROM is opened: the built-in BIOS, a placeholder cartridge, and the
/// browser store. The real ROM arrives as a dropped/picked file (`open_rom`).
fn emulator() -> Emulator {
    let config = Config::web_default();
    let rom = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../gba-core/tests/roms/ppu-hello.gba")).to_vec();
    let build = Build { rom: rom.clone(), bios: gba_core::BUILT_IN_BIOS.to_vec(), skip_boot: true, backup_type: None, rtc: false };
    Emulator::new(Setup {
        gba: build.console(None, None),
        device: device(),
        web: true,
        audio: None,
        config,
        config_path: PathBuf::from("config.toml"),
        store: Box::<Memory>::default(),
        paths: Paths::new(Path::new("game.gba"), None, false),
        build,
        rom_crc32: gba_core::crc32(&rom),
        game_code: game_code(&rom),
        games: Games::default(),
        rom_dialog: None,
    })
}
