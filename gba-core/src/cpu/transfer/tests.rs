//! Load/store execution: addressing modes, widths, misaligned behavior, PC special cases and
//! bus timing. Programs live at 0, data around 0x800.

use crate::bus::test_bus::{TestBus, Transaction, Width};
use crate::bus::Access;
use crate::cpu::instruction::{HalfwordKind, HalfwordOffset, Indexing, ShiftType, TransferOffset};
use crate::cpu::registers::Reg::*;
use crate::cpu::test_asm::*;
use crate::cpu::test_harness::{run_arm_on, TEST_MEMORY_SIZE};
use crate::cpu::CPU;

/// A bus with `words` stored at the given addresses.
fn memory(words: &[(u32, u32)]) -> TestBus {
    let mut bus = TestBus::new(TEST_MEMORY_SIZE);
    for &(addr, value) in words {
        bus.poke32(addr, value);
    }
    bus
}

/// Run `program` with R1 = `base` (the usual base register here).
fn run(bus: TestBus, program: &[u32], steps: usize, base: u32) -> (CPU, TestBus) {
    run_arm_on(bus, program, steps, |cpu| cpu.write_reg(R1, base))
}

// ---------------------------------------------------------------------------------------------
// Addressing modes
// ---------------------------------------------------------------------------------------------

#[test]
fn immediate_offsets_up_and_down() {
    let bus = memory(&[(0x800, 0x1111_1111), (0x804, 0x2222_2222)]);
    let (cpu, _) = run(bus, &[ldr(R0, R1, 4), ldr(R2, R1, -4)], 2, 0x800);
    assert_eq!(cpu.read_reg(R0), 0x2222_2222, "[r1, #4]");
    // R1 is unchanged by the first load (no writeback), so [r1, #-4] reads value at 0x7FC (zero).
    assert_eq!(cpu.read_reg(R2), 0);
    assert_eq!(cpu.read_reg(R1), 0x800, "no writeback");
}

#[test]
fn pre_indexed_writeback() {
    let bus = memory(&[(0x800, 0xAAAA_AAAA)]);
    let program = [single_transfer(true, false, R0, R1, TransferOffset::Immediate(4), Indexing::pre_indexed(true))];
    let (cpu, _) = run(bus, &program, 1, 0x7FC);
    assert_eq!(cpu.read_reg(R0), 0xAAAA_AAAA, "accessed base + 4");
    assert_eq!(cpu.read_reg(R1), 0x800, "wrote back base + 4");
}

#[test]
fn post_indexed_always_writes_back() {
    let bus = memory(&[(0x800, 0xBBBB_BBBB)]);
    let program = [single_transfer(true, false, R0, R1, TransferOffset::Immediate(8), Indexing::post_indexed(true))];
    let (cpu, _) = run(bus, &program, 1, 0x800);
    assert_eq!(cpu.read_reg(R0), 0xBBBB_BBBB, "accessed the base");
    assert_eq!(cpu.read_reg(R1), 0x808, "then wrote back base + 8");
}

#[test]
fn shifted_register_offset() {
    let bus = memory(&[(0x800, 0xCCCC_CCCC)]);
    let program = [single_transfer(true, false, R0, R1, reg_offset(R2, ShiftType::Lsl, 2), Indexing::offset(true))];
    let (cpu, _) = run_arm_on(bus, &program, 1, |cpu| {
        cpu.write_reg(R1, 0x700);
        cpu.write_reg(R2, 0x40); // 0x40 << 2 = 0x100
    });
    assert_eq!(cpu.read_reg(R0), 0xCCCC_CCCC);
}

// ---------------------------------------------------------------------------------------------
// Widths and alignment
// ---------------------------------------------------------------------------------------------

