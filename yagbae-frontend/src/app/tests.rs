use super::*;
use crate::session::MAX_CATCH_UP;
use crate::store::Files;
use yagbae_core::crc32;
use yagbae_core::state::Layer;

const B_SELF: u32 = 0xEAFF_FFFE; // b .
/// One frame of real time, in nanoseconds (280896 cycles at 2^24 Hz); the `+ 1` is what clears
/// `frames_due`'s floor.
const FRAME_NANOS: u64 = 16_742_706;

fn emulator(dir: &std::path::Path) -> Emulator {
    emulator_with(dir, Config::default())
}

/// An emulator built with `config`, for the tests that need a non-default setting (rewind on).
fn emulator_with(dir: &std::path::Path, config: Config) -> Emulator {
    let build = Build { rom: B_SELF.to_le_bytes().to_vec(), bios: Vec::new(), skip_boot: true, backup_type: None, rtc: false };
    let gba = Gba::new(B_SELF.to_le_bytes().to_vec());
    Emulator::new(Setup {
        gba,
        device: Device::Desktop,
        web: false,
        audio: None,
        config,
        config_path: dir.join("config.toml"),
        store: Box::new(Files),
        paths: Paths::new(&dir.join("game.gba"), None, false),
        build,
        rom_crc32: 0x1234_5678,
        game_code: Some("TEST".into()),
        games: Games::default(),
        rom_dialog: None,
    })
}

/// "Turn on replay", then off: the state is captured and both files are written, and the
/// header's `state crc32=` matches the state beside it.
#[test]
fn toggling_replay_writes_a_pair() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-replay-{}", std::process::id()));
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
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-timeline-{}", std::process::id()));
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

/// Pausing stops frames; a frame advance runs exactly one; fast-forward multiplies. Vsync pacing,
/// so this doesn't depend on the clock.
#[test]
fn run_control() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-run-{}", std::process::id()));
    let mut emulator = emulator(&dir);
    emulator.pacing = Pacing::Vsync;

    emulator.controls.paused = true;
    assert_eq!(emulator.frames_for(Duration::ZERO, None, false), 0, "paused: no frames");
    assert_eq!(emulator.frames_for(Duration::ZERO, None, true), 1, "a frame advance while paused");

    emulator.controls.paused = false;
    assert_eq!(emulator.frames_for(Duration::ZERO, None, false), 1, "a frame per refresh");
    assert_eq!(emulator.frames_for(Duration::ZERO, Some(4), false), 4, "fast-forward multiplies");
}

/// Timer pacing runs the frames the clock owes, at most `MAX_CATCH_UP` at a time. The clock counts
/// *real* frames, so fast-forward is steady (four frames of time at 4× is sixteen frames, not a
/// burst then a stall) and the time given up on isn't retried.
#[test]
fn timer_pacing() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-pacing-{}", std::process::id()));
    let mut emulator = emulator(&dir);
    let frame = Duration::from_nanos(FRAME_NANOS + 1); // just over one frame of real time

    emulator.controls.paused = true;
    assert_eq!(emulator.frames_for(Duration::ZERO, None, false), 0, "paused: no frames");
    assert_eq!(emulator.frames_for(Duration::ZERO, None, true), 1, "a frame advance while paused");

    emulator.controls.paused = false;
    assert_eq!(emulator.frames_for(frame, None, false), 1, "one frame of time, one frame");
    assert_eq!(emulator.frames_for(frame, None, false), 0, "the same instant owes nothing more");
    assert_eq!(emulator.frames_for(frame * 3, None, false), 2, "two more frames of time");

    // At 4×, four frames of real time is sixteen frames, and the clock still advanced by four.
    emulator.paced = 0;
    let mut total = 0;
    for step in 1..=4u32 {
        total += emulator.frames_for(frame * step, Some(4), false);
    }
    assert_eq!(total, 16, "4× over four frames of time");
    assert_eq!(emulator.paced, 4, "the clock counted real frames, not the 4× ones");

    // Far behind: at most the cap runs at once, and the rest is counted as given up on, so the
    // next call at the same instant owes nothing.
    assert_eq!(emulator.frames_for(Duration::from_secs(1), None, false), MAX_CATCH_UP, "at most the cap at once");
    assert_eq!(emulator.frames_for(Duration::from_secs(1), None, false), 0, "the given-up time isn't retried");
}

