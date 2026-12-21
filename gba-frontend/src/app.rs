//! The window: runs the console at its pace, shows its frames scaled, feeds it the keyboard, and
//! writes its save. The decisions are in `session`; this is the glue to eframe.

use std::path::PathBuf;
use std::time::Duration;

use web_time::Instant;

use eframe::egui::{self, Color32, Rect, TextureHandle, TextureOptions, pos2, vec2};
use gba_core::state::{Button, Keys};
use gba_core::{Gba, SCREEN_HEIGHT, SCREEN_WIDTH};

use crate::audio::Audio;
use crate::config::{Config, Pacing};
use crate::keys::{Action, ActionKind, Hotkeys};
use crate::rtc;
use crate::session::{Recording, SaveTimer, frames_due, image, keys_held, png, state_slot_path};
use crate::store::Store;

/// The window's size when the config asks for "the largest that fits" (scale 0).
pub const DEFAULT_WINDOW_SCALE: u32 = 3;
const SCREEN: [f32; 2] = [SCREEN_WIDTH as f32, SCREEN_HEIGHT as f32];
/// One step of volume up/down (percent).
const VOLUME_STEP: u8 = 10;

/// The flags the toggle actions flip, and the pause.
/// Hold flags are per-update, not kept here.
#[derive(Clone, Copy, Debug, Default)]
pub struct Controls {
    pub paused: bool,
    pub fast_forward_toggle: bool,
    /// The FPS / audio-health overlay (F10).
    pub overlay: bool,
    /// Muted (`mute`); the volume itself is kept, so unmuting restores it.
    pub muted: bool,
}

/// What this update's actions ask for, besides their own side effects.
#[derive(Clone, Copy, Debug, Default)]
struct Demands {
    /// Run one frame (a frame advance while paused).
    advance: bool,
    /// Fast-forward's chord is held.
    fast_forward_held: bool,
}

pub struct Emulator {
    pub gba: Gba,
    pub bindings: [(egui::Key, Button); 10],
    pub hotkeys: Hotkeys,
    pub allow_opposite: bool,
    pub pacing: Pacing,
    /// The fast-forward multiple (`video.fast_forward`).
    pub fast_forward: u32,
    /// 0: the largest that fits.
    pub scale: u32,
    /// Fullscreen now; the `fullscreen` action flips it. The picture fits the screen while set.
    pub fullscreen: bool,
    pub save_path: PathBuf,
    /// The RTC file, if this game has a clock; `None` otherwise.
    pub rtc_path: Option<PathBuf>,
    /// Where the save is written (files, natively).
    pub store: Box<dyn Store>,
    /// The playing audio stream, if one started (`None` without an output device).
    pub audio: Option<Audio>,
    /// The output volume, 0-100 (%), while not muted (`config.audio.volume` at start).
    pub volume: u8,
    /// The configuration, and where a setting changed at run time is written back.
    pub config: Config,
    pub config_path: PathBuf,
    pub save_timer: SaveTimer,
    /// Where a screenshot goes: `<rom name>.png`.
    pub screenshot_path: PathBuf,
    /// The toggled settings, and the hold flags for this update.
    pub controls: Controls,
    /// Menu items clicked in `ui`, applied at the start of the next `logic` (so a frame advance
    /// still runs through the frame loop).
    pub menu_actions: Vec<Action>,
    /// The replay being recorded, if "turn on replay" was pressed (pressed again, the pair is
    /// written).
    pub recording: Option<Recording>,
    /// The loaded ROM's identity, for a replay's header: its CRC-32 and game code.
    pub rom_crc32: u32,
    pub game_code: Option<String>,
    /// Where a replay and its paired start state go.
    pub replay_path: PathBuf,
    pub state_path: PathBuf,
    /// Where a timeline dump goes: `<rom name>.timeline`.
    pub timeline_path: PathBuf,
    /// The ring sizes the timeline is enabled with (`[debug.timeline]`).
    pub timeline_capacity: gba_core::trace::TimelineCapacity,
    /// When emulation started, and the frames counted since (run, or given up on).
    pub started: Instant,
    pub frames: u64,
    pub texture: Option<TextureHandle>,
}

