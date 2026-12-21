//! The native binary: a thin wrapper over `gba_frontend::native`. The browser entry is the
//! library's `web` module (`wasm`), started from JavaScript.

/// The native entry: parse the command line and run.
#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    gba_frontend::native::main()
}

/// On wasm the binary isn't used; the library's `web` entry starts the app.
#[cfg(target_arch = "wasm32")]
fn main() {}
