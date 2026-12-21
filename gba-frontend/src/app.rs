//! The window: runs the console at its pace, shows its frames scaled, feeds it the keyboard, and
//! writes its save. The decisions are in `session`; this is the glue to eframe.

use std::path::PathBuf;
use std::time::Duration;

use web_time::Instant;

use eframe::egui::{self, Color32, Rect, TextureHandle, TextureOptions, pos2, vec2};
use gba_core::state::{Button, Keys};
use gba_core::{Gba, SCREEN_HEIGHT, SCREEN_WIDTH};

use crate::audio::{Audio, QUEUE};
use crate::config::{Config, Pacing};
use crate::keys::{Action, ActionKind, Chord, Hotkeys, TOGGLE_LAYERS};
use crate::rtc;
use crate::session::{Build, Paths, Recording, SaveTimer, frames_due, image, keys_held, png, state_slot_path};
use crate::store::Store;

/// The window's size when the config asks for "the largest that fits" (scale 0).
pub const DEFAULT_WINDOW_SCALE: u32 = 3;
const SCREEN: [f32; 2] = [SCREEN_WIDTH as f32, SCREEN_HEIGHT as f32];
/// One step of volume up/down (percent).
const VOLUME_STEP: u8 = 10;
/// How long a notice (the last action's confirmation) stays on screen.
const NOTICE_DURATION: Duration = Duration::from_secs(2);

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

/// The hold actions whose chords are down this update. Recomputed each update by `dispatch`,
/// never kept: only one-shot actions need state between the action and the run loop.
#[derive(Clone, Copy, Debug, Default)]
struct Holds {
    /// Fast-forward's chord is held.
    fast_forward: bool,
}

/// The key-remap window's state: whether it's showing, which binding is waiting for a key, and
/// why the last rebind was refused.
#[derive(Clone, Debug, Default)]
pub struct Remap {
    pub open: bool,
    pub target: Option<RemapTarget>,
    pub error: Option<String>,
    /// Whether the game was paused when the window opened, so closing it can restore that.
    pub paused_before: Option<bool>,
}

/// A binding row armed for the next key press: a GBA button (a bare key) or an action (a chord).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemapTarget {
    Button(Button),
    Action(Action),
}

/// The last action's confirmation, shown briefly at the bottom of the picture (a "toast").
#[derive(Clone, Debug)]
pub struct Notice {
    pub text: String,
    /// Red for a refusal or a failed write, green for a success.
    pub error: bool,
    /// `started.elapsed()` when it appeared; dropped once `NOTICE_DURATION` has passed.
    pub shown_at: Duration,
}

/// What a caller supplies to start a session: the constructed console and sink, the settings and
/// where they live, where the game's files go, and the ROM's identity. `Emulator::new` derives
/// everything else, so a new derived field doesn't have to touch every caller.
pub struct Setup {
    pub gba: Gba,
    pub audio: Option<Audio>,
    pub config: Config,
    pub config_path: PathBuf,
    pub store: Box<dyn Store>,
    pub paths: Paths,
    /// What it takes to rebuild the console on reset.
    pub build: Build,
    /// The ROM's CRC-32, for a replay's header.
    pub rom_crc32: u32,
    pub game_code: Option<String>,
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
    /// Every file this game reads and writes (save, states, replay, screenshot, timeline, clock).
    pub paths: Paths,
    /// What it takes to rebuild the console (`reset`).
    pub build: Build,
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
    /// The toggled settings, and the hold flags for this update.
    pub controls: Controls,
    /// A frame advance was asked for this update (`apply`), consumed by `logic` so a menu click
    /// and its hotkey run a frame the same way.
    frame_advance: bool,
    /// The last action's confirmation, shown briefly (a "toast").
    pub notice: Option<Notice>,
    /// The key-remap window (Input ▸ Remap keys…).
    pub remap: Remap,
    /// Menu items clicked in `ui`, applied at the start of the next `logic` (so a frame advance
    /// still runs through the frame loop).
    pub menu_actions: Vec<Action>,
    /// The replay being recorded, if "turn on replay" was pressed (pressed again, the pair is
    /// written).
    pub recording: Option<Recording>,
    /// The loaded ROM's identity, for a replay's header: its CRC-32 and game code.
    pub rom_crc32: u32,
    pub game_code: Option<String>,
    /// The ring sizes the timeline is enabled with (`[debug.timeline]`).
    pub timeline_capacity: gba_core::trace::TimelineCapacity,
    /// When emulation started, and the frames counted since (run, or given up on).
    pub started: Instant,
    pub frames: u64,
    pub texture: Option<TextureHandle>,
}

