//! LDM/STM execution: addressing modes, writeback, the ARM7TDMI edge cases, `^`, and timing.
//! Programs live at 0, data around 0x800.

use crate::bus::test_bus::{Transaction};
use crate::bus::Size;
use crate::bus::Access;
use crate::cpu::registers::{Mode, Reg::*, RegisterAccess};
use crate::cpu::test_asm::*;
use crate::cpu::test_harness::{bus_with_words, run_arm, run_arm_on};
use crate::cpu::CPU;

/// Put the CPU in IRQ mode (keeping the rest of the CPSR).
fn enter_irq_mode(cpu: &mut CPU) {
    let mut psr = cpu.status_register();
    psr.mode = Mode::Irq;
    cpu.set_status_register(psr);
}

#[test]
fn lowest_register_at_lowest_address() {
    let (_, bus) = run_arm(&[stmia(R0, false, &[R3, R1, R2])], 1, |cpu| {
        cpu.write_reg(R0, 0x800);
        cpu.write_reg(R1, 0x11);
        cpu.write_reg(R2, 0x22);
        cpu.write_reg(R3, 0x33);
    });
    assert_eq!([bus.peek32(0x800), bus.peek32(0x804), bus.peek32(0x808)], [0x11, 0x22, 0x33]);
}

/// All four modes, storing R1 and R2 from base 0x800 with writeback.
#[test]
fn addressing_modes() {
    // (program, first address written, Rn afterwards)
    let cases = [
        (stmia(R0, true, &[R1, R2]), 0x800, 0x808, "IA"),
        (stmib(R0, true, &[R1, R2]), 0x804, 0x808, "IB"),
        (stmda(R0, true, &[R1, R2]), 0x7FC, 0x7F8, "DA"),
        (stmdb(R0, true, &[R1, R2]), 0x7F8, 0x7F8, "DB"),
    ];
    for (program, first, final_base, mode) in cases {
        let (cpu, bus) = run_arm(&[program], 1, |cpu| {
            cpu.write_reg(R0, 0x800);
            cpu.write_reg(R1, 0xA1);
            cpu.write_reg(R2, 0xA2);
        });
        assert_eq!((bus.peek32(first), bus.peek32(first + 4)), (0xA1, 0xA2), "{mode}: R1 at {first:#x}");
        assert_eq!(cpu.read_reg(R0), final_base, "{mode}: Rn after writeback");
    }
}

#[test]
fn no_writeback_leaves_rn() {
    let (cpu, _) = run_arm(&[stmia(R0, false, &[R1, R2])], 1, |cpu| cpu.write_reg(R0, 0x800));
    assert_eq!(cpu.read_reg(R0), 0x800);
}

#[test]
fn push_then_pop() {
    let program = [push(&[R0, R1, LR]), pop(&[R2, R3, R4])];
    let (cpu, bus) = run_arm(&program, 2, |cpu| {
        cpu.write_reg(SP, 0x900);
        cpu.write_reg(R0, 1);
        cpu.write_reg(R1, 2);
        cpu.write_reg(LR, 3);
    });
    assert_eq!([bus.peek32(0x8F4), bus.peek32(0x8F8), bus.peek32(0x8FC)], [1, 2, 3], "pushed below SP");
    assert_eq!([cpu.read_reg(R2), cpu.read_reg(R3), cpu.read_reg(R4)], [1, 2, 3], "popped in order");
    assert_eq!(cpu.read_reg(SP), 0x900, "SP back where it started");
}

#[test]
fn empty_list_transfers_pc_and_moves_rn_by_0x40() {
    let (cpu, bus) = run_arm(&[stmia(R0, true, &[])], 1, |cpu| cpu.write_reg(R0, 0x800));
    assert_eq!(bus.peek32(0x800), 0 + 12, "stored PC (+ 12)");
    assert_eq!(cpu.read_reg(R0), 0x840, "Rn moved as if 16 registers");

    let bus = bus_with_words(&[(0x800, 0x100)]);
    let (cpu, _) = run_arm_on(bus, &[ldmia(R0, true, &[])], 1, |cpu| cpu.write_reg(R0, 0x800));
    assert_eq!(cpu.pc(), 0x108, "loaded PC, branched");
    assert_eq!(cpu.read_reg(R0), 0x840);
}

#[test]
fn stm_rn_in_list_with_writeback() {
    // Rn is the lowest register: the old base is stored.
    let (_, bus) = run_arm(&[stmia(R0, true, &[R0, R1])], 1, |cpu| cpu.write_reg(R0, 0x800));
    assert_eq!(bus.peek32(0x800), 0x800, "Rn first in list: old value");
    // Rn isn't the lowest register: it's stored after the writeback, so the new base.
    let (_, bus) = run_arm(&[stmia(R1, true, &[R0, R1])], 1, |cpu| cpu.write_reg(R1, 0x800));
    assert_eq!(bus.peek32(0x804), 0x808, "Rn later in list: written-back value");
}

