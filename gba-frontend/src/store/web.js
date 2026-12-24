// The browser store's persistence: one IndexedDB object store of `Uint8Array`s by string key.
// Imported by `store/web.rs` with `#[wasm_bindgen(module = "/src/store/web.js")]`; wasm-bindgen
// copies it into the wasm glue's snippets. The database handle is cached across calls.

let dbPromise;

function db() {
  if (!dbPromise) {
    dbPromise = new Promise((resolve, reject) => {
      const request = indexedDB.open("gba-redux", 1);
      request.onupgradeneeded = () => request.result.createObjectStore("files");
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
  }
  return dbPromise;
}

/** Every stored file, as an array of `[key, Uint8Array]` entries. */
export async function load_all() {
  const database = await db();
  return await new Promise((resolve, reject) => {
    const request = database.transaction("files", "readonly").objectStore("files").openCursor();
    const entries = [];
    request.onsuccess = () => {
      const cursor = request.result;
      if (cursor) {
        entries.push([cursor.key, new Uint8Array(cursor.value)]);
        cursor.continue();
      } else {
        resolve(entries);
      }
    };
    request.onerror = () => reject(request.error);
  });
}

/** Store `bytes` (a `Uint8Array`) under `key`, replacing any existing value. */
export async function put(key, bytes) {
  const database = await db();
  await new Promise((resolve, reject) => {
    const tx = database.transaction("files", "readwrite");
    tx.objectStore("files").put(new Uint8Array(bytes), key);
    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(tx.error);
  });
}
