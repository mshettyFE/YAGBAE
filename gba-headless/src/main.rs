//! `gba-headless`: a windowless runner driven over the GDB Remote Serial Protocol, with monitor
//! commands for the emulator's own state. See `design/headless.md`.

mod dispatch;
mod executor;
mod look;
mod monitor;
mod output;
mod rsp;
mod session;
mod transport;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use gba_core::Gba;

use session::Session;

/// Run a GBA with no window, driven over GDB's Remote Serial Protocol.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// The ROM to run.
    rom: PathBuf,

    /// Use a BIOS image instead of the built-in one.
    #[arg(long, value_name = "FILE", conflicts_with = "no_bios")]
    bios: Option<PathBuf>,

    /// Start without a BIOS, as if one had just jumped to the ROM.
    #[arg(long, conflicts_with = "bios")]
    no_bios: bool,

    /// Start at power-on and let the BIOS boot the ROM, instead of skipping the boot.
    #[arg(long)]
    boot: bool,

    /// Where `shot`, `save` and `movie` find and write bare file names. Created on first use.
    #[arg(long, value_name = "DIR", default_value = "headless-out")]
    dir: PathBuf,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match serve(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("gba-headless: {error}");
            ExitCode::FAILURE
        }
    }
}

fn serve(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    let rom = std::fs::read(&cli.rom)?;
    eprintln!("gba-headless: {} ({})", cli.rom.display(), cli.label());
    let gba = cli.build(rom)?;
    let mut session = Session::new(gba, cli.dir);
    transport::run(&mut session, std::io::stdin().lock(), std::io::stdout().lock())?;
    Ok(())
}

impl Cli {
    /// The BIOS the banner names.
    fn label(&self) -> &'static str {
        match (&self.bios, self.no_bios) {
            (Some(_), _) => "file BIOS",
            (None, true) => "no BIOS",
            (None, false) => "built-in BIOS, skip-boot",
        }
    }

    /// Build the machine: the `--bios` image if given, else the built-in, else no BIOS.
    fn build(&self, rom: Vec<u8>) -> std::io::Result<Gba> {
        match &self.bios {
            Some(path) => Ok(start(rom, &std::fs::read(path)?, self.boot)),
            None if self.no_bios => Ok(Gba::new(rom)),
            None => Ok(start(rom, gba_core::BUILT_IN_BIOS, self.boot)),
        }
    }
}

fn start(rom: Vec<u8>, bios: &[u8], boot: bool) -> Gba {
    if boot {
        Gba::boot(rom, bios)
    } else {
        Gba::with_bios(rom, bios)
    }
}