/// `Uncapped` beats any multiple, and the default config asks for it.
#[test]
fn uncapped_is_the_default_and_beats_any_multiple() {
    assert_eq!(Speed::Multiple(4).faster(Speed::Multiple(2)), Speed::Multiple(4), "the larger multiple");
    assert_eq!(Speed::Uncapped.faster(Speed::Multiple(8)), Speed::Uncapped, "uncapped beats any multiple");
    assert_eq!(Speed::Multiple(8).faster(Speed::Uncapped), Speed::Uncapped);
    assert_eq!(Config::default().video.fast_forward, Speed::Uncapped, "held fast-forward is uncapped by default");
    assert_eq!(Config::default().video.fast_forward_toggle, Speed::Uncapped, "the toggle too");
}

/// Uncapped runs whole frames for the update's budget: a spent budget runs one frame (drawn, so
/// `present` has a picture), a live one runs a batch. Either way only the first frame is drawn.
#[test]
fn uncapped_runs_a_batch_for_the_budget() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-uncapped-{}", std::process::id()));
    let mut emulator = emulator(&dir);
    emulator.pacing = Pacing::Vsync;

    let spent = emulator.run_uncapped(Instant::now(), false);
    assert_eq!(spent, 1, "a spent budget runs the one drawn frame");
    assert!(emulator.gba.render_enabled(), "its picture is left to present");

    let batch = emulator.run_uncapped(Instant::now() + Duration::from_millis(100), false);
    assert!(batch >= 2, "a live budget runs a batch: {batch}");
    assert!(emulator.gba.render_enabled(), "the batch's first frame is left to present");
}

/// An uncapped fast-forward speed takes the uncapped path in `run_frames`: it runs even when the
/// clock owes nothing (the paced path would run none).
#[test]
fn uncapped_runs_even_with_no_time_on_the_clock() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-uncapped-dispatch-{}", std::process::id()));
    let mut emulator = emulator(&dir);
    emulator.pacing = Pacing::Timer;
    emulator.fast_forward = Speed::Uncapped;
    let run = emulator.run_frames(Holds { fast_forward: true, rewind: false }, false);
    assert!(run >= 1, "uncapped runs a frame even with no time on the clock: {run}");
}

/// Slow motion runs a fraction of the paced frames (the remainder carries) and fast-forward
/// multiplies. Vsync pacing, so the result doesn't depend on wall-clock time.
#[test]
fn slow_motion_and_fast_forward_scale_the_frames() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-speed-{}", std::process::id()));
    let mut emulator = emulator(&dir);
    emulator.pacing = Pacing::Vsync;
    emulator.fast_forward = Speed::Multiple(4);
    emulator.config.video.slow_motion = 2;

    assert_eq!(emulator.frames_for(Duration::ZERO, None, false), 1, "full speed runs a frame an update");
    emulator.controls.slow_motion = true;
    assert_eq!(emulator.frames_for(Duration::ZERO, None, false), 0, "half speed owes a frame on the first update");
    assert_eq!(emulator.frames_for(Duration::ZERO, None, false), 1, "and runs it on the second");
    emulator.controls.slow_motion = false;
    assert_eq!(emulator.frames_for(Duration::ZERO, Some(4), false), 4, "fast-forward multiplies");
}

/// The slow-motion action flips its toggle, and the menu's check mark follows.
#[test]
fn slow_motion_toggles() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-slow-{}", std::process::id()));
    let mut emulator = emulator(&dir);
    let ctx = egui::Context::default();

    emulator.apply(&ctx, Action::SlowMotion);
    assert!(emulator.controls.slow_motion && emulator.checked(Action::SlowMotion));
    assert_eq!(emulator.notice.as_ref().unwrap().text, "Slow motion on");
    emulator.apply(&ctx, Action::SlowMotion);
    assert!(!emulator.controls.slow_motion);
}

/// Scale up/down step from the window's fit while `video.scale` is 0, and write the setting back
/// like the volume.
#[test]
fn scaling_writes_the_config() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-rescale-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut emulator = emulator(&dir);
    let ctx = egui::Context::default();
    emulator.fit_scale = 3;
    emulator.scale = 0;

    emulator.apply(&ctx, Action::ScaleUp);
    assert_eq!(emulator.scale, 4, "from fit, one above it");
    emulator.apply(&ctx, Action::ScaleDown);
    assert_eq!(emulator.scale, 3, "and back down");
    let text = std::fs::read_to_string(&emulator.config_path).unwrap();
    assert!(text.contains("scale = 3"), "{text}");
    std::fs::remove_dir_all(&dir).ok();
}

