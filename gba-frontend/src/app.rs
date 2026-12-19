//! The window: runs the console at its pace, shows its frames scaled, feeds it the keyboard, and
//! writes its save. The decisions are in `session`; this is the glue to eframe.

use std::path::PathBuf;
use std::time::Duration;

use web_time::Instant;

use eframe::egui::{self, Color32, Rect, TextureHandle, TextureOptions, pos2, vec2};
use gba_core::state::Button;
use gba_core::{Gba, SCREEN_HEIGHT, SCREEN_WIDTH};

use crate::config::Pacing;
use crate::rtc;
use crate::session::{SaveTimer, frames_due, image, keys_held};
use crate::store::Store;

/// The window's size when the config asks for "the largest that fits" (scale 0).
pub const DEFAULT_WINDOW_SCALE: u32 = 3;
const SCREEN: [f32; 2] = [SCREEN_WIDTH as f32, SCREEN_HEIGHT as f32];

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
}

impl eframe::App for Emulator {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let held = ctx.input(|input| keys_held(&self.bindings, |key| input.key_down(key), self.allow_opposite));
        self.gba.set_keys(held);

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
