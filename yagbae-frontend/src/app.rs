//! The window: runs the console at its pace, shows its frames scaled, feeds it the keyboard, and
//! writes its save. The decisions are in `session`; this is the glue to eframe.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use web_time::Instant;

use eframe::egui::{self, Color32, Rect, TextureHandle, TextureOptions, pos2, vec2};
use yagbae_core::state::{Button, Keys};
use yagbae_core::{Gba, Header, Replay, SCREEN_HEIGHT, SCREEN_WIDTH, Thumbnail};

use crate::audio::{Audio, QUEUE};
use crate::config::{Config, Pacing, Speed};
use crate::games::Games;
use crate::keys::{Action, ActionKind, Chord, Hotkeys, TOGGLE_LAYERS};
use crate::rtc;
use crate::session::{
    Anchors, Build, Device, Paths, Recording, Rewind, SaveTimer, TouchControls, color, controls, frames_due, game_code, image, keys_held, png, report_ring,
    scale_down, scale_up, state_slot_path, state_slot_time_path, timestamp, without_opposites,
};
use crate::store::Store;
use crate::touch::{Fingers, Pad, Side, Touch};

/// The window's size when the config asks for "the largest that fits" (scale 0).
pub const DEFAULT_WINDOW_SCALE: u32 = 3;
const SCREEN: [f32; 2] = [SCREEN_WIDTH as f32, SCREEN_HEIGHT as f32];
/// One step of volume up/down (percent).
const VOLUME_STEP: u8 = 10;
/// How long a notice (the last action's confirmation) stays on screen.
const NOTICE_DURATION: Duration = Duration::from_secs(2);
/// How long an uncapped fast-forward update emulates before presenting. The frame loop is
/// vsync-paced, so it would otherwise emulate once per refresh; this spends most of the refresh
/// emulating (leaving the rest to draw) for near-host-speed fast-forward.
const UNCAPPED_BUDGET: Duration = Duration::from_millis(14);

/// The flags the toggle actions flip, and the pause.
/// Hold flags are per-update, not kept here.
#[derive(Clone, Copy, Debug, Default)]
pub struct Controls {
    pub paused: bool,
    pub fast_forward_toggle: bool,
    /// Run below the GBA's rate (`video.slow_motion`).
    pub slow_motion: bool,
    /// The FPS / audio-health overlay (F10).
    pub overlay: bool,
    /// Muted (`mute`); the volume itself is kept, so unmuting restores it.
    pub muted: bool,
}

/// The hold actions whose chords are down this update.
#[derive(Clone, Copy, Debug, Default)]
struct Holds {
    /// Fast-forward's chord is held.
    fast_forward: bool,
    /// Rewind's chord is held.
    rewind: bool,
}

/// One update's input: the buttons, the hold chords, and the actions to apply.
#[derive(Default)]
struct Intent {
    /// The GBA buttons held this update.
    held: Keys,
    /// The hold actions whose chords are down.
    holds: Holds,
    /// The actions to apply, in order: the chords' presses, then the queued menu clicks.
    actions: Vec<Action>,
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

/// A save-state action requested from the slot panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlotAction {
    Save,
    Load,
}