#[test]
fn misaligned_ldr_rotates() {
    for (offset, expected) in [(0, 0x1122_3344), (1, 0x4411_2233), (2, 0x3344_1122), (3, 0x2233_4411)] {
        let bus = memory(&[(0x800, 0x1122_3344)]);
        let (cpu, _) = run(bus, &[ldr(R0, R1, offset)], 1, 0x800);
        assert_eq!(cpu.read_reg(R0), expected, "LDR from 0x800 + {offset}");
    }
}

#[test]
fn bytes_zero_extend_and_store_one_byte() {
    let bus = memory(&[(0x800, 0xF0E0_D0C0)]);
    let (cpu, bus) = run_arm_on(bus, &[ldrb(R0, R1, 3), strb(R2, R1, 1)], 2, |cpu| {
        cpu.write_reg(R1, 0x800);
        cpu.write_reg(R2, 0x1234_5677);
    });
    assert_eq!(cpu.read_reg(R0), 0xF0, "LDRB zero-extends");
    assert_eq!(bus.peek32(0x800), 0xF0E0_77C0, "STRB writes only the low byte");
}

#[test]
fn word_store() {
    let (_, bus) = run_arm_on(memory(&[]), &[str(R0, R1, 0)], 1, |cpu| {
        cpu.write_reg(R0, 0xAABB_CCDD);
        cpu.write_reg(R1, 0x800);
    });
    assert_eq!(bus.peek32(0x800), 0xAABB_CCDD);
}

#[test]
fn halfwords_and_sign_extension() {
    let bus = memory(&[(0x800, 0x8000_0080)]);
    let program = [ldrh(R0, R1, 2), ldrsb(R2, R1, 0), ldrsh(R3, R1, 2), strh(R4, R1, 4)];
    let (cpu, bus) = run_arm_on(bus, &program, 4, |cpu| {
        cpu.write_reg(R1, 0x800);
        cpu.write_reg(R4, 0x1234_ABCD);
    });
    assert_eq!(cpu.read_reg(R0), 0x0000_8000, "LDRH zero-extends");
    assert_eq!(cpu.read_reg(R2), 0xFFFF_FF80, "LDRSB sign-extends");
    assert_eq!(cpu.read_reg(R3), 0xFFFF_8000, "LDRSH sign-extends");
    assert_eq!(bus.peek32(0x804), 0x0000_ABCD, "STRH writes only the low halfword");
}

#[test]
fn misaligned_halfword_loads() {
    // Bytes at 0x800: CD AB.
    let bus = memory(&[(0x800, 0x0000_ABCD)]);
    let (cpu, _) = run(bus, &[ldrh(R0, R1, 1), ldrsh(R2, R1, 1)], 2, 0x800);
    assert_eq!(cpu.read_reg(R0), 0xCD00_00AB, "misaligned LDRH: halfword rotated right by 8");
    assert_eq!(cpu.read_reg(R2), 0xFFFF_FFAB, "misaligned LDRSH: LDRSB of the addressed byte");
}

// ---------------------------------------------------------------------------------------------
// PC and Rd = Rn special cases
// ---------------------------------------------------------------------------------------------

#[test]
fn str_pc_stores_plus_12() {
    let (_, bus) = run(memory(&[]), &[str(PC, R1, 0)], 1, 0x800);
    assert_eq!(bus.peek32(0x800), 0 + 12);
}

#[test]
fn ldr_pc_branches() {
    let bus = memory(&[(0x800, 0x0000_0100)]);
    let (cpu, _) = run(bus, &[ldr(PC, R1, 0)], 1, 0x800);
    assert_eq!(cpu.pc(), 0x108);
    assert!(!cpu.status_register().thumb, "no interworking on ARMv4");
}

#[test]
fn loaded_value_wins_over_writeback() {
    let bus = memory(&[(0x800, 0xDDDD_DDDD)]);
    let program = [single_transfer(true, false, R1, R1, TransferOffset::Immediate(4), Indexing::post_indexed(true))];
    let (cpu, _) = run(bus, &program, 1, 0x800);
    assert_eq!(cpu.read_reg(R1), 0xDDDD_DDDD);
}

