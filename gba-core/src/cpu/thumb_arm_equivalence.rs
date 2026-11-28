//! THUMB/ARM equivalence: Executing a THUMB instruction and its ARM equivalent
//! from the same starting state must give the same result, so this checks the THUMB execution
//! against the ARM execution over every THUMB opcode.
//!
//! What is compared after one step: R0–R14, the N/Z/C/V flags, and every data access
//! (address, width, value, read/write). PC and instruction fetches differ by design.
//!
//! Not covered, because the two forms differ by design: anything that reads or writes PC
//! (PC-relative loads, format 5 with R15, POP {PC}; THUMB reads PC as +4, ARM as +8),
//! branches, BX and SWI. Also skipped: MUL with Rd = Rs (its ARM equivalent would have
//! Rd = Rm, unpredictable on ARMv4), and empty register lists (unpredictable).

use super::decoder::{decode_thumb, encode_arm};
use super::instruction::*;
use super::registers::{Mode, Reg, RegisterAccess};
use super::test_asm::{imm, nop, reg, shifted_by, t_nop};
use super::CPU;
use crate::test_rng::{rng_for, Rng, RngExt};
use crate::bits::align;
use crate::bus::Size;
use crate::bus::test_bus::{TestBus, Transaction};

/// The ARM equivalent of a THUMB instruction, and whether the C flag is meaningless
/// afterwards (MUL), or `None` if the instruction has no exactly equivalent ARM form.
fn arm_equivalent(thumb: ThumbInstruction) -> Option<(u32, bool)> {
    use ThumbInstruction as T;
    const AL: Condition = Condition::Al;
    let dp = |op, set_flags, rd, rn, operand2| {
        encode_arm(ArmInstruction::DataProcessing(AL, DataProcessing { op, set_flags, rn, rd, operand2 }))
    };
    let pre = Indexing { pre_index: true, up: true, writeback: false };
    let uses_pc = |regs: &[Reg]| regs.contains(&Reg::PC);

    let arm = match thumb {
        // Format 1: LSL/LSR/ASR Rd, Rs, #n -> MOVS Rd, Rs, <shift> #n
        T::MoveShifted { op, amount, rs, rd } => dp(
            AluOp::Mov,
            true,
            rd,
            Reg::R0,
            ShifterOperand::Register { rm: rs, shift: op, amount: ShiftAmount::Immediate(amount) },
        ),
        // Format 2: ADDS/SUBS Rd, Rs, Rn/#imm3
        T::AddSubtract { subtract, operand, rs, rd } => {
            let operand2 = match operand {
                ThumbAddSubOperand::Register(rn) => reg(rn),
                ThumbAddSubOperand::Immediate(n) => imm(n as u32),
            };
            dp(if subtract { AluOp::Sub } else { AluOp::Add }, true, rd, rs, operand2)
        }
        // Format 3: MOVS/CMP/ADDS/SUBS Rd, #imm8
        T::Immediate { op, rd, imm: n } => match op {
            ThumbImmediateOp::Mov => dp(AluOp::Mov, true, rd, Reg::R0, imm(n as u32)),
            ThumbImmediateOp::Cmp => dp(AluOp::Cmp, true, Reg::R0, rd, imm(n as u32)),
            ThumbImmediateOp::Add => dp(AluOp::Add, true, rd, rd, imm(n as u32)),
            ThumbImmediateOp::Sub => dp(AluOp::Sub, true, rd, rd, imm(n as u32)),
        },
        // Format 4: Rd := Rd <op> Rs, flags always set
        T::Alu { op, rs, rd } => {
            use ThumbAluOp::*;
            let shift = |shift| dp(AluOp::Mov, true, rd, Reg::R0, shifted_by(rd, shift, rs));
            match op {
                And => dp(AluOp::And, true, rd, rd, reg(rs)),
                Eor => dp(AluOp::Eor, true, rd, rd, reg(rs)),
                Lsl => shift(ShiftType::Lsl),
                Lsr => shift(ShiftType::Lsr),
                Asr => shift(ShiftType::Asr),
                Ror => shift(ShiftType::Ror),
                Adc => dp(AluOp::Adc, true, rd, rd, reg(rs)),
                Sbc => dp(AluOp::Sbc, true, rd, rd, reg(rs)),
                Tst => dp(AluOp::Tst, true, Reg::R0, rd, reg(rs)),
                Neg => dp(AluOp::Rsb, true, rd, rs, imm(0)),
                Cmp => dp(AluOp::Cmp, true, Reg::R0, rd, reg(rs)),
                Cmn => dp(AluOp::Cmn, true, Reg::R0, rd, reg(rs)),
                Orr => dp(AluOp::Orr, true, rd, rd, reg(rs)),
                Mul => {
                    // THUMB MUL Rd, Rs: Rd := Rs * Rd  ->  ARM MULS Rd, Rs, Rd (Rd, Rm, Rs)
                    if rd == rs {
                        return None;
                    }
                    let mul = ArmInstruction::Multiply(AL, Multiply {
                        accumulate: false,
                        set_flags: true,
                        rd,
                        rn: Reg::R0,
                        rs: rd,
                        rm: rs,
                    });
                    return Some((encode_arm(mul), true));
                }
                Bic => dp(AluOp::Bic, true, rd, rd, reg(rs)),
                Mvn => dp(AluOp::Mvn, true, rd, Reg::R0, reg(rs)),
            }
        }
        // Format 5: ADD/CMP/MOV with high registers (only ADD and MOV leave flags alone)
        T::HiRegister { op, rs, rd } => {
            if uses_pc(&[rs, rd]) {
                return None;
            }
            match op {
                ThumbHiRegisterOp::Add => dp(AluOp::Add, false, rd, rd, reg(rs)),
                ThumbHiRegisterOp::Cmp => dp(AluOp::Cmp, true, Reg::R0, rd, reg(rs)),
                ThumbHiRegisterOp::Mov => dp(AluOp::Mov, false, rd, Reg::R0, reg(rs)),
                ThumbHiRegisterOp::Bx => return None,
            }
        }
        // Format 7: LDR/STR/LDRB/STRB Rd, [Rb, Ro]
        T::LoadStoreRegister { load, byte, ro, rb, rd } => encode_arm(ArmInstruction::SingleTransfer(AL, SingleTransfer {
            load,
            byte,
            indexing: pre,
            rn: rb,
            rd,
            offset: TransferOffset::Register { rm: ro, shift: ShiftType::Lsl, amount: 0 },
        })),
        // Format 8: STRH/LDSB/LDRH/LDSH Rd, [Rb, Ro]
        T::LoadStoreSigned { op, ro, rb, rd } => {
            let (load, kind) = match op {
                ThumbSignedOp::StoreHalfword => (false, HalfwordKind::UnsignedHalfword),
                ThumbSignedOp::LoadSignedByte => (true, HalfwordKind::SignedByte),
                ThumbSignedOp::LoadHalfword => (true, HalfwordKind::UnsignedHalfword),
                ThumbSignedOp::LoadSignedHalfword => (true, HalfwordKind::SignedHalfword),
            };
            encode_arm(ArmInstruction::HalfwordTransfer(AL, HalfwordTransfer {
                load,
                kind,
                indexing: pre,
                rn: rb,
                rd,
                offset: HalfwordOffset::Register(ro),
            }))
        }
        // Format 9: LDR/STR/LDRB/STRB Rd, [Rb, #offset]
        T::LoadStoreImmediate { load, byte, offset, rb, rd } => encode_arm(ArmInstruction::SingleTransfer(AL, SingleTransfer {
            load,
            byte,
            indexing: pre,
            rn: rb,
            rd,
            offset: TransferOffset::Immediate(offset as u16),
        })),
        // Format 10: LDRH/STRH Rd, [Rb, #offset]
        T::LoadStoreHalfword { load, offset, rb, rd } => encode_arm(ArmInstruction::HalfwordTransfer(AL, HalfwordTransfer {
            load,
            kind: HalfwordKind::UnsignedHalfword,
            indexing: pre,
            rn: rb,
            rd,
            offset: HalfwordOffset::Immediate(offset),
        })),
        // Format 11: LDR/STR Rd, [SP, #offset]
        T::SpRelative { load, rd, offset } => encode_arm(ArmInstruction::SingleTransfer(AL, SingleTransfer {
            load,
            byte: false,
            indexing: pre,
            rn: Reg::SP,
            rd,
            offset: TransferOffset::Immediate(offset),
        })),
        // Format 12: ADD Rd, SP, #offset (the PC form reads PC differently)
        T::LoadAddress { from_sp, rd, offset } => {
            if !from_sp {
                return None;
            }
            dp(AluOp::Add, false, rd, Reg::SP, imm(offset as u32))
        }
        // Format 13: ADD SP, #±offset
        T::AdjustSp { offset } => {
            let op = if offset < 0 { AluOp::Sub } else { AluOp::Add };
            dp(op, false, Reg::SP, Reg::SP, imm(offset.unsigned_abs() as u32))
        }
        // Format 14: PUSH {Rlist, LR} -> STMDB SP!, ... ; POP {Rlist} -> LDMIA SP!, ...
        T::PushPop { pop, include_lr_pc, registers } => {
            if (pop && include_lr_pc) || (registers == 0 && !include_lr_pc) {
                return None;
            }
            let lr = if include_lr_pc { 1 << Reg::LR as u16 } else { 0 };
            encode_arm(ArmInstruction::BlockTransfer(AL, BlockTransfer {
                load: pop,
                pre_index: !pop,
                up: pop,
                psr_or_user: false,
                writeback: true,
                rn: Reg::SP,
                registers: registers as u16 | lr,
            }))
        }
        // Format 15: LDMIA/STMIA Rb!, {Rlist}
        T::MultipleTransfer { load, rb, registers } => {
            if registers == 0 {
                return None;
            }
            encode_arm(ArmInstruction::BlockTransfer(AL, BlockTransfer {
                load,
                pre_index: false,
                up: true,
                psr_or_user: false,
                writeback: true,
                rn: rb,
                registers: registers as u16,
            }))
        }
        // PC-relative load, branches, SWI, undefined: no exact equivalent.
        T::PcRelativeLoad { .. }
        | T::ConditionalBranch { .. }
        | T::Swi { .. }
        | T::Branch { .. }
        | T::LongBranchLink { .. }
        | T::Undefined { .. } => return None,
    };
    Some((arm, false))
}

