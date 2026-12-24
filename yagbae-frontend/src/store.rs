//! Where the frontend keeps what it reads back and writes: the configuration, the games'
//! overrides, save files. Behind one small trait, so a browser build can keep them in browser
//! storage instead of files (`design/frontend.md`, step 7). The ROM and the BIOS aren't stored
//! data (the command line names them natively, a file picker on the web), so they're not here.

use std::path::Path;

/// Stored bytes, by key (natively, a path).
pub trait Store {
    /// The bytes under `key`, or `None` if nothing is there.
    fn load(&self, key: &Path) -> Result<Option<Vec<u8>>, String>;
    /// Store `bytes` under `key`, whole or not at all.
    fn save(&self, key: &Path, bytes: &[u8]) -> Result<(), String>;
}

/// Files: the native store. Keys are paths.
pub struct Files;

impl Store for Files {
    fn load(&self, key: &Path) -> Result<Option<Vec<u8>>, String> {
        match std::fs::read(key) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("couldn't read {}: {error}", key.display())),
        }
    }

    /// To a temporary file beside it, then renamed over it, so a crash never leaves half a
    /// file. The directory is created if it isn't there.
    fn save(&self, key: &Path, bytes: &[u8]) -> Result<(), String> {
        let failed = |error: std::io::Error| format!("couldn't write {}: {error}", key.display());
        if let Some(directory) = key.parent().filter(|directory| !directory.as_os_str().is_empty()) {
            std::fs::create_dir_all(directory).map_err(failed)?;
        }
        let mut temporary = key.as_os_str().to_owned();
        temporary.push(".tmp");
        std::fs::write(&temporary, bytes).map_err(failed)?;
        std::fs::rename(&temporary, key).map_err(failed)
    }
}

/// Export/import: a game's files as one CBOR bundle, for backup and bug reports.
mod bundle;
pub use bundle::{export, import};

/// The browser store: IndexedDB, hydrated into memory (see `web.rs`).
#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(target_arch = "wasm32")]
pub use web::{WebStore, hydrate};

#[cfg(test)]
mod tests;
