//! The window: runs the console at its pace, shows its frames scaled, feeds it the keyboard, and
//! writes its save. The decisions are in `session`; this is the glue to eframe.

use std::path::PathBuf;
use std::time::Duration;

use web_time::Instant;

use eframe::egui::{self, Color32, Rect, TextureHandle, TextureOptions, pos2, vec2};
use gba_core::state::{Button, Keys};
use gba_core::{Gba, SCREEN_HEIGHT, SCREEN_WIDTH};

use crate::config::Pacing;
use crate::rtc;
use crate::session::{Recording, SaveTimer, frames_due, image, keys_held};
use crate::store::Store;

/// The window's size when the config asks for "the largest that fits" (scale 0).
pub const DEFAULT_WINDOW_SCALE: u32 = 3;
const SCREEN: [f32; 2] = [SCREEN_WIDTH as f32, SCREEN_HEIGHT as f32];
/// Starts or writes a replay. A fixed key stands in until the action/hotkey system
///  names actions.
const REPLAY_KEY: egui::Key = egui::Key::F7;

pub struct Emulator {
    pub gba: Gba,
    pub bindings: [(egui::Key, Button); 10],
    pub allow_opposite: bool,
    pub pacing: Pacing,
    /// 0: the largest that fits.
    pub scale: u32,
    pub save_path: PathBuf,
    /// The RTC file, if this game has a clock; `None` otherwise.
    pub rtc_path: Option<PathBuf>,
    /// Where the save is written (files, natively).
    pub store: Box<dyn Store>,
    pub save_timer: SaveTimer,
    /// The replay being recorded, if "turn on replay" was pressed (pressed again, the pair is
    /// written).
    pub recording: Option<Recording>,
    /// The loaded ROM's identity, for a replay's header: its CRC-32 and game code.
    pub rom_crc32: u32,
    pub game_code: Option<String>,
    /// Where a replay and its paired start state go.
    pub replay_path: PathBuf,
    pub state_path: PathBuf,
    /// When emulation started, and the frames counted since (run, or given up on).
    pub started: Instant,
    pub frames: u64,
    pub texture: Option<TextureHandle>,
}

impl Emulator {
    /// Write the save file, if the console has a backup. Errors are reported, not fatal: the
    /// game goes on, and the next change tries again.
    fn write_save(&self) {
        let Some(save) = self.gba.save() else { return };
        if let Err(error) = self.store.save(&self.save_path, save) {
            eprintln!("{error}");
        }
    }

    /// Write the RTC file, if this game has one: the clock's current time (it is frozen between
    /// sessions, so this is what it resumes at) and its control bits. Errors are reported, not
    /// fatal, like the save.
    fn write_rtc(&self) {
        let Some(path) = &self.rtc_path else { return };
        let (Some(settings), Some(time)) = (self.gba.rtc_settings(), self.gba.rtc_now()) else { return };
        let rtc = rtc::Rtc { time, control: settings.control, weekday_offset: settings.weekday_offset };
        if let Err(error) = rtc::save(&*self.store, path, rtc) {
            eprintln!("{error}");
        }
    }

    /// The scale to draw at in physical pixels, for `available` points at `pixels_per_point`.
    fn scale_px(&self, available: egui::Vec2, pixels_per_point: f32) -> f32 {
        if self.scale > 0 {
            return self.scale as f32;
        }
        let fit = (available.x * pixels_per_point / SCREEN[0]).min(available.y * pixels_per_point / SCREEN[1]);
        fit.floor().max(1.0)
    }

    /// "Turn on replay": capture the start state and open the log at the current cycle. Pressed
    /// again, write the pair (`<rom>.replay` and `<rom>.state`).
    fn toggle_replay(&mut self, held: Keys) {
        match self.recording.take() {
            Some(mut recording) => {
                recording.stop(self.gba.cycles());
                if let Err(error) = self.store.save(&self.replay_path, recording.file().as_bytes()) {
                    eprintln!("{error}");
                }
                if let Err(error) = self.store.save(&self.state_path, recording.state()) {
                    eprintln!("{error}");
                }
                println!("replay: {} + {}", self.replay_path.display(), self.state_path.display());
            }
            None => {
                let state = self.gba.save_state();
                self.recording = Some(Recording::start(self.rom_crc32, self.game_code.clone(), state, self.gba.cycles(), held));
                println!("recording; {} again writes the replay", REPLAY_KEY.name());
            }
        }
    }
}