impl Emulator {
    /// The effective output volume (mute included) to the sink, if there is one.
    fn apply_volume(&self) {
        if let Some(audio) = &self.audio {
            audio.set_volume(if self.controls.muted { 0 } else { self.volume });
        }
    }

    /// Set the output volume (0-100%), apply it, and keep it (`audio.volume`).
    fn set_volume(&mut self, volume: u8) {
        self.volume = volume;
        self.config.audio.volume = volume;
        self.apply_volume();
        self.save_config();
    }

    /// Write the configuration back, so a setting changed at run time survives the session. The
    /// whole file is re-checked first; errors are reported, not fatal, like the save.
    fn save_config(&self) {
        match self.config.checked() {
            Ok(config) => {
                if let Err(error) = self.store.save(&self.config_path, config.file().as_bytes()) {
                    eprintln!("{error}");
                }
            }
            Err(error) => eprintln!("config: {error}; not written"),
        }
    }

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
    /// Fullscreen always fits the screen at the largest integer scale, so a fixed `scale` chosen
    /// for the window doesn't leave the picture small on a monitor.
    fn scale_px(&self, fullscreen: bool, available: egui::Vec2, pixels_per_point: f32) -> f32 {
        let scale = if fullscreen { 0 } else { self.scale };
        if scale > 0 {
            return scale as f32;
        }
        let fit = (available.x * pixels_per_point / SCREEN[0]).min(available.y * pixels_per_point / SCREEN[1]);
        fit.floor().max(1.0)
    }

    /// Turn fullscreen on or off (`eframe`'s viewport command), and keep the setting
    /// (`video.fullscreen`), written back like the volume.
    fn toggle_fullscreen(&mut self, ctx: &egui::Context) {
        self.fullscreen = !self.fullscreen;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
        self.config.video.fullscreen = self.fullscreen;
        self.save_config();
    }

    /// Save slot `slot` (1-9) to `<save>.ss<slot>` (`Gba::save_state`). Errors are reported, not
    /// fatal, like the save file.
    fn save_state(&mut self, slot: u8) {
        let path = state_slot_path(&self.save_path, slot);
        let bytes = self.gba.save_state();
        match self.store.save(&path, &bytes) {
            Ok(()) => println!("state: saved slot {slot} to {}", path.display()),
            Err(error) => eprintln!("{error}"),
        }
    }

    /// Load slot `slot` (1-9) from `<save>.ss<slot>` (`Gba::load_state`), which checks it against
    /// this ROM and BIOS.
    fn load_state(&mut self, slot: u8) {
        let path = state_slot_path(&self.save_path, slot);
        match self.store.load(&path) {
            Ok(Some(bytes)) => match self.gba.load_state(&bytes) {
                Ok(()) => println!("state: loaded slot {slot} from {}", path.display()),
                Err(error) => eprintln!("{error}"),
            },
            Ok(None) => eprintln!("state: no slot {slot} at {}", path.display()),
            Err(error) => eprintln!("{error}"),
        }
    }

    /// The current frame as a PNG beside the save (`screenshot`).
    fn screenshot(&mut self) {
        let bytes = match png(self.gba.frame()) {
            Ok(bytes) => bytes,
            Err(error) => {
                eprintln!("screenshot: {error}");
                return;
            }
        };
        match self.store.save(&self.screenshot_path, &bytes) {
            Ok(()) => println!("screenshot: {}", self.screenshot_path.display()),
            Err(error) => eprintln!("{error}"),
        }
    }

