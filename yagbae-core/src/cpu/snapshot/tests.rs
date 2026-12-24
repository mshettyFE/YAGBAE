//! `CpuState`: the current mode's view, every bank, status registers decoded, the pipeline.

use crate::bus::test_bus::TestBus;
use crate::cpu::CPU;
use crate::cpu::registers::{Mode, Reg, RegisterAccess};
use crate::state::{Flags, Psr};

/// After skip-BIOS: System mode, IRQ/FIQ enabled, the BIOS's stacks, pipeline at the cartridge.
#[test]
fn after_skip_bios() {
    let mut bus = TestBus::new(0x100);
    bus.load_arm(0, &[0xE3A0_0001, 0xEAFF_FFFE]); // mirrored to 0x0800_0000
    let mut cpu = CPU::default();
    cpu.skip_bios(&mut bus);
    let s = cpu.state();
    assert_eq!(s.cpsr.mode, Mode::System);
    assert!(!s.cpsr.irq_disabled && !s.cpsr.fiq_disabled && !s.cpsr.thumb);
    assert_eq!(s.registers[13], 0x0300_7F00, "System SP, as the current mode sees it");
    assert_eq!(s.banks.user[5], 0x0300_7F00, "the same register in the User/System bank (R13)");
    assert_eq!((s.banks.irq[0], s.banks.supervisor[0]), (0x0300_7FA0, 0x0300_7FE0));
    assert_eq!(s.registers[15], 0x0800_0008);
    assert_eq!(s.pipeline.next_instruction, 0x0800_0000);
    assert_eq!(s.pipeline.opcodes, [0xE3A0_0001, 0xEAFF_FFFE]);
}

/// `registers` is the current mode's view; `banks` holds every mode's own copies.
#[test]
fn current_view_and_banks() {
    let mut cpu = CPU::default();
    for mode in [Mode::User, Mode::Fiq] {
        for r in 8..=14 {
            cpu.registers.write(Reg::from_index(r), mode, (mode as u32) << 8 | r);
        }
    }
    cpu.registers.set_cpsr(Mode::Fiq.bits());
    let s = cpu.state();
    assert_eq!(s.registers[8], (Mode::Fiq as u32) << 8 | 8, "FIQ sees its own R8");
    assert_eq!(s.banks.fiq, std::array::from_fn(|i| (Mode::Fiq as u32) << 8 | (8 + i as u32)));
    assert_eq!(s.banks.user, std::array::from_fn(|i| (Mode::User as u32) << 8 | (8 + i as u32)));
}

/// `Psr::try_from_bits` decodes a raw value for looking at, and says so if its mode bits aren't
/// a mode instead of treating that as an unpredictable case.
#[test]
fn status_registers_decode_for_inspection() {
    let raw = 0xA000_00F3; // N and C set; I, F, T set; Supervisor
    let psr = Psr::try_from_bits(raw).expect("valid mode bits");
    assert_eq!(psr.flags, Flags { n: true, z: false, c: true, v: false });
    assert!(psr.irq_disabled && psr.fiq_disabled && psr.thumb);
    assert_eq!(psr.mode, Mode::Supervisor);
    assert_eq!(psr.to_bits(), raw, "round-trips");
    assert_eq!(Psr::try_from_bits(0x0000_0000), None, "mode bits 00000 aren't a mode");
}

/// SPSRs keep whatever was written, invalid mode bits included.
#[test]
fn spsrs_per_mode() {
    let mut cpu = CPU::default();
    cpu.registers.set_spsr(Mode::Irq, 0x6000_001F);
    cpu.registers.set_spsr(Mode::Undefined, 0x0000_0005);
    let s = cpu.state();
    assert_eq!((s.spsrs.irq, s.spsrs.undefined), (0x6000_001F, 5), "raw, as written");
    let irq = Psr::try_from_bits(s.spsrs.irq).expect("valid");
    assert!(irq.mode == Mode::System && irq.flags.z && irq.flags.c);
    assert_eq!(Psr::try_from_bits(s.spsrs.undefined), None, "invalid mode bits");
}

/// A snapshot is a copy: it doesn't change when the CPU does, so two can be compared.
#[test]
fn snapshots_are_copies_for_diffing() {
    let mut bus = TestBus::new(0x100);
    bus.load_arm(0, &[0xE3A0_0001]); // mov r0, #1
    let mut cpu = CPU::default();
    cpu.reset(&mut bus);
    let before = cpu.state();
    cpu.step(&mut bus, false);
    let after = cpu.state();
    let changed: Vec<usize> = (0..16).filter(|&r| before.registers[r] != after.registers[r]).collect();
    assert_eq!(changed, [0, 15], "the instruction wrote R0, and PC advanced");
}
