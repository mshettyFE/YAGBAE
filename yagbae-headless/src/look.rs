//! The "looking" commands (`cpu`, `disasm`, `device`): the monitor's view of a snapshot or a few
//! instructions. The rendering itself is the core's — each snapshot's `Display` gives the
//! `path: value` lines, and `Gba::disasm` the disassembly — so this is only the monitor-specific
//! mapping: which snapshot `device` names, and `arm`/`thumb`/current for `disasm`.

use std::fmt::Display;

use yagbae_core::state::{TimerState, TIMERS};
use yagbae_core::trace::TimelineRing;
use yagbae_core::Gba;

use crate::monitor::{Device, InstructionSet};

/// `cpu`: the CPU's snapshot (the banked registers, `spsr`s, and pipeline RSP leaves out).
pub fn cpu(gba: &Gba) -> Vec<String> {
    lines(&gba.cpu_state())
}

/// `disasm`: `count` instructions at `addr`, ARM or THUMB, or the CPU's current state.
pub fn disasm(gba: &Gba, addr: u32, count: u32, state: Option<InstructionSet>) -> Vec<String> {
    let thumb = match state {
        Some(InstructionSet::Thumb) => true,
        Some(InstructionSet::Arm) => false,
        None => gba.cpu_state().cpsr.thumb,
    };
    gba.disasm(addr, count, thumb)
}

/// `device`: the named device's snapshot.
pub fn device(gba: &Gba, device: Device) -> Vec<String> {
    match device {
        Device::Ppu => lines(&gba.ppu_state()),
        Device::Apu => lines(&gba.apu_state()),
        Device::Irq => lines(&gba.interrupt_state()),
        Device::Timers => timers(gba.timer_state()),
        Device::Dma => lines(&gba.dma_state()),
        Device::Keypad => lines(&gba.keypad_state()),
        Device::Sched => lines(&gba.scheduler_state()),
        Device::Waits => lines(&gba.wait_state()),
        Device::Backup => lines(&gba.backup_state()),
    }
}

/// `text`: the visible 30×20 characters of a text background, decoded through a font whose
/// space (ASCII 32) is tile `offset`. `None` when `bg` isn't a text background in this mode.
pub fn text(gba: &Gba, bg: u8, offset: u8) -> Option<Vec<String>> {
    let tiles = gba.text_tiles(bg as usize)?;
    Some(tiles.iter().map(|row| row.iter().map(|&tile| glyph(tile, offset)).collect()).collect())
}

/// The character a font tile shows: `offset` is the tile that shows ASCII space, so the code is
/// `32 + tile - offset`. A tile that falls outside printable ASCII shows `.`.
fn glyph(tile: u16, offset: u8) -> char {
    let code = 32i32 + tile as i32 - offset as i32;
    if (0x20..=0x7E).contains(&code) {
        code as u8 as char
    } else {
        '.'
    }
}

/// `timeline` with neither `on` nor `off`: the last `count` entries, oldest first, optionally
/// only these rings. Empty when nothing was recorded (tracing off, or nothing yet happened).
pub fn timeline_tail(gba: &Gba, count: usize, rings: &[TimelineRing]) -> Vec<String> {
    let entries = gba.timeline();
    let kept: Vec<_> = entries
        .iter()
        .filter(|entry| rings.is_empty() || rings.contains(&entry.kind.ring()))
        .collect();
    kept[kept.len().saturating_sub(count)..].iter().map(|entry| entry.to_string()).collect()
}

/// A snapshot's `Display`, split into the lines the monitor's `Output` wants.
fn lines(snapshot: &impl Display) -> Vec<String> {
    snapshot.to_string().lines().map(str::to_string).collect()
}

/// The four timers: each `Display` line prefixed with its index (`timers[0].reload: 0xFFFF`).
/// The core's `TimerState` prints one timer's fields, without knowing its place in the array.
fn timers(state: [TimerState; TIMERS]) -> Vec<String> {
    let mut lines = Vec::new();
    for (at, timer) in state.iter().enumerate() {
        for line in timer.to_string().lines() {
            lines.push(format!("timers[{at}].{line}"));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    const B_SELF: u32 = 0xEAFF_FFFE; // b .
    const ENTRY: u32 = 0x0800_0000;

    fn gba() -> Gba {
        Gba::new(B_SELF.to_le_bytes().to_vec())
    }

    #[test]
    fn cpu_lists_the_banks_spsrs_and_pipeline() {
        let lines = cpu(&gba());
        assert!(lines.iter().any(|line| line.starts_with("banks.user.r8:")));
        assert!(lines.iter().any(|line| line.starts_with("banks.irq.sp:")));
        assert!(lines.iter().any(|line| line.starts_with("spsrs.fiq:")));
        assert!(lines.iter().any(|line| line.starts_with("pipeline.next:")));
    }

    #[test]
    fn disasm_prints_address_opcode_and_text() {
        let arm = disasm(&gba(), ENTRY, 2, Some(InstructionSet::Arm));
        assert_eq!(arm.len(), 2);
        assert!(arm[0].starts_with("0x08000000: eafffffe "));
        assert!(arm[1].starts_with("0x08000004: "));
    }

    #[test]
    fn text_decodes_a_font_offset_and_refuses_affine() {
        let mut gba = gba();
        gba.poke16(0x0400_0000, 0); // mode 0
        gba.poke16(0x0400_0008, 0); // BG0: character base 0, screen base 0
        gba.poke16(0x0600_0000, 0x0041); // tile 0x41
        let lines = text(&gba, 0, 32).unwrap();
        assert_eq!(lines.len(), 20);
        assert!(lines[0].starts_with('A'), "{:?}", lines[0]);
        // Offset 0x41 (the tile itself) maps that tile to ASCII space.
        assert!(text(&gba, 0, 0x41).unwrap()[0].starts_with(' '));
        // Mode 2 has no text backgrounds.
        gba.poke16(0x0400_0000, 2);
        assert_eq!(text(&gba, 0, 32), None);
    }

    #[test]
    fn timeline_tail_filters_and_takes_the_last() {
        let mut gba = gba();
        assert!(timeline_tail(&gba, 1000, &[]).is_empty(), "off: nothing");
        gba.enable_timeline(yagbae_core::trace::TimelineCapacity::default());
        let _ = gba.run(10);
        assert_eq!(timeline_tail(&gba, 3, &[]).len(), 3, "the last three");
        let steps = timeline_tail(&gba, 1000, &[TimelineRing::Steps]);
        assert!(!steps.is_empty() && steps.iter().all(|line| line.contains("cpu")));
        assert!(timeline_tail(&gba, 1000, &[TimelineRing::Backup]).is_empty(), "no backup access");
    }

    #[test]
    fn device_prints_one_field_per_line() {
        let lines = device(&gba(), Device::Ppu);
        assert!(lines.iter().any(|line| line == "line: 0"));
        assert!(lines.iter().any(|line| line.starts_with("dispstat: 0x")));
        let lines = device(&gba(), Device::Timers);
        assert!(lines.iter().any(|line| line == "timers[0].reload: 0x0000"));
    }

    #[test]
    fn device_apu_reports_the_registers_and_channels() {
        let lines = device(&gba(), Device::Apu);
        assert!(lines.iter().any(|line| line == "enabled: false"), "{lines:?}");
        assert!(lines.iter().any(|line| line == "rate: 32768"));
        assert!(lines.iter().any(|line| line == "bias: 0x0200"));
        assert!(lines.iter().any(|line| line == "channels[0].playing: false"));
        assert!(lines.iter().any(|line| line == "fifo[0].queued: 0"));
    }
}