impl Emulator {
    /// Start a session: derive the live bindings, pacing, volume and timeline rings from the
    /// configuration, and default the rest.
    pub fn new(setup: Setup) -> Emulator {
        let Setup { gba, audio, config, config_path, store, paths, build, rom_crc32, game_code } = setup;
        let bindings = config.input.buttons.bindings();
        let hotkeys = config.input.hotkeys.clone();
        let allow_opposite = config.input.allow_opposite_directions;
        let (pacing, fast_forward, scale, fullscreen) = (config.video.pacing, config.video.fast_forward, config.video.scale, config.video.fullscreen);
        let volume = config.audio.volume;
        let save_timer = save_timer(config.saves.write_after_ms);
        let timeline_capacity = config.debug.capacity();
        Emulator {
            gba,
            bindings,
            hotkeys,
            allow_opposite,
            pacing,
            fast_forward,
            scale,
            fullscreen,
            paths,
            build,
            store,
            audio,
            volume,
            config,
            config_path,
            save_timer,
            controls: Controls::default(),
            frame_advance: false,
            notice: None,
            remap: Remap::default(),
            menu_actions: Vec::new(),
            recording: None,
            rom_crc32,
            game_code,
            timeline_capacity,
            started: Instant::now(),
            frames: 0,
            texture: None,
        }
    }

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

    /// Re-derive the live bindings from the configuration after a rebind: the button keys, the
    /// action chords and the opposite-directions rule all live in `config.input`.
    fn refresh_input(&mut self) {
        self.bindings = self.config.input.buttons.bindings();
        self.hotkeys = self.config.input.hotkeys.clone();
        self.allow_opposite = self.config.input.allow_opposite_directions;
    }

    /// Bind a GBA button to a key, keep it, and write it back. `Err` is why it was refused.
    fn rebind_button(&mut self, button: Button, key: egui::Key) -> Result<(), String> {
        self.config.input.rebind_button(button, key).map_err(|taken| taken.to_string())?;
        self.refresh_input();
        self.save_config();
        Ok(())
    }

    /// Bind an action to a chord (or unbind it with `None`), keep it, and write it back.
    fn rebind_action(&mut self, action: Action, chord: Option<Chord>) -> Result<(), String> {
        self.config.input.rebind_action(action, chord).map_err(|taken| taken.to_string())?;
        self.refresh_input();
        self.save_config();
        Ok(())
    }

    /// While a remap row is armed, take the next key press as its new binding. Buttons take a
    /// bare key; actions take a chord. Escape cancels. Returns nothing: the error (if any) is
    /// kept for the window to show.
    fn capture_key(&mut self, ctx: &egui::Context) {
        let Some(target) = self.remap.target else { return };
        let Some((key, modifiers)) = ctx.input(|input| {
            input.events.iter().find_map(|event| match event {
                egui::Event::Key { key, pressed: true, repeat: false, .. } => Some((*key, input.modifiers)),
                _ => None,
            })
        }) else {
            return;
        };

        if key == egui::Key::Escape {
            self.remap.target = None;
            self.remap.error = None;
            return;
        }
        let result = match target {
            RemapTarget::Button(button) => {
                if modifiers == egui::Modifiers::default() {
                    self.rebind_button(button, key)
                } else {
                    Err("a button is a single key, with no Ctrl/Shift/Alt".into())
                }
            }
            RemapTarget::Action(action) => {
                let chord = Chord { ctrl: modifiers.ctrl || modifiers.command, shift: modifiers.shift, alt: modifiers.alt, key };
                self.rebind_action(action, Some(chord))
            }
        };
        match result {
            Ok(()) => {
                self.remap.target = None;
                self.remap.error = None;
            }
            Err(error) => self.remap.error = Some(error),
        }
    }

    /// Write the save file, if the console has a backup. Errors are reported, not fatal: the
    /// game goes on, and the next change tries again.
    fn write_save(&self) {
        let Some(save) = self.gba.save() else { return };
        if let Err(error) = self.store.save(&self.paths.save, save) {
            eprintln!("{error}");
        }
    }

    /// Write the RTC file, if this game has one: the clock's current time (it is frozen between
    /// sessions, so this is what it resumes at) and its control bits. Errors are reported, not
    /// fatal, like the save.
    fn write_rtc(&self) {
        let Some(path) = &self.paths.rtc else { return };
        let (Some(settings), Some(time)) = (self.gba.rtc_settings(), self.gba.rtc_now()) else { return };
        let rtc = rtc::Rtc { time, control: settings.control, weekday_offset: settings.weekday_offset };
        if let Err(error) = rtc::save(&*self.store, path, rtc) {
            eprintln!("{error}");
        }
    }

