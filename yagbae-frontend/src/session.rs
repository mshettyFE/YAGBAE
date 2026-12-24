//! The frontend's logic, as plain functions: colours, keys, pacing, when to write a save, where
//! files go. No window, so all of it is tested; `app.rs` is the thin layer on top.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Duration;

use eframe::egui::{self, Color32, ColorImage};
use yagbae_core::state::{Button, Keys};
use yagbae_core::{BackupType, Cartridge, DateTime, Frame, Gba, Header, InputLog, MachineState, Replay, RtcSettings, SCREEN_HEIGHT, SCREEN_WIDTH, crc32};

use crate::config::MAX_SCALE;
use crate::games::GAME_CODE_LENGTH;

/// Cycles a frame (228 lines of 1232), at 2^24 cycles a second: 59.73 frames a second.
const CYCLES_PER_FRAME: u128 = 280_896;
const CYCLES_PER_SECOND: u128 = 1 << 24;
const NANOS_PER_SECOND: u128 = 1_000_000_000;
/// The most frames run to catch up at once; further behind (the window was dragged, the machine
/// slept), the clock gives up on the lost time rather than racing through it.
pub const MAX_CATCH_UP: u64 = 4;

/// Where the game code is in the header.
const GAME_CODE_OFFSET: usize = 0xAC;

/// A BGR555 colour as egui's `Color32` (`Frame::rgb8`).
pub fn color(bgr555: u16) -> Color32 {
    let [r, g, b] = Frame::rgb8(bgr555);
    Color32::from_rgb(r, g, b)
}

/// The frame as an image.
pub fn image(frame: &Frame) -> ColorImage {
    ColorImage::new([SCREEN_WIDTH, SCREEN_HEIGHT], frame.pixels().iter().map(|&pixel| color(pixel)).collect())
}

/// The frame as an 8-bit RGB PNG (the runner's `shot` encodes the same way): BGR555 widened to
/// 8 bits a channel (`c << 3 | c >> 2`).
pub fn png(frame: &Frame) -> Result<Vec<u8>, png::EncodingError> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, SCREEN_WIDTH as u32, SCREEN_HEIGHT as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        let pixels: Vec<u8> = frame.pixels().iter().flat_map(|&pixel| Frame::rgb8(pixel)).collect();
        writer.write_image_data(&pixels)?;
        writer.finish()?;
    }
    Ok(bytes)
}

/// Which kind of host is playing. Detected on the fly, never stored: on the web a coarse
/// pointer (or any touch points) is `Touch`; natively it's `Desktop`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Desktop,
    Touch,
}

/// The `?touch` / `?layout=` URL override, if present: a desktop browser (or a test) picks the
/// layout it can't be detected as. `?touch`, `?touch=1`, `?layout=touch` or `?layout=mobile`
/// force touch; `?touch=0`, `?layout=desktop` or `?layout=web` force desktop. Anything else:
/// `None`, so the caller falls back to detection.
pub fn device_override(search: &str) -> Option<Device> {
    for pair in search.trim_start_matches('?').split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let forced = match key {
            "touch" => match value {
                "" | "1" | "true" | "on" => Some(Device::Touch),
                "0" | "false" | "off" => Some(Device::Desktop),
                _ => None,
            },
            "layout" => match value {
                "touch" | "mobile" => Some(Device::Touch),
                "desktop" | "web" => Some(Device::Desktop),
                _ => None,
            },
            _ => None,
        };
        if forced.is_some() {
            return forced;
        }
    }
    None
}

/// Where the touch controls go
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TouchControls {
    /// No touch controls (desktop/web): the picture uses the whole area, menu bar on top.
    None,
    /// Reserve a band across the bottom for the controls.
    Bottom { height: f32 },
    /// Reserve a gutter down each side for the controls.
    Sides { width: f32 },
    /// No room to reserve: draw the controls translucent over the picture.
    Overlay,
}

/// The smallest bottom band / side gutter worth reserving, in points. Below these, overlay.
const MIN_BAND: f32 = 120.0;
const MIN_GUTTER: f32 = 72.0;

/// The largest 3:2 (the picture's aspect) rect that fits in `available` (points).
pub fn picture_fit(available: egui::Vec2) -> egui::Vec2 {
    const ASPECT: f32 = SCREEN_WIDTH as f32 / SCREEN_HEIGHT as f32;
    let by_width = egui::vec2(available.x, available.x / ASPECT);
    if by_width.y <= available.y { by_width } else { egui::vec2(available.y * ASPECT, available.y) }
}