/// A slot action waiting for a confirm: an overwrite (Save over an occupied slot) or a Load (which
/// throws away progress since the state).
#[derive(Clone, Copy, Debug)]
struct SlotRequest {
    slot: u8,
    action: SlotAction,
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

/// A file name for display, or the whole path if it has no name.
fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

/// The ROM a drag n' dropped file carries, as (a name to key it by, its bytes).
/// The web backend hands the bytes with the event; the native backend gives only a path, read here.
fn dropped_rom(ctx: &egui::Context) -> Option<(PathBuf, Vec<u8>)> {
    let file = ctx.input(|input| input.raw.dropped_files.first().cloned())?;
    if let Some(bytes) = file.bytes {
        return Some((PathBuf::from(file.name), bytes.to_vec()));
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(path) = file.path {
        let bytes = std::fs::read(&path).ok()?;
        return Some((path, bytes));
    }
    None
}

/// A platform's "Open ROM" picker. `Ok(Some((name, bytes)))` opens that ROM, `Ok(None)` means the
/// user cancelled, and `Err` is a failure to show (a file that wouldn't read). Only `native`
/// supplies one (`rfd`); the web and tests have none, and a dropped file works everywhere.
pub type RomDialog = fn() -> Result<Option<(PathBuf, Vec<u8>)>, String>;

/// The native picker's thread result: the chosen ROM's path and bytes, or `None` if cancelled.
pub type PickedRom = Result<Option<(PathBuf, Vec<u8>)>, String>;

/// A ROM the web picker handed over, waiting for the next `logic` to open it: the browser picker
/// is asynchronous, so it can't call `open_rom` directly. Native never sets one.
pub type PendingRom = std::rc::Rc<std::cell::RefCell<Option<(String, Vec<u8>)>>>;

/// What a caller supplies to start a session: the constructed console and sink, the settings and
/// where they live, where the game's files go, and the ROM's identity. `Emulator::new` derives
/// everything else, so a new derived field doesn't have to touch every caller.
pub struct Setup {
    pub gba: Gba,
    /// The host: keyboard + menu bar (`Desktop`) or the touch layout. The platform entry detects
    /// it (a coarse pointer on the web; `Desktop` natively).
    pub device: Device,
    /// Whether this is the browser build: the actions with no web place are unbound, and the
    /// rebind path refuses them (`Config::web_default`).
    pub web: bool,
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
    /// The per-game overrides (`games.toml`), applied when a ROM is opened at run time.
    pub games: Games,
    /// The platform's file picker for Open ROM, if it has one.
    pub rom_dialog: Option<RomDialog>,
}

pub struct Emulator {
    pub gba: Gba,
    /// The host: keyboard + menu bar (`Desktop`) or the touch layout.
    pub device: Device,
    /// Whether this is the browser build (the web-meaningless actions are unbound and refused).
    pub web: bool,
    /// A ROM the web picker handed over, waiting for `logic` (the picker is asynchronous). Native
    /// never sets one.
    pub web_rom: Option<PendingRom>,
    /// The on-screen touch controls' rectangles, from the last frame's layout.
    pub touch_pad: Pad,
    /// Which finger is on which control (multi-touch).
    pub fingers: Fingers,
    /// Whether a real touch has ever arrived; once it has, the desktop-mouse fallback is off (egui
    /// also derives a pointer from touch, so using both would double-report the primary finger).
    touch_seen: bool,
    pub bindings: [(egui::Key, Button); 10],
    pub hotkeys: Hotkeys,
    pub allow_opposite: bool,
    pub pacing: Pacing,
    /// How fast the fast-forward chord runs (`video.fast_forward`).
    pub fast_forward: Speed,
    /// How fast the fast-forward toggle runs (`video.fast_forward_toggle`).
    pub fast_forward_toggle_speed: Speed,
    /// 0: the largest that fits.
    pub scale: u32,
    /// Fullscreen now; the `fullscreen` action flips it. The picture fits the screen while set.
    pub fullscreen: bool,
    /// Every file this game reads and writes (save, states, replay, screenshot, timeline, clock).
    pub paths: Paths,
    /// The per-game overrides, applied when another ROM is opened.
    pub games: Games,
    /// The platform's file picker for Open ROM (`None` on the web and in tests).
    pub rom_dialog: Option<RomDialog>,
    /// The running picker's thread, while it's open: `logic` polls it each frame (the dialog
    /// blocks its own thread, not the UI's).
    pending_rom: Option<Receiver<PickedRom>>,
    /// The player's pause state when the picker opened, put back once it closes (the game is
    /// held paused while choosing a ROM).
    paused_before_rom: Option<bool>,
    /// What it takes to rebuild the console (`reset`).
    pub build: Build,
    /// Where the save is written (files, natively).
    pub store: Box<dyn Store>,
    /// The playing audio stream, if one started (`None` without an output device).
    pub audio: Option<Audio>,
    /// Whether sound has been started (or a start attempted). The web waits for a user gesture
    /// (`should_start_web_audio`); native starts at construction.
    pub audio_started: bool,
    /// The output volume, 0-100 (%), while not muted (`config.audio.volume` at start).
    pub volume: u8,
    /// The configuration, and where a setting changed at run time is written back.
    pub config: Config,
    pub config_path: PathBuf,
    pub save_timer: SaveTimer,
    /// The toggled settings, and the hold flags for this update.
    pub controls: Controls,
    /// The recent-frame snapshots the `rewind` action walks back through.
    pub rewind: Rewind,
    /// The recent machine snapshots a bug report falls back to (`design/report.md`).
    pub anchors: Anchors,
    /// The fractional part of a slow-motion frame not yet run (see `frames_for`).
    pub speed_carry: u64,
    /// The integer scale the picture last fit its window at (what `scale_up`/`down` step from
    /// while `video.scale` is 0).
    pub fit_scale: u32,
    /// The last action's confirmation, shown briefly (a "toast").
    pub notice: Option<Notice>,
    /// The key-remap window (Input ▸ Remap keys…).
    pub remap: Remap,
    /// The touch menu sheet (the ☰): whether it's open, and the player's pause state while it is.
    pub sheet_open: bool,
    pub sheet_paused_before: Option<bool>,
    /// The save-state panel (slots + thumbnails): whether it's open, the player's pause state while
    /// it is, and each slot's cached preview and whether it holds a state.
    pub states_open: bool,
    pub states_paused_before: Option<bool>,
    /// The About window (`Help ▸ About` / the touch sheet): the version and the BIOS licence.
    pub about_open: bool,
    slot_present: [bool; 9],
    slot_textures: [Option<TextureHandle>; 9],
    slot_times: [Option<String>; 9],
    /// The most recently used save-state slot (1-9): what `QuickSave`/`QuickLoad` target.
    pub last_slot: u8,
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
    pub timeline_capacity: yagbae_core::trace::TimelineCapacity,
    /// When emulation started (for pacing and notices).
    pub started: Instant,
    /// Real frames the timer has accounted for. `frames_due` targets and subtracts in these, so
    /// this stays in step with wall time.
    pub paced: u64,
    /// Emulated frames actually run since start, for the FPS overlay. Not `Gba::frames`, which a
    /// reset clears, and not `paced`, which counts real frames, not the fast-forward multiple.
    pub ran: u64,
    /// Paced updates since start: `video.render_every` counts these to skip display frames.
    pub updates: u64,
    pub texture: Option<TextureHandle>,
}

impl Emulator {
    /// Start a session: derive the live bindings, pacing, volume and timeline rings from the
    /// configuration, and default the rest.
    pub fn new(setup: Setup) -> Emulator {
        let Setup { gba, device, web, audio, config, config_path, store, paths, build, rom_crc32, game_code, games, rom_dialog } = setup;
        let bindings = config.input.buttons.bindings();
        let hotkeys = config.input.hotkeys.clone();
        let allow_opposite = config.input.allow_opposite_directions;
        let (pacing, fast_forward, fast_forward_toggle_speed, scale, fullscreen) =
            (config.video.pacing, config.video.fast_forward, config.video.fast_forward_toggle, config.video.scale, config.video.fullscreen);
        let volume = config.audio.volume;
        let save_timer = save_timer(config.saves.write_after_ms);
        let timeline_capacity = config.debug.capacity();
        let rewind = Rewind::new(config.rewind.interval, config.rewind.size, config.rewind.enabled);
        let (anchor_interval, anchor_size) = report_ring(config.report.anchor, config.report.window);
        let anchors = Anchors::new(anchor_interval, anchor_size);
        Emulator {
            gba,
            device,
            web,
            web_rom: None,
            touch_pad: Pad::default(),
            fingers: Fingers::default(),
            touch_seen: false,
            bindings,
            hotkeys,
            allow_opposite,
            pacing,
            fast_forward,
            fast_forward_toggle_speed,
            scale,
            fullscreen,
            paths,
            games,
            rom_dialog,
            pending_rom: None,
            paused_before_rom: None,
            build,
            store,
            audio,
            audio_started: !web,
            volume,
            config,
            config_path,
            save_timer,
            controls: Controls::default(),
            rewind,
            anchors,
            speed_carry: 0,
            fit_scale: DEFAULT_WINDOW_SCALE,
            notice: None,
            remap: Remap::default(),
            sheet_open: false,
            sheet_paused_before: None,
            states_open: false,
            states_paused_before: None,
            about_open: false,
            slot_present: [false; 9],
            slot_textures: std::array::from_fn(|_| None),
            slot_times: std::array::from_fn(|_| None),
            last_slot: 1,
            menu_actions: Vec::new(),
            recording: None,
            rom_crc32,
            game_code,
            timeline_capacity,
            started: Instant::now(),
            paced: 0,
            ran: 0,
            updates: 0,
            texture: None,
        }
    }

    /// Start the sound sink: enable the core's sample queue and build the host stream. Native does
    /// this at construction (no autoplay policy); the web defers to the first user gesture
    /// (`should_start_web_audio`), since the browser's `AudioContext` stays suspended until one.
    fn start_audio(&mut self) {
        if self.audio.is_some() {
            return;
        }
        let consumer = self.gba.enable_audio(QUEUE);
        match Audio::start(consumer, self.gba.audio_rate(), self.gba.audio_bias(), self.volume) {
            Ok(audio) => {
                self.audio = Some(audio);
                self.apply_volume();
            }
            Err(error) => {
                eprintln!("audio: {error}; running without sound");
                self.gba.disable_audio();
            }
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
        if self.web && action.web_unavailable() {
            return Err(format!("{} isn't available in the browser", action.label()));
        }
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
        self.rewind.clear();
        self.anchors.clear();
        self.reset_pacing();
    }

    /// Account for the real time since the last update without running it, and drop any half-run
    /// slow-motion frame: a rewind, a reset or a new ROM moved the machine back in time, so the
    /// pacer starts from here rather than racing to catch up. `started` and `ran` — the overlay's
    /// clock and count — are deliberately left alone, so the reported rate doesn't glitch.
    fn reset_pacing(&mut self) {
        if self.pacing == Pacing::Timer {
            let (due, skipped) = frames_due(self.started.elapsed(), 0);
            self.paced = due + skipped;
        }
        self.speed_carry = 0;
    }

    /// Open a ROM the web picker handed over between frames (the browser picker is asynchronous,
    /// so it can't call `open_rom` directly). Native has no such slot.
    fn poll_web_rom(&mut self, ctx: &egui::Context) {
        let Some(slot) = self.web_rom.clone() else { return };
        let Some((name, rom)) = slot.borrow_mut().take() else { return };
        let result = self.open_rom(ctx, Path::new(&name), &rom).map(|()| format!("Opened {name}"));
        self.report(result);
    }

    /// Whether the game is paused because the window/tab is hidden (`video.pause_when_hidden`).
    /// eframe sets the viewport's `occluded` on a hidden tab and on an occluded/minimized window,
    /// so `visible() == Some(false)` covers both; `None` (unknown) counts as visible.
    fn backgrounded(&self, ctx: &egui::Context) -> bool {
        self.config.video.pause_when_hidden && ctx.input(|input| input.viewport().visible()) == Some(false)
    }

    /// Put `picture` on the screen texture, making it the first time.
    fn set_texture(&mut self, ctx: &egui::Context, picture: egui::ColorImage) {
        match &mut self.texture {
            Some(texture) => texture.set(picture, TextureOptions::NEAREST),
            None => self.texture = Some(ctx.load_texture("screen", picture, TextureOptions::NEAREST)),
        }
    }

    /// Step back one snapshot (`rewind` requested): stop any recording, restore the previous
    /// machine and show it, and account for the time spent rewinding so the pacer doesn't race to
    /// catch up. Rewind is **opt-in**, so the first request turns it on: a fresh ring has nothing
    /// to step back to until frames run again, and the notice says so.
    fn step_back(&mut self, ctx: &egui::Context) {
        if !self.rewind.enabled() {
            self.rewind.set_enabled(true);
            self.notify("Rewind on");
        }
        if self.recording.take().is_some() {
            self.gba.stop_recording();
        }
        if self.rewind.back(&mut self.gba) {
            let picture = image(self.gba.frame());
            self.set_texture(ctx, picture);
        }
        self.reset_pacing();
    }

    /// Switch to another ROM at run time, from its **bytes** and a **name** to key it by (a path
    /// natively, the dropped/picked file's name on the web): apply its per-game overrides, load
    /// its save and clock, build a fresh console, and keep the session's settings (tracing, sound,
    /// the configuration).
    fn open_rom(&mut self, ctx: &egui::Context, name: &Path, rom: &[u8]) -> Result<(), String> {
        // A GBA ROM is at most 32 MB (the bus's ROM windows). A bigger file is an overdump or the
        // wrong file: refuse it with its size rather than silently running a truncated game. (The
        // core truncates too, as a safety net, but the frontend never reaches it oversized.)
        if rom.len() > yagbae_core::MAX_ROM_SIZE as usize {
            return Err(format!("{} is {:.1} MB; a GBA ROM is at most 32 MB", file_name(name), rom.len() as f64 / (1024.0 * 1024.0)));
        }
        let code = game_code(rom);
        let rom_crc32 = yagbae_core::crc32(rom);
        let game = self.games.game(code.as_deref());
        // The web build always uses the built-in Cult-of-GBA BIOS: no filesystem, no picker.
        let bios = if self.web {
            yagbae_core::BUILT_IN_BIOS.to_vec()
        } else {
            match &self.config.system.bios {
                Some(bios_path) => std::fs::read(bios_path).map_err(|error| format!("couldn't read the BIOS {}: {error}", bios_path.display()))?,
                None => yagbae_core::BUILT_IN_BIOS.to_vec(),
            }
        };
        let build = Build { rom: rom.to_vec(), bios, skip_boot: self.config.system.skip_boot, backup_type: game.backup_type, rtc: game.rtc == Some(true) };
        let paths = Paths::new(name, self.config.saves.directory.as_deref(), build.rtc);
        let save = self.store.load(&paths.save)?;
        let rtc = match &paths.rtc {
            Some(rtc_path) => Some(rtc::load(&*self.store, rtc_path)?.unwrap_or_default().parts()),
            None => None,
        };

        let (timeline, sound) = (self.gba.timeline_enabled(), self.audio.is_some());
        self.gba = build.console(save.as_deref(), rtc);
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

        self.build = build;
        self.paths = paths;
        self.rom_crc32 = rom_crc32;
        self.game_code = code;
        self.recording = None;
        self.rewind.clear();
        self.anchors.clear();
        self.save_timer = save_timer(self.config.saves.write_after_ms);
        self.texture = None;
        self.controls.paused = false;
        self.reset_pacing();
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(file_name(name)));
        Ok(())
    }

    /// One integer scale up or down (`scale` action), kept in `video.scale` like the volume.
    /// Steps from the window's own fit while `video.scale` is 0.
    fn rescale(&mut self, up: bool) {
        self.scale = if up { scale_up(self.scale, self.fit_scale) } else { scale_down(self.scale, self.fit_scale) };
        self.config.video.scale = self.scale;
        self.save_config();
        let text = if self.scale == 0 { "Scale: fit".to_string() } else { format!("Scale {}x", self.scale) };
        self.notify(text);
    }

    /// The integer scale the picture fits its window at, at least 1.
    fn fit_px(&self, available: egui::Vec2, pixels_per_point: f32) -> u32 {
        let fit = (available.x * pixels_per_point / SCREEN[0]).min(available.y * pixels_per_point / SCREEN[1]);
        fit.floor().max(1.0) as u32
    }

    /// The scale to draw at in physical pixels, for `available` points at `pixels_per_point`.
    /// Fullscreen always fits the screen at the largest integer scale, so a fixed `scale` chosen
    /// for the window doesn't leave the picture small on a monitor.
    fn scale_px(&self, fullscreen: bool, available: egui::Vec2, pixels_per_point: f32) -> f32 {
        let scale = if fullscreen { 0 } else { self.scale };
        if scale > 0 {
            return scale as f32;
        }
        self.fit_px(available, pixels_per_point) as f32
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
        self.store.save(&state_slot_time_path(&self.paths.save, slot), timestamp().as_bytes()).map_err(|error| error.to_string())?;
        self.last_slot = slot;
        Ok(format!("Saved state {slot}"))
    }

    /// Load slot `slot` (1-9) from `<save>.ss<slot>` (`Gba::load_state`), which checks it against
    /// this ROM and BIOS.
    fn load_state(&mut self, slot: u8) -> Result<String, String> {
        let path = state_slot_path(&self.paths.save, slot);
        match self.store.load(&path).map_err(|error| error.to_string())? {
            Some(bytes) => {
                self.gba.load_state(&bytes).map_err(|error| error.to_string())?;
                self.anchors.clear();
                self.last_slot = slot;
                Ok(format!("Loaded state {slot}"))
            }
            None => Err(format!("No state in slot {slot}")),
        }
    }

    /// This game's stored files as one bundle (`store::bundle`), for backup or a bug report.
    pub fn export_backup(&self) -> Result<Vec<u8>, String> {
        crate::store::export(&*self.store, &self.paths.backup_keys())
    }

    /// Write a bundle's entries back. Only this game's own keys are accepted, all-or-nothing. A
    /// restored save is picked up by the next save check; a slot's preview when the panel opens.
    pub fn import_backup(&mut self, bytes: &[u8]) -> Result<usize, String> {
        crate::store::import(&*self.store, &self.paths.backup_keys(), bytes)
    }

    /// Package the recent past into a bug report (`design/report.md`): the oldest anchor's state
    /// bytes and the input history from its cycle to now, as the `<name>.state` and
    /// `<name>.replay` pair. `None` if no anchor is held (the ring is off, or nothing has run).
    fn capture_report(&self) -> Option<(Vec<u8>, String)> {
        let (cycle, state) = self.anchors.oldest()?;
        let header = Header { rom_crc32: self.rom_crc32, game_code: self.game_code.clone(), state_crc32: yagbae_core::crc32(state) };
        let replay = Replay { header, end: Some(self.gba.cycles()), log: self.gba.input_since(cycle) };
        Some((state.to_vec(), replay.to_string()))
    }

    /// Write a bug report beside the save (`design/report.md`): the state + replay pair, the
    /// current frame as a PNG, and the manifest. `Err` is why it couldn't (no anchor yet, or a
    /// write failure).
    fn write_report(&mut self) -> Result<String, String> {
        let Some((state, replay)) = self.capture_report() else {
            return Err("No report yet: nothing has run".to_string());
        };
        let frame = png(self.gba.frame()).map_err(|error| error.to_string())?;
        let manifest = self.report_manifest();
        self.store.save(&self.paths.state, &state).map_err(|error| error.to_string())?;
        self.store.save(&self.paths.replay, replay.as_bytes()).map_err(|error| error.to_string())?;
        self.store.save(&self.paths.screenshot, &frame).map_err(|error| error.to_string())?;
        self.store.save(&self.paths.report, manifest.as_bytes()).map_err(|error| error.to_string())?;
        Ok(format!("Bug report saved ({} KB state)", state.len() / 1024))
    }

    /// The report's manifest (`design/report.md`), minimal for now.
    fn report_manifest(&self) -> String {
        let bios = if self.web || self.config.system.bios.is_none() { "built-in" } else { "dump" };
        format!(
            "format = 1\nemulator = \"{}\"\n\n[rom]\ncrc32 = \"{:08x}\"\ncode = \"{}\"\n\n[bios]\nkind = \"{bios}\"\n\n[end]\ncycle = {}\n",
            env!("CARGO_PKG_VERSION"),
            self.rom_crc32,
            self.game_code.as_deref().unwrap_or("-"),
            self.gba.cycles(),
        )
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
        if wrote.is_empty() { Ok("Timeline off; nothing to dump".to_string()) } else { Ok(format!("Wrote {}", wrote.join(" and "))) }
    }

    /// Read this update's input (re: what needs to be done this update).
    ///  forces the compiler to enforce the data-dependency order (read → apply → run → present)
    ///  The *semantic* order among otherwise-independent steps
    ///  (`set_keys` and the remap pause after the actions) is still only visible in `logic`, not enforced.
    fn read_intent(&mut self, ctx: &egui::Context) -> Intent {
        // While a remap row is armed, take the next key as its binding: the game sees neither
        // keys nor hold chords until it's bound (or Escape cancels).
        if self.remap.target.is_some() {
            self.capture_key(ctx);
            let actions = std::mem::take(&mut self.menu_actions);
            return Intent { held: Keys::default(), holds: Holds::default(), actions };
        }
        let bound = self.hotkeys.bindings();
        let (mut held, mut actions, fast_forward, rewind) = ctx.input(|input| {
            let (mut suppressed, mut fired, mut fast_forward, mut rewind) = (Vec::new(), Vec::new(), false, false);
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
                if action == Action::Rewind {
                    rewind = held;
                }
            }
            let held = keys_held(&self.bindings, |key| input.key_down(key) && !suppressed.contains(&key), self.allow_opposite);
            (held, fired, fast_forward, rewind)
        });
        if self.device == Device::Touch {
            let touches = self.touch_events(ctx);
            let touch_keys = self.fingers.update(&touches, &self.touch_pad, self.allow_opposite);
            for button in touch_keys.iter() {
                held.insert(button);
            }
            // Reapply opposite key guard
            held = without_opposites(held, self.allow_opposite);
        }
        actions.append(&mut self.menu_actions);
        Intent { held, holds: Holds { fast_forward, rewind }, actions }
    }

    /// This update's fingers: the raw `Event::Touch`es, or — until a real touch has ever arrived —
    /// the desktop mouse as a single finger, so the touch layout is usable (and testable) with a
    /// mouse. egui's . Only called for `Device::Touch`.
    fn touch_events(&mut self, ctx: &egui::Context) -> Vec<Touch> {
        const POINTER: u64 = u64::MAX;
        let (real, pos, pressed, released, down) = ctx.input(|input| {
            let real: Vec<Touch> = input
                .events
                .iter()
                .filter_map(|event| match event {
                    egui::Event::Touch { id, phase, pos, .. } => Some(Touch { id: id.0, phase: *phase, pos: *pos }),
                    _ => None,
                })
                .collect();
            (real, input.pointer.interact_pos(), input.pointer.primary_pressed(), input.pointer.primary_released(), input.pointer.primary_down())
        });
        if !real.is_empty() {
            self.touch_seen = true;
            return real;
        }
        if self.touch_seen {
            return Vec::new();
        }
        let mut synthetic = Vec::new();
        if pressed {
            if let Some(pos) = pos {
                synthetic.push(Touch { id: POINTER, phase: egui::TouchPhase::Start, pos });
            }
        } else if released {
            synthetic.push(Touch { id: POINTER, phase: egui::TouchPhase::End, pos: pos.unwrap_or(egui::Pos2::ZERO) });
        } else if down && let Some(pos) = pos {
            synthetic.push(Touch { id: POINTER, phase: egui::TouchPhase::Move, pos });
        }
        synthetic
    }

    /// Apply this update's actions (the chords' presses, then the menu clicks), returning whether
    /// the run loop should run a frame while paused. Runs before `set_keys` and the remap pause,
    /// so those settle the frame whichever actions fired.
    fn apply_actions(&mut self, ctx: &egui::Context, actions: &[Action]) -> bool {
        let mut advance = false;
        for &action in actions {
            advance |= self.apply(ctx, action);
        }
        advance
    }

    /// Apply one action: the hotkeys and the menu bar both go through here, so a menu item does
    /// exactly what its chord does. Most actions leave a notice (the transient confirmation).
    /// Returns whether the action asked the run loop to run a frame while paused.
    fn apply(&mut self, ctx: &egui::Context, action: Action) -> bool {
        match action {
            Action::Pause => {
                self.controls.paused = !self.controls.paused;
                self.notify(if self.controls.paused { "Paused" } else { "Running" });
            }
            Action::FastForwardToggle => {
                self.controls.fast_forward_toggle = !self.controls.fast_forward_toggle;
                self.notify(if self.controls.fast_forward_toggle { "Fast-forward on" } else { "Fast-forward off" });
            }
            Action::FrameAdvance => return true,
            Action::Reset => {
                self.reset();
                self.notify("Reset");
            }
            Action::SlowMotion => {
                self.controls.slow_motion = !self.controls.slow_motion;
                self.notify(if self.controls.slow_motion { "Slow motion on" } else { "Slow motion off" });
            }
            Action::ScaleUp => self.rescale(true),
            Action::ScaleDown => self.rescale(false),
            // A hold, handled from `Intent.holds` in `logic`; nothing to do here.
            Action::Rewind => {}
            Action::RewindToggle => {
                let enabled = !self.rewind.enabled();
                self.rewind.set_enabled(enabled);
                self.notify(if enabled { "Rewind on" } else { "Rewind off" });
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
            Action::Report => {
                let result = self.write_report();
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
            Action::QuickSave => {
                let result = self.save_state(self.last_slot);
                self.report(result);
            }
            Action::QuickLoad => {
                let result = self.load_state(self.last_slot);
                self.report(result);
            }
            Action::OpenRom => match self.rom_dialog {
                None => self.notify_error("No ROM picker; drop a file on the window"),
                Some(dialog) => {
                    if self.pending_rom.is_some() {
                        self.notify("Already choosing a ROM…");
                    } else {
                        // The dialog blocks whatever thread runs it, and a blocked UI thread
                        // makes the OS offer to force-quit; so run it off-thread and poll.
                        let (sender, receiver) = mpsc::channel();
                        std::thread::spawn(move || {
                            let _ = sender.send(dialog());
                        });
                        self.pending_rom = Some(receiver);
                        // Hold the game paused while the dialog is open.
                        self.paused_before_rom = Some(self.controls.paused);
                        self.controls.paused = true;
                        self.notify("Choosing a ROM…");
                    }
                }
            },
            Action::FastForward => {}
        }
        false
    }

    /// Check the Open ROM picker's thread: if it finished this frame, open the picked ROM (or
    /// show its failure) and return true. `logic` calls this every frame; the tests call it to
    /// wait for their stand-in picker.
    fn poll_rom_dialog(&mut self, ctx: &egui::Context) -> bool {
        let Some(receiver) = self.pending_rom.as_ref() else { return false };
        let picked = match receiver.try_recv() {
            Ok(picked) => picked,
            Err(TryRecvError::Empty) => return false, // still open
            Err(TryRecvError::Disconnected) => Err("the ROM picker stopped".to_string()),
        };
        self.pending_rom = None;
        match picked {
            Ok(Some((name, rom))) => {
                let result = self.open_rom(ctx, &name, &rom).map(|()| format!("Opened {}", file_name(&name)));
                self.report(result);
            }
            Ok(None) => {} // cancelled
            Err(error) => self.notify_error(error),
        }
        // The picker held the game paused; put the player's own state back (as the remap window
        // does, so a game already paused stays paused).
        self.controls.paused = self.paused_before_rom.take().unwrap_or(false);
        true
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
            Action::SlowMotion => self.controls.slow_motion,
            Action::Fullscreen => self.fullscreen,
            Action::Mute => self.controls.muted,
            Action::Overlay => self.controls.overlay,
            Action::ReplayRecord => self.recording.is_some(),
            Action::TimelineToggle => self.gba.timeline_enabled(),
            Action::RewindToggle => self.rewind.enabled(),
            Action::ToggleLayer(layer) => !self.gba.layer_hidden(layer),
            _ => false,
        }
    }

    /// The picture, drawn in the central area below the menu bar: the frame scaled and centred
    /// on black, the health overlay when it's on, and the last action's notice.
    fn picture(&mut self, ui: &mut egui::Ui) {
        let area = ui.max_rect();
        let pixels_per_point = ui.ctx().pixels_per_point();
        // Remember the window's own fit, so `scale_up`/`down` can step from it while `scale` is 0.
        self.fit_scale = self.fit_px(area.size(), pixels_per_point);
        if let Some(texture) = &self.texture {
            let scale = self.scale_px(self.fullscreen, area.size(), pixels_per_point);
            let size = vec2(SCREEN[0], SCREEN[1]) * scale / pixels_per_point;
            let screen = Rect::from_center_size(area.center(), size);
            let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            ui.painter().image(texture.id(), screen, whole, Color32::WHITE);
        }

        // The FPS / audio-health overlay (`F10`): the rate, and the transport's crackle signals.
        if self.controls.overlay {
            let fps = self.ran as f64 / self.started.elapsed().as_secs_f64().max(1e-9);
            let underruns = self.audio.as_ref().map_or(0, Audio::underruns);
            let dropped = self.gba.audio_dropped().unwrap_or(0);
            let rewound = self.rewind.len();
            let volume = if self.controls.muted { "muted".to_string() } else { format!("{}%", self.volume) };
            let text = format!("{fps:.1} fps\nvolume {volume}\nunderruns {underruns}\ndropped {dropped}\nrewind {rewound}");
            ui.painter().text(area.left_top() + vec2(8.0, 8.0), egui::Align2::LEFT_TOP, text, egui::FontId::monospace(14.0), Color32::LIGHT_GREEN);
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

    /// How many frames to run this update, `elapsed` into real time: none while paused (unless a
    /// frame advance fired), otherwise the frames the clock owes times the speed. Fast-forward is
    /// a multiple, slow motion a divisor whose remainder is carried, so it runs a frame every few
    /// updates rather than none. The clock (`paced`) counts real frames, so a multiple never
    /// disturbs what `frames_due` targets and subtracts.
    fn frames_for(&mut self, elapsed: Duration, fast_forward: Option<u32>, advance: bool) -> u64 {
        if self.controls.paused {
            return u64::from(advance);
        }
        let (num, den) = match fast_forward {
            Some(multiple) => (u64::from(multiple.max(1)), 1),
            None if self.controls.slow_motion => (1, u64::from(self.config.video.slow_motion.max(1))),
            None => (1, 1),
        };
        let base = match self.pacing {
            Pacing::Timer => {
                let (due, skipped) = frames_due(elapsed, self.paced);
                self.paced += due + skipped;
                due
            }
            Pacing::Vsync => 1,
        };
        let scaled = u128::from(base) * u128::from(num) + u128::from(self.speed_carry);
        self.speed_carry = (scaled % u128::from(den)) as u64;
        (scaled / u128::from(den)) as u64
    }

    /// Run the frames this update is due, at the current speed (fast-forward, or a single frame
    /// for a frame advance while paused). Returns how many ran; the overlay's count adds them.
    fn run_frames(&mut self, holds: Holds, advance: bool) -> u64 {
        let speed = match (self.controls.fast_forward_toggle, holds.fast_forward) {
            (true, true) => Some(self.fast_forward_toggle_speed.faster(self.fast_forward)),
            (true, false) => Some(self.fast_forward_toggle_speed),
            (false, true) => Some(self.fast_forward),
            (false, false) => None,
        };
        let run = match speed {
            // Uncapped: run until this update's budget is spent (a paused console just advances).
            Some(Speed::Uncapped) if !self.controls.paused => self.run_uncapped(Instant::now() + UNCAPPED_BUDGET, advance),
            Some(Speed::Uncapped) | None => self.run_paced(None, advance),
            Some(Speed::Multiple(multiple)) => self.run_paced(Some(multiple), advance),
        };
        if run > 0 {
            self.updates = self.updates.wrapping_add(1);
        }
        self.ran += run;
        run
    }

    /// The clocked run: the frames the clock owes, times `speed`, drawing only the last.
    fn run_paced(&mut self, speed: Option<u32>, advance: bool) -> u64 {
        let run = self.frames_for(self.started.elapsed(), speed, advance);
        let rewind_on = self.rewind.enabled();
        let shown = run > 0 && (advance || self.show_this_update());
        for frame in 0..run {
            self.run_one(rewind_on || (shown && frame + 1 == run));
        }
        run
    }

    /// Uncapped: whole frames until `deadline` so the batch fills the update's time budget. Only
    /// the batch's first frame is drawn; `present` shows that picture while the rest advance time
    /// (a one-batch lag is invisible while fast-forwarding). The pacer is reset after, since the
    /// clock kept running while the batch did, so releasing fast-forward owes no catch-up burst.
    fn run_uncapped(&mut self, deadline: Instant, advance: bool) -> u64 {
        let rewind_on = self.rewind.enabled();
        let shown = advance || self.show_this_update();
        let mut run = 0;
        loop {
            self.run_one(rewind_on || (shown && run == 0));
            run += 1;
            if Instant::now() >= deadline {
                break;
            }
        }
        // The first frame drew, so let `present` take the picture (the later frames kept it).
        if shown && !rewind_on {
            self.gba.set_render_enabled(true);
        }
        self.reset_pacing();
        run
    }

    /// One frame: rewind's snapshot and the report anchor, then the frame, drawn or not.
    fn run_one(&mut self, render: bool) {
        self.gba.set_render_enabled(render);
        self.rewind.record(&self.gba);
        // The report anchor ring: coarse and on by default. Trim the core's input history to the
        // same window when an anchor is taken, so it stays bounded.
        if self.config.report.enabled && self.anchors.record(&mut self.gba) {
            let oldest = self.anchors.oldest().map(|(cycle, _)| cycle);
            if let Some(cycle) = oldest {
                self.gba.trim_history(cycle);
            }
        }
        self.gba.run_frame();
    }

    /// Whether this update draws (`video.render_every`); every update when it's 1.
    fn show_this_update(&self) -> bool {
        let every = self.config.video.render_every;
        every <= 1 || self.updates.is_multiple_of(u64::from(every))
    }

    /// After the frames ran: hand the audio callback the console's current `SOUNDBIAS` values (a
    /// frame may have changed them), and put the new picture on the screen.
    fn present(&mut self, ctx: &egui::Context, ran: u64) {
        if let Some(audio) = &self.audio {
            audio.set_dac_rate(self.gba.audio_rate());
            audio.set_bias(self.gba.audio_bias());
        }
        // A skipped update keeps the old picture: only update the texture when the last frame drew.
        if ran > 0 && self.gba.render_enabled() {
            let picture = image(self.gba.frame());
            self.set_texture(ctx, picture);
        }
    }

    /// The per-update bookkeeping that isn't a frame: drop an expired notice, and write the save
    /// (and the clock) once the save has settled.
    fn tick(&mut self) {
        let now = self.started.elapsed();
        self.expire_notice(now);
        if self.save_timer.update(self.gba.save_changed(), now) {
            self.write_save();
            self.write_rtc();
        }
    }

    /// Hold the game paused while the touch menu sheet is open, and put back the player's pause
    /// state when it closes (a game already paused stays paused).
    fn sync_sheet_pause(&mut self) {
        if self.sheet_open {
            if self.sheet_paused_before.is_none() {
                self.sheet_paused_before = Some(self.controls.paused);
            }
            self.controls.paused = true;
        } else if let Some(paused) = self.sheet_paused_before.take() {
            self.controls.paused = paused;
        }
    }

    /// Hold the game paused while the save-state panel is open (like the remap window and sheet).
    fn sync_states_pause(&mut self) {
        if self.states_open {
            if self.states_paused_before.is_none() {
                self.states_paused_before = Some(self.controls.paused);
            }
            self.controls.paused = true;
        } else if let Some(paused) = self.states_paused_before.take() {
            self.controls.paused = paused;
        }
    }

    /// Open the save-state panel, reading every slot's preview.
    fn open_states(&mut self, ctx: &egui::Context) {
        self.states_open = true;
        self.refresh_slots(ctx);
    }

    /// Read each slot through the `Store`: whether it holds a state, and its thumbnail as a texture.
    fn refresh_slots(&mut self, ctx: &egui::Context) {
        for slot in 1..=9 {
            self.refresh_slot(ctx, slot);
        }
    }

    /// Read one slot's bytes and cache its preview (empty, saved-without-preview, or a thumbnail).
    fn refresh_slot(&mut self, ctx: &egui::Context, slot: u8) {
        let index = usize::from(slot) - 1;
        let bytes = self.store.load(&state_slot_path(&self.paths.save, slot)).ok().flatten();
        self.slot_present[index] = bytes.is_some();
        self.slot_times[index] = if bytes.is_some() {
            self.store.load(&state_slot_time_path(&self.paths.save, slot)).ok().flatten().and_then(|bytes| String::from_utf8(bytes).ok())
        } else {
            None
        };
        let image = bytes
            .as_deref()
            .and_then(Thumbnail::from_state)
            .map(|thumbnail| egui::ColorImage::new([thumbnail.width(), thumbnail.height()], thumbnail.pixels().map(color).collect()));
        self.slot_textures[index] = image.map(|image| ctx.load_texture(format!("slot-{slot}"), image, TextureOptions::NEAREST));
    }

    /// The save-state panel (`File ▸ Save states…` / the touch sheet): a 3×3 grid of slots, each
    /// with its preview and Save / Load. An overwrite or a load waits for a confirm.
    fn states_window(&mut self, ctx: &egui::Context) {
        if !self.states_open {
            return;
        }
        let mut open = self.states_open;
        let mut requested = None;
        egui::Window::new("Save states").open(&mut open).resizable(false).show(ctx, |ui| {
            egui::Grid::new("save-states").num_columns(3).spacing([8.0, 8.0]).show(ui, |ui| {
                for slot in 1..=9u8 {
                    let index = usize::from(slot) - 1;
                    ui.vertical(|ui| {
                        match &self.slot_textures[index] {
                            Some(texture) => {
                                ui.image((texture.id(), egui::vec2(120.0, 80.0)));
                            }
                            None => {
                                let (rect, _) = ui.allocate_exact_size(egui::vec2(120.0, 80.0), egui::Sense::hover());
                                ui.painter().rect_filled(rect, 4.0, Color32::from_black_alpha(80));
                                let text = if self.slot_present[index] { "no preview" } else { "empty" };
                                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(13.0), Color32::from_gray(160));
                            }
                        }
                        ui.strong(format!("Slot {slot}"));
                        if let Some(time) = &self.slot_times[index] {
                            ui.small(time);
                        }
                        ui.horizontal(|ui| {
                            if ui.button("Save").clicked() {
                                requested = Some(SlotRequest { slot, action: SlotAction::Save });
                            }
                            if self.slot_present[index] && ui.button("Load").clicked() {
                                requested = Some(SlotRequest { slot, action: SlotAction::Load });
                            }
                        });
                    });
                    if slot % 3 == 0 {
                        ui.end_row();
                    }
                }
            });
        });
        self.states_open = open;
        if let Some(request) = requested {
            self.execute_slot(ctx, request);
        }
    }

    /// Run a slot action: save or load, then close the panel (which unpauses, via
    /// `sync_states_pause`). A save refreshes that slot's cached preview first.
    fn execute_slot(&mut self, ctx: &egui::Context, request: SlotRequest) {
        match request.action {
            SlotAction::Save => {
                let result = self.save_state(request.slot);
                self.report(result);
                self.refresh_slot(ctx, request.slot);
            }
            SlotAction::Load => {
                let result = self.load_state(request.slot);
                self.report(result);
            }
        }
        self.states_open = false;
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

    /// The About window (`Help ▸ About` / the touch sheet): the version, what the app is, and the
    /// built-in BIOS's licence.
    fn about_window(&mut self, ctx: &egui::Context) {
        if !self.about_open {
            return;
        }
        let mut open = self.about_open;
        egui::Window::new("About").open(&mut open).resizable(false).show(ctx, |ui| {
            ui.set_max_width(460.0);
            ui.heading(format!("YAGBAE {}", env!("CARGO_PKG_VERSION")));
            ui.label("A Game Boy Advance emulator. Because we definitely needed another one of these.");
            ui.separator();
            ui.label("The built-in BIOS is the Cult-of-GBA BIOS (MIT):");
            ui.hyperlink_to("github.com/Cult-of-GBA/BIOS", "https://github.com/Cult-of-GBA/BIOS");
            ui.add_space(4.0);
            egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                ui.add(egui::Label::new(egui::RichText::new(yagbae_core::BUILT_IN_BIOS_LICENSE).monospace().size(11.0)).wrap());
            });
        });
        self.about_open = open;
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

    /// The desktop/web layout: the menu bar on top, the picture filling the rest. The keyboard
    /// (and later a gamepad) is the input; there are no touch controls.
    fn ui_desktop(&mut self, ui: &mut egui::Ui) {
        let clicks = {
            let checked = |action: Action| self.checked(action);
            menubar(ui, &self.hotkeys, self.web, &checked)
        };
        self.menu_actions.extend(clicks.actions);
        if clicks.remap {
            self.remap.open = true;
        }
        if clicks.states {
            self.open_states(ui.ctx());
        }
        if clicks.about {
            self.about_open = true;
        }
        self.picture_panel(ui);
    }

    /// The touch layout: the picture, with the on-screen controls reserved beside/below it, or
    /// (no room) overlaid on it. The controls are drawn here; their rectangles are kept in
    /// `touch_pad` for `logic` to hit-test the next update.
    fn ui_touch(&mut self, ui: &mut egui::Ui) {
        let available = ui.max_rect().size();
        let mut pad = Pad::default();
        match controls(self.device, available) {
            // Reserved space is claimed before the central panel takes the rest.
            TouchControls::Bottom { height } => {
                egui::Panel::bottom("touch-controls-bottom").exact_size(height).show(ui, |ui| {
                    let band = Pad::band(ui.max_rect());
                    draw_pad(ui.painter(), &band, &self.fingers);
                    pad.buttons.extend(band.buttons);
                });
                self.picture_panel(ui);
            }
            TouchControls::Sides { width } => {
                egui::Panel::left("touch-controls-left").exact_size(width).show(ui, |ui| {
                    let left = Pad::gutter(ui.max_rect(), Side::Left);
                    draw_pad(ui.painter(), &left, &self.fingers);
                    pad.buttons.extend(left.buttons);
                });
                egui::Panel::right("touch-controls-right").exact_size(width).show(ui, |ui| {
                    let right = Pad::gutter(ui.max_rect(), Side::Right);
                    draw_pad(ui.painter(), &right, &self.fingers);
                    pad.buttons.extend(right.buttons);
                });
                self.picture_panel(ui);
            }
            // No room to reserve: the picture first, then the controls painted over it.
            TouchControls::Overlay => {
                self.picture_panel(ui);
                let band = Pad::band(ui.max_rect());
                let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("touch-controls")));
                draw_pad(&painter, &band, &self.fingers);
                pad.buttons.extend(band.buttons);
            }
            TouchControls::None => self.picture_panel(ui),
        }
        self.touch_pad = pad;
        self.touch_menu(ui.ctx());
    }

    /// The touch menu (the ☰) and, when open, the bottom sheet over the game. Only the touch
    /// layout has it; desktop uses the menu bar.
    fn touch_menu(&mut self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::new("touch-menu-button")).order(egui::Order::Foreground).anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 8.0)).show(
            ctx,
            |ui| {
                let label = if self.sheet_open { "Close" } else { "Menu" };
                if ui.button(label).clicked() {
                    self.sheet_open = !self.sheet_open;
                }
            },
        );
        if self.sheet_open {
            self.sheet(ctx);
        }
    }

    /// The bottom sheet: the touch-sized menu over the same actions, so a phone without a keyboard
    /// can reach them. Toggles show their state; clicking runs the action. Opening pauses the game
    /// (`sync_sheet_pause`).
    fn sheet(&mut self, ctx: &egui::Context) {
        // On a short screen (landscape) the sheet would run off the top edge; cap its height and let
        // it scroll instead.
        let max_height = (ctx.content_rect().height() - 32.0).max(160.0);
        egui::Area::new(egui::Id::new("touch-menu-sheet")).order(egui::Order::Foreground).anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -8.0)).show(
            ctx,
            |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_max_width(330.0);
                    egui::ScrollArea::vertical().max_height(max_height).show(ui, |ui| {
                        ui.set_max_width(330.0);
                        ui.strong("Menu");
                        ui.separator();
                        egui::Grid::new("touch-menu-grid").num_columns(2).spacing([8.0, 8.0]).show(ui, |ui| {
                            for (index, action) in sheet_actions(self.web).into_iter().enumerate() {
                                let text = if self.checked(action) { format!("✓ {}", action.label()) } else { action.label() };
                                if ui.add_sized([150.0, 40.0], egui::Button::new(text)).clicked() {
                                    self.apply(ctx, action);
                                }
                                if index % 2 == 1 {
                                    ui.end_row();
                                }
                            }
                        });
                        ui.separator();
                        if ui.add_sized([ui.available_width(), 40.0], egui::Button::new("Save states")).clicked() {
                            self.sheet_open = false;
                            self.open_states(ctx);
                        }
                        if ui.add_sized([ui.available_width(), 40.0], egui::Button::new("About")).clicked() {
                            self.sheet_open = false;
                            self.about_open = true;
                        }
                        if ui.add_sized([ui.available_width(), 40.0], egui::Button::new("Close")).clicked() {
                            self.sheet_open = false;
                        }
                    });
                });
            },
        );
    }

    /// The picture on its own, filling the area it's given.
    fn picture_panel(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(Color32::BLACK)).show(ui, |ui| self.picture(ui));
    }
}

