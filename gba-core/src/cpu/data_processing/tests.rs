//! Data-processing execution: operands, results, flags, conditions, PC as operand and
//! destination. ALU and shifter arithmetic are tested in their own modules; these check the
//! wiring around them.

use crate::bus::test_bus::{Transaction};
use crate::bus::Size;
use crate::bus::Access;
use crate::cpu::instruction::{Condition, ShiftType};
use crate::cpu::registers::{Mode, Reg::*, RegisterAccess};
use crate::cpu::test_asm::*;
use crate::cpu::test_harness::run_arm;

#[test]
fn flags_change_only_with_s() {
    // SUB R0, R0, #1 with R0 = 1 (no S): flags untouched. SUBS: Z and C set.
    let (cpu, _) = run_arm(&[sub(R0, R0, imm(1))], 1, |cpu| cpu.write_reg(R0, 1));
    assert_eq!(cpu.status_register().flags, Default::default());
    let (cpu, _) = run_arm(&[subs(R0, R0, imm(1))], 1, |cpu| cpu.write_reg(R0, 1));
    let flags = cpu.status_register().flags;
    assert!(flags.z && flags.c && !flags.n && !flags.v, "{flags:?}");
}

#[test]
fn compares_set_flags_without_writing_rd() {
    let (cpu, _) = run_arm(&[cmp(R1, imm(3))], 1, |cpu| {
        cpu.write_reg(R0, 0xDEAD);
        cpu.write_reg(R1, 3);
    });
    assert_eq!(cpu.read_reg(R0), 0xDEAD, "Rd (encoded as R0) untouched");
    assert!(cpu.status_register().flags.z);
}

#[test]
fn failing_condition_does_nothing_but_the_fetch() {
    // Reset leaves Z clear, so MOVEQ fails.
    let (cpu, bus) = run_arm(&[cond(mov(R0, imm(1)), Condition::Eq)], 1, |_| {});
    assert_eq!(cpu.read_reg(R0), 0);
    assert_eq!(cpu.pc(), 12);
    assert_eq!(bus.transactions.len(), 1, "{:?}", bus.transactions);
}

#[test]
fn pc_reads_as_plus_8_or_plus_12_with_register_shift() {
    let (cpu, bus) = run_arm(&[mov(R0, reg(PC)), add(R1, PC, imm(0)), mov(R2, shifted_by(PC, ShiftType::Lsl, R3))], 3, |_| {});
    assert_eq!(cpu.read_reg(R0), 0 + 8, "MOV R0, PC at 0");
    assert_eq!(cpu.read_reg(R1), 4 + 8, "ADD R1, PC, #0 at 4");
    assert_eq!(cpu.read_reg(R2), 8 + 12, "MOV R2, PC, LSL R3 at 8 (R3 = 0)");
    assert!(
        bus.transactions.contains(&Transaction::Internal { cycles: 1 }),
        "register-specified shift costs an internal cycle: {:?}",
        bus.transactions
    );
}

#[test]
fn writing_pc_branches() {
    // MOV PC, #0x100 at 0: refill from 0x100 (N then S), PC = 0x108.
    let (cpu, bus) = run_arm(&[mov(PC, imm(0x100))], 1, |_| {});
    assert_eq!(cpu.pc(), 0x108);
    let fetches: Vec<_> = bus
        .transactions
        .iter()
        .map(|t| match *t {
            Transaction::Read { addr, size: Size::Word, access, .. } => (addr, access),
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    assert_eq!(fetches, [(8, Access::Seq), (0x100, Access::NonSeq), (0x104, Access::Seq)]);
}

#[test]
fn s_with_pc_destination_restores_cpsr_from_spsr() {
    // In IRQ mode with SPSR = User mode, THUMB: MOVS PC, LR returns to THUMB code at LR.
    let (cpu, _) = run_arm(&[movs(PC, reg(LR))], 1, |cpu| {
        let mut psr = cpu.status_register();
        psr.mode = Mode::Irq;
        cpu.set_status_register(psr);
        let mut user = psr;
        user.mode = Mode::User;
        user.thumb = true;
        user.flags.n = true;
        cpu.registers.set_spsr(Mode::Irq, user.to_bits());
        cpu.write_reg(LR, 0x201);
    });
    let psr = cpu.status_register();
    assert_eq!(psr.mode, Mode::User);
    assert!(psr.thumb && psr.flags.n, "{psr:?}");
    // Refilled in THUMB state from 0x200 (bit 0 ignored): PC = 0x200 + 4.
    assert_eq!(cpu.pc(), 0x204);
}

/// A compare with Rd = PC copies the SPSR into the CPSR (mode and flags; the old TEQP) and does
/// not refill the pipeline, so the next instruction still runs. Hardware behavior, checked by
/// gba-tests ARM 234 and 235.
#[cfg(not(feature = "strict"))]
#[test]
fn compare_with_pc_destination_copies_spsr_without_refill() {
    const CMP_PC_PC_R0: u32 = 0xE15F_F000; // cmp pc, pc, r0 (Rd field = PC); what the ROM uses
    let (cpu, bus) = run_arm(&[CMP_PC_PC_R0, mov(R1, imm(1))], 2, |cpu| {
        let mut psr = cpu.status_register();
        psr.mode = Mode::Fiq;
        cpu.set_status_register(psr);
        cpu.registers.set_spsr(Mode::Fiq, Mode::System.bits()); // flags all clear
    });
    let psr = cpu.status_register();
    assert_eq!(psr.mode, Mode::System, "mode from the SPSR");
    assert!(!psr.flags.z, "flags from the SPSR, not from comparing PC with itself");
    assert_eq!(cpu.read_reg(R1), 1, "the next instruction ran: no refill");
    let refills = bus.transactions.iter().filter(|t| matches!(t, Transaction::Read { access: Access::NonSeq, .. })).count();
    assert_eq!(refills, 0, "only sequential fetches: {:?}", bus.transactions);
}

/// The T bit is copied too: the CPU switches state with no refill. Incoherent (as on hardware),
/// but it's what the copy does.
#[cfg(not(feature = "strict"))]
#[test]
fn compare_with_pc_destination_copies_the_t_bit() {
    const CMP_PC_PC_R0: u32 = 0xE15F_F000;
    let (cpu, _) = run_arm(&[CMP_PC_PC_R0], 1, |cpu| {
        cpu.registers.set_spsr(Mode::Supervisor, Mode::Supervisor.bits() | 1 << 5); // SVC, THUMB
    });
    assert!(cpu.status_register().thumb);
}

/// The executor passes the ALU the right inputs: Rn first (RSB would show a swap), the
/// shifter operand second, and the *shifter's* carry for logical ops rather than the old C.
/// The arithmetic itself is covered by the ALU tests.
#[test]
fn alu_gets_operands_in_order_and_the_shifter_carry() {
    let (cpu, _) = run_arm(&[rsb(R0, R1, reg(R2))], 1, |cpu| {
        cpu.write_reg(R1, 3);
        cpu.write_reg(R2, 10);
    });
    assert_eq!(cpu.read_reg(R0), 7, "RSB R0, R1, R2 = R2 - R1");

    let (cpu, _) = run_arm(&[movs(R0, lsl(R1, 1))], 1, |cpu| cpu.write_reg(R1, 0x8000_0000));
    let flags = cpu.status_register().flags;
    assert!(flags.z && flags.c, "MOVS R0, R1, LSL #1: C = bit shifted out, {flags:?}");
}