#[cfg(not(feature = "strict"))]
#[test]
fn signed_halfword_store_does_nothing() {
    let program = [halfword_transfer(false, HalfwordKind::SignedHalfword, R0, R1, HalfwordOffset::Immediate(0), Indexing::offset(true))];
    let (_, bus) = run_arm_on(memory(&[(0x800, 0x5555_5555)]), &program, 1, |cpu| {
        cpu.write_reg(R0, 0xFFFF_FFFF);
        cpu.write_reg(R1, 0x800);
    });
    assert_eq!(bus.peek32(0x800), 0x5555_5555);
}

// ---------------------------------------------------------------------------------------------
// Swap
// ---------------------------------------------------------------------------------------------

#[test]
fn swap_word_and_byte() {
    let bus = memory(&[(0x800, 5), (0x804, 0x0000_00AA)]);
    let (cpu, bus) = run_arm_on(bus, &[swp(R0, R1, R2), swpb(R3, R4, R5)], 2, |cpu| {
        cpu.write_reg(R1, 9);
        cpu.write_reg(R2, 0x800);
        cpu.write_reg(R4, 0x1234_56BB);
        cpu.write_reg(R5, 0x804);
    });
    assert_eq!((cpu.read_reg(R0), bus.peek32(0x800)), (5, 9), "SWP");
    assert_eq!((cpu.read_reg(R3), bus.peek32(0x804)), (0xAA, 0xBB), "SWPB");
}

// ---------------------------------------------------------------------------------------------
// Bus timing
// ---------------------------------------------------------------------------------------------

/// LDR: fetch (S), data read (N), internal cycle; the following fetch is non-sequential.
#[test]
fn load_timing() {
    let bus = memory(&[(0x800, 7)]);
    let (_, bus) = run(bus, &[ldr(R0, R1, 0), nop()], 2, 0x800);
    assert_eq!(
        bus.transactions,
        [
            // Fetch of address 8, past the two-instruction program, so it reads empty memory.
            Transaction::Read { addr: 8, width: Width::Word, access: Access::Seq, value: 0 },
            Transaction::Read { addr: 0x800, width: Width::Word, access: Access::NonSeq, value: 7 },
            Transaction::Internal { cycles: 1 },
            Transaction::Read { addr: 12, width: Width::Word, access: Access::NonSeq, value: 0 },
        ]
    );
}

/// STR: fetch (S), data write (N); the following fetch is non-sequential.
#[test]
fn store_timing() {
    let (_, bus) = run_arm_on(memory(&[]), &[str(R0, R1, 0), nop()], 2, |cpu| {
        cpu.write_reg(R0, 3);
        cpu.write_reg(R1, 0x800);
    });
    assert_eq!(
        bus.transactions,
        [
            Transaction::Read { addr: 8, width: Width::Word, access: Access::Seq, value: 0 },
            Transaction::Write { addr: 0x800, width: Width::Word, access: Access::NonSeq, value: 3 },
            Transaction::Read { addr: 12, width: Width::Word, access: Access::NonSeq, value: 0 },
        ]
    );
}

/// SWP: fetch (S), read (N), write (N), internal cycle.
#[test]
fn swap_timing() {
    let (_, bus) = run_arm_on(memory(&[(0x800, 1)]), &[swp(R0, R1, R2)], 1, |cpu| {
        cpu.write_reg(R1, 2);
        cpu.write_reg(R2, 0x800);
    });
    assert_eq!(
        bus.transactions,
        [
            Transaction::Read { addr: 8, width: Width::Word, access: Access::Seq, value: 0 },
            Transaction::Read { addr: 0x800, width: Width::Word, access: Access::NonSeq, value: 1 },
            Transaction::Write { addr: 0x800, width: Width::Word, access: Access::NonSeq, value: 2 },
            Transaction::Internal { cycles: 1 },
        ]
    );
}