/// Draw the on-screen touch controls: a translucent "glass" fill that brightens while a finger is
/// on it, so the controls read over both the black control bands and the picture itself.
fn draw_pad(painter: &egui::Painter, pad: &Pad, fingers: &Fingers) {
    for &(button, rect) in &pad.buttons {
        let down = fingers.is_down(button);
        let fill = if down { Color32::from_rgba_unmultiplied(255, 255, 255, 70) } else { Color32::from_rgba_unmultiplied(0, 0, 0, 70) };
        let stroke = egui::Stroke::new(1.5, Color32::from_rgba_unmultiplied(255, 255, 255, 120));
        let rounding = (rect.width().min(rect.height()) * 0.5).min(18.0);
        painter.rect(rect, rounding, fill, stroke, egui::StrokeKind::Inside);
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label(button),
            egui::FontId::proportional((rect.height() * 0.4).clamp(10.0, 22.0)),
            Color32::from_rgba_unmultiplied(255, 255, 255, 220),
        );
    }
}

/// A control's glyph, ASCII so it renders in the default font.
fn label(button: Button) -> &'static str {
    match button {
        Button::Up => "^",
        Button::Down => "v",
        Button::Left => "<",
        Button::Right => ">",
        Button::Start => "STA",
        Button::Select => "SEL",
        other => other.name(),
    }
}