#[test]
fn ldm_rn_in_list_loaded_value_wins() {
    let bus = bus_with_words(&[(0x800, 0xAAAA), (0x804, 0xBBBB)]);
    let (cpu, _) = run_arm_on(bus, &[ldmia(R0, true, &[R0, R1])], 1, |cpu| cpu.write_reg(R0, 0x800));
    assert_eq!(cpu.read_reg(R0), 0xAAAA);
}

#[test]
fn stm_pc_stores_plus_12() {
    let (_, bus) = run_arm(&[nop(), stmia(R0, false, &[PC])], 2, |cpu| cpu.write_reg(R0, 0x800));
    assert_eq!(bus.peek32(0x800), 4 + 12);
}

/// `LDM ... {PC}^`: CPSR restored from SPSR, then the refill in the restored (THUMB) state.
#[test]
fn ldm_pc_with_s_returns_from_exception() {
    let bus = bus_with_words(&[(0x800, 0x201)]);
    let program = [block_transfer(true, false, true, true, false, R0, &[PC])];
    let (cpu, _) = run_arm_on(bus, &program, 1, |cpu| {
        enter_irq_mode(cpu);
        let mut user = cpu.status_register();
        user.mode = Mode::User;
        user.thumb = true;
        cpu.registers.set_spsr(Mode::Irq, user.to_bits());
        cpu.write_reg(R0, 0x800);
    });
    let psr = cpu.status_register();
    assert_eq!(psr.mode, Mode::User);
    assert!(psr.thumb);
    assert_eq!(cpu.pc(), 0x204, "THUMB refill from 0x200");
}

/// `STM ...^` in IRQ mode stores the User-mode R13, not R13_irq.
#[test]
fn stm_with_s_uses_user_registers() {
    let program = [block_transfer(false, false, true, true, false, R0, &[SP])];
    let (_, bus) = run_arm(&program, 1, |cpu| {
        cpu.registers.write(SP, Mode::User, 0x1111);
        enter_irq_mode(cpu);
        cpu.write_reg(SP, 0x2222); // R13_irq
        cpu.write_reg(R0, 0x800);
    });
    assert_eq!(bus.peek32(0x800), 0x1111);
}

/// `LDM ...^` without PC in IRQ mode loads the User-mode R13, leaving R13_irq alone.
#[test]
fn ldm_with_s_without_pc_loads_user_registers() {
    let bus = bus_with_words(&[(0x800, 0x3333)]);
    let program = [block_transfer(true, false, true, true, false, R0, &[SP])];
    let (cpu, _) = run_arm_on(bus, &program, 1, |cpu| {
        enter_irq_mode(cpu);
        cpu.write_reg(SP, 0x2222);
        cpu.write_reg(R0, 0x800);
    });
    assert_eq!(cpu.registers.read(SP, Mode::User), 0x3333);
    assert_eq!(cpu.read_reg(SP), 0x2222, "R13_irq untouched");
    assert_eq!(cpu.mode(), Mode::Irq, "no CPSR restore without PC");
}

/// LDM: fetch (S), first read N, rest S, internal cycle; next fetch N.
#[test]
fn ldm_timing() {
    let bus = bus_with_words(&[(0x800, 1), (0x804, 2)]);
    let (_, bus) = run_arm_on(bus, &[ldmia(R0, false, &[R1, R2]), nop()], 2, |cpu| cpu.write_reg(R0, 0x800));
    let read = |addr, access, value| Transaction::Read { addr, size: Size::Word, access, value };
    assert_eq!(
        bus.transactions,
        [
            read(8, Access::Seq, 0), // past the program: empty memory
            read(0x800, Access::NonSeq, 1),
            read(0x804, Access::Seq, 2),
            Transaction::Internal { cycles: 1 },
            read(12, Access::NonSeq, 0),
        ]
    );
}

/// STM: fetch (S), first write N, rest S; next fetch N.
#[test]
fn stm_timing() {
    let (_, bus) = run_arm(&[stmia(R0, false, &[R1, R2]), nop()], 2, |cpu| {
        cpu.write_reg(R0, 0x800);
        cpu.write_reg(R1, 1);
        cpu.write_reg(R2, 2);
    });
    let write = |addr, access, value| Transaction::Write { addr, size: Size::Word, access, value };
    let read = |addr, access| Transaction::Read { addr, size: Size::Word, access, value: 0 };
    assert_eq!(
        bus.transactions,
        [read(8, Access::Seq), write(0x800, Access::NonSeq, 1), write(0x804, Access::Seq, 2), read(12, Access::NonSeq)]
    );
}