/// Fullscreen fits the screen at the largest integer scale, whatever `video.scale` says;
/// windowed keeps the fixed scale.
#[test]
fn fullscreen_fits_the_screen() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-scale-{}", std::process::id()));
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
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-fullscreen-{}", std::process::id()));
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
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-menu-{}", std::process::id()));
    let mut emulator = emulator(&dir);
    let ctx = egui::Context::default();
    assert!(!emulator.checked(Action::Pause) && !emulator.checked(Action::Mute), "nothing toggled yet");
    assert!(emulator.checked(Action::ToggleLayer(Layer::Bg0)), "layers start visible");

    emulator.apply(&ctx, Action::Pause);
    emulator.apply(&ctx, Action::Mute);
    assert!(emulator.apply(&ctx, Action::FrameAdvance), "a frame advance was asked for");
    assert!(emulator.checked(Action::Pause) && emulator.checked(Action::Mute), "the toggles show");

    emulator.apply(&ctx, Action::Pause);
    assert!(!emulator.checked(Action::Pause), "and off again");
}

/// `apply_actions` applies every action even after one asks for a frame advance: the advance
/// is gathered, not an early return (which would drop later menu clicks).
#[test]
fn apply_actions_gathers_a_frame_advance_without_stopping() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-actions-{}", std::process::id()));
    let mut emulator = emulator(&dir);
    let ctx = egui::Context::default();
    let advance = emulator.apply_actions(&ctx, &[Action::FrameAdvance, Action::Pause]);
    assert!(advance, "the frame advance was gathered");
    assert!(emulator.checked(Action::Pause), "and the later action still applied");
}

/// `checked` reads each toggle from whoever owns it: the frontend (`Controls`), the console
/// (the timeline), the recording, and the viewport. A non-toggle is never checked.
#[test]
fn checked_reports_each_owner() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-checked-{}", std::process::id()));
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
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-notice-{}", std::process::id()));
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
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-notice-expiry-{}", std::process::id()));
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
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-layer-{}", std::process::id()));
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
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-reset-{}", std::process::id()));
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
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-remap-{}", std::process::id()));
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
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-capture-{}", std::process::id()));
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

/// Keystrokes are suppressed while a remap row is armed, but a menu click queued for this update
/// still runs: the capture suppresses input, not the menu.
#[test]
fn a_capture_still_applies_queued_menu_clicks() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-capture-menu-{}", std::process::id()));
    let mut emulator = emulator(&dir);
    let ctx = egui::Context::default();
    emulator.remap.target = Some(RemapTarget::Button(Button::A));
    emulator.menu_actions.push(Action::Pause);

    let intent = emulator.read_intent(&ctx);
    assert_eq!(intent.held.bits(), 0, "the game sees no buttons while armed");
    assert_eq!(intent.actions, [Action::Pause], "a queued click still runs");
    assert!(emulator.menu_actions.is_empty(), "and the queue is drained");
}

/// The remap window pauses the game while it's open, and closing it puts back whatever the
/// player had: running stays running, already-paused stays paused.
#[test]
fn the_remap_window_pauses_and_restores() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-remap-pause-{}", std::process::id()));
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
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-config-{}", std::process::id()));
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
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-state-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut emulator = emulator(&dir);
    emulator.gba.run(1000);
    let cycle = emulator.gba.cycles();
    let _ = emulator.save_state(2);
    assert!(dir.join("game.ss2").exists(), "the slot was written");
    let slot = std::fs::read(dir.join("game.ss2")).unwrap();
    let thumbnail = yagbae_core::Thumbnail::from_state(&slot).expect("the slot carries a preview");
    assert_eq!(thumbnail.pixels().count(), thumbnail.width() * thumbnail.height(), "a full thumbnail");
    emulator.gba.run(1000);
    assert_ne!(emulator.gba.cycles(), cycle, "the machine moved on");
    let _ = emulator.load_state(2);
    assert_eq!(emulator.gba.cycles(), cycle, "the slot is back");
    std::fs::remove_dir_all(&dir).ok();
}