impl eframe::App for Emulator {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let held = ctx.input(|input| keys_held(&self.bindings, |key| input.key_down(key), self.allow_opposite));
        self.gba.set_keys(held);

        // "Turn on replay", on the key's falling edge (not its repeats).
        let replay_pressed = ctx.input(|input| {
            input.events.iter().any(|event| matches!(event, egui::Event::Key { key: REPLAY_KEY, pressed: true, repeat: false, .. }))
        });
        if replay_pressed {
            self.toggle_replay(held);
        }
        if let Some(recording) = &mut self.recording {
            recording.keys(self.gba.cycles(), held);
        }

        let run = match self.pacing {
            Pacing::Timer => {
                let (run, skipped) = frames_due(self.started.elapsed(), self.frames);
                self.frames += run + skipped;
                run
            }
            Pacing::Vsync => 1,
        };
        for _ in 0..run {
            self.gba.run_frame();
        }
        if run > 0 {
            let picture = image(self.gba.frame());
            match &mut self.texture {
                Some(texture) => texture.set(picture, TextureOptions::NEAREST),
                None => self.texture = Some(ctx.load_texture("screen", picture, TextureOptions::NEAREST)),
            }
        }

        let now = self.started.elapsed();
        if self.save_timer.update(self.gba.save_changed(), now) {
            self.write_save();
            self.write_rtc();
        }
        ctx.request_repaint();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let area = ui.max_rect();
        ui.painter().rect_filled(area, 0.0, Color32::BLACK);
        let Some(texture) = &self.texture else { return };
        let pixels_per_point = ui.ctx().pixels_per_point();
        let scale = self.scale_px(area.size(), pixels_per_point);
        let size = vec2(SCREEN[0], SCREEN[1]) * scale / pixels_per_point;
        let screen = Rect::from_center_size(area.center(), size);
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        ui.painter().image(texture.id(), screen, whole, Color32::WHITE);
    }

    /// On shutdown: keep the clock's time, so the RTC resumes where it left off (the save is
    /// deliberately not written on exit).
    fn on_exit(&mut self) {
        self.write_rtc();
    }
}

/// The window's starting size, in points.
pub fn window_size(scale: u32) -> [f32; 2] {
    let scale = if scale == 0 { DEFAULT_WINDOW_SCALE } else { scale } as f32;
    [SCREEN[0] * scale, SCREEN[1] * scale]
}

/// The save timer for `write_after_ms`.
pub fn save_timer(write_after_ms: u64) -> SaveTimer {
    SaveTimer::new(Duration::from_millis(write_after_ms))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Pacing;
    use crate::keys::ButtonKeys;
    use crate::store::Files;
    use gba_core::crc32;

    const B_SELF: u32 = 0xEAFF_FFFE; // b .

    fn emulator(dir: &std::path::Path) -> Emulator {
        Emulator {
            gba: Gba::new(B_SELF.to_le_bytes().to_vec()),
            bindings: ButtonKeys::default().bindings(),
            allow_opposite: false,
            pacing: Pacing::Timer,
            scale: 1,
            save_path: dir.join("game.sav"),
            rtc_path: None,
            store: Box::new(Files),
            save_timer: save_timer(1000),
            recording: None,
            rom_crc32: 0x1234_5678,
            game_code: Some("TEST".into()),
            replay_path: dir.join("game.replay"),
            state_path: dir.join("game.state"),
            started: Instant::now(),
            frames: 0,
            texture: None,
        }
    }

    /// "Turn on replay", then off: the state is captured and both files are written, and the
    /// header's `state crc32=` matches the state beside it.
    #[test]
    fn toggling_replay_writes_a_pair() {
        let dir = std::env::temp_dir().join(format!("gba-frontend-replay-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut emulator = emulator(&dir);

        let cycle = emulator.gba.cycles();
        emulator.toggle_replay(Keys::default());
        assert!(emulator.recording.is_some(), "the start state was captured and the log opened");
        emulator.toggle_replay(Keys::default());
        assert!(emulator.recording.is_none(), "turning it off clears the recording");

        let replay = std::fs::read_to_string(&emulator.replay_path).unwrap();
        let state = std::fs::read(&emulator.state_path).unwrap();
        assert!(replay.starts_with("rom crc32=12345678 code=TEST\n"), "{replay}");
        assert!(replay.contains(&format!("state crc32={:08x}", crc32(&state))), "the header names the state beside it: {replay}");
        assert!(replay.ends_with(&format!("---\n{cycle} -")), "the log starts at the captured cycle: {replay}");
        std::fs::remove_dir_all(&dir).ok();
    }
}