impl eframe::App for Emulator {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        //   read input (no side effects) -> apply the actions it found -> settle the frame's
        //   keys and pause -> run the frames due -> show the result -> per-update bookkeeping.
        // A picker that finished since last frame opens before this frame's input settles.
        self.poll_rom_dialog(ctx);
        self.poll_web_rom(ctx);
        // The web starts sound only on the first user gesture: the browser's `AudioContext` stays
        // suspended until one. eframe runs this `logic` call synchronously inside pointer/key
        // handlers, so cpal's `resume()` lands within the gesture.
        let interacted = ctx.input(|input| input.pointer.any_pressed() || input.pointer.any_released() || input.pointer.any_down());
        if should_start_web_audio(self.web, self.audio_started, interacted) {
            self.audio_started = true;
            self.start_audio();
        }
        let intent = self.read_intent(ctx);
        let advance = self.apply_actions(ctx, &intent.actions);

        // A ROM dropped on the window opens it (native and web alike); this frame's keys still
        // apply to whatever console ends up live.
        if let Some((name, rom)) = dropped_rom(ctx) {
            match self.open_rom(ctx, &name, &rom) {
                Ok(()) => self.notify(format!("Opened {}", file_name(&name))),
                Err(error) => self.notify_error(error),
            }
        }

        // After the actions (and any ROM switch): a Reset must get this frame's keys, and a Pause
        // toggle must not override the remap window's hold.
        self.gba.set_keys(intent.held);
        self.sync_remap_pause();
        self.sync_sheet_pause();
        self.sync_states_pause();

