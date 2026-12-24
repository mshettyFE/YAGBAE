//! THUMB execution for what the THUMB/ARM equivalence test can't cover: PC-relative
//! operations, branches, BL, SWI, PC as a high register, POP {PC}, undefined instructions,
//! and the basic step (halfword fetches, PC += 2). Everything else is checked by
//! `thumb_arm_equivalence`.

use crate::bus::test_bus::{Transaction};
use crate::bus::Size;
use crate::bus::Access;
use crate::cpu::instruction::Condition;
use crate::cpu::registers::{Mode, Reg::*, RegisterAccess};
use crate::cpu::test_asm::*;
use crate::cpu::test_harness::run_thumb;

/// `B .` in THUMB: a branch to itself, for ending programs.
fn t_halt() -> u16 {
    t_b(-4)
}

#[test]
fn step_fetches_halfwords_and_advances_by_2() {
    let (cpu, bus) = run_thumb(&[t_nop(), t_nop(), t_nop()], 1, |_| {});
    assert_eq!(cpu.pc(), 6);
    assert_eq!(
        bus.transactions,
        [Transaction::Read { addr: 4, size: Size::Half, access: Access::Seq, value: t_nop() as u32 }]
    );
}

#[test]
fn pc_relative_load_clears_bit_1_of_pc() {
    // Both loads read the word at 8: from 0, PC = 4; from 2, PC = 6 -> 4 with bit 1 cleared.
    // The value alone can't show the bit-1 clearing (the bus would align 10 down to 8 anyway),
    // so check the address the CPU put on the bus too.
    let mut program = vec![t_ldr_pc(R0, 4), t_ldr_pc(R1, 4), t_halt(), t_halt()];
    program.extend([0x5678, 0x1234]); // the word 0x1234_5678 at address 8
    let (cpu, bus) = run_thumb(&program, 2, |_| {});
    assert_eq!(cpu.read_reg(R0), 0x1234_5678);
    assert_eq!(cpu.read_reg(R1), 0x1234_5678);
    let data_reads: Vec<u32> = bus
        .transactions
        .iter()
        .filter_map(|t| match *t {
            Transaction::Read { addr, size: Size::Word, .. } => Some(addr),
            _ => None,
        })
        .collect();
    assert_eq!(data_reads, [8, 8], "both loads address 8 exactly");
}

#[test]
fn add_to_pc_and_sp() {
    let (cpu, _) = run_thumb(&[t_nop(), t_add_pc(R0, 8), t_add_sp(R1, 12)], 3, |cpu| cpu.write_reg(SP, 0x800));
    assert_eq!(cpu.read_reg(R0), (6 & !2) + 8, "ADD R0, PC, #8 at 2: PC = 6, bit 1 cleared");
    assert_eq!(cpu.read_reg(R1), 0x800 + 12);
}

#[test]
fn adjust_sp() {
    use crate::cpu::decoder::encode_thumb;
    use crate::cpu::instruction::ThumbInstruction::AdjustSp;
    let program = [encode_thumb(AdjustSp { offset: 16 }), encode_thumb(AdjustSp { offset: -28 })];
    let (cpu, _) = run_thumb(&program, 2, |cpu| cpu.write_reg(SP, 0x800));
    assert_eq!(cpu.read_reg(SP), 0x800 + 16 - 28);
}

#[test]
fn branches() {
    // B forward from 0 to 8.
    let (cpu, _) = run_thumb(&[t_b(t_branch_offset(0, 8) as i16)], 1, |_| {});
    assert_eq!(cpu.pc(), 8 + 4);
    // BEQ with Z clear (reset): not taken, just advances.
    let (cpu, _) = run_thumb(&[t_bcond(Condition::Eq, t_branch_offset(0, 8))], 1, |_| {});
    assert_eq!(cpu.pc(), 6);
    // BNE with Z clear: taken, backwards from 4 to 0.
    let (cpu, _) = run_thumb(&[t_nop(), t_nop(), t_bcond(Condition::Ne, t_branch_offset(4, 0))], 3, |_| {});
    assert_eq!(cpu.pc(), 0 + 4);
}

