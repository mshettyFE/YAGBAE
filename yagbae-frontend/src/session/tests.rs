use super::*;

/// One frame: 280896 cycles at 2^24 a second, 16742706.3 ns.
const FRAME_NANOS: u64 = 16_742_706;

#[test]
fn colors() {
    let cases = [
        (0x0000, (0, 0, 0)),
        (0x7FFF, (255, 255, 255)),
        (0x001F, (255, 0, 0)),
        (0x03E0, (0, 255, 0)),
        (0x7C00, (0, 0, 255)),
        (0x0010, (132, 0, 0)), // 16 << 3 | 16 >> 2
        (0x8000, (0, 0, 0)),   // bit 15 isn't a colour
    ];
    for (bgr555, (r, g, b)) in cases {
        assert_eq!(color(bgr555), Color32::from_rgb(r, g, b), "{bgr555:#06x}");
    }
}

#[test]
fn keys() {
    let bindings = [(egui::Key::X, Button::A), (egui::Key::ArrowLeft, Button::Left), (egui::Key::ArrowRight, Button::Right), (egui::Key::ArrowUp, Button::Up)];
    let held = |down: &[egui::Key], allow| keys_held(&bindings, |key| down.contains(&key), allow);
    assert_eq!(held(&[egui::Key::X, egui::Key::ArrowUp], false).bits(), 1 << Button::A as u16 | 1 << Button::Up as u16);
    assert_eq!(held(&[egui::Key::Q], false).bits(), 0, "an unbound key");
    let both = [egui::Key::ArrowLeft, egui::Key::ArrowRight, egui::Key::ArrowUp];
    assert_eq!(held(&both, false).bits(), 1 << Button::Up as u16, "left and right cancel");
    assert_eq!(held(&both, true).bits(), 1 << Button::Left as u16 | 1 << Button::Right as u16 | 1 << Button::Up as u16, "unless allowed");
}

#[test]
fn pacing() {
    let at = |nanos: u64| Duration::from_nanos(nanos);
    assert_eq!(frames_due(at(0), 0), (0, 0));
    assert_eq!(frames_due(at(FRAME_NANOS), 0), (0, 0), "just short of a frame");
    assert_eq!(frames_due(at(FRAME_NANOS + 1), 0), (1, 0));
    assert_eq!(frames_due(at(FRAME_NANOS + 1), 1), (0, 0), "already run");
    assert_eq!(frames_due(Duration::from_secs(1), 57), (2, 0), "59 frames in a second");
    assert_eq!(frames_due(Duration::from_secs(1), 50), (MAX_CATCH_UP, 9 - MAX_CATCH_UP), "at most 4 at once; the rest given up");
}

#[test]
fn saves_are_written_once_left_alone() {
    let ms = Duration::from_millis;
    let mut timer = SaveTimer::new(ms(1000));
    assert!(!timer.update(false, ms(0)), "nothing changed");
    assert!(!timer.update(true, ms(100)));
    assert!(!timer.update(true, ms(600)), "still changing");
    assert!(!timer.update(false, ms(1599)));
    assert!(timer.update(false, ms(1600)), "a second after the last change");
    assert!(!timer.update(false, ms(5000)), "written once");
}

#[test]
fn game_codes() {
    let mut rom = vec![0; 0xC0];
    rom[0xAC..0xB0].copy_from_slice(b"BPEE");
    assert_eq!(game_code(&rom), Some("BPEE".into()));
    rom[0xAF] = 0;
    assert_eq!(game_code(&rom), None, "not letters and digits");
    assert_eq!(game_code(&[0; 0xAE]), None, "too short");
}

#[test]
fn save_paths() {
    assert_eq!(save_path(Path::new("/games/emerald.gba"), None), Path::new("/games/emerald.sav"));
    assert_eq!(save_path(Path::new("/games/emerald.gba"), Some(Path::new("/saves"))), Path::new("/saves/emerald.sav"));
    assert_eq!(save_path(Path::new("emerald"), None), Path::new("emerald.sav"));
}

#[test]
fn state_slot_paths_are_beside_the_save() {
    assert_eq!(state_slot_path(Path::new("/games/emerald.sav"), 1), Path::new("/games/emerald.ss1"));
    assert_eq!(state_slot_path(Path::new("/saves/emerald.sav"), 9), Path::new("/saves/emerald.ss9"));
}

#[test]
fn the_system_clock_as_a_date() {
    assert_eq!(date_time_from_unix(946_684_800), DateTime { year: 2000, month: 1, day: 1, hour: 0, minute: 0, second: 0 });
    assert_eq!(date_time_from_unix(1_709_214_330), DateTime { year: 2024, month: 2, day: 29, hour: 13, minute: 45, second: 30 }, "a leap day");
}