    /// "Turn on replay": capture the start state and open the log at the current cycle. Pressed
    /// again, write the pair (`<rom>.replay` and `<rom>.state`).
    fn toggle_replay(&mut self) {
        match self.recording.take() {
            Some(mut recording) => {
                let end = self.gba.cycles();
                recording.stop(end);
                let log = self.gba.stop_recording().unwrap_or_default();
                if let Err(error) = self.store.save(&self.replay_path, recording.file(&log).as_bytes()) {
                    eprintln!("{error}");
                }
                if let Err(error) = self.store.save(&self.state_path, recording.state()) {
                    eprintln!("{error}");
                }
                println!("replay: wrote {} and {} (to cycle {end})", self.replay_path.display(), self.state_path.display());
            }
            None => {
                let cycle = self.gba.cycles();
                let state = self.gba.save_state();
                self.gba.start_recording();
                let key = self.hotkeys.get(Action::ReplayRecord).map_or_else(|| "the replay action".to_string(), |chord| chord.to_string());
                self.recording = Some(Recording::start(self.rom_crc32, self.game_code.clone(), state));
                println!("replay: recording from cycle {cycle}; {key} again writes {}", self.replay_path.display());
            }
        }
    }

    /// Turn the timeline on (with the configured ring sizes) or off, while running.
    fn toggle_timeline(&mut self) {
        if self.gba.timeline_enabled() {
            self.gba.disable_timeline();
            println!("timeline: off");
        } else {
            self.gba.enable_timeline(self.timeline_capacity);
            println!("timeline: on");
        }
    }

    /// Write the timeline (if on) and the active input recording to files: `<name>.timeline`, and
    /// the `<name>.replay`/`<name>.state` pair when a replay is being recorded.
    fn dump(&self) {
        match self.gba.timeline_dump() {
            Some(timeline) => match self.store.save(&self.timeline_path, timeline.as_bytes()) {
                Ok(()) => println!("timeline: wrote {}", self.timeline_path.display()),
                Err(error) => eprintln!("{error}"),
            },
            None => println!("timeline: off; bind `timeline` and turn it on to record"),
        }
        if let Some(recording) = &self.recording {
            let log = self.gba.recording().cloned().unwrap_or_default();
            if let Err(error) = self.store.save(&self.replay_path, recording.file(&log).as_bytes()) {
                eprintln!("{error}");
            }
            if let Err(error) = self.store.save(&self.state_path, recording.state()) {
                eprintln!("{error}");
            }
            println!("dump: wrote {} and {}", self.replay_path.display(), self.state_path.display());
        }
    }

    /// Fire the press/toggle actions whose chords were pressed, and report what they ask for.
    /// Returns the held GBA buttons, where a button is suppressed when the key it is bound to is
    /// the base of a *held* action chord: the chord does its action, and the game doesn't also
    /// see the button.
    fn dispatch(&mut self, ctx: &egui::Context) -> (Keys, Demands) {
        let bound = self.hotkeys.bindings();
        let (buttons, fired, fast_forward_held) = ctx.input(|input| {
            let (mut suppressed, mut fired, mut fast_forward_held) = (Vec::new(), Vec::new(), false);
            for &(chord, action) in &bound {
                let held = chord.held(input);
                if held {
                    suppressed.push(chord.key);
                }
                let fires = match action.kind() {
                    ActionKind::Hold => false,
                    ActionKind::Press | ActionKind::Toggle => chord.pressed(input),
                    ActionKind::Repeat => chord.repeated(input),
                };
                if fires {
                    fired.push(action);
                }
                if action == Action::FastForward {
                    fast_forward_held = held;
                }
            }
            let buttons = keys_held(&self.bindings, |key| input.key_down(key) && !suppressed.contains(&key), self.allow_opposite);
            (buttons, fired, fast_forward_held)
        });

        let mut demands = Demands { fast_forward_held, ..Demands::default() };
        for action in fired {
            self.apply(ctx, action, &mut demands);
        }
        (buttons, demands)
    }