/// The rewind ring (when enabled) restores the machine to an earlier frame; a default-config
/// emulator has it off, so this opts in through the config.
#[test]
fn rewinding_restores_an_earlier_frame() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-rewind-{}", std::process::id()));
    let mut config = Config::default();
    config.rewind.enabled = true;
    let mut emulator = emulator_with(&dir, config);
    for _ in 0..5 {
        emulator.rewind.record(&emulator.gba);
        emulator.gba.run_frame();
    }
    assert!(emulator.rewind.len() >= 2, "the ring filled");
    let now = emulator.gba.frames();
    assert!(emulator.rewind.back(&mut emulator.gba), "there's a snapshot to step back to");
    assert!(emulator.gba.frames() < now, "the machine moved back");
}

/// The rewind on/off action flips the ring (freeing or starting its history), and the menu check
/// follows.
#[test]
fn rewind_toggle_flips_the_ring() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-rewind-toggle-{}", std::process::id()));
    let mut emulator = emulator(&dir);
    let ctx = egui::Context::default();
    assert!(!emulator.rewind.enabled() && !emulator.checked(Action::RewindToggle), "off by default");

    emulator.apply(&ctx, Action::RewindToggle);
    assert!(emulator.rewind.enabled() && emulator.checked(Action::RewindToggle));
    assert_eq!(emulator.notice.as_ref().unwrap().text, "Rewind on");

    emulator.rewind.record(&emulator.gba);
    emulator.gba.run_frame();
    assert_eq!(emulator.rewind.len(), 1, "it started keeping snapshots");

    emulator.apply(&ctx, Action::RewindToggle);
    assert!(!emulator.rewind.enabled() && !emulator.checked(Action::RewindToggle));
    assert_eq!(emulator.rewind.len(), 0, "and turning it off frees them");
    assert_eq!(emulator.notice.as_ref().unwrap().text, "Rewind off");
}

/// Rewind is opt-in, but the first request turns it on, so you don't have to know about the
/// toggle to use it.
#[test]
fn rewind_enables_on_first_use() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-rewind-lazy-{}", std::process::id()));
    let mut emulator = emulator(&dir);
    let ctx = egui::Context::default();
    assert!(!emulator.rewind.enabled(), "off by default");

    emulator.step_back(&ctx);
    assert!(emulator.rewind.enabled() && emulator.checked(Action::RewindToggle), "the first request turns it on");
    assert_eq!(emulator.notice.as_ref().unwrap().text, "Rewind on");
}

/// Opening another ROM (from its bytes and a name) rebuilds the session around it: its code, save
/// paths, bytes, and a fresh picture.
#[test]
fn opening_another_rom_switches_the_session() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-open-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut emulator = emulator(&dir);
    let ctx = egui::Context::default();

    let mut rom = 0xEAFF_FFFEu32.to_le_bytes().to_vec(); // b .
    rom.resize(0xC0, 0);
    rom[0xAC..0xB0].copy_from_slice(b"BPEE");
    let other = dir.join("emerald.gba");

    emulator.open_rom(&ctx, &other, &rom).unwrap();
    assert_eq!(emulator.game_code.as_deref(), Some("BPEE"));
    assert_eq!(emulator.paths.save, dir.join("emerald.sav"));
    assert_eq!(emulator.build.rom, rom);
    assert!(emulator.texture.is_none(), "a new game gets a fresh picture");
    std::fs::remove_dir_all(&dir).ok();
}

/// A file bigger than the bus can address is refused with its size, not run truncated, and the
/// session goes on unchanged.
#[test]
fn an_oversized_rom_is_refused() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-toobig-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut emulator = emulator(&dir);
    let ctx = egui::Context::default();

    let too_big = vec![0u8; yagbae_core::MAX_ROM_SIZE as usize + 1];
    let error = emulator.open_rom(&ctx, &dir.join("huge.gba"), &too_big).unwrap_err();
    assert!(error.contains("at most 32 MB"), "{error}");
    assert_eq!(emulator.game_code.as_deref(), Some("TEST"), "the session is unchanged");
    std::fs::remove_dir_all(&dir).ok();
}

/// A stand-in for the native picker: a fixed ROM (game code `BPEE`).
fn picked_rom() -> Result<Option<(PathBuf, Vec<u8>)>, String> {
    let mut rom = 0xEAFF_FFFEu32.to_le_bytes().to_vec();
    rom.resize(0xC0, 0);
    rom[0xAC..0xB0].copy_from_slice(b"BPEE");
    Ok(Some((std::env::temp_dir().join("yagbae-frontend-picked.gba"), rom)))
}