#[test]
fn replay_and_state_paths() {
    assert_eq!(replay_path(Path::new("/games/emerald.gba"), None), Path::new("/games/emerald.replay"));
    assert_eq!(replay_path(Path::new("/games/emerald.gba"), Some(Path::new("/saves"))), Path::new("/saves/emerald.replay"));
    assert_eq!(state_path(Path::new("/games/emerald.gba"), None), Path::new("/games/emerald.state"));
    assert_eq!(screenshot_path(Path::new("/games/emerald.gba"), None), Path::new("/games/emerald.png"));
    assert_eq!(timeline_path(Path::new("/games/emerald.gba"), None), Path::new("/games/emerald.timeline"));
}

/// `Paths` gathers every per-game file: beside the ROM, or in the saves directory, with a clock
/// only when the game has one.
#[test]
fn all_the_paths_for_a_game() {
    let paths = Paths::new(Path::new("/games/emerald.gba"), None, false);
    assert_eq!(paths.save, Path::new("/games/emerald.sav"));
    assert_eq!(paths.state, Path::new("/games/emerald.state"));
    assert_eq!(paths.replay, Path::new("/games/emerald.replay"));
    assert_eq!(paths.screenshot, Path::new("/games/emerald.png"));
    assert_eq!(paths.timeline, Path::new("/games/emerald.timeline"));
    assert_eq!(paths.rtc, None, "no clock unless the game has one");

    let paths = Paths::new(Path::new("/games/emerald.gba"), Some(Path::new("/saves")), true);
    assert_eq!(paths.save, Path::new("/saves/emerald.sav"));
    assert_eq!(paths.rtc.as_deref(), Some(Path::new("/saves/emerald.clock")));
}

/// A `Build` makes a fresh console: the backup chip holds what was handed in (so a reset keeps
/// the battery-backed save), and an untouched chip reads `FF`.
#[test]
fn a_build_seeds_the_backup() {
    let build = Build { rom: vec![0; 0x100], bios: Vec::new(), skip_boot: true, backup_type: Some(BackupType::Sram), rtc: false };
    let save = vec![0xAB; 32 * 1024];
    assert_eq!(build.console(Some(&save), None).save(), Some(save.as_slice()), "the SRAM holds what was handed in");
    assert_eq!(build.console(None, None).save(), Some([0xFF; 32 * 1024].as_slice()), "a fresh chip reads FF");
}

#[test]
fn a_screenshot_is_a_png() {
    let mut gba = yagbae_core::Gba::new(vec![0u8; 0x100]);
    let bytes = png(gba.frame()).unwrap();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "a PNG signature");
}

/// Scaling steps from the window's fit while `video.scale` is 0, capped at `MAX_SCALE`.
#[test]
fn scaling_steps() {
    assert_eq!(scale_up(0, 3), 4, "from fit, one above what the window fits");
    assert_eq!(scale_up(4, 3), 5);
    assert_eq!(scale_up(MAX_SCALE, 3), MAX_SCALE, "capped");
    assert_eq!(scale_down(4, 3), 3);
    assert_eq!(scale_down(1, 3), 0, "below 1 is fit again");
    assert_eq!(scale_down(0, 3), 2, "from fit, one below what the window fits");
    assert_eq!(scale_down(0, 1), 0, "a 1x fit has nowhere to go");
}

/// The rewind ring keeps the last few snapshots and `back` walks them, newest first, until
/// there's nothing left.
#[test]
fn rewind_steps_back_through_snapshots() {
    let rom = 0xEAFF_FFFEu32.to_le_bytes().to_vec(); // b .
    let mut gba = Gba::new(rom);
    let mut rewind = Rewind::new(1, 4, true);
    for _ in 0..6 {
        rewind.record(&gba);
        gba.run_frame();
    }
    let now = gba.frames();
    assert_eq!(rewind.len(), 4, "the ring keeps only its size");
    assert!(rewind.back(&mut gba) && gba.frames() < now, "a step back moves the machine");
    assert_eq!(rewind.len(), 3, "the restored snapshot is dropped");
    while rewind.back(&mut gba) {}
    assert!(!rewind.back(&mut gba), "nothing left to rewind");
    rewind.clear();
    assert_eq!(rewind.len(), 0);
}

/// An opted-out ring records nothing (and so clones nothing) and has nothing to step back to.
#[test]
fn rewind_is_opt_in() {
    let rom = 0xEAFF_FFFEu32.to_le_bytes().to_vec();
    let mut gba = Gba::new(rom);
    let mut rewind = Rewind::new(1, 4, false);
    for _ in 0..5 {
        rewind.record(&gba);
        gba.run_frame();
    }
    assert_eq!(rewind.len(), 0, "disabled: nothing is kept");
    assert!(!rewind.back(&mut gba), "and nothing to step back to");
}

