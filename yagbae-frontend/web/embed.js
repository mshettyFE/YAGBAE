// Embed bootstrap for the YAGBAE web build, for a blog/article page.
//
// Sits beside `pkg/` (the wasm-bindgen output) and is loaded as a module. It boots one emulator
// per `[data-yagbae]` element, using that element's `<canvas>`, loads a ROM beside the script (or
// `data-rom="…"`), and, if present, wires an `<input type="file">` for opening one.
//
//   <div data-yagbae>
//     <canvas></canvas>
//     <p data-yagbae-status>Loading…</p>
//     <label>Open ROM<input type="file" accept=".gba,.agb,.bin" hidden></label>
//     <button data-yagbae-about>About</button>
//     <dialog>…</dialog>
//   </div>
//   <script type="module" src="/emulator/yagbae.js"></script>
//
// Unlike the standalone `main.js`, errors are shown inside the embed (never `document.body`), and
// the ROM is resolved relative to this script, so it works under a site subpath. The handle is
// reachable only as `window.yagbae`, for debugging.
import init, { WebHandle } from "./pkg/yagbae_frontend.js";

// The bus can address 32 MB; refuse larger before reading the file into memory.
const MAX_ROM = 32 * 1024 * 1024;

async function boot(root) {
  const canvas = root.querySelector("canvas");
  if (!canvas) throw new Error("yagbae: no <canvas> inside the embed element");

  const handle = new WebHandle();
  await handle.start(canvas);
  window.yagbae = handle; // keep the handle alive (dropping it destroys the runner)
  root.querySelector("[data-yagbae-status]")?.remove();

  // A ROM beside this script (the default), or `data-rom`. Resolved against `import.meta.url`, so
  // a site served under a subpath still finds it.
  const rom = root.dataset.rom || "default.gba";
  try {
    const response = await fetch(new URL(rom, import.meta.url), { cache: "no-cache" });
    if (response.ok) {
      handle.open_rom(rom.split("/").pop(), new Uint8Array(await response.arrayBuffer()));
    }
  } catch (error) {
    console.warn(`yagbae: no ROM at ${rom}`, error);
  }

  const input = root.querySelector("input[type=file]");
  if (input) {
    input.addEventListener("change", async () => {
      const file = input.files && input.files[0];
      if (!file) return;
      if (file.size > MAX_ROM) {
        alert(`${file.name} is ${(file.size / 1048576).toFixed(1)} MB; a GBA ROM is at most 32 MB`);
        input.value = "";
        return;
      }
      handle.open_rom(file.name, new Uint8Array(await file.arrayBuffer()));
    });
  }

  const about = root.querySelector("[data-yagbae-about]");
  const dialog = root.querySelector("dialog");
  if (about && dialog) about.addEventListener("click", () => dialog.showModal());

  // Progressive enhancement: a real fullscreen where the API exists (Android/desktop). Safari on
  // iOS doesn't allow it on a canvas, so the button is dropped there — the CSS layout still fills
  // the screen without it.
  const fullscreen = root.querySelector("[data-yagbae-fullscreen]");
  if (fullscreen) {
    if (!document.fullscreenEnabled) {
      fullscreen.remove();
    } else {
      const label = () => (document.fullscreenElement ? "Exit fullscreen" : "Fullscreen");
      fullscreen.textContent = label();
      fullscreen.addEventListener("click", () => {
        if (document.fullscreenElement) document.exitFullscreen();
        else root.requestFullscreen().catch(() => {});
      });
      document.addEventListener("fullscreenchange", () => {
        fullscreen.textContent = label();
      });
    }
  }
}

/// Show a boot failure inside its embed element (not the whole page).
function fail(root, error) {
  console.error(error);
  const text = String(error && error.stack ? error.stack : error);
  const status = root.querySelector("[data-yagbae-status]");
  if (status) {
    status.textContent = `couldn't start: ${text}`;
    return;
  }
  const pre = document.createElement("pre");
  pre.style.cssText = "color:#f88;white-space:pre-wrap;font:14px monospace";
  pre.textContent = text;
  root.replaceChildren(pre);
}

async function main() {
  await init();
  for (const root of document.querySelectorAll("[data-yagbae]")) {
    boot(root).catch((error) => fail(root, error));
  }
}

main().catch((error) => {
  const first = document.querySelector("[data-yagbae]");
  if (first) fail(first, error);
  else console.error(error);
});
