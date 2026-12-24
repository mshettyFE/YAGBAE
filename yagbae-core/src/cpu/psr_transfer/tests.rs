//! MRS/MSR execution, plus SWI and undefined-instruction exceptions (which, like MSR, are
//! about status registers and modes).

use crate::cpu::CPU;
use crate::cpu::instruction::PsrKind::*;
use crate::cpu::registers::{Mode, Reg::*, RegisterAccess};
use crate::cpu::test_asm::*;
use crate::cpu::test_harness::{bus_with_code, run_arm, run_arm_on};

/// Put the CPU in `mode` with IRQs/FIQs as reset left them.
fn set_mode(cpu: &mut CPU, mode: Mode) {
    let mut psr = cpu.status_register();
    psr.mode = mode;
    cpu.set_status_register(psr);
}

// ---------------------------------------------------------------------------------------------
// MRS
// ---------------------------------------------------------------------------------------------

#[test]
fn mrs_reads_cpsr_and_spsr() {
    let (cpu, _) = run_arm(&[mrs(R0, Cpsr), mrs(R1, Spsr)], 2, |cpu| {
        cpu.registers.set_spsr(Mode::Supervisor, 0x1234_5678);
    });
    assert_eq!(cpu.read_reg(R0), cpu.registers.cpsr(), "reset state: SVC, IRQ/FIQ masked");
    assert_eq!(cpu.read_reg(R0) & 0x1F, Mode::Supervisor.bits());
    assert_eq!(cpu.read_reg(R1), 0x1234_5678);
}

// ---------------------------------------------------------------------------------------------
// MSR
// ---------------------------------------------------------------------------------------------

#[test]
fn msr_writes_only_the_selected_fields() {
    // Flags only: NZCV set, mode and masks untouched.
    let (cpu, _) = run_arm(&[msr_imm(Cpsr, FIELD_F, 0xF000_0000)], 1, |_| {});
    let psr = cpu.status_register();
    assert!(psr.flags.n && psr.flags.z && psr.flags.c && psr.flags.v);
    assert_eq!(psr.mode, Mode::Supervisor, "control byte not selected");
    assert!(psr.irq_disabled);
}

#[test]
fn msr_control_changes_mode_and_banks() {
    // SVC -> IRQ (0b10010, I and F set): R13 now reads the IRQ bank.
    let (cpu, _) = run_arm(&[msr_imm(Cpsr, FIELD_C, 0xD2), mov(R0, reg(SP))], 2, |cpu| {
        cpu.registers.write(SP, Mode::Irq, 0x3000);
    });
    assert_eq!(cpu.mode(), Mode::Irq);
    assert_eq!(cpu.read_reg(R0), 0x3000, "the next instruction already sees R13_irq");
}

#[test]
fn user_mode_can_only_write_flags() {
    let (cpu, _) = run_arm(&[msr(Cpsr, FIELD_F | FIELD_C, R0)], 1, |cpu| {
        set_mode(cpu, Mode::User);
        cpu.write_reg(R0, 0x8000_00D3); // N, and try to switch to SVC with IRQs masked
    });
    let psr = cpu.status_register();
    assert!(psr.flags.n, "flags written");
    assert_eq!(psr.mode, Mode::User, "control byte ignored in User mode");
}

#[cfg(not(feature = "strict"))]
#[test]
fn msr_cannot_change_the_t_bit() {
    let (cpu, _) = run_arm(&[msr_imm(Cpsr, FIELD_C, 0xF3)], 1, |_| {}); // SVC with T set
    assert!(!cpu.status_register().thumb);
    assert_eq!(cpu.mode(), Mode::Supervisor);
}

#[test]
fn msr_writes_spsr() {
    let (cpu, _) = run_arm(&[msr(Spsr, FIELD_F | FIELD_S | FIELD_X | FIELD_C, R0)], 1, |cpu| {
        cpu.write_reg(R0, 0x6000_0030); // Z, C, THUMB bit: all allowed in an SPSR
    });
    assert_eq!(cpu.registers.spsr(Mode::Supervisor), 0x6000_0030);
    assert_eq!(cpu.mode(), Mode::Supervisor, "CPSR untouched");
}

// ---------------------------------------------------------------------------------------------
// SWI and undefined instructions
// ---------------------------------------------------------------------------------------------

#[test]
fn swi_enters_supervisor_mode() {
    let (cpu, _) = run_arm(&[nop(), swi(0x06_0000)], 2, |cpu| {
        set_mode(cpu, Mode::User);
        let mut psr = cpu.status_register();
        psr.flags.z = true;
        cpu.set_status_register(psr);
    });
    let psr = cpu.status_register();
    assert_eq!(psr.mode, Mode::Supervisor);
    assert!(psr.irq_disabled);
    assert_eq!(cpu.registers.read(LR, Mode::Supervisor), 4 + 4, "LR = the instruction after the SWI");
    let saved = cpu.registers.spsr(Mode::Supervisor);
    assert_eq!(saved & 0x1F, Mode::User.bits(), "SPSR_svc holds the User-mode CPSR");
    assert_ne!(saved & (1 << 30), 0, "including its Z flag");
    assert_eq!(cpu.pc(), 0x08 + 8, "jumped to the SWI vector");
}

#[test]
fn undefined_instruction_enters_undefined_mode() {
    // A coprocessor instruction: no coprocessor on the GBA, so it's undefined.
    const CDP: u32 = 0xEE00_0000;
    let (cpu, _) = run_arm(&[CDP], 1, |_| {});
    assert_eq!(cpu.mode(), Mode::Undefined);
    assert_eq!(cpu.registers.read(LR, Mode::Undefined), 0 + 4);
    assert_eq!(cpu.pc(), 0x04 + 8, "jumped to the undefined-instruction vector");
}

/// A full round trip: User code calls SWI, the handler at the SWI vector sets R0 and returns
/// with MOVS PC, LR, and execution continues after the SWI, back in User mode.
#[test]
fn swi_and_return() {
    const USER_CODE: u32 = 0x100;
    const HANDLER: u32 = 0x200;
    let bus = bus_with_code(&[
        (0x00, &[b(branch_offset(0x00, USER_CODE))]), // reset vector
        (0x08, &[b(branch_offset(0x08, HANDLER))]),   // SWI vector
        (
            USER_CODE,
            &[
                msr_imm(Cpsr, FIELD_C, 0x10), // drop to User mode
                swi(0),
                mov(R1, imm(2)), // the handler returns here
                halt(),
            ],
        ),
        (HANDLER, &[mov(R0, imm(1)), movs(PC, reg(LR))]),
    ]);
    let (cpu, _) = run_arm_on(bus, &[], 20, |_| {});
    assert_eq!(cpu.read_reg(R0), 1, "handler ran");
    assert_eq!(cpu.read_reg(R1), 2, "returned to the instruction after the SWI");
    assert_eq!(cpu.mode(), Mode::User, "CPSR restored: back in User mode");
    assert_eq!(cpu.pc(), USER_CODE + 12 + 8, "halted after the return");
}