    /// Apply one action: the hotkeys and the menu bar both go through here, so a menu item does
    /// exactly what its chord does.
    fn apply(&mut self, ctx: &egui::Context, action: Action, demands: &mut Demands) {
        match action {
            Action::Pause => self.controls.paused = !self.controls.paused,
            Action::FastForwardToggle => self.controls.fast_forward_toggle = !self.controls.fast_forward_toggle,
            Action::FrameAdvance => demands.advance = true,
            Action::Fullscreen => self.toggle_fullscreen(ctx),
            Action::Screenshot => self.screenshot(),
            Action::ReplayRecord => self.toggle_replay(),
            Action::TimelineToggle => self.toggle_timeline(),
            Action::Dump => self.dump(),
            Action::Overlay => self.controls.overlay = !self.controls.overlay,
            Action::Mute => {
                self.controls.muted = !self.controls.muted;
                self.apply_volume();
            }
            Action::VolumeUp => {
                self.controls.muted = false;
                self.set_volume((self.volume + VOLUME_STEP).min(100));
            }
            Action::VolumeDown => self.set_volume(self.volume.saturating_sub(VOLUME_STEP)),
            Action::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Action::SaveState(slot) => self.save_state(slot),
            Action::LoadState(slot) => self.load_state(slot),
            Action::FastForward => {}
        }
    }

    /// The toggle states the menu bar shows (its check marks).
    fn menu_state(&self) -> MenuState {
        MenuState {
            paused: self.controls.paused,
            fast_forward: self.controls.fast_forward_toggle,
            fullscreen: self.fullscreen,
            muted: self.controls.muted,
            overlay: self.controls.overlay,
            replay: self.recording.is_some(),
            timeline: self.gba.timeline_enabled(),
        }
    }

    /// The picture, drawn in the central area below the menu bar: the frame scaled and centred
    /// on black, and the health overlay when it's on.
    fn picture(&mut self, ui: &mut egui::Ui) {
        let area = ui.max_rect();
        let Some(texture) = &self.texture else { return };
        let pixels_per_point = ui.ctx().pixels_per_point();
        let scale = self.scale_px(self.fullscreen, area.size(), pixels_per_point);
        let size = vec2(SCREEN[0], SCREEN[1]) * scale / pixels_per_point;
        let screen = Rect::from_center_size(area.center(), size);
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        ui.painter().image(texture.id(), screen, whole, Color32::WHITE);

        // The FPS / audio-health overlay (`F10`): the rate, and the transport's crackle signals.
        if self.controls.overlay {
            let fps = self.frames as f64 / self.started.elapsed().as_secs_f64().max(1e-9);
            let underruns = self.audio.as_ref().map_or(0, Audio::underruns);
            let dropped = self.gba.audio_dropped().unwrap_or(0);
            let volume = if self.controls.muted { "muted".to_string() } else { format!("{}%", self.volume) };
            let text = format!("{fps:.1} fps\nvolume {volume}\nunderruns {underruns}\ndropped {dropped}");
            ui.painter().text(
                area.left_top() + vec2(8.0, 8.0),
                egui::Align2::LEFT_TOP,
                text,
                egui::FontId::monospace(14.0),
                Color32::LIGHT_GREEN,
            );
        }
    }

    /// How many frames to run this update: none while paused (unless a frame advance fired),
    /// otherwise the paced count times the fast-forward multiple.
    fn frames_for(&mut self, fast_forward: bool, advance: bool) -> u64 {
        if self.controls.paused {
            return u64::from(advance);
        }
        let speed = if fast_forward { u64::from(self.fast_forward.max(1)) } else { 1 };
        match self.pacing {
            Pacing::Timer => {
                let (due, skipped) = frames_due(self.started.elapsed(), self.frames);
                self.frames += (due + skipped) * speed;
                due * speed
            }
            Pacing::Vsync => {
                self.frames += speed;
                speed
            }
        }
    }
}

impl eframe::App for Emulator {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let (held, mut demands) = self.dispatch(ctx);
        for action in std::mem::take(&mut self.menu_actions) {
            self.apply(ctx, action, &mut demands);
        }
        self.gba.set_keys(held);