    /// Reset the console: a fresh `Gba` from the same ROM and BIOS, its backup chip seeded with
    /// what it holds now and its clock left at the time it reads (a reset neither wipes the
    /// battery-backed save nor stops the clock). Tracing and sound are re-attached; an input
    /// recording is dropped, since its run is over.
    fn reset(&mut self) {
        let save = self.gba.save().map(<[u8]>::to_vec);
        let rtc = match (self.gba.rtc_settings(), self.gba.rtc_now()) {
            (Some(settings), Some(now)) => Some((now, settings)),
            _ => None,
        };
        let (timeline, sound) = (self.gba.timeline_enabled(), self.audio.is_some());
        self.gba = self.build.console(save.as_deref(), rtc);
        if timeline {
            self.gba.enable_timeline(self.timeline_capacity);
        }
        if sound {
            self.audio = None; // stop the old stream: it fed the console just replaced
            let consumer = self.gba.enable_audio(QUEUE);
            match Audio::start(consumer, self.gba.audio_rate(), self.gba.audio_bias(), self.volume) {
                Ok(audio) => {
                    self.audio = Some(audio);
                    self.apply_volume();
                }
                Err(error) => {
                    eprintln!("audio: {error}; running without sound");
                    self.gba.disable_audio();
                    self.audio = None;
                }
            }
        }
        self.recording = None;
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

    /// Save slot `slot` (1-9) to `<save>.ss<slot>` (`Gba::save_state`). `Ok` is the notice to
    /// show; `Err` is a check or a write failure.
    fn save_state(&mut self, slot: u8) -> Result<String, String> {
        let path = state_slot_path(&self.paths.save, slot);
        let bytes = self.gba.save_state();
        self.store.save(&path, &bytes).map_err(|error| error.to_string())?;
        Ok(format!("Saved state {slot}"))
    }

    /// Load slot `slot` (1-9) from `<save>.ss<slot>` (`Gba::load_state`), which checks it against
    /// this ROM and BIOS.
    fn load_state(&mut self, slot: u8) -> Result<String, String> {
        let path = state_slot_path(&self.paths.save, slot);
        match self.store.load(&path).map_err(|error| error.to_string())? {
            Some(bytes) => {
                self.gba.load_state(&bytes).map_err(|error| error.to_string())?;
                Ok(format!("Loaded state {slot}"))
            }
            None => Err(format!("No state in slot {slot}")),
        }
    }

    /// The current frame as a PNG beside the save (`screenshot`).
    fn screenshot(&mut self) -> Result<String, String> {
        let bytes = png(self.gba.frame()).map_err(|error| error.to_string())?;
        self.store.save(&self.paths.screenshot, &bytes).map_err(|error| error.to_string())?;
        Ok("Screenshot saved".to_string())
    }

    /// "Turn on replay": capture the start state and open the log at the current cycle. Pressed
    /// again, write the pair (`<rom>.replay` and `<rom>.state`).
    fn toggle_replay(&mut self) -> Result<String, String> {
        match self.recording.take() {
            Some(mut recording) => {
                let end = self.gba.cycles();
                recording.stop(end);
                let log = self.gba.stop_recording().unwrap_or_default();
                self.store.save(&self.paths.replay, recording.file(&log).as_bytes()).map_err(|error| error.to_string())?;
                self.store.save(&self.paths.state, recording.state()).map_err(|error| error.to_string())?;
                Ok(format!("Replay written (to cycle {end})"))
            }
            None => {
                let cycle = self.gba.cycles();
                let state = self.gba.save_state();
                self.gba.start_recording();
                self.recording = Some(Recording::start(self.rom_crc32, self.game_code.clone(), state));
                Ok(format!("Recording replay from cycle {cycle}"))
            }
        }
    }

    /// Turn the timeline on (with the configured ring sizes) or off, while running.
    fn toggle_timeline(&mut self) -> Result<String, String> {
        if self.gba.timeline_enabled() {
            self.gba.disable_timeline();
            Ok("Timeline off".to_string())
        } else {
            self.gba.enable_timeline(self.timeline_capacity);
            Ok("Timeline on".to_string())
        }
    }

    /// Write the timeline (if on) and the active input recording to files: `<name>.timeline`, and
    /// the `<name>.replay`/`<name>.state` pair when a replay is being recorded.
    fn dump(&self) -> Result<String, String> {
        let mut wrote = Vec::new();
        if let Some(timeline) = self.gba.timeline_dump() {
            self.store.save(&self.paths.timeline, timeline.as_bytes()).map_err(|error| error.to_string())?;
            wrote.push("timeline");
        }
        if let Some(recording) = &self.recording {
            let log = self.gba.recording().cloned().unwrap_or_default();
            self.store.save(&self.paths.replay, recording.file(&log).as_bytes()).map_err(|error| error.to_string())?;
            self.store.save(&self.paths.state, recording.state()).map_err(|error| error.to_string())?;
            wrote.push("replay");
        }
        if wrote.is_empty() {
            Ok("Timeline off; nothing to dump".to_string())
        } else {
            Ok(format!("Wrote {}", wrote.join(" and ")))
        }
    }

    /// Fire the press/toggle actions whose chords were pressed, and report what they ask for.
    /// Returns the held GBA buttons, where a button is suppressed when the key it is bound to is
    /// the base of a *held* action chord: the chord does its action, and the game doesn't also
    /// see the button.
    fn dispatch(&mut self, ctx: &egui::Context) -> (Keys, Holds) {
        let bound = self.hotkeys.bindings();
        let (buttons, fired, fast_forward) = ctx.input(|input| {
            let (mut suppressed, mut fired, mut fast_forward) = (Vec::new(), Vec::new(), false);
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
                    fast_forward = held;
                }
            }
            let buttons = keys_held(&self.bindings, |key| input.key_down(key) && !suppressed.contains(&key), self.allow_opposite);
            (buttons, fired, fast_forward)
        });