/// The THUMB→ARM table itself, checked against assembler output for one instruction of each
/// translated form (`arm-none-eabi-as -mcpu=arm7tdmi`, THUMB in unified syntax).
#[test]
fn arm_equivalents_match_the_assembler() {
    let cases: [(u16, u32, &str); 35] = [
        (0x0088, 0xE1B0_0101, "lsls r0, r1, #2"),
        (0x081A, 0xE1B0_2023, "lsrs r2, r3, #32"),
        (0x19AC, 0xE095_4006, "adds r4, r5, r6"),
        (0x1EC7, 0xE250_7003, "subs r7, r0, #3"),
        (0x21C8, 0xE3B0_10C8, "movs r1, #200"),
        (0x2A07, 0xE352_0007, "cmp r2, #7"),
        (0x3309, 0xE293_3009, "adds r3, #9"),
        (0x3C01, 0xE254_4001, "subs r4, #1"),
        (0x4008, 0xE010_0001, "ands r0, r1"),
        (0x409A, 0xE1B0_2312, "lsls r2, r3"),
        (0x41EC, 0xE1B0_4574, "rors r4, r5"),
        (0x417E, 0xE0B6_6007, "adcs r6, r7"),
        (0x4248, 0xE271_0000, "negs r0, r1"),
        (0x435A, 0xE012_0293, "muls r2, r3"),
        (0x43EC, 0xE1F0_4005, "mvns r4, r5"),
        (0x423E, 0xE116_0007, "tst r6, r7"),
        (0x44C8, 0xE088_8009, "add r8, r9"),
        (0x468A, 0xE1A0_A001, "mov r10, r1"),
        (0x455A, 0xE152_000B, "cmp r2, r11"),
        (0x5888, 0xE791_0002, "ldr r0, [r1, r2]"),
        (0x5563, 0xE7C4_3005, "strb r3, [r4, r5]"),
        (0x563E, 0xE197_60D0, "ldrsb r6, [r7, r0]"),
        (0x52D1, 0xE182_10B3, "strh r1, [r2, r3]"),
        (0x5FAC, 0xE195_40F6, "ldrsh r4, [r5, r6]"),
        (0x6FC8, 0xE591_007C, "ldr r0, [r1, #124]"),
        (0x77DA, 0xE5C3_201F, "strb r2, [r3, #31]"),
        (0x8FEC, 0xE1D5_43BE, "ldrh r4, [r5, #62]"),
        (0x96FF, 0xE58D_63FC, "str r6, [sp, #1020]"),
        (0xAFFF, 0xE28D_7FFF, "add r7, sp, #1020"),
        (0xB07F, 0xE28D_DF7F, "add sp, #508"),
        (0xB081, 0xE24D_D004, "sub sp, #4"),
        (0xB505, 0xE92D_4005, "push {r0, r2, lr}"),
        (0xBC82, 0xE8BD_0082, "pop {r1, r7}"),
        (0xCB03, 0xE8B3_0003, "ldmia r3!, {r0, r1}"),
        (0xC420, 0xE8A4_0020, "stmia r4!, {r5}"),
    ];
    for (thumb, arm, asm) in cases {
        let got = arm_equivalent(decode_thumb(thumb)).map(|(op, _)| op);
        assert_eq!(got, Some(arm), "{asm}: got {got:x?}, assembler gives {arm:#010x}");
    }
}