/// Where the touch controls go for `device` in `available` (points).
pub fn controls(device: Device, available: egui::Vec2) -> TouchControls {
    if device == Device::Desktop {
        return TouchControls::None;
    }
    let leftover = available - picture_fit(available);
    if leftover.y >= leftover.x && leftover.y >= MIN_BAND {
        TouchControls::Bottom { height: leftover.y.min(available.y * 0.5) }
    } else if leftover.x >= 2.0 * MIN_GUTTER {
        TouchControls::Sides { width: (leftover.x / 2.0).min(available.x * 0.25) }
    } else {
        TouchControls::Overlay
    }
}

/// The GBA buttons held, from which host keys are down. Unless allowed, Left+Right and Up+Down
/// together count as neither, as a real pad can't press both.
pub fn keys_held(bindings: &[(egui::Key, Button)], is_down: impl Fn(egui::Key) -> bool, allow_opposite: bool) -> Keys {
    let mut keys = Keys::from_bits(0);
    for &(host, button) in bindings {
        if is_down(host) {
            keys.insert(button);
        }
    }
    without_opposites(keys, allow_opposite)
}

/// `keys` with opposite directions removed (a real pad can't press Left+Right or Up+Down at
/// once), unless `allow_opposite`. Shared by the keyboard and the touch controls.
pub fn without_opposites(keys: Keys, allow_opposite: bool) -> Keys {
    let mut keys = keys;
    if !allow_opposite {
        for (one, other) in [(Button::Left, Button::Right), (Button::Up, Button::Down)] {
            if keys.contains(one) && keys.contains(other) {
                keys.remove_all(Keys::from_bits(1 << one as u16 | 1 << other as u16));
            }
        }
    }
    keys
}

/// How many frames to run after `elapsed` of real time, `run` having run already: the GBA's
/// rate, at most `MAX_CATCH_UP` at once. Returns the frames to run, and how many to count as
/// run without running them (the time given up on).
pub fn frames_due(elapsed: Duration, run: u64) -> (u64, u64) {
    let target = (elapsed.as_nanos() * CYCLES_PER_SECOND / (CYCLES_PER_FRAME * NANOS_PER_SECOND)) as u64;
    let behind = target.saturating_sub(run);
    (behind.min(MAX_CATCH_UP), behind.saturating_sub(MAX_CATCH_UP))
}

/// When to write a changed save: once it's been left unchanged for `delay` (so a game writing
/// over several frames is written once).
#[derive(Clone, Debug)]
pub struct SaveTimer {
    delay: Duration,
    /// When the save last changed, if it hasn't been written since.
    changed_at: Option<Duration>,
}

impl SaveTimer {
    pub fn new(delay: Duration) -> SaveTimer {
        SaveTimer { delay, changed_at: None }
    }

    /// At `now`, the save `changed` (or not) since the last call. Returns whether to write it.
    pub fn update(&mut self, changed: bool, now: Duration) -> bool {
        if changed {
            self.changed_at = Some(now);
        }
        match self.changed_at {
            Some(at) if now - at >= self.delay => {
                self.changed_at = None;
                true
            }
            _ => false,
        }
    }
}

/// The scale a picture is drawn at: `scale` as it is, or the window's fit when it's 0.
fn effective_scale(scale: u32, fit: u32) -> u32 {
    if scale == 0 { fit.max(1) } else { scale }
}

/// One integer step up from `scale` (0 = fit), where `fit` is the scale currently drawn: never
/// above `MAX_SCALE`, and leaving fit mode for `fit + 1`.
pub fn scale_up(scale: u32, fit: u32) -> u32 {
    (effective_scale(scale, fit) + 1).min(MAX_SCALE)
}

/// One integer step down from `scale` (0 = fit): below 1 it goes back to fit (0).
pub fn scale_down(scale: u32, fit: u32) -> u32 {
    effective_scale(scale, fit).saturating_sub(1)
}

/// The recent-frame snapshots the `rewind` action walks back through: `Gba::machine` (ROM-free)
/// every `interval` frames, the oldest dropped once `size` are kept. `back` restores the newest
/// and drops it, so holding rewind steps back one snapshot at a time. Opt-in: when `enabled` is
/// false, `record` keeps nothing and `back` has nothing to restore, so the clone cost is avoided.
pub struct Rewind {
    states: VecDeque<MachineState>,
    enabled: bool,
    interval: u64,
    size: usize,
    /// The frame count at which to take the next snapshot.
    next: u64,
}