        let fast_forward = self.controls.fast_forward_toggle || demands.fast_forward_held;
        let run = self.frames_for(fast_forward, demands.advance);
        for _ in 0..run {
            self.gba.run_frame();
        }
        // `SOUNDBIAS` may have changed while frames ran; the audio callback reads these.
        if let Some(audio) = &self.audio {
            audio.set_dac_rate(self.gba.audio_rate());
            audio.set_bias(self.gba.audio_bias());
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
        let clicked = menubar(ui, self.menu_state(), &self.hotkeys);
        self.menu_actions.extend(clicked);
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(Color32::BLACK)).show(ui, |ui| self.picture(ui));
    }

    /// On shutdown: keep the clock's time, so the RTC resumes where it left off (the save is
    /// deliberately not written on exit).
    fn on_exit(&mut self) {
        self.write_rtc();
    }
}

/// The toggled settings the menu bar's check marks reflect.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct MenuState {
    paused: bool,
    fast_forward: bool,
    fullscreen: bool,
    muted: bool,
    overlay: bool,
    replay: bool,
    timeline: bool,
}

/// The top menu bar: the implemented actions as menu items, grouped the way a person looks for
/// them. Returns the items clicked this frame, for `logic` to apply, so a menu item and its
/// hotkey run the same code (and menus work on a phone with no keyboard).
fn menubar(ui: &mut egui::Ui, state: MenuState, hotkeys: &Hotkeys) -> Vec<Action> {
    let mut clicked = Vec::new();
    egui::Panel::top("menubar").show(ui, |ui| {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                item(ui, &mut clicked, Action::Screenshot, "Screenshot", false, hotkeys);
                ui.separator();
                ui.menu_button("Save state", |ui| {
                    for slot in 1..=9 {
                        item(ui, &mut clicked, Action::SaveState(slot), &format!("Slot {slot}"), false, hotkeys);
                    }
                });
                ui.menu_button("Load state", |ui| {
                    for slot in 1..=9 {
                        item(ui, &mut clicked, Action::LoadState(slot), &format!("Slot {slot}"), false, hotkeys);
                    }
                });
                ui.separator();
                item(ui, &mut clicked, Action::Quit, "Quit", false, hotkeys);
            });
            ui.menu_button("Emulator", |ui| {
                item(ui, &mut clicked, Action::Pause, "Pause", state.paused, hotkeys);
                item(ui, &mut clicked, Action::FrameAdvance, "Frame advance", false, hotkeys);
                item(ui, &mut clicked, Action::FastForwardToggle, "Fast-forward", state.fast_forward, hotkeys);
                item(ui, &mut clicked, Action::Fullscreen, "Fullscreen", state.fullscreen, hotkeys);
            });
            ui.menu_button("Audio", |ui| {
                item(ui, &mut clicked, Action::Mute, "Mute", state.muted, hotkeys);
                item(ui, &mut clicked, Action::VolumeUp, "Volume up", false, hotkeys);
                item(ui, &mut clicked, Action::VolumeDown, "Volume down", false, hotkeys);
            });
            ui.menu_button("Debug", |ui| {
                item(ui, &mut clicked, Action::ReplayRecord, "Replay", state.replay, hotkeys);
                item(ui, &mut clicked, Action::TimelineToggle, "Timeline", state.timeline, hotkeys);
                item(ui, &mut clicked, Action::Dump, "Dump", false, hotkeys);
                item(ui, &mut clicked, Action::Overlay, "Overlay", state.overlay, hotkeys);
            });
        });
    });
    clicked
}