        for action in fired {
            self.apply(ctx, action);
        }
        (buttons, Holds { fast_forward })
    }

    /// Apply one action: the hotkeys and the menu bar both go through here, so a menu item does
    /// exactly what its chord does. Most actions leave a notice (the transient confirmation).
    /// A frame advance sets `frame_advance`, which `logic` reads after applying this update's
    /// menu clicks too.
    fn apply(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::Pause => {
                self.controls.paused = !self.controls.paused;
                self.notify(if self.controls.paused { "Paused" } else { "Running" });
            }
            Action::FastForwardToggle => {
                self.controls.fast_forward_toggle = !self.controls.fast_forward_toggle;
                self.notify(if self.controls.fast_forward_toggle { "Fast-forward on" } else { "Fast-forward off" });
            }
            Action::FrameAdvance => self.frame_advance = true,
            Action::Reset => {
                self.reset();
                self.notify("Reset");
            }
            Action::ToggleLayer(layer) => {
                let hidden = self.gba.layer_hidden(layer);
                self.gba.set_layer_hidden(layer, !hidden);
                self.notify(format!("{} {}", action.label(), if hidden { "shown" } else { "hidden" }));
            }
            Action::Fullscreen => {
                self.toggle_fullscreen(ctx);
                self.notify(if self.fullscreen { "Fullscreen on" } else { "Fullscreen off" });
            }
            Action::Screenshot => {
                let result = self.screenshot();
                self.report(result);
            }
            Action::ReplayRecord => {
                let result = self.toggle_replay();
                self.report(result);
            }
            Action::TimelineToggle => {
                let result = self.toggle_timeline();
                self.report(result);
            }
            Action::Dump => {
                let result = self.dump();
                self.report(result);
            }
            Action::Overlay => {
                self.controls.overlay = !self.controls.overlay;
                self.notify(if self.controls.overlay { "Overlay on" } else { "Overlay off" });
            }
            Action::Mute => {
                self.controls.muted = !self.controls.muted;
                self.apply_volume();
                self.notify(if self.controls.muted { "Muted" } else { "Unmuted" });
            }
            Action::VolumeUp => {
                self.controls.muted = false;
                self.set_volume((self.volume + VOLUME_STEP).min(100));
                self.notify(format!("Volume {}%", self.volume));
            }
            Action::VolumeDown => {
                self.set_volume(self.volume.saturating_sub(VOLUME_STEP));
                self.notify(format!("Volume {}%", self.volume));
            }
            Action::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Action::SaveState(slot) => {
                let result = self.save_state(slot);
                self.report(result);
            }
            Action::LoadState(slot) => {
                let result = self.load_state(slot);
                self.report(result);
            }
            Action::FastForward => {}
        }
    }

    /// Show a notice: a brief confirmation at the bottom of the picture.
    fn notify(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice { text: text.into(), error: false, shown_at: self.started.elapsed() });
    }

    /// Show a notice for a refusal or a failed write (in red).
    fn notify_error(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice { text: text.into(), error: true, shown_at: self.started.elapsed() });
    }

    /// Show an action's outcome: its text, or its error.
    fn report(&mut self, result: Result<String, String>) {
        match result {
            Ok(text) => self.notify(text),
            Err(text) => self.notify_error(text),
        }
    }

    /// Drop the notice once it's been up for `NOTICE_DURATION`.
    fn expire_notice(&mut self, now: Duration) {
        if self.notice.as_ref().is_some_and(|notice| now.saturating_sub(notice.shown_at) >= NOTICE_DURATION) {
            self.notice = None;
        }
    }

    /// Whether the menu shows a ✓ for `action`: a toggle's current state, or whether a layer is
    /// visible. Actions that aren't toggles are never checked. This is the one place every
    /// toggle's state is read, whichever it belongs to (the frontend's `Controls`, the console,
    /// the recording), so a new toggle has no parallel list of fields to keep in step.
    fn checked(&self, action: Action) -> bool {
        match action {
            Action::Pause => self.controls.paused,
            Action::FastForwardToggle => self.controls.fast_forward_toggle,
            Action::Fullscreen => self.fullscreen,
            Action::Mute => self.controls.muted,
            Action::Overlay => self.controls.overlay,
            Action::ReplayRecord => self.recording.is_some(),
            Action::TimelineToggle => self.gba.timeline_enabled(),
            Action::ToggleLayer(layer) => !self.gba.layer_hidden(layer),
            _ => false,
        }
    }

    /// The picture, drawn in the central area below the menu bar: the frame scaled and centred
    /// on black, the health overlay when it's on, and the last action's notice.
    fn picture(&mut self, ui: &mut egui::Ui) {
        let area = ui.max_rect();
        if let Some(texture) = &self.texture {
            let pixels_per_point = ui.ctx().pixels_per_point();
            let scale = self.scale_px(self.fullscreen, area.size(), pixels_per_point);
            let size = vec2(SCREEN[0], SCREEN[1]) * scale / pixels_per_point;
            let screen = Rect::from_center_size(area.center(), size);
            let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            ui.painter().image(texture.id(), screen, whole, Color32::WHITE);
        }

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

        // The last action's notice (a transient toast): bottom-left, on its own dark plate.
        if let Some(notice) = &self.notice {
            let color = if notice.error { Color32::LIGHT_RED } else { Color32::LIGHT_GREEN };
            let pad = vec2(6.0, 3.0);
            let galley = ui.painter().layout_no_wrap(notice.text.clone(), egui::FontId::monospace(14.0), color);
            let size = galley.size() + pad * 2.0;
            let min = pos2(area.left() + 8.0, area.bottom() - 8.0 - size.y);
            ui.painter().rect_filled(Rect::from_min_size(min, size), 4.0, Color32::from_black_alpha(160));
            ui.painter().galley(min + pad, galley, color);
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

    /// Hold the game paused while the remap window is open, and put back the player's pause
    /// state when it closes (a game already paused stays paused).
    fn sync_remap_pause(&mut self) {
        if self.remap.open {
            if self.remap.paused_before.is_none() {
                self.remap.paused_before = Some(self.controls.paused);
            }
            self.controls.paused = true;
        } else if let Some(paused) = self.remap.paused_before.take() {
            self.controls.paused = paused;
        }
    }

    /// The key-remap window (`Input ▸ Remap keys…`): every button and action with its binding,
    /// each clickable to arm the next key press. Changes go through the same `Input` checks the
    /// file does, so an inconsistency is refused with a message rather than kept.
    fn remap_window(&mut self, ctx: &egui::Context) {
        if !self.remap.open {
            self.remap.target = None;
            return;
        }
        let mut open = self.remap.open;
        egui::Window::new("Input").open(&mut open).resizable(false).show(ctx, |ui| {
            ui.label("Click a binding, then press the key (Escape cancels).");
            let mut allow = self.config.input.allow_opposite_directions;
            if ui.checkbox(&mut allow, "Allow opposite directions").changed() {
                self.config.input.allow_opposite_directions = allow;
                self.refresh_input();
                self.save_config();
            }
            if let Some(error) = &self.remap.error {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }

            ui.separator();
            let mut capture = None;
            egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                ui.label("Buttons");
                egui::Grid::new("remap-buttons").num_columns(2).show(ui, |ui| {
                    for (key, button) in self.bindings {
                        ui.label(format!("{button:?}"));
                        let armed = self.remap.target == Some(RemapTarget::Button(button));
                        let text = if armed { "press a key…".to_string() } else { key.name().to_string() };
                        if ui.button(text).clicked() {
                            capture = Some(RemapTarget::Button(button));
                        }
                        ui.end_row();
                    }
                });

                ui.separator();
                ui.label("Actions");
                egui::Grid::new("remap-actions").num_columns(3).show(ui, |ui| {
                    for action in Action::all() {
                        ui.label(action.name());
                        let armed = self.remap.target == Some(RemapTarget::Action(action));
                        let text = if armed {
                            "press a chord…".to_string()
                        } else {
                            self.hotkeys.get(action).map_or_else(|| "unbound".to_string(), |chord| chord.to_string())
                        };
                        if ui.button(text).clicked() {
                            capture = Some(RemapTarget::Action(action));
                        }
                        let mut clear = false;
                        ui.add_enabled_ui(self.hotkeys.get(action).is_some(), |ui| {
                            clear = ui.small_button("clear").clicked();
                        });
                        if clear {
                            let _ = self.rebind_action(action, None);
                        }
                        ui.end_row();
                    }
                });
            });

            if let Some(target) = capture {
                self.remap.target = Some(target);
                self.remap.error = None;
            }
        });
        self.remap.open = open;
        if !open {
            self.remap.target = None;
        }
    }
}