/// A stand-in for a picker that fails to read the chosen file.
fn failing_rom() -> Result<Option<(PathBuf, Vec<u8>)>, String> {
    Err("couldn't read the ROM".into())
}

/// The picker runs on its own thread (so the UI never blocks); wait for the stand-in to finish
/// and apply its result, as `logic` does each frame.
fn wait_for_pick(emulator: &mut Emulator, ctx: &egui::Context) {
    for _ in 0..5_000 {
        if emulator.poll_rom_dialog(ctx) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    panic!("the picker never finished");
}

/// The Open ROM action asks the platform's picker and opens what it returns.
#[test]
fn open_rom_uses_the_picker() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-pick-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _ = std::fs::remove_file(std::env::temp_dir().join("yagbae-frontend-picked.sav"));
    let mut emulator = emulator(&dir);
    emulator.rom_dialog = Some(picked_rom);
    let ctx = egui::Context::default();

    assert!(!emulator.apply(&ctx, Action::OpenRom), "a press action doesn't run a frame");
    assert!(emulator.controls.paused, "the game is paused while choosing");
    wait_for_pick(&mut emulator, &ctx);
    assert!(!emulator.controls.paused, "and runs again once the pick finishes");
    assert_eq!(emulator.game_code.as_deref(), Some("BPEE"));
    assert_eq!(emulator.paths.save, std::env::temp_dir().join("yagbae-frontend-picked.sav"));
    assert_eq!(emulator.notice.as_ref().unwrap().text, "Opened yagbae-frontend-picked.gba");
    std::fs::remove_dir_all(&dir).ok();
}

/// A picker that fails (an unreadable file) shows its error without touching the running game.
#[test]
fn open_rom_shows_a_picker_error() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-badpick-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut emulator = emulator(&dir);
    emulator.rom_dialog = Some(failing_rom);
    let ctx = egui::Context::default();

    emulator.apply(&ctx, Action::OpenRom);
    assert!(emulator.controls.paused);
    wait_for_pick(&mut emulator, &ctx);
    assert!(!emulator.controls.paused, "the game resumes after a failed pick");
    let notice = emulator.notice.as_ref().unwrap();
    assert!(notice.error, "a failure is shown in red");
    assert_eq!(notice.text, "couldn't read the ROM");
    assert_eq!(emulator.game_code.as_deref(), Some("TEST"), "the ROM didn't change");
}

/// Without a picker (the web, or a caller that didn't supply one), Open ROM refuses without
/// touching the running game.
#[test]
fn open_rom_without_a_picker_refuses() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-nopick-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut emulator = emulator(&dir);
    let ctx = egui::Context::default();

    emulator.apply(&ctx, Action::OpenRom);
    assert!(emulator.notice.as_ref().unwrap().error, "a refusal is shown in red");
    assert_eq!(emulator.game_code.as_deref(), Some("TEST"), "the ROM didn't change");
}

/// A game the player had already paused stays paused after the picker closes.
#[test]
fn the_picker_restores_the_players_pause() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-pickpaused-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut emulator = emulator(&dir);
    emulator.controls.paused = true;
    emulator.rom_dialog = Some(picked_rom);
    let ctx = egui::Context::default();

    emulator.apply(&ctx, Action::OpenRom);
    wait_for_pick(&mut emulator, &ctx);
    assert!(emulator.controls.paused, "the player had paused before choosing");
}

/// A dropped file's bytes (the web backend's form) become the ROM's bytes, with the file's name.
#[test]
fn a_dropped_rom_reads_its_bytes() {
    let ctx = egui::Context::default();
    let file = egui::DroppedFile { name: "emerald.gba".into(), bytes: Some(vec![1u8, 2, 3].into()), ..Default::default() };
    let input = egui::RawInput { dropped_files: vec![file], ..Default::default() };
    let mut got = None;
    let _ = ctx.run_ui(input, |ui| got = dropped_rom(ui.ctx()));
    assert_eq!(got, Some((PathBuf::from("emerald.gba"), vec![1u8, 2, 3])), "the name keys it and the bytes are the ROM");
}

