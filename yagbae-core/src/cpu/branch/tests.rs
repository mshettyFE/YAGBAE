//! Branch execution: targets, the link register, state switching and refill fetches.

use crate::bus::test_bus::{Transaction};
use crate::bus::Size;
use crate::bus::Access;
use crate::cpu::instruction::Condition;
use crate::cpu::registers::Reg::*;
use crate::cpu::test_asm::*;
use crate::cpu::test_harness::run_arm;

/// (address, width, access) of each read, for checking refill fetches.
fn reads(transactions: &[Transaction]) -> Vec<(u32, Size, Access)> {
    transactions
        .iter()
        .map(|t| match *t {
            Transaction::Read { addr, size, access, .. } => (addr, size, access),
            other => panic!("unexpected {other:?}"),
        })
        .collect()
}

#[test]
fn b_jumps_and_refills() {
    let (cpu, bus) = run_arm(&[b(branch_offset(0, 0x40))], 1, |_| {});
    assert_eq!(cpu.pc(), 0x48);
    assert_eq!(cpu.read_reg(LR), 0, "B doesn't touch LR");
    assert_eq!(
        reads(&bus.transactions),
        [(8, Size::Word, Access::Seq), (0x40, Size::Word, Access::NonSeq), (0x44, Size::Word, Access::Seq)],
        "2S + 1N"
    );
}

#[test]
fn b_backwards() {
    let (cpu, _) = run_arm(&[nop(), nop(), b(branch_offset(8, 0))], 3, |_| {});
    assert_eq!(cpu.pc(), 0 + 8);
}

#[test]
fn bl_sets_lr_to_the_next_instruction() {
    let (cpu, _) = run_arm(&[nop(), bl(branch_offset(4, 0x100))], 2, |_| {});
    assert_eq!(cpu.read_reg(LR), 8, "BL at 4 returns to 8");
    assert_eq!(cpu.pc(), 0x108);
}

#[test]
fn branch_not_taken_just_advances() {
    // Reset leaves Z clear, so BEQ fails.
    let (cpu, bus) = run_arm(&[cond(b(branch_offset(0, 0x40)), Condition::Eq)], 1, |_| {});
    assert_eq!(cpu.pc(), 12);
    assert_eq!(reads(&bus.transactions), [(8, Size::Word, Access::Seq)]);
}

#[test]
fn bx_to_thumb() {
    let (cpu, bus) = run_arm(&[bx(R0)], 1, |cpu| cpu.write_reg(R0, 0x101));
    assert!(cpu.status_register().thumb);
    assert_eq!(cpu.pc(), 0x104, "THUMB: PC = target + 4");
    assert_eq!(
        reads(&bus.transactions),
        [(8, Size::Word, Access::Seq), (0x100, Size::Half, Access::NonSeq), (0x102, Size::Half, Access::Seq)],
        "refill uses THUMB halfword fetches"
    );
}

#[test]
fn bx_to_arm() {
    let (cpu, _) = run_arm(&[bx(R0)], 1, |cpu| cpu.write_reg(R0, 0x200));
    assert!(!cpu.status_register().thumb);
    assert_eq!(cpu.pc(), 0x208);
}

/// A call and return: BL to a subroutine, which sets R0 and returns with MOV PC, LR to the
/// instruction after the BL. The program ends in a halt loop, so it doesn't matter exactly how
/// many steps run; instructions that must not run write R3 or R4.
#[test]
fn call_and_return() {
    let program = [
        bl(branch_offset(0x00, 0x10)), // 0x00: call the subroutine
        mov(R1, imm(2)),               // 0x04: return lands here
        halt(),                        // 0x08: stop
        mov(R3, imm(0xEE)),           // 0x0C: trap: skipped by the call
        mov(R0, imm(1)),               // 0x10: subroutine
        mov(PC, reg(LR)),              // 0x14: return
        mov(R4, imm(0xEE)),           // 0x18: trap: fell through the return
    ];
    let (cpu, _) = run_arm(&program, 20, |_| {});
    assert_eq!(cpu.read_reg(LR), 0x04, "BL at 0x00 links to 0x04");
    assert_eq!(cpu.read_reg(R0), 1, "subroutine ran");
    assert_eq!(cpu.read_reg(R1), 2, "returned to 0x04");
    assert_eq!((cpu.read_reg(R3), cpu.read_reg(R4)), (0, 0), "no trap ran");
    assert_eq!(cpu.pc(), 0x08 + 8, "halted at 0x08");
}