impl Rewind {
    pub fn new(interval: u64, size: usize, enabled: bool) -> Rewind {
        Rewind { states: VecDeque::new(), enabled, interval: interval.max(1), size: size.max(1), next: 0 }
    }

    /// Before running a frame: snapshot `gba` if its frame count has reached the next mark. A
    /// snapshot is the state *before* the frame, so `back` lands on a frame boundary. Does
    /// nothing when the ring is disabled.
    pub fn record(&mut self, gba: &Gba) {
        if !self.enabled || gba.frames() < self.next {
            return;
        }
        while self.states.len() >= self.size {
            self.states.pop_front();
        }
        self.states.push_back(gba.machine());
        self.next = gba.frames().saturating_add(self.interval);
    }

    /// Restore the newest snapshot into `gba` and drop it. `false` when there's none left.
    pub fn back(&mut self, gba: &mut Gba) -> bool {
        match self.states.pop_back() {
            Some(state) => {
                gba.restore(state);
                self.next = gba.frames().saturating_add(self.interval);
                true
            }
            None => false,
        }
    }

    /// Forget the history (a reset or a new ROM: its snapshots belong to the old run).
    pub fn clear(&mut self) {
        self.states.clear();
        self.next = 0;
    }

    /// How many snapshots are held, for the overlay.
    pub fn len(&self) -> usize {
        self.states.len()
    }

    /// Whether no snapshots are held.
    pub fn is_empty(&self) -> bool {
        self.states.is_empty()
    }

    /// Whether snapshots are being kept.
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Turn the ring on or off at run time. Either way it starts fresh: turning it on begins a new
    /// history, and turning it off frees what it held.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        self.clear();
    }
}

/// The anchor ring's `(interval frames, snapshots)` for `anchor`/`window` seconds: one snapshot
/// every `anchor` seconds, enough to cover `window` seconds. ~59.73 frames a second; the coarse
/// ring doesn't need exactness.
pub fn report_ring(anchor: u64, window: u64) -> (u64, usize) {
    let anchor = anchor.max(1);
    let window = window.max(1);
    (anchor * 60, window.div_ceil(anchor).max(1) as usize)
}

/// The recent machine snapshots a bug report falls back to (`design/report.md`): a `save_state`
/// every `interval` frames, the oldest dropped once `size` are kept. Coarse and **on by default**
/// (unlike `Rewind`): a few snapshots cover the trailing window cheaply, so a bug seen once can
/// still be reported. Each snapshot's cycle pairs with `Gba::input_since` for the replay.
pub struct Anchors {
    states: VecDeque<(u64, Vec<u8>)>,
    interval: u64,
    size: usize,
    /// The frame count at which to take the next snapshot.
    next: u64,
}

impl Anchors {
    pub fn new(interval: u64, size: usize) -> Anchors {
        Anchors { states: VecDeque::new(), interval: interval.max(1), size: size.max(1), next: 0 }
    }

    /// Before running a frame: snapshot `gba` if its frame count reached the next mark, and say
    /// whether it did (so the caller can trim the core's input history to the same window).
    pub fn record(&mut self, gba: &mut Gba) -> bool {
        if gba.frames() < self.next {
            return false;
        }
        while self.states.len() >= self.size {
            self.states.pop_front();
        }
        let cycle = gba.cycles();
        let state = gba.save_state();
        self.states.push_back((cycle, state));
        self.next = gba.frames().saturating_add(self.interval);
        true
    }

    /// The oldest snapshot held: its cycle and state bytes, what a report replays from.
    pub fn oldest(&self) -> Option<(u64, &[u8])> {
        self.states.front().map(|(cycle, state)| (*cycle, state.as_slice()))
    }

    /// Forget the history (a reset, a new ROM, a loaded state: the snapshots belong to the old run).
    pub fn clear(&mut self) {
        self.states.clear();
        self.next = 0;
    }

    /// How many snapshots are held, for the overlay.
    pub fn len(&self) -> usize {
        self.states.len()
    }

    /// Whether no snapshots are held.
    pub fn is_empty(&self) -> bool {
        self.states.is_empty()
    }
}

/// The game code in `rom`'s header (four letters and digits), if it has one.
pub fn game_code(rom: &[u8]) -> Option<String> {
    let code = rom.get(GAME_CODE_OFFSET..GAME_CODE_OFFSET + GAME_CODE_LENGTH)?;
    code.iter().all(u8::is_ascii_alphanumeric).then(|| String::from_utf8_lossy(code).into_owned())
}