impl eframe::App for Emulator {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // While a remap row is armed, the next key is its new binding: the game doesn't run the
        // actions or see the buttons until it's bound (or Escape cancels).
        let capturing = self.remap.target.is_some();
        if capturing {
            self.capture_key(ctx);
        }
        let (held, holds) = if capturing {
            (Keys::from_bits(0), Holds::default())
        } else {
            self.dispatch(ctx)
        };
        for action in std::mem::take(&mut self.menu_actions) {
            self.apply(ctx, action);
        }
        self.gba.set_keys(held);
        // The remap window holds the game paused (after the actions, so a Pause toggle that frame
        // doesn't win over it).
        self.sync_remap_pause();

        let fast_forward = self.controls.fast_forward_toggle || holds.fast_forward;
        let advance = std::mem::take(&mut self.frame_advance);
        let run = self.frames_for(fast_forward, advance);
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
        self.expire_notice(now);
        if self.save_timer.update(self.gba.save_changed(), now) {
            self.write_save();
            self.write_rtc();
        }
        ctx.request_repaint();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let clicks = {
            let checked = |action: Action| self.checked(action);
            menubar(ui, &self.hotkeys, &checked)
        };
        self.menu_actions.extend(clicks.actions);
        if clicks.remap {
            self.remap.open = true;
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(Color32::BLACK)).show(ui, |ui| self.picture(ui));
        self.remap_window(ui.ctx());
    }

    /// On shutdown: keep the clock's time, so the RTC resumes where it left off (the save is
    /// deliberately not written on exit).
    fn on_exit(&mut self) {
        self.write_rtc();
    }
}

/// What the menu bar was asked to do this frame: the actions clicked, and whether the remap
/// window should open.
#[derive(Default)]
struct MenuClicks {
    actions: Vec<Action>,
    remap: bool,
}