        // Hidden (a backgrounded tab, a minimized window): run nothing, and keep the pacing clock
        // in step so the hidden time isn't owed as catch-up when it returns.
        let backgrounded = self.backgrounded(ctx);
        if backgrounded {
            self.reset_pacing();
        }

        // Rewind (its held chord): step back one snapshot, run nothing this update, and restart
        // the pacing clock (the machine moved back in time).
        let rewinding = intent.holds.rewind && !backgrounded;
        if rewinding {
            self.step_back(ctx);
        }
        let ran = if rewinding || backgrounded { 0 } else { self.run_frames(intent.holds, advance) };
        self.present(ctx, ran);
        self.tick();
        ctx.request_repaint();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        match self.device {
            Device::Desktop => self.ui_desktop(ui),
            Device::Touch => self.ui_touch(ui),
        }
        self.remap_window(ui.ctx());
        self.states_window(ui.ctx());
        self.about_window(ui.ctx());
    }

    // Specify on_exit for both frontends b/c the call sig is different
    #[cfg(target_arch = "wasm32")]
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.write_rtc();
    }

    #[cfg(not(target_arch = "wasm32"))]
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
    states: bool,
    about: bool,
}

/// Whether the web build should start sound on this update: once, on the first user gesture (the
/// browser keeps the `AudioContext` suspended until one). Native starts at construction.
fn should_start_web_audio(web: bool, started: bool, interacted: bool) -> bool {
    web && !started && interacted
}

