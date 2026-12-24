// The web bootstrap: load the wasm module, hand eframe the canvas, and wire the ROM picker.
import init, { WebHandle } from "./pkg/yagbae_frontend.js";

// The bus can address 32 MB; refuse larger before reading the file into memory.
const MAX_ROM = 32 * 1024 * 1024;

async function main() {
  await init();

  const canvas = document.getElementById("screen");
  const handle = new WebHandle();
  await handle.start(canvas);
  window.gba = handle; // keep the handle alive (dropping it destroys the runner)

  // A ROM to boot into, if one is deployed as `default.gba` — next to the page, or next to the
  // wasm in `pkg/`. Without it, the wasm's built-in placeholder keeps running. Fetched, so
  // swapping ROMs needs no rebuild.
  for (const path of ["./default.gba", "./pkg/default.gba"]) {
    try {
      const response = await fetch(path, { cache: "no-cache" });
      if (response.ok) {
        handle.open_rom("default.gba", new Uint8Array(await response.arrayBuffer()));
        break;
      }
    } catch (error) {
      console.warn(`no ${path}`, error);
    }
  }

  // The <label for="rom"> opens the picker natively; here we only handle the chosen file.
  const input = document.getElementById("rom");
  input.addEventListener("change", async () => {
    const file = input.files && input.files[0];
    if (!file) return;
    if (file.size > MAX_ROM) {
      alert(`${file.name} is ${(file.size / 1048576).toFixed(1)} MB; a GBA ROM is at most 32 MB`);
      input.value = "";
      return;
    }
    const bytes = new Uint8Array(await file.arrayBuffer());
    handle.open_rom(file.name, bytes);
  });
}

main().catch((error) => {
  console.error(error);
  const pre = document.createElement("pre");
  pre.id = "error";
  pre.textContent = String(error && error.stack ? error.stack : error);
  document.body.replaceChildren(pre);
});