/// Where `rom`'s save file goes: `<rom name>.sav`, in `directory`, or else beside the ROM.
pub fn save_path(rom: &Path, directory: Option<&Path>) -> PathBuf {
    let name = rom.file_stem().map(|stem| stem.to_os_string()).unwrap_or_else(|| "game".into());
    let directory = directory.or_else(|| rom.parent()).unwrap_or(Path::new(""));
    directory.join(name).with_extension("sav")
}

/// Where a save-state slot goes: the save file's path with `ss<slot>` for its extension
/// (`game.sav` → `game.ss3`), so a slot lives beside its save.
pub fn state_slot_path(save_path: &Path, slot: u8) -> PathBuf {
    save_path.with_extension(format!("ss{slot}"))
}

/// Where a slot's saved-at time goes: the slot path plus `.time` (`game.ss3.time`), beside the
/// state it describes. Frontend metadata, not part of the (deterministic) state.
pub fn state_slot_time_path(save_path: &Path, slot: u8) -> PathBuf {
    state_slot_path(save_path, slot).with_extension(format!("ss{slot}.time"))
}

/// The system clock as a short display string for a slot, `YYYY-MM-DD HH:MM` (UTC).
pub fn timestamp() -> String {
    let now = now();
    format!("{:04}-{:02}-{:02} {:02}:{:02}", now.year, now.month, now.day, now.hour, now.minute)
}

/// Where `rom`'s replay goes: `<rom name>.replay`, beside the save.
pub fn replay_path(rom: &Path, directory: Option<&Path>) -> PathBuf {
    let name = rom.file_stem().map(|stem| stem.to_os_string()).unwrap_or_else(|| "game".into());
    let directory = directory.or_else(|| rom.parent()).unwrap_or(Path::new(""));
    directory.join(name).with_extension("replay")
}

/// Where `rom`'s paired start state goes: `<rom name>.state`, beside the replay.
pub fn state_path(rom: &Path, directory: Option<&Path>) -> PathBuf {
    let name = rom.file_stem().map(|stem| stem.to_os_string()).unwrap_or_else(|| "game".into());
    let directory = directory.or_else(|| rom.parent()).unwrap_or(Path::new(""));
    directory.join(name).with_extension("state")
}

/// Where a bug report's manifest goes: `<rom name>.report.toml`, beside the save.
pub fn report_path(rom: &Path, directory: Option<&Path>) -> PathBuf {
    let name = rom.file_stem().map(|stem| stem.to_os_string()).unwrap_or_else(|| "game".into());
    let directory = directory.or_else(|| rom.parent()).unwrap_or(Path::new(""));
    directory.join(name).with_extension("report.toml")
}

/// Where a screenshot goes: `<rom name>.png`, beside the save.
pub fn screenshot_path(rom: &Path, directory: Option<&Path>) -> PathBuf {
    let name = rom.file_stem().map(|stem| stem.to_os_string()).unwrap_or_else(|| "game".into());
    let directory = directory.or_else(|| rom.parent()).unwrap_or(Path::new(""));
    directory.join(name).with_extension("png")
}

/// Where a timeline dump goes: `<rom name>.timeline`, beside the save.
pub fn timeline_path(rom: &Path, directory: Option<&Path>) -> PathBuf {
    let name = rom.file_stem().map(|stem| stem.to_os_string()).unwrap_or_else(|| "game".into());
    let directory = directory.or_else(|| rom.parent()).unwrap_or(Path::new(""));
    directory.join(name).with_extension("timeline")
}

/// Every file a session reads and writes for a game, all derived from the ROM's path (and the
/// saves directory): beside the ROM by default, with a clock only when the game has one.
#[derive(Clone, Debug)]
pub struct Paths {
    pub save: PathBuf,
    pub state: PathBuf,
    pub replay: PathBuf,
    pub screenshot: PathBuf,
    pub timeline: PathBuf,
    /// The bug report's manifest, `<rom name>.report.toml`.
    pub report: PathBuf,
    /// The clock file, when the game has an RTC; `None` otherwise.
    pub rtc: Option<PathBuf>,
}

impl Paths {
    /// The usual places: `<rom name>.<ext>` beside the ROM (or in `directory`). `rtc` adds the
    /// clock file.
    pub fn new(rom: &Path, directory: Option<&Path>, rtc: bool) -> Paths {
        Paths {
            save: save_path(rom, directory),
            state: state_path(rom, directory),
            replay: replay_path(rom, directory),
            screenshot: screenshot_path(rom, directory),
            timeline: timeline_path(rom, directory),
            report: report_path(rom, directory),
            rtc: rtc.then(|| crate::rtc::path(rom, directory)),
        }
    }