/// A coarser interval snapshots less often, and `record` only fires on its marks.
#[test]
fn rewind_records_on_its_interval() {
    let rom = 0xEAFF_FFFEu32.to_le_bytes().to_vec();
    let mut gba = Gba::new(rom);
    let mut rewind = Rewind::new(4, 8, true);
    for _ in 0..10 {
        rewind.record(&gba);
        gba.run_frame();
    }
    assert_eq!(rewind.len(), 3, "frames 0, 4 and 8");
}

#[test]
fn the_report_ring_covers_the_window() {
    assert_eq!(report_ring(5, 30), (300, 6), "6 anchors of 5s cover 30s");
    assert_eq!(report_ring(0, 0), (60, 1), "clamped to at least one");
}

#[test]
fn anchors_keep_the_window() {
    let rom = 0xEAFF_FFFEu32.to_le_bytes().to_vec();
    let mut gba = Gba::new(rom);
    let mut anchors = Anchors::new(2, 3);
    let mut taken = 0;
    for _ in 0..10 {
        if anchors.record(&mut gba) {
            taken += 1;
        }
        gba.run_frame();
    }
    assert_eq!(taken, 5, "one every 2 frames: 0, 2, 4, 6, 8");
    assert_eq!(anchors.len(), 3, "at most `size` kept");
    assert!(anchors.oldest().is_some());

    anchors.clear();
    assert_eq!(anchors.len(), 0);
}

#[test]
fn a_recording_captures_a_state_and_writes_a_pair() {
    let state = vec![1u8, 2, 3, 4];
    let a: Keys = [Button::A].into_iter().collect();
    let mut log = InputLog::new();
    log.record(1000, Keys::default());
    log.record(2000, a);
    let mut recording = Recording::start(0x1234_5678, Some("BPEE".into()), state.clone());
    recording.stop(2500);

    assert_eq!(recording.state(), &state[..], "the captured state comes back for the export");
    assert_eq!(
        recording.file(&log),
        format!("rom crc32=12345678 code=BPEE\nstate crc32={:08x}\nend 2500\n---\n1000 -\n+1000 A", crc32(&state))
    );
}

#[test]
fn desktop_has_no_touch_controls() {
    assert_eq!(controls(Device::Desktop, egui::vec2(400.0, 800.0)), TouchControls::None);
    assert_eq!(controls(Device::Desktop, egui::vec2(1280.0, 720.0)), TouchControls::None);
}

#[test]
fn a_tall_touch_viewport_reserves_a_bottom_band() {
    // 400x800: the picture fits the width (400x266.7), leaving ~533 below, capped to half.
    match controls(Device::Touch, egui::vec2(400.0, 800.0)) {
        TouchControls::Bottom { height } => {
            assert!(height >= MIN_BAND, "{height}");
            assert!(height <= 800.0 * 0.5, "capped so the picture keeps at least half: {height}");
        }
        other => panic!("expected a bottom band, got {other:?}"),
    }
}

#[test]
fn a_wide_touch_viewport_reserves_side_gutters() {
    // 800x400: the picture fits the height (600x400), leaving 100 down each side.
    assert_eq!(controls(Device::Touch, egui::vec2(800.0, 400.0)), TouchControls::Sides { width: 100.0 });
}

#[test]
fn a_touch_viewport_with_no_room_overlays() {
    // Exactly 3:2: the picture fills it, nothing to reserve.
    assert_eq!(controls(Device::Touch, egui::vec2(480.0, 320.0)), TouchControls::Overlay);
    // 4:3 landscape leaves only a thin vertical sliver, below the band minimum.
    assert_eq!(controls(Device::Touch, egui::vec2(320.0, 240.0)), TouchControls::Overlay);
}

#[test]
fn the_url_override_forces_the_layout() {
    assert_eq!(device_override("?touch"), Some(Device::Touch));
    assert_eq!(device_override("?touch=1"), Some(Device::Touch));
    assert_eq!(device_override("?touch=0"), Some(Device::Desktop));
    assert_eq!(device_override("?layout=touch"), Some(Device::Touch));
    assert_eq!(device_override("?layout=mobile"), Some(Device::Touch));
    assert_eq!(device_override("?layout=desktop"), Some(Device::Desktop));
    assert_eq!(device_override("?foo=bar&layout=mobile"), Some(Device::Touch), "later parameters still count");
    assert_eq!(device_override("?touch=maybe"), None, "an unknown value falls through to detection");
    assert_eq!(device_override(""), None);
}

#[test]
fn the_picture_fit_keeps_the_3_2_aspect() {
    assert_eq!(picture_fit(egui::vec2(400.0, 800.0)), egui::vec2(400.0, 400.0 / 1.5));
    assert_eq!(picture_fit(egui::vec2(800.0, 400.0)), egui::vec2(600.0, 400.0));
}
