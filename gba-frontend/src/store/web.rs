//! The browser store: every file in an in-memory map, hydrated from IndexedDB at start and
//! written back asynchronously. `Store`'s `load`/`save` are synchronous, so the map is what they
//! see; `save` updates it and persists in the background.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};

use super::Store;

// The IndexedDB persistence lives in `web.js` (a real JS file, so it gets normal tooling); the
// leading `/` is the crate root. wasm-bindgen copies it into the glue's snippets.
#[wasm_bindgen(module = "/src/store/web.js")]
extern "C" {
    #[wasm_bindgen(js_name = load_all)]
    fn js_load_all() -> js_sys::Promise;
    #[wasm_bindgen(js_name = put)]
    fn js_put(key: &str, bytes: &[u8]) -> js_sys::Promise;
}

/// The browser's store, backed by an in-memory map hydrated from IndexedDB.
#[derive(Clone, Default)]
pub struct WebStore {
    files: Rc<RefCell<HashMap<String, Vec<u8>>>>,
}

impl WebStore {
    pub fn new(files: Rc<RefCell<HashMap<String, Vec<u8>>>>) -> WebStore {
        WebStore { files }
    }
}

impl Store for WebStore {
    fn load(&self, key: &Path) -> Result<Option<Vec<u8>>, String> {
        Ok(self.files.borrow().get(&store_key(key)).cloned())
    }

    /// Update the map, then persist in the background (fire-and-forget). A failure is logged, not
    /// fatal: the session goes on with the memory copy.
    fn save(&self, key: &Path, bytes: &[u8]) -> Result<(), String> {
        let key = store_key(key);
        self.files.borrow_mut().insert(key.clone(), bytes.to_vec());
        let promise = js_put(&key, bytes);
        spawn_local(async move {
            if let Err(error) = JsFuture::from(promise).await {
                log::error!("couldn't store {key}: {error:?}");
            }
        });
        Ok(())
    }
}

/// The store key for a path: its text (the browser has no paths).
fn store_key(key: &Path) -> String {
    key.to_string_lossy().into_owned()
}

/// Every stored file, read into memory at start. `Store` is synchronous, so this hydrates the map
/// once; a failure (private mode, no IndexedDB) leaves an empty store rather than a dead app.
pub async fn hydrate() -> Rc<RefCell<HashMap<String, Vec<u8>>>> {
    let files = match JsFuture::from(js_load_all()).await {
        Ok(value) => js_sys::Array::from(&value)
            .iter()
            .filter_map(|entry| {
                let pair = js_sys::Array::from(&entry);
                let key = pair.get(0).as_string()?;
                Some((key, js_sys::Uint8Array::new(&pair.get(1)).to_vec()))
            })
            .collect(),
        Err(error) => {
            log::warn!("browser storage unavailable: {error:?}");
            HashMap::new()
        }
    };
    Rc::new(RefCell::new(files))
}
