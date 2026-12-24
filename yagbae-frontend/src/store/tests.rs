use super::*;

/// A fresh directory of its own under the system's temporary directory, removed when dropped.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let directory = std::env::temp_dir().join(format!("yagbae-frontend-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        Scratch(directory)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn nothing_stored_is_none() {
    let scratch = Scratch::new("none");
    assert_eq!(Files.load(&scratch.0.join("missing.sav")), Ok(None));
}

#[test]
fn saved_then_loaded() {
    let scratch = Scratch::new("round");
    let key = scratch.0.join("game.sav");
    Files.save(&key, b"a save").unwrap();
    assert_eq!(Files.load(&key), Ok(Some(b"a save".to_vec())));
}

/// Over what's there, whole, leaving no temporary file.
#[test]
fn saving_replaces_atomically() {
    let scratch = Scratch::new("replace");
    let key = scratch.0.join("game.sav");
    std::fs::write(&key, b"old").unwrap();
    Files.save(&key, b"new save").unwrap();
    assert_eq!(std::fs::read(&key).unwrap(), b"new save");
    let names: Vec<_> = std::fs::read_dir(&scratch.0).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    assert_eq!(names, ["game.sav"], "no temporary file left");
}

/// A missing directory (a new configuration directory, a saves directory) is created.
#[test]
fn saving_creates_the_directory() {
    let scratch = Scratch::new("directory");
    let key = scratch.0.join("yagbae").join("config.toml");
    Files.save(&key, b"[video]").unwrap();
    assert_eq!(Files.load(&key), Ok(Some(b"[video]".to_vec())));
}

/// What isn't "not there" is an error naming the key: a directory where a file should be.
#[test]
fn errors_name_the_key() {
    let scratch = Scratch::new("errors");
    let error = Files.load(&scratch.0).unwrap_err();
    assert!(error.contains(&scratch.0.display().to_string()), "{error}");
}
