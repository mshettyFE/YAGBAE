//! The "looking" commands (`cpu`, `disasm`, `device`): the monitor's view of a snapshot or a few
//! instructions. The rendering itself is the core's — each snapshot's `Display` gives the
//! `path: value` lines, and `Gba::disasm` the disassembly — so this is only the monitor-specific
//! mapping: which snapshot `device` names, and `arm`/`thumb`/current for `disasm`.

use std::fmt::Display;

use gba_core::state::{TimerState, TIMERS};
use gba_core::Gba;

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
        Device::Irq => lines(&gba.interrupt_state()),
        Device::Timers => timers(gba.timer_state()),
        Device::Dma => lines(&gba.dma_state()),
        Device::Keypad => lines(&gba.keypad_state()),
        Device::Sched => lines(&gba.scheduler_state()),
        Device::Waits => lines(&gba.wait_state()),
        Device::Backup => lines(&gba.backup_state()),
    }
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
    use crate::monitor::Device;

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
    fn device_prints_one_field_per_line() {
        let lines = device(&gba(), Device::Ppu);
        assert!(lines.iter().any(|line| line == "line: 0"));
        assert!(lines.iter().any(|line| line.starts_with("dispstat: 0x")));
        let lines = device(&gba(), Device::Timers);
        assert!(lines.iter().any(|line| line == "timers[0].reload: 0x0000"));
    }
}