    /// Every key this game stores — save, clock, states, the report's files, and the nine slots
    /// with their times — for an export bundle (`store::export` / `store::import`).
    pub fn backup_keys(&self) -> Vec<PathBuf> {
        let mut keys = vec![self.save.clone(), self.state.clone(), self.replay.clone(), self.screenshot.clone(), self.timeline.clone(), self.report.clone()];
        if let Some(rtc) = &self.rtc {
            keys.push(rtc.clone());
        }
        for slot in 1..=9 {
            keys.push(state_slot_path(&self.save, slot));
            keys.push(state_slot_time_path(&self.save, slot));
        }
        keys
    }
}

/// What it takes to build a console: the ROM and BIOS bytes and the choices fixed for a session.
/// A reset rebuilds from this, so it has to outlive the `Gba` it first built.
pub struct Build {
    pub rom: Vec<u8>,
    pub bios: Vec<u8>,
    /// Start at the game, as the BIOS leaves things; false runs the BIOS boot.
    pub skip_boot: bool,
    /// Overrides backup detection when the host knows better (`games.toml`).
    pub backup_type: Option<BackupType>,
    /// Whether this game has an RTC (the per-game override).
    pub rtc: bool,
}

impl Build {
    /// A fresh console: the ROM, its backup chip seeded with `save` (a loaded file at start-up,
    /// or the current chip's contents on a reset), and its clock at `rtc` if it has one.
    pub fn console(&self, save: Option<&[u8]>, rtc: Option<(DateTime, RtcSettings)>) -> Gba {
        let mut cartridge = Cartridge::new(self.rom.clone());
        if let Some(backup_type) = self.backup_type {
            cartridge = cartridge.with_backup_type(backup_type);
        }
        if let Some(save) = save {
            cartridge = cartridge.with_save(save);
        }
        if let Some((start, settings)) = rtc {
            cartridge = cartridge.with_rtc(start, settings);
        }
        if self.skip_boot { Gba::with_bios(cartridge, &self.bios) } else { Gba::boot(cartridge, &self.bios) }
    }
}

/// A replay being recorded: the start state (captured when recording is turned on) and the
/// bounds of the run. The input log itself lives in the `Gba` (`start_recording` /
/// `stop_recording`), recorded from `set_keys` once; `file` takes it at export.
pub struct Recording {
    header: Header,
    state: Vec<u8>,
    end: Option<u64>,
}

impl Recording {
    /// Turn recording on here: `state` is `Gba::save_state()`. Call `Gba::start_recording` for
    /// the log itself.
    pub fn start(rom_crc32: u32, game_code: Option<String>, state: Vec<u8>) -> Recording {
        Recording { header: Header { rom_crc32, game_code, state_crc32: crc32(&state) }, state, end: None }
    }

    /// Turn recording off at `cycle`: where a replay of this recording ends.
    pub fn stop(&mut self, cycle: u64) {
        self.end = Some(cycle);
    }

    /// The replay file (`<name>.replay`), as an export writes it, over the recorded `log`.
    pub fn file(&self, log: &InputLog) -> String {
        Replay { header: self.header.clone(), end: self.end, log: log.clone() }.to_string()
    }

    /// The paired start state (`<name>.state`), as an export writes it.
    pub fn state(&self) -> &[u8] {
        &self.state
    }
}

/// The system clock as a GBA date and time, clamped to the chip's 2000–2099. UTC: local time
/// would need a time crate. `web-time`'s `SystemTime`, not
/// `std`'s: the latter panics on `wasm32-unknown-unknown` (the same reason `main`/`app` use
/// `web_time::Instant`).
pub fn now() -> DateTime {
    let seconds = web_time::SystemTime::now().duration_since(web_time::SystemTime::UNIX_EPOCH).map_or(0, |since| since.as_secs());
    date_time_from_unix(seconds)
}

/// `seconds` since the Unix epoch as a date and time (civil-from-days, Howard Hinnant).
fn date_time_from_unix(seconds: u64) -> DateTime {
    let days = (seconds / 86_400) as i64;
    let time = seconds % 86_400;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    DateTime {
        year: (year + (month <= 2) as i64).clamp(2000, 2099) as u16,
        month: month as u8,
        day: day as u8,
        hour: (time / 3_600) as u8,
        minute: (time % 3_600 / 60) as u8,
        second: (time % 60) as u8,
    }
}

#[cfg(test)]
mod tests;