/// The browser build takes a normal rebind but refuses a web-meaningless action, leaving its
/// binding unchanged.
#[test]
fn the_web_build_refuses_web_unavailable_rebinds() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-web-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut emulator = emulator(&dir);
    emulator.web = true;

    assert_eq!(emulator.rebind_action(Action::Pause, Some(Chord::key(egui::Key::Q))), Ok(()), "a gameplay action rebinds");
    let before = emulator.hotkeys.get(Action::Quit);
    assert!(emulator.rebind_action(Action::Quit, Some(Chord::key(egui::Key::Q))).is_err(), "Quit has no place on the web");
    assert_eq!(emulator.hotkeys.get(Action::Quit), before, "a refused rebind changes nothing");
    std::fs::remove_dir_all(&dir).ok();
}

/// `pause_when_hidden` pauses only when the viewport reports hidden; it's on by default, and a
/// visible viewport (or the setting turned off) runs.
#[test]
fn the_game_pauses_when_the_viewport_is_hidden() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-hidden-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut emulator = emulator(&dir);
    let ctx = egui::Context::default();

    let set_visible = |ctx: &egui::Context, visible: bool| {
        let mut raw = egui::RawInput::default();
        raw.viewports.entry(egui::ViewportId::ROOT).or_default().occluded = Some(!visible);
        let _ = ctx.run_ui(raw, |_ui| {});
    };

    set_visible(&ctx, false);
    assert!(emulator.backgrounded(&ctx), "hidden, and the default is to pause");
    emulator.config.video.pause_when_hidden = false;
    assert!(!emulator.backgrounded(&ctx), "the setting turns it off");
    emulator.config.video.pause_when_hidden = true;
    set_visible(&ctx, true);
    assert!(!emulator.backgrounded(&ctx), "a visible viewport runs");
    std::fs::remove_dir_all(&dir).ok();
}

/// The web picker's callback: a ROM left in the pending slot is opened on the next poll.
#[test]
fn the_web_picker_opens_the_handed_rom() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-picked-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut emulator = emulator(&dir);
    let slot: PendingRom = Default::default();
    emulator.web_rom = Some(slot.clone());
    let ctx = egui::Context::default();

    let mut rom = 0xEAFF_FFFEu32.to_le_bytes().to_vec();
    rom.resize(0xC0, 0);
    rom[0xAC..0xB0].copy_from_slice(b"BPEE");
    *slot.borrow_mut() = Some(("emerald.gba".to_string(), rom.clone()));

    emulator.poll_web_rom(&ctx);
    assert_eq!(emulator.game_code.as_deref(), Some("BPEE"));
    assert_eq!(emulator.build.rom, rom);
    std::fs::remove_dir_all(&dir).ok();
}

/// The web build starts sound only on the first user gesture; native starts at construction.
#[test]
fn the_web_starts_audio_on_the_first_gesture_only() {
    assert!(should_start_web_audio(true, false, true));
    assert!(!should_start_web_audio(true, true, true), "only once");
    assert!(!should_start_web_audio(true, false, false), "a gesture is required");
    assert!(!should_start_web_audio(false, false, true), "native starts at construction");
}

/// The slot panel: a Save or a Load runs straight away (no confirm) and closes the panel.
#[test]
fn a_slot_action_runs_and_closes_the_panel() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-slots-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut emulator = emulator(&dir);
    let ctx = egui::Context::default();
    emulator.open_states(&ctx);
    assert!(emulator.states_open, "the panel is open");
    assert_eq!(emulator.slot_present, [false; 9], "nothing saved yet");

    emulator.execute_slot(&ctx, SlotRequest { slot: 2, action: SlotAction::Save });
    assert!(emulator.slot_present[1], "the slot now holds a state");
    assert!(!emulator.states_open, "the panel closes after a save");

    emulator.open_states(&ctx);
    emulator.execute_slot(&ctx, SlotRequest { slot: 2, action: SlotAction::Load });
    assert!(!emulator.states_open, "the panel closes after a load");
    std::fs::remove_dir_all(&dir).ok();
}