/// BL into a subroutine and back with BX LR (LR has bit 0 set, so it stays in THUMB).
#[test]
fn bl_call_and_return() {
    let [bl_hi, bl_lo] = t_bl(t_branch_offset(0x00, 0x40));
    let mut program = vec![
        bl_hi,           // 0x00
        bl_lo,           // 0x02
        t_mov(R1, 2),    // 0x04: returns here
        t_halt(),        // 0x06
    ];
    program.resize(0x40 / 2, t_halt());
    program.extend([t_mov(R0, 1), t_bx(LR)]); // 0x40: subroutine
    let (cpu, _) = run_thumb(&program, 20, |_| {});
    assert_eq!(cpu.read_reg(LR), 0x04 | 1, "LR = after the BL pair, bit 0 set");
    assert_eq!(cpu.read_reg(R0), 1);
    assert_eq!(cpu.read_reg(R1), 2);
    assert!(cpu.status_register().thumb);
    assert_eq!(cpu.pc(), 0x06 + 4, "halted at 0x06");
}

#[test]
fn swi_from_thumb() {
    let (cpu, _) = run_thumb(&[t_nop(), t_swi(5)], 2, |_| {});
    let psr = cpu.status_register();
    assert_eq!(psr.mode, Mode::Supervisor);
    assert!(!psr.thumb, "the handler runs in ARM state");
    assert_eq!(cpu.registers.read(LR, Mode::Supervisor), 2 + 2, "LR = the instruction after the SWI");
    assert_ne!(cpu.registers.spsr(Mode::Supervisor) & (1 << 5), 0, "SPSR remembers THUMB state");
    assert_eq!(cpu.pc(), 0x08 + 8);
}

#[test]
fn undefined_in_thumb() {
    const BLX_SUFFIX: u16 = 0xE800; // 11101...: BLX on ARMv5, undefined on ARMv4T
    let (cpu, _) = run_thumb(&[BLX_SUFFIX], 1, |_| {});
    assert_eq!(cpu.mode(), Mode::Undefined);
    assert_eq!(cpu.registers.read(LR, Mode::Undefined), 0 + 2);
    assert_eq!(cpu.pc(), 0x04 + 8);
}

#[test]
fn high_register_writes_to_pc_branch() {
    // MOV PC, LR: stays in THUMB, bit 0 ignored.
    let (cpu, _) = run_thumb(&[t_mov_hi(PC, LR)], 1, |cpu| cpu.write_reg(LR, 0x101));
    assert!(cpu.status_register().thumb);
    assert_eq!(cpu.pc(), 0x100 + 4);
    // ADD PC, R0 at 0: PC (4) + R0.
    let (cpu, _) = run_thumb(&[t_add_hi(PC, R0)], 1, |cpu| cpu.write_reg(R0, 0x20));
    assert_eq!(cpu.pc(), 4 + 0x20 + 4);
}

#[test]
fn bx_to_arm() {
    let (cpu, _) = run_thumb(&[t_bx(R0)], 1, |cpu| cpu.write_reg(R0, 0x200));
    assert!(!cpu.status_register().thumb);
    assert_eq!(cpu.pc(), 0x208);
}

#[test]
fn push_lr_and_pop_pc() {
    let program = [t_push(&[R0], true), t_pop(&[R1], true)];
    let (cpu, bus) = run_thumb(&program, 2, |cpu| {
        cpu.write_reg(SP, 0x900);
        cpu.write_reg(R0, 7);
        cpu.write_reg(LR, 0x81);
    });
    assert_eq!((bus.peek32(0x8F8), bus.peek32(0x8FC)), (7, 0x81), "PUSH {{R0, LR}}");
    assert_eq!(cpu.read_reg(R1), 7);
    assert!(cpu.status_register().thumb, "POP {{PC}} stays in THUMB on ARMv4T");
    assert_eq!(cpu.pc(), 0x80 + 4, "popped 0x81, bit 0 ignored");
    assert_eq!(cpu.read_reg(SP), 0x900);
}


/// THUMB's empty-list STMIA stores PC as this instruction + 6 (one instruction past what PC
/// reads), and moves the base by 0x40 as in ARM. Checked by gba-tests THUMB 229.
#[test]
fn empty_list_stmia_stores_this_instruction_plus_6() {
    const STMIA_R0_EMPTY: u16 = 0xC000; // stmia r0!, {}
    let (cpu, bus) = run_thumb(&[STMIA_R0_EMPTY], 1, |cpu| cpu.write_reg(R0, 0x800));
    assert_eq!(bus.peek32(0x800), 0 + 6, "stored PC");
    assert_eq!(cpu.read_reg(R0), 0x840, "base moved as if 16 registers");
}