/// The top menu bar: the implemented actions as menu items, grouped the way a person looks for
/// them. `checked` answers whether an action's ✓ is shown (the emulator's state, in one place).
/// Returns the items clicked this frame, for `logic` to apply, so a menu item and its hotkey run
/// the same code (and menus work on a phone with no keyboard).
fn menubar(ui: &mut egui::Ui, hotkeys: &Hotkeys, checked: &dyn Fn(Action) -> bool) -> MenuClicks {
    let mut clicked = Vec::new();
    let mut remap = false;
    egui::Panel::top("menubar").show(ui, |ui| {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                item(ui, &mut clicked, Action::Screenshot, false, hotkeys);
                ui.separator();
                ui.menu_button("Save state", |ui| {
                    for slot in 1..=9 {
                        item(ui, &mut clicked, Action::SaveState(slot), false, hotkeys);
                    }
                });
                ui.menu_button("Load state", |ui| {
                    for slot in 1..=9 {
                        item(ui, &mut clicked, Action::LoadState(slot), false, hotkeys);
                    }
                });
                ui.separator();
                item(ui, &mut clicked, Action::Quit, false, hotkeys);
            });
            ui.menu_button("Emulator", |ui| {
                item(ui, &mut clicked, Action::Pause, checked(Action::Pause), hotkeys);
                item(ui, &mut clicked, Action::FrameAdvance, false, hotkeys);
                item(ui, &mut clicked, Action::Reset, false, hotkeys);
                item(ui, &mut clicked, Action::FastForwardToggle, checked(Action::FastForwardToggle), hotkeys);
                item(ui, &mut clicked, Action::Fullscreen, checked(Action::Fullscreen), hotkeys);
            });
            ui.menu_button("Input", |ui| {
                if ui.button("Remap keys…").clicked() {
                    remap = true;
                    ui.close();
                }
            });
            ui.menu_button("Audio", |ui| {
                item(ui, &mut clicked, Action::Mute, checked(Action::Mute), hotkeys);
                item(ui, &mut clicked, Action::VolumeUp, false, hotkeys);
                item(ui, &mut clicked, Action::VolumeDown, false, hotkeys);
            });
            ui.menu_button("Debug", |ui| {
                item(ui, &mut clicked, Action::ReplayRecord, checked(Action::ReplayRecord), hotkeys);
                item(ui, &mut clicked, Action::TimelineToggle, checked(Action::TimelineToggle), hotkeys);
                item(ui, &mut clicked, Action::Dump, false, hotkeys);
                item(ui, &mut clicked, Action::Overlay, checked(Action::Overlay), hotkeys);
                ui.separator();
                ui.menu_button("Layers", |ui| {
                    for layer in TOGGLE_LAYERS {
                        item(ui, &mut clicked, Action::ToggleLayer(layer), checked(Action::ToggleLayer(layer)), hotkeys);
                    }
                });
            });
        });
    });
    MenuClicks { actions: clicked, remap }
}