/// A bug report pairs the oldest anchor's state with the input history from its cycle: the
/// `<state>` + `<replay>` pair a replay needs.
#[test]
fn capturing_a_report_pairs_an_anchor_with_the_input_log() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-report-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut emulator = emulator(&dir);
    assert!(emulator.capture_report().is_none(), "nothing run yet: no anchor");

    emulator.gba.set_keys([Button::A].into_iter().collect());
    emulator.gba.run_frame();
    emulator.anchors.record(&mut emulator.gba);

    let (state, replay) = emulator.capture_report().unwrap();
    assert!(!state.is_empty(), "the anchor's state bytes");
    assert!(replay.starts_with("rom crc32=12345678 code=TEST\n"), "{replay}");
    assert!(replay.contains("state crc32=") && replay.contains("\n---\n"), "{replay}");
    let body = replay.split("\n---\n").nth(1).expect("the log body");
    assert!(body.chars().next().is_some_and(|c| c.is_ascii_digit()), "stamped with a cycle: {body}");
    assert!(body.ends_with(" A"), "the input history from the anchor's cycle: {body}");
    std::fs::remove_dir_all(&dir).ok();
}

/// The report action writes the pair, the screenshot, and the manifest through the store.
#[test]
fn a_bug_report_writes_the_pair_screenshot_and_manifest() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-writereport-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut emulator = emulator(&dir);
    emulator.gba.set_keys([Button::A].into_iter().collect());
    emulator.gba.run_frame();
    emulator.anchors.record(&mut emulator.gba);

    let notice = emulator.write_report().unwrap();
    assert!(notice.contains("Bug report"), "{notice}");
    assert!(std::fs::metadata(&emulator.paths.state).unwrap().len() > 0, "the state");
    assert!(std::fs::metadata(&emulator.paths.screenshot).unwrap().len() > 0, "the screenshot");
    let replay = std::fs::read_to_string(&emulator.paths.replay).unwrap();
    assert!(replay.starts_with("rom crc32=12345678 code=TEST\n"), "{replay}");
    let manifest = std::fs::read_to_string(&emulator.paths.report).unwrap();
    assert!(manifest.contains("format = 1") && manifest.contains("code = \"TEST\""), "{manifest}");
    std::fs::remove_dir_all(&dir).ok();
}

/// A backup exports this game's files and imports them back, all-or-nothing.
#[test]
fn a_backup_restores_a_deleted_slot() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-backup-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut emulator = emulator(&dir);
    let slot = state_slot_path(&emulator.paths.save, 2);
    let _ = emulator.save_state(2);
    assert!(slot.exists(), "the slot was written");

    let bytes = emulator.export_backup().unwrap();
    std::fs::remove_file(&slot).unwrap();
    assert!(!slot.exists());

    let written = emulator.import_backup(&bytes).unwrap();
    assert!(written >= 2, "the state and its time came back: {written}");
    assert!(slot.exists(), "the slot is restored");
    std::fs::remove_dir_all(&dir).ok();
}

/// Quick save / load target the most recently used slot.
#[test]
fn quick_save_and_load_use_the_last_slot() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-quick-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut emulator = emulator(&dir);
    let ctx = egui::Context::default();

    emulator.gba.run(1000);
    let saved = emulator.gba.cycles();
    emulator.last_slot = 3;
    let _ = emulator.apply(&ctx, Action::QuickSave);
    assert!(dir.join("game.ss3").exists(), "quick save wrote the last slot");

    emulator.gba.run(1000);
    assert_ne!(emulator.gba.cycles(), saved, "the machine moved on");
    let _ = emulator.apply(&ctx, Action::QuickLoad);
    assert_eq!(emulator.gba.cycles(), saved, "quick load restored the slot");
    std::fs::remove_dir_all(&dir).ok();
}

/// Saving a slot records a timestamp beside it, which the panel reads back.
#[test]
fn a_saved_slot_records_its_time() {
    let dir = std::env::temp_dir().join(format!("yagbae-frontend-time-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut emulator = emulator(&dir);
    let ctx = egui::Context::default();

    emulator.save_state(2).unwrap();
    let time = std::fs::read_to_string(dir.join("game.ss2.time")).unwrap();
    assert!(time.contains('-') && time.contains(':'), "a display timestamp: {time}");

    emulator.refresh_slot(&ctx, 2);
    assert_eq!(emulator.slot_times[1].as_deref(), Some(time.as_str()));
    std::fs::remove_dir_all(&dir).ok();
}

/// The touch menu sheet leaves out the actions that do nothing in the browser.
#[test]
fn the_sheet_offers_only_valid_actions() {
    let native = sheet_actions(false);
    assert!(native.contains(&Action::Reset) && native.contains(&Action::Mute));
    assert!(sheet_actions(true).iter().all(|action| !action.web_unavailable()), "nothing meaningless on the web");
}
