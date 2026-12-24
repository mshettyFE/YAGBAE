//! `yagbae-headless`: a windowless runner driven over the GDB Remote Serial Protocol, with monitor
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
use yagbae_core::{Cartridge, DateTime, Gba, RtcSettings};

use session::Session;

/// Run a GBA with no window, driven over GDB's Remote Serial Protocol.
#[derive(Debug, Parser)]
#[command(version, about, after_help = "The stub speaks RSP on stdin/stdout. In GDB: `target remote | yagbae-headless game.gba`.\nIts own commands are under `monitor`, e.g. `monitor help`.")]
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

    /// The backup contents at power-on (`Cartridge::with_save`).
    #[arg(long, value_name = "FILE")]
    save: Option<PathBuf>,

    /// Enable the RTC, starting at this time, emulated from then on.
    #[arg(long, value_name = "YYYY-MM-DDTHH:MM:SS")]
    rtc: Option<String>,

    /// Where `shot`, `save` and `replay` find and write bare file names. Created on first use.
    #[arg(long, value_name = "DIR", default_value = "headless-out")]
    dir: PathBuf,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match serve(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("yagbae-headless: {error}");
            ExitCode::FAILURE
        }
    }
}

fn serve(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    let rom = std::fs::read(&cli.rom)?;
    eprintln!("yagbae-headless: {} ({})", cli.rom.display(), cli.label());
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

    /// Build the machine: the cartridge first (the backup and RTC), then the BIOS and start mode.
    fn build(&self, rom: Vec<u8>) -> Result<Gba, Box<dyn std::error::Error>> {
        let mut cartridge = Cartridge::new(rom);
        if let Some(path) = &self.save {
            cartridge = cartridge.with_save(&std::fs::read(path)?);
        }
        if let Some(text) = &self.rtc {
            cartridge = cartridge.with_rtc(datetime(text)?, RtcSettings::default());
        }
        match &self.bios {
            Some(path) => Ok(start(cartridge, &std::fs::read(path)?, self.boot)),
            None if self.no_bios => Ok(Gba::new(cartridge)),
            None => Ok(start(cartridge, yagbae_core::BUILT_IN_BIOS, self.boot)),
        }
    }
}

fn start(cartridge: Cartridge, bios: &[u8], boot: bool) -> Gba {
    if boot {
        Gba::boot(cartridge, bios)
    } else {
        Gba::with_bios(cartridge, bios)
    }
}

/// `YYYY-MM-DDTHH:MM:SS` as a GBA date and time. Refuses anything else, or a field out of the
/// chip's range (the year 2000–2099).
fn datetime(text: &str) -> Result<DateTime, String> {
    let bad = || format!("`{text}` isn't YYYY-MM-DDTHH:MM:SS");
    let (date, time) = text.split_once('T').ok_or_else(bad)?;
    let (mut date, mut time) = (date.split('-'), time.split(':'));
    let fields = (date.next(), date.next(), date.next(), time.next(), time.next(), time.next());
    if date.next().is_some() || time.next().is_some() {
        return Err(bad());
    }
    let number = |field: Option<&str>| field.and_then(|word| word.parse::<u32>().ok());
    let (Some(year), Some(month), Some(day), Some(hour), Some(minute), Some(second)) = (
        number(fields.0),
        number(fields.1),
        number(fields.2),
        number(fields.3),
        number(fields.4),
        number(fields.5),
    ) else {
        return Err(bad());
    };
    let in_range = (2000..=2099).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day) && hour <= 23 && minute <= 59 && second <= 59;
    if !in_range {
        return Err(bad());
    }
    Ok(DateTime {
        year: year as u16,
        month: month as u8,
        day: day as u8,
        hour: hour as u8,
        minute: minute as u8,
        second: second as u8,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const B_SELF: u32 = 0xEAFF_FFFE; // b .

    fn cli() -> Cli {
        Cli { rom: PathBuf::new(), bios: None, no_bios: true, boot: false, save: None, rtc: None, dir: PathBuf::new() }
    }

    #[test]
    fn datetime_reads_the_iso_form_and_refuses_the_rest() {
        assert_eq!(
            datetime("2026-12-06T12:34:56").unwrap(),
            DateTime { year: 2026, month: 12, day: 6, hour: 12, minute: 34, second: 56 }
        );
        for bad in ["2026-12-06 12:34:56", "2026-13-06T12:34:56", "2026-12-06T24:00:00", "2026-12-06T12:34", "1999-12-06T12:34:56", "2026-12-06T12:34:56:7"] {
            assert!(datetime(bad).is_err(), "{bad} should be refused");
        }
    }

    #[test]
    fn save_and_rtc_configure_the_cartridge() {
        let mut cli = cli();
        let path = std::env::temp_dir().join(format!("yagbae-headless-cli-{}", std::process::id()));
        std::fs::write(&path, b"hello").unwrap();
        let mut rom = B_SELF.to_le_bytes().to_vec();
        rom.extend(b"SRAM_V113\0\0\0");
        cli.save = Some(path.clone());
        cli.rtc = Some("2026-12-06T12:00:00".to_string());
        let gba = cli.build(rom).unwrap();
        assert_eq!(gba.backup_state().size, Some(32 * 1024), "SRAM, from the ID string");
        assert_eq!(gba.save().unwrap().len(), 32 * 1024, "the save was loaded, padded to the chip");
        assert_eq!(gba.rtc_settings(), Some(RtcSettings::default()), "the RTC is on");
        std::fs::remove_file(&path).ok();
    }
}