/// One menu item: `✓` when `checked`, the action's chord shown on the right. Pushes the action
/// and closes the menu when clicked.
fn item(ui: &mut egui::Ui, clicked: &mut Vec<Action>, action: Action, checked: bool, hotkeys: &Hotkeys) {
    let label = action.label();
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
    use crate::store::Files;
    use gba_core::crc32;
    use gba_core::state::Layer;

    const B_SELF: u32 = 0xEAFF_FFFE; // b .

    fn emulator(dir: &std::path::Path) -> Emulator {
        let build = Build {
            rom: B_SELF.to_le_bytes().to_vec(),
            bios: Vec::new(),
            skip_boot: true,
            backup_type: None,
            rtc: false,
        };
        let gba = Gba::new(B_SELF.to_le_bytes().to_vec());
        Emulator::new(Setup {
            gba,
            audio: None,
            config: Config::default(),
            config_path: dir.join("config.toml"),
            store: Box::new(Files),
            paths: Paths::new(&dir.join("game.gba"), None, false),
            build,
            rom_crc32: 0x1234_5678,
            game_code: Some("TEST".into()),
        })
    }

    /// "Turn on replay", then off: the state is captured and both files are written, and the
    /// header's `state crc32=` matches the state beside it.
    #[test]
    fn toggling_replay_writes_a_pair() {
        let dir = std::env::temp_dir().join(format!("gba-frontend-replay-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut emulator = emulator(&dir);

        let cycle = emulator.gba.cycles();
        let _ = emulator.toggle_replay();
        assert!(emulator.recording.is_some(), "the start state was captured and the log opened");
        let _ = emulator.toggle_replay();
        assert!(emulator.recording.is_none(), "turning it off clears the recording");

        let replay = std::fs::read_to_string(&emulator.paths.replay).unwrap();
        let state = std::fs::read(&emulator.paths.state).unwrap();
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

        let _ = emulator.toggle_timeline();
        assert!(emulator.gba.timeline_enabled(), "the toggle turned it on");
        emulator.gba.run(1);
        let _ = emulator.dump();
        let timeline = std::fs::read_to_string(&emulator.paths.timeline).unwrap();
        assert!(timeline.starts_with("# timeline:"), "{timeline}");

        let _ = emulator.toggle_timeline();
        assert!(!emulator.gba.timeline_enabled(), "the toggle turned it off");

        let _ = emulator.toggle_replay();
        emulator.gba.run(1);
        let _ = emulator.dump();
        assert!(emulator.paths.replay.exists() && emulator.paths.state.exists(), "the pair is written");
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

    /// A menu item is just an action: applying one does what its hotkey does, and `checked`
    /// reports the toggles the bar's check marks show.
    #[test]
    fn menu_actions_match_the_hotkeys() {
        let dir = std::env::temp_dir().join(format!("gba-frontend-menu-{}", std::process::id()));
        let mut emulator = emulator(&dir);
        let ctx = egui::Context::default();
        assert!(!emulator.checked(Action::Pause) && !emulator.checked(Action::Mute), "nothing toggled yet");
        assert!(emulator.checked(Action::ToggleLayer(Layer::Bg0)), "layers start visible");

        emulator.apply(&ctx, Action::Pause);
        emulator.apply(&ctx, Action::Mute);
        emulator.apply(&ctx, Action::FrameAdvance);
        assert!(emulator.frame_advance, "a frame advance was asked for");
        assert!(emulator.checked(Action::Pause) && emulator.checked(Action::Mute), "the toggles show");

        emulator.apply(&ctx, Action::Pause);
        assert!(!emulator.checked(Action::Pause), "and off again");
    }

    /// `checked` reads each toggle from whoever owns it: the frontend (`Controls`), the console
    /// (the timeline), the recording, and the viewport. A non-toggle is never checked.
    #[test]
    fn checked_reports_each_owner() {
        let dir = std::env::temp_dir().join(format!("gba-frontend-checked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut emulator = emulator(&dir);
        let ctx = egui::Context::default();
        assert!(!emulator.checked(Action::Fullscreen) && !emulator.checked(Action::TimelineToggle) && !emulator.checked(Action::ReplayRecord));

        emulator.apply(&ctx, Action::Fullscreen);
        emulator.apply(&ctx, Action::TimelineToggle);
        emulator.apply(&ctx, Action::ReplayRecord);
        assert!(emulator.checked(Action::Fullscreen), "the frontend's fullscreen");
        assert!(emulator.checked(Action::TimelineToggle), "the console's timeline");
        assert!(emulator.checked(Action::ReplayRecord), "the recording");
        assert!(!emulator.checked(Action::Screenshot), "a non-toggle is never checked");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// An action leaves a notice describing what it did: the state a toggle ended in, a file it
    /// wrote, or why it was refused.
    #[test]
    fn actions_leave_a_notice() {
        let dir = std::env::temp_dir().join(format!("gba-frontend-notice-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut emulator = emulator(&dir);
        let ctx = egui::Context::default();
        assert!(emulator.notice.is_none(), "nothing yet");

        emulator.apply(&ctx, Action::Pause);
        let notice = emulator.notice.as_ref().unwrap();
        assert_eq!((notice.text.as_str(), notice.error), ("Paused", false));

        emulator.volume = 50;
        emulator.apply(&ctx, Action::VolumeUp);
        assert_eq!(emulator.notice.as_ref().unwrap().text, "Volume 60%", "the new value");

        emulator.apply(&ctx, Action::SaveState(1));
        assert_eq!(emulator.notice.as_ref().unwrap().text, "Saved state 1");
        assert!(dir.join("game.ss1").exists(), "and the slot was written");

        emulator.apply(&ctx, Action::LoadState(5));
        let notice = emulator.notice.as_ref().unwrap();
        assert_eq!((notice.text.as_str(), notice.error), ("No state in slot 5", true), "a refusal is an error notice");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A notice is dropped once it's been up for its time.
    #[test]
    fn a_notice_expires() {
        let dir = std::env::temp_dir().join(format!("gba-frontend-notice-expiry-{}", std::process::id()));
        let mut emulator = emulator(&dir);
        emulator.notify("hello");
        let at = emulator.notice.as_ref().unwrap().shown_at;
        emulator.expire_notice(at);
        assert!(emulator.notice.is_some(), "still up the moment it appeared");
        emulator.expire_notice(at + NOTICE_DURATION);
        assert!(emulator.notice.is_none(), "gone after its time");
    }

    /// A layer toggle hides the layer (and shows it again), the notice says which way, and the
    /// menu's check marks follow.
    #[test]
    fn layer_toggles_hide_a_layer() {
        let dir = std::env::temp_dir().join(format!("gba-frontend-layer-{}", std::process::id()));
        let mut emulator = emulator(&dir);
        let ctx = egui::Context::default();
        assert!(!emulator.gba.layer_hidden(Layer::Bg0), "shown at the start");
        assert!(emulator.checked(Action::ToggleLayer(Layer::Bg0)), "so the menu checks it");

        emulator.apply(&ctx, Action::ToggleLayer(Layer::Bg0));
        assert!(emulator.gba.layer_hidden(Layer::Bg0), "hidden");
        assert!(!emulator.checked(Action::ToggleLayer(Layer::Bg0)), "the menu shows it hidden");
        assert_eq!(emulator.notice.as_ref().unwrap().text, "BG0 hidden");

        emulator.apply(&ctx, Action::ToggleLayer(Layer::Bg0));
        assert!(!emulator.gba.layer_hidden(Layer::Bg0), "shown again");
        assert!(emulator.checked(Action::ToggleLayer(Layer::Bg0)));
        assert_eq!(emulator.notice.as_ref().unwrap().text, "BG0 shown");
    }

    /// Reset builds a fresh console from the same ROM, carrying over the session's tracing (and
    /// dropping an input recording, whose run is over).
    #[test]
    fn reset_starts_a_fresh_console() {
        let dir = std::env::temp_dir().join(format!("gba-frontend-reset-{}", std::process::id()));
        let mut emulator = emulator(&dir);
        let fresh = emulator.gba.cycles();
        emulator.gba.run(1000);
        assert!(emulator.gba.cycles() > fresh, "the console has run");
        emulator.gba.enable_timeline(emulator.timeline_capacity);
        let _ = emulator.toggle_replay();
        assert!(emulator.recording.is_some());

        emulator.reset();
        assert_eq!(emulator.gba.cycles(), fresh, "a fresh console's time is back");
        assert!(emulator.gba.timeline_enabled(), "tracing is re-attached");
        assert!(emulator.recording.is_none(), "the recording is dropped");
    }

    /// A button's key, from the live bindings.
    fn key_of(bindings: &[(egui::Key, Button)], button: Button) -> egui::Key {
        bindings.iter().find(|&&(_, each)| each == button).unwrap().0
    }

    /// A rebind goes through `Input`'s checks (a taken key is refused), updates the live
    /// bindings, and writes the configuration back.
    #[test]
    fn rebinding_updates_the_bindings_and_the_file() {
        let dir = std::env::temp_dir().join(format!("gba-frontend-remap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut emulator = emulator(&dir);

        assert_eq!(emulator.rebind_button(Button::A, egui::Key::K), Ok(()));
        assert_eq!(key_of(&emulator.bindings, Button::A), egui::Key::K);
        assert!(emulator.rebind_button(Button::A, egui::Key::Z).is_err(), "Z is B's key");
        assert_eq!(key_of(&emulator.bindings, Button::A), egui::Key::K, "a refusal changes nothing");

        let chord = Chord { ctrl: true, shift: false, alt: false, key: egui::Key::F };
        assert_eq!(emulator.rebind_action(Action::Pause, Some(chord)), Ok(()));
        assert_eq!(emulator.hotkeys.get(Action::Pause), Some(chord));
        assert!(emulator.rebind_action(Action::Pause, Some(Chord::key(egui::Key::Tab))).is_err(), "Tab is fast_forward's");
        assert_eq!(emulator.hotkeys.get(Action::Pause), Some(chord), "the refusal left it alone");

        let text = std::fs::read_to_string(&emulator.config_path).unwrap();
        assert!(text.contains("a = \"K\""), "{text}");
        assert!(text.contains("pause = \"Ctrl+F\""), "{text}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Arming a row and pressing a key binds it (the capture reads the frame's key event);
    /// Escape cancels without binding.
    #[test]
    fn capturing_a_key_rebinds_or_cancels() {
        let dir = std::env::temp_dir().join(format!("gba-frontend-capture-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut emulator = emulator(&dir);
        let ctx = egui::Context::default();

        let press = |key: egui::Key| egui::RawInput {
            events: vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::default() }],
            ..Default::default()
        };

        emulator.remap.target = Some(RemapTarget::Button(Button::A));
        let _ = ctx.run_ui(press(egui::Key::K), |ui| emulator.capture_key(ui.ctx()));
        assert_eq!(key_of(&emulator.bindings, Button::A), egui::Key::K);
        assert!(emulator.remap.target.is_none(), "the row is disarmed after binding");

        emulator.remap.target = Some(RemapTarget::Button(Button::B));
        let _ = ctx.run_ui(press(egui::Key::Escape), |ui| emulator.capture_key(ui.ctx()));
        assert!(emulator.remap.target.is_none(), "Escape cancels");
        assert_eq!(key_of(&emulator.bindings, Button::B), egui::Key::Z, "B is unchanged");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The remap window pauses the game while it's open, and closing it puts back whatever the
    /// player had: running stays running, already-paused stays paused.
    #[test]
    fn the_remap_window_pauses_and_restores() {
        let dir = std::env::temp_dir().join(format!("gba-frontend-remap-pause-{}", std::process::id()));
        let mut emulator = emulator(&dir);

        emulator.remap.open = true;
        emulator.sync_remap_pause();
        assert!(emulator.controls.paused, "opening the window pauses");
        emulator.remap.open = false;
        emulator.sync_remap_pause();
        assert!(!emulator.controls.paused, "closing resumes a game that was running");

        emulator.controls.paused = true;
        emulator.remap.open = true;
        emulator.sync_remap_pause();
        assert!(emulator.controls.paused, "still paused while open");
        emulator.remap.open = false;
        emulator.sync_remap_pause();
        assert!(emulator.controls.paused, "a game paused by the player stays paused on close");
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
        let _ = emulator.save_state(2);
        assert!(dir.join("game.ss2").exists(), "the slot was written");
        emulator.gba.run(1000);
        assert_ne!(emulator.gba.cycles(), cycle, "the machine moved on");
        let _ = emulator.load_state(2);
        assert_eq!(emulator.gba.cycles(), cycle, "the slot is back");
        std::fs::remove_dir_all(&dir).ok();
    }
}
