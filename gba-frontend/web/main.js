// The web bootstrap: load the wasm module, then hand eframe the canvas.
import init, { WebHandle } from "./pkg/gba_frontend.js";

async function main() {
  await init();
  const canvas = document.getElementById("screen");
  const handle = new WebHandle();
  await handle.start(canvas);
  // Keep the handle alive (dropping it destroys the runner).
  window.gba = handle;
}

main().catch((error) => {
  console.error(error);
  const pre = document.createElement("pre");
  pre.id = "error";
  pre.textContent = String(error && error.stack ? error.stack : error);
  document.body.replaceChildren(pre);
});