/// The actions the touch menu sheet offers: the ones a phone without a keyboard can use. The
/// actions that do nothing in the browser (`web_unavailable`) are left out.
fn sheet_actions(web: bool) -> Vec<Action> {
    [
        Action::Reset,
        Action::Report,
        Action::QuickSave,
        Action::QuickLoad,
        Action::FastForwardToggle,
        Action::SlowMotion,
        Action::RewindToggle,
        Action::Mute,
        Action::VolumeUp,
        Action::VolumeDown,
    ]
    .into_iter()
    .filter(|action| !(web && action.web_unavailable()))
    .collect()
}

/// The top menu bar: the implemented actions as menu items, grouped the way a person looks for
/// them. `checked` answers whether an action's ✓ is shown (the emulator's state, in one place).
/// Returns the items clicked this frame, for `logic` to apply, so a menu item and its hotkey run
/// the same code (and menus work on a phone with no keyboard). On the web the **Open ROM** item
/// is left out: the browser's corner **Open ROM** `<label>` is that entry point.
fn menubar(ui: &mut egui::Ui, hotkeys: &Hotkeys, web: bool, checked: &dyn Fn(Action) -> bool) -> MenuClicks {
    let mut clicked = Vec::new();
    let mut remap = false;
    let mut states = false;
    let mut about = false;
    egui::Panel::top("menubar").show(ui, |ui| {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if !web {
                    item(ui, &mut clicked, Action::OpenRom, false, hotkeys);
                }
                if ui.button("Save states…").clicked() {
                    states = true;
                    ui.close();
                }
                item(ui, &mut clicked, Action::QuickSave, false, hotkeys);
                item(ui, &mut clicked, Action::QuickLoad, false, hotkeys);
                ui.separator();
                item(ui, &mut clicked, Action::Screenshot, false, hotkeys);
                item(ui, &mut clicked, Action::Report, false, hotkeys);
                ui.separator();
                item(ui, &mut clicked, Action::Quit, false, hotkeys);
            });
            ui.menu_button("Emulator", |ui| {
                item(ui, &mut clicked, Action::Pause, checked(Action::Pause), hotkeys);
                item(ui, &mut clicked, Action::FrameAdvance, false, hotkeys);
                item(ui, &mut clicked, Action::Reset, false, hotkeys);
                item(ui, &mut clicked, Action::RewindToggle, checked(Action::RewindToggle), hotkeys);
                ui.separator();
                item(ui, &mut clicked, Action::FastForwardToggle, checked(Action::FastForwardToggle), hotkeys);
                item(ui, &mut clicked, Action::SlowMotion, checked(Action::SlowMotion), hotkeys);
                item(ui, &mut clicked, Action::ScaleUp, false, hotkeys);
                item(ui, &mut clicked, Action::ScaleDown, false, hotkeys);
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
            ui.menu_button("Help", |ui| {
                if ui.button("About YAGBAE…").clicked() {
                    about = true;
                    ui.close();
                }
            });
        });
    });
    MenuClicks { actions: clicked, remap, states, about }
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
mod tests;