/// One menu item: `✓` when `checked`, the action's chord shown on the right. Pushes the action
/// and closes the menu when clicked.
fn item(ui: &mut egui::Ui, clicked: &mut Vec<Action>, action: Action, label: &str, checked: bool, hotkeys: &Hotkeys) {
    let text = if checked { format!("✓ {label}") } else { format!("   {label}") };
    let mut button = egui::Button::new(text);
    if let Some(chord) = hotkeys.get(action) {
        button = button.shortcut_text(chord.to_string());
    }
    if ui.add(button).clicked() {
        clicked.push(action);
        ui.close();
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
    use crate::keys::ButtonKeys;
    use crate::store::Files;
    use gba_core::crc32;

    const B_SELF: u32 = 0xEAFF_FFFE; // b .

    fn emulator(dir: &std::path::Path) -> Emulator {
        Emulator {
            gba: Gba::new(B_SELF.to_le_bytes().to_vec()),
            bindings: ButtonKeys::default().bindings(),
            hotkeys: Hotkeys::default(),
            allow_opposite: false,
            pacing: Pacing::Timer,
            fast_forward: 4,
            scale: 1,
            fullscreen: false,
            save_path: dir.join("game.sav"),
            rtc_path: None,
            store: Box::new(Files),
            audio: None,
            volume: 100,
            config: Config::default(),
            config_path: dir.join("config.toml"),
            save_timer: save_timer(1000),
            screenshot_path: dir.join("game.png"),
            controls: Controls::default(),
            menu_actions: Vec::new(),
            recording: None,
            rom_crc32: 0x1234_5678,
            game_code: Some("TEST".into()),
            replay_path: dir.join("game.replay"),
            state_path: dir.join("game.state"),
            timeline_path: dir.join("game.timeline"),
            timeline_capacity: gba_core::trace::TimelineCapacity::all(16),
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
        emulator.toggle_replay();
        assert!(emulator.recording.is_some(), "the start state was captured and the log opened");
        emulator.toggle_replay();
        assert!(emulator.recording.is_none(), "turning it off clears the recording");

        let replay = std::fs::read_to_string(&emulator.replay_path).unwrap();
        let state = std::fs::read(&emulator.state_path).unwrap();
        assert!(replay.starts_with("rom crc32=12345678 code=TEST\n"), "{replay}");
        assert!(replay.contains(&format!("state crc32={:08x}", crc32(&state))), "the header names the state beside it: {replay}");
        assert!(replay.ends_with(&format!("---\n{cycle} -")), "the log starts at the captured cycle: {replay}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The timeline toggle turns tracing on with the configured rings and off again; the dump
    /// writes the timeline, and an active recording's pair.
    #[test]
    fn timeline_toggle_and_dump() {
        let dir = std::env::temp_dir().join(format!("gba-frontend-timeline-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut emulator = emulator(&dir);

        emulator.toggle_timeline();
        assert!(emulator.gba.timeline_enabled(), "the toggle turned it on");
        emulator.gba.run(1);
        emulator.dump();
        let timeline = std::fs::read_to_string(&emulator.timeline_path).unwrap();
        assert!(timeline.starts_with("# timeline:"), "{timeline}");

        emulator.toggle_timeline();
        assert!(!emulator.gba.timeline_enabled(), "the toggle turned it off");

        emulator.toggle_replay();
        emulator.gba.run(1);
        emulator.dump();
        assert!(emulator.replay_path.exists() && emulator.state_path.exists(), "the pair is written");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Pausing stops frames; a frame advance runs exactly one; fast-forward multiplies.
    #[test]
    fn run_control() {
        let dir = std::env::temp_dir().join(format!("gba-frontend-run-{}", std::process::id()));
        let mut emulator = emulator(&dir);

        emulator.controls.paused = true;
        assert_eq!(emulator.frames_for(false, false), 0, "paused: no frames");
        assert_eq!(emulator.frames_for(false, true), 1, "a frame advance while paused");
        emulator.controls.paused = false;
        let normally = emulator.frames_for(false, false);
        assert_eq!(emulator.frames_for(true, false), normally * 4, "fast-forward is a multiple");
    }

    /// Fullscreen fits the screen at the largest integer scale, whatever `video.scale` says;
    /// windowed keeps the fixed scale.
    #[test]
    fn fullscreen_fits_the_screen() {
        let dir = std::env::temp_dir().join(format!("gba-frontend-scale-{}", std::process::id()));
        let mut emulator = emulator(&dir);
        let monitor = egui::vec2(1920.0, 1080.0);
        emulator.scale = 5;
        assert_eq!(emulator.scale_px(false, monitor, 1.0), 5.0, "windowed keeps the setting");
        assert_eq!(emulator.scale_px(true, monitor, 1.0), 6.0, "fullscreen fits the screen");
        emulator.scale = 0;
        assert_eq!(emulator.scale_px(false, egui::vec2(1000.0, 800.0), 1.0), 4.0, "scale 0 fits the window");
        assert_eq!(emulator.scale_px(true, egui::vec2(960.0, 540.0), 2.0), 6.0, "the fit is in physical pixels");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The fullscreen action flips the setting, sends the viewport command, and writes the
    /// setting back (`video.fullscreen`), so the next start opens fullscreen.
    #[test]
    fn fullscreen_writes_the_config() {
        let dir = std::env::temp_dir().join(format!("gba-frontend-fullscreen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut emulator = emulator(&dir);
        let ctx = egui::Context::default();
        assert!(!emulator.fullscreen && !emulator.config.video.fullscreen, "off by default");
        emulator.toggle_fullscreen(&ctx);
        assert!(emulator.fullscreen && emulator.config.video.fullscreen, "the toggle turned it on and kept it");
        let text = std::fs::read_to_string(&emulator.config_path).unwrap();
        assert!(text.contains("fullscreen = true"), "{text}");
        emulator.toggle_fullscreen(&ctx);
        assert!(!emulator.fullscreen && !emulator.config.video.fullscreen, "and back off");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A menu item is just an action: applying one does what its hotkey does, and `menu_state`
    /// reports the toggles the bar's check marks show.
    #[test]
    fn menu_actions_match_the_hotkeys() {
        let dir = std::env::temp_dir().join(format!("gba-frontend-menu-{}", std::process::id()));
        let mut emulator = emulator(&dir);
        let ctx = egui::Context::default();
        let mut demands = Demands::default();
        assert_eq!(emulator.menu_state(), MenuState::default(), "nothing toggled yet");

        emulator.apply(&ctx, Action::Pause, &mut demands);
        emulator.apply(&ctx, Action::Mute, &mut demands);
        emulator.apply(&ctx, Action::FrameAdvance, &mut demands);
        assert!(demands.advance, "a frame advance was asked for");
        assert!(emulator.menu_state().paused && emulator.menu_state().muted, "the toggles show");

        emulator.apply(&ctx, Action::Pause, &mut demands);
        assert!(!emulator.menu_state().paused, "and off again");
    }

    /// A run-time setting change is written back to the configuration file.
    #[test]
    fn set_volume_writes_the_config() {
        let dir = std::env::temp_dir().join(format!("gba-frontend-config-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut emulator = emulator(&dir);
        emulator.set_volume(40);
        let text = std::fs::read_to_string(&emulator.config_path).unwrap();
        assert!(text.contains("volume = 40"), "{text}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A save state round-trips through a slot file beside the save.
    #[test]
    fn save_and_load_state_slots() {
        let dir = std::env::temp_dir().join(format!("gba-frontend-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut emulator = emulator(&dir);
        emulator.gba.run(1000);
        let cycle = emulator.gba.cycles();
        emulator.save_state(2);
        assert!(dir.join("game.ss2").exists(), "the slot was written");
        emulator.gba.run(1000);
        assert_ne!(emulator.gba.cycles(), cycle, "the machine moved on");
        emulator.load_state(2);
        assert_eq!(emulator.gba.cycles(), cycle, "the slot is back");
        std::fs::remove_dir_all(&dir).ok();
    }
}
