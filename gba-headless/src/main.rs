//! `gba-headless`: a windowless runner driven over the GDB Remote Serial Protocol, with
//! monitor commands for the emulator's own state.

mod dispatch;
mod monitor;
mod rsp;
mod session;
mod transport;

fn main() {
    // TODO: parse the invocation, build the machine, print the startup banner, and serve RSP
    // over stdin/stdout.
    eprintln!("gba-headless: not implemented yet");
    std::process::exit(2);
}