// ---------------------------------------------------------------------------------------------
// The equivalence test
// ---------------------------------------------------------------------------------------------

const MEMORY_SIZE: usize = 0x400;
/// Where the instruction under test (and the pipeline's prefetches after it) live.
const CODE: std::ops::Range<u32> = 0x200..0x210;

const SEED: u64 = 0x5EED_1234;

/// Starting state shared by both runs: R0–R14, NZCV, and memory contents.
struct Start {
    registers: [u32; 15],
    flags: [bool; 4],
    memory: Vec<u8>,
}

impl Start {
    fn random(rng: &mut impl Rng) -> Start {
        let mut memory = vec![0; MEMORY_SIZE];
        rng.fill_bytes(&mut memory);
        Start {
            registers: std::array::from_fn(|_| rng.next_u32()),
            flags: std::array::from_fn(|_| rng.random()),
            memory,
        }
    }
}

/// What both runs must agree on.
#[derive(Debug, PartialEq)]
struct Outcome {
    registers: [u32; 15],
    flags: [bool; 4],
    data_accesses: Vec<Transaction>,
}

/// Run one instruction from `start`: THUMB if `program` holds 16-bit opcodes, else ARM.
fn run(start: &Start, thumb: bool, program: &[u32]) -> Option<Outcome> {
    let mut bus = TestBus::new(MEMORY_SIZE);
    bus.load(0, &start.memory);
    if thumb {
        bus.load_thumb(CODE.start, &program.iter().map(|&op| op as u16).collect::<Vec<_>>());
    } else {
        bus.load_arm(CODE.start, program);
    }

    let mut cpu = CPU::default();
    let mut psr = cpu.status_register();
    psr.mode = Mode::User;
    psr.thumb = thumb;
    [psr.flags.n, psr.flags.z, psr.flags.c, psr.flags.v] = start.flags;
    cpu.set_status_register(psr);
    for (i, &value) in start.registers.iter().enumerate() {
        cpu.registers.write(Reg::from_index(i as u32), Mode::User, value);
    }
    cpu.set_pc(CODE.start);
    cpu.flush_pipeline(&mut bus);
    bus.transactions.clear();

    cpu.step(&mut bus, false);

    // The step's first transaction is its instruction fetch (none of the compared instructions
    // branch, so there are no refill fetches). Everything after it is a data access or an
    // internal cycle. Skip the case if a data access touched the code: its contents differ
    // between the THUMB and ARM runs, so the results legitimately differ.
    let mut transactions = bus.transactions.into_iter();
    assert!(matches!(transactions.next(), Some(Transaction::Read { .. })), "first transaction is the fetch");
    let mut data_accesses = Vec::new();
    for t in transactions {
        let addr = match t {
            Transaction::Read { addr, .. } | Transaction::Write { addr, .. } => addr,
            Transaction::Internal { .. } => continue,
        };
        let touches_code = |a: u32| CODE.contains(&(a % MEMORY_SIZE as u32));
        if touches_code(align(addr, Size::Word)) || touches_code(addr | 3) {
            return None;
        }
        data_accesses.push(t);
    }
    let psr = cpu.status_register();
    Some(Outcome {
        registers: std::array::from_fn(|i| cpu.registers.read(Reg::from_index(i as u32), Mode::User)),
        flags: [psr.flags.n, psr.flags.z, psr.flags.c, psr.flags.v],
        data_accesses,
    })
}

/// Every THUMB opcode with an ARM equivalent, from two random starting states each.
#[test]
fn thumb_matches_arm_equivalent() {
    let mut compared = 0;
    for opcode in 0..=u16::MAX {
        let Some((arm, carry_meaningless)) = arm_equivalent(decode_thumb(opcode)) else { continue };
        for state in 0..2u64 {
            // Each (opcode, state) case has its own stream, so any case can be rerun alone.
            let start = Start::random(&mut rng_for(SEED, (opcode as u64) << 1 | state));
            let thumb_run = run(&start, true, &[opcode as u32, t_nop() as u32, t_nop() as u32]);
            let arm_run = run(&start, false, &[arm, nop(), nop()]);
            let (Some(mut thumb_run), Some(mut arm_run)) = (thumb_run, arm_run) else { continue };
            if carry_meaningless {
                thumb_run.flags[2] = false;
                arm_run.flags[2] = false;
            }
            assert_eq!(
                thumb_run,
                arm_run,
                "THUMB {opcode:#06x} ({:?}) vs ARM {arm:#010x}",
                decode_thumb(opcode)
            );
            compared += 1;
        }
    }
    assert!(compared > 50_000, "only {compared} cases compared");
}
