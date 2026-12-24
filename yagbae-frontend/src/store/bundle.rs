//! Export/import: a game's stored files as one CBOR item, for backup and bug reports.
//!

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::Store;

/// Container magic and version.
const MAGIC: [u8; 4] = *b"GBAB";
const VERSION: u16 = 1;
/// Caps, so a malformed bundle is refused rather than loaded: the raw input, the entry count, and
/// the summed entry sizes.
const MAX_BUNDLE_BYTES: usize = 16 * 1024 * 1024;
const MAX_ENTRIES: usize = 64;
const MAX_TOTAL_BYTES: usize = 16 * 1024 * 1024;

/// One bundle: the magic/version, and the game's files by key.
#[derive(Serialize, Deserialize)]
struct Bundle {
    magic: [u8; 4],
    version: u16,
    files: BTreeMap<String, serde_bytes::ByteBuf>,
}

/// `keys`' bytes as one bundle. Keys that aren't stored are left out.
pub fn export(store: &dyn Store, keys: &[PathBuf]) -> Result<Vec<u8>, String> {
    let mut files = BTreeMap::new();
    for key in keys {
        if let Some(bytes) = store.load(key)? {
            files.insert(key_text(key), serde_bytes::ByteBuf::from(bytes));
        }
    }
    let bundle = Bundle { magic: MAGIC, version: VERSION, files };
    let mut out = Vec::new();
    ciborium::into_writer(&bundle, &mut out).map_err(|error| error.to_string())?;
    Ok(out)
}

/// Write `bytes`' entries into `store`, but only for keys in `keys` (the current game's own), after
/// validating every entry. Returns how many were written.
pub fn import(store: &dyn Store, keys: &[PathBuf], bytes: &[u8]) -> Result<usize, String> {
    if bytes.len() > MAX_BUNDLE_BYTES {
        return Err("the backup is too large".to_string());
    }
    let mut cursor = std::io::Cursor::new(bytes);
    let bundle: Bundle = ciborium::from_reader(&mut cursor).map_err(|_| "not a backup".to_string())?;
    if cursor.position() as usize != bytes.len() {
        return Err("trailing bytes after the backup".to_string());
    }
    if bundle.magic != MAGIC {
        return Err("not a backup".to_string());
    }
    if bundle.version != VERSION {
        return Err(format!("backup format {}; this build reads {VERSION}", bundle.version));
    }
    if bundle.files.len() > MAX_ENTRIES {
        return Err("the backup has too many entries".to_string());
    }

    // Validate every entry first: only the current game's keys, within the size cap. Nothing is
    // written until all of them pass, so a half-bad bundle leaves the store untouched.
    let allowed: BTreeMap<String, &PathBuf> = keys.iter().map(|key| (key_text(key), key)).collect();
    let mut planned = Vec::with_capacity(bundle.files.len());
    let mut total = 0usize;
    for (name, data) in &bundle.files {
        let path = allowed.get(name).ok_or_else(|| format!("the backup has an unexpected entry `{name}`"))?;
        total = total.checked_add(data.len()).ok_or("the backup is too large")?;
        if total > MAX_TOTAL_BYTES {
            return Err("the backup is too large".to_string());
        }
        planned.push((path.as_path(), data.as_ref()));
    }
    for (path, data) in &planned {
        store.save(path, data)?;
    }
    Ok(planned.len())
}

/// A path as the bundle's key (its text; the browser has no paths).
fn key_text(key: &Path) -> String {
    key.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// A `Store` in a map, for tests.
    #[derive(Default)]
    struct Map(Rc<RefCell<std::collections::HashMap<String, Vec<u8>>>>);

    impl Map {
        fn keys(&self) -> Vec<String> {
            self.0.borrow().keys().cloned().collect()
        }
    }

    impl Store for Map {
        fn load(&self, key: &Path) -> Result<Option<Vec<u8>>, String> {
            Ok(self.0.borrow().get(&key_text(key)).cloned())
        }
        fn save(&self, key: &Path, bytes: &[u8]) -> Result<(), String> {
            self.0.borrow_mut().insert(key_text(key), bytes.to_vec());
            Ok(())
        }
    }

    /// The keys a game would offer (two, for the tests).
    fn keys() -> Vec<PathBuf> {
        vec![PathBuf::from("game.sav"), PathBuf::from("game.ss1")]
    }

    /// A bundle from `files`, as `export` would write it.
    fn encode(files: &[(&str, &[u8])]) -> Vec<u8> {
        let files = files.iter().map(|(name, data)| (name.to_string(), serde_bytes::ByteBuf::from(data.to_vec()))).collect();
        let mut out = Vec::new();
        ciborium::into_writer(&Bundle { magic: MAGIC, version: VERSION, files }, &mut out).unwrap();
        out
    }

    /// A few bytes, deterministic from a seed (an xorshift; no rand dependency).
    fn pseudo_random(seed: u32, len: usize) -> Vec<u8> {
        let mut state = seed.wrapping_mul(2_654_435_761).wrapping_add(1);
        (0..len)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                (state & 0xff) as u8
            })
            .collect()
    }

    #[test]
    fn a_bundle_round_trips() {
        let source = Map::default();
        source.save(Path::new("game.sav"), b"save bytes").unwrap();
        source.save(Path::new("game.ss1"), b"state bytes").unwrap();
        // A key with no data is left out.
        let bytes = export(&source, &keys()).unwrap();

        let target = Map::default();
        assert_eq!(import(&target, &keys(), &bytes), Ok(2));
        assert_eq!(target.load(Path::new("game.sav")).unwrap().as_deref(), Some(&b"save bytes"[..]));
        assert_eq!(target.load(Path::new("game.ss1")).unwrap().as_deref(), Some(&b"state bytes"[..]));
    }

    #[test]
    fn an_unexpected_key_is_refused_and_writes_nothing() {
        let target = Map::default();
        let bytes = encode(&[("game.sav", b"ok"), ("evil.sav", b"x")]);
        assert!(import(&target, &keys(), &bytes).is_err(), "an off-whitelist key is refused");
        assert!(target.keys().is_empty(), "and nothing is written (all-or-nothing)");
    }

    #[test]
    fn arbitrary_bytes_never_panic_or_write() {
        let target = Map::default();
        for seed in 0..256u32 {
            for len in 0..48usize {
                let _ = import(&target, &keys(), &pseudo_random(seed, len));
            }
        }
        assert!(target.keys().is_empty(), "garbage wrote nothing");
    }
}
