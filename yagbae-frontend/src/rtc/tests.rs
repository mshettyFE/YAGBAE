use super::*;
use std::cell::RefCell;
use std::collections::HashMap;

/// An in-memory store, for the file round trip.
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

const TIME: DateTime = DateTime { year: 2024, month: 2, day: 29, hour: 13, minute: 45, second: 30 };

#[test]
fn round_trips_through_the_file() {
    let store = Memory::default();
    let path = Path::new("/roms/game.clock");
    let rtc = Rtc { time: TIME, control: 0x40, weekday_offset: 3 };
    save(&store, path, rtc).unwrap();
    assert_eq!(load(&store, path).unwrap(), Some(rtc));
    assert_eq!(load(&store, Path::new("/roms/none.clock")).unwrap(), None, "nothing there");
}

#[test]
fn the_time_is_the_base_and_the_offset_starts_at_zero() {
    let rtc = Rtc { time: TIME, control: 0x40, weekday_offset: 1 };
    let (start, settings) = rtc.parts();
    assert_eq!(start, TIME);
    assert_eq!(settings, RtcSettings { offset: 0, weekday_offset: 1, control: 0x40 });
}

#[test]
fn an_unknown_field_is_refused() {
    let store = Memory::default();
    let path = Path::new("/roms/bad.clock");
    store
        .save(path, b"time = { year = 2024, month = 1, day = 1, hour = 0, minute = 0, second = 0 }\ncontrol = 64\nweekday_offset = 0\nnonsense = 1\n")
        .unwrap();
    assert!(load(&store, path).is_err());
}

#[test]
fn an_invalid_time_is_an_error_not_a_panic() {
    let store = Memory::default();
    let path = Path::new("/roms/bad.clock");
    store.save(path, b"time = { year = 2024, month = 13, day = 1, hour = 0, minute = 0, second = 0 }\ncontrol = 64\nweekday_offset = 0\n").unwrap();
    assert!(load(&store, path).unwrap_err().contains("2000 to 2099"));
}

#[test]
fn where_the_file_goes() {
    assert_eq!(path(Path::new("/roms/game.gba"), None), Path::new("/roms/game.clock"));
    assert_eq!(path(Path::new("game.gba"), Some(Path::new("/saves"))), Path::new("/saves/game.clock"));
}
