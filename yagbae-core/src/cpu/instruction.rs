//! Decoded ARM and THUMB instructions.
//!
//! One variant per instruction class (as laid out in the ARM7TDMI manual's encoding tables)
//!
//! Fields hold the decoded meaning rather than raw bits. The one
//! exception is ARM's rotated immediate, kept as encoded, because the rotation determines the
//! barrel shifter's carry-out.

use super::registers::Reg;

// ---------------------------------------------------------------------------------------------
// Shared building blocks
// ---------------------------------------------------------------------------------------------

/// ARM condition field (bits 31–28), also used by THUMB conditional branches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Condition {
    Eq, // Z set
    Ne, // Z clear
    Cs, // C set (unsigned >=)
    Cc, // C clear (unsigned <)
    Mi, // N set
    Pl, // N clear
    Vs, // V set
    Vc, // V clear
    Hi, // C set and Z clear (unsigned >)
    Ls, // C clear or Z set (unsigned <=)
    Ge, // N == V
    Lt, // N != V
    Gt, // Z clear and N == V
    Le, // Z set or N != V
    Al, // always
    Nv, // 0b1111: "never" on ARMv4; reserved, behavior unpredictable
}

impl Condition {
    /// The assembly suffix (`eq`, `ne`, ...), empty for "always".
    pub const fn suffix(self) -> &'static str {
        use Condition::*;
        match self {
            Eq => "eq",
            Ne => "ne",
            Cs => "cs",
            Cc => "cc",
            Mi => "mi",
            Pl => "pl",
            Vs => "vs",
            Vc => "vc",
            Hi => "hi",
            Ls => "ls",
            Ge => "ge",
            Lt => "lt",
            Gt => "gt",
            Le => "le",
            Al => "",
            Nv => "nv",
        }
    }
}

/// Barrel shifter operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShiftType {
    Lsl,
    Lsr,
    Asr,
    /// ROR; with an immediate amount of 0 it encodes RRX (rotate right by one through carry).
    Ror,
}

impl ShiftType {
    /// The assembly name: `lsl`, `lsr`, `asr`, `ror`.
    pub const fn name(self) -> &'static str {
        match self {
            ShiftType::Lsl => "lsl",
            ShiftType::Lsr => "lsr",
            ShiftType::Asr => "asr",
            ShiftType::Ror => "ror",
        }
    }
}

/// How far a register operand is shifted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShiftAmount {
    /// 5-bit immediate, as encoded. Amount 0 has special meanings for LSR/ASR/ROR
    /// (LSR #32, ASR #32, RRX).
    Immediate(u8),
    /// Bottom byte of this register.
    Register(Reg),
}

/// An 8-bit value rotated right by twice a 4-bit amount, as encoded in ARM instructions.
/// Kept unrotated because the rotation decides the shifter carry-out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RotatedImmediate {
    pub value: u8,
    /// The 4-bit rotate field; the actual rotation is `2 * rotate` bits.
    pub rotate: u8,
}

impl RotatedImmediate {
    /// `value` rotated right by `2 * rotate`.
    pub const fn rotated(self) -> u32 {
        // `rotate_right` reduces modulo 32, so an out-of-range field would rotate wrongly
        // instead of failing.
        debug_assert!(self.rotate < 16, "rotate is a 4-bit field");
        (self.value as u32).rotate_right(2 * self.rotate as u32)
    }
}

/// Second operand of a data-processing instruction (or of MSR).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShifterOperand {
    Immediate(RotatedImmediate),
    Register { rm: Reg, shift: ShiftType, amount: ShiftAmount },
}

/// Which status register an MRS/MSR refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PsrKind {
    Cpsr,
    /// The SPSR of the current mode.
    Spsr,
}

impl PsrKind {
    /// The assembly name: `cpsr` or `spsr`.
    pub const fn name(self) -> &'static str {
        match self {
            PsrKind::Cpsr => "cpsr",
            PsrKind::Spsr => "spsr",
        }
    }
}

/// Addressing-mode flags shared by the load/store classes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Indexing {
    /// P: apply the offset before the access (true) or after it (false).
    pub pre_index: bool,
    /// U: add the offset (true) or subtract it (false).
    pub up: bool,
    /// W: write the final address back to the base register. With post-indexing the
    /// address is always written back; there W=1 instead means a User-mode access
    /// (LDRT/STRT), which only matters with memory protection.
    pub writeback: bool,
}

impl Indexing {
    /// `[rn, ±offset]`: offset applied before the access, no writeback.
    pub const fn offset(up: bool) -> Indexing {
        Indexing { pre_index: true, up, writeback: false }
    }

    /// `[rn, ±offset]!`: offset applied before the access, written back to Rn.
    #[cfg(test)]
    pub const fn pre_indexed(up: bool) -> Indexing {
        Indexing { pre_index: true, up, writeback: true }
    }

    /// `[rn], ±offset`: access at Rn, then Rn ± offset written back.
    #[cfg(test)]
    pub const fn post_indexed(up: bool) -> Indexing {
        Indexing { pre_index: false, up, writeback: false }
    }
}

// ---------------------------------------------------------------------------------------------
// ARM
// ---------------------------------------------------------------------------------------------

/// Data-processing opcode (bits 24–21).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AluOp {
    And,
    Eor,
    Sub,
    Rsb,
    Add,
    Adc,
    Sbc,
    Rsc,
    /// Like AND, flags only.
    Tst,
    /// Like EOR, flags only.
    Teq,
    /// Like SUB, flags only.
    Cmp,
    /// Like ADD, flags only.
    Cmn,
    Orr,
    Mov,
    Bic,
    Mvn,
}

impl AluOp {
    /// The assembly mnemonic, without suffixes: `and`, `eor`, ..., `mvn`.
    pub const fn name(self) -> &'static str {
        use AluOp::*;
        match self {
            And => "and",
            Eor => "eor",
            Sub => "sub",
            Rsb => "rsb",
            Add => "add",
            Adc => "adc",
            Sbc => "sbc",
            Rsc => "rsc",
            Tst => "tst",
            Teq => "teq",
            Cmp => "cmp",
            Cmn => "cmn",
            Orr => "orr",
            Mov => "mov",
            Bic => "bic",
            Mvn => "mvn",
        }
    }
}

/// Offset of a word/byte load/store (LDR/STR/LDRB/STRB).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferOffset {
    /// 12-bit unsigned immediate.
    Immediate(u16),
    /// Register shifted by an immediate (register-specified shifts are not allowed here).
    Register { rm: Reg, shift: ShiftType, amount: u8 },
}

/// What a halfword/signed transfer moves (the S and H bits).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HalfwordKind {
    /// LDRH/STRH
    UnsignedHalfword,
    /// LDRSB
    SignedByte,
    /// LDRSH
    SignedHalfword,
}

/// Offset of a halfword/signed transfer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HalfwordOffset {
    /// 8-bit unsigned immediate.
    Immediate(u8),
    Register(Reg),
}

/// A decoded ARM instruction: its condition, and the operation for its class. Each class's
/// operands are their own struct.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArmInstruction {
    DataProcessing(Condition, DataProcessing),
    Mrs(Condition, Mrs),
    Msr(Condition, Msr),
    Multiply(Condition, Multiply),
    MultiplyLong(Condition, MultiplyLong),
    Swap(Condition, Swap),
    BranchExchange(Condition, BranchExchange),
    HalfwordTransfer(Condition, HalfwordTransfer),
    SingleTransfer(Condition, SingleTransfer),
    BlockTransfer(Condition, BlockTransfer),
    Branch(Condition, Branch),
    Swi(Condition, Swi),
    Undefined(Condition, Undefined),
}

impl ArmInstruction {
    /// The condition field. Every ARM instruction has one (bits 31–28).
    pub const fn cond(self) -> Condition {
        use ArmInstruction::*;
        match self {
            DataProcessing(cond, _)
            | Mrs(cond, _)
            | Msr(cond, _)
            | Multiply(cond, _)
            | MultiplyLong(cond, _)
            | Swap(cond, _)
            | BranchExchange(cond, _)
            | HalfwordTransfer(cond, _)
            | SingleTransfer(cond, _)
            | BlockTransfer(cond, _)
            | Branch(cond, _)
            | Swi(cond, _)
            | Undefined(cond, _) => cond,
        }
    }
}

/// AND, EOR, SUB, ..., MOV, BIC, MVN.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataProcessing {
    pub op: AluOp,
    /// S bit. With Rd = PC this instead means "copy SPSR into CPSR" (exception return).
    pub set_flags: bool,
    pub rn: Reg,
    pub rd: Reg,
    pub operand2: ShifterOperand,
}

/// MRS: copy a status register into a general register.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mrs {
    pub psr: PsrKind,
    pub rd: Reg,
}

/// MSR: write selected fields of a status register.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Msr {
    pub psr: PsrKind,
    /// Bits 19–16: which bytes to write, as f (flags, bits 31–24), s, x, c (control,
    /// bits 7–0) from high to low.
    pub field_mask: u8,
    pub operand: MsrOperand,
}

/// MUL, MLA.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Multiply {
    pub accumulate: bool,
    pub set_flags: bool,
    pub rd: Reg,
    /// Accumulate register (MLA only).
    pub rn: Reg,
    pub rs: Reg,
    pub rm: Reg,
}

/// UMULL, UMLAL, SMULL, SMLAL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MultiplyLong {
    pub signed: bool,
    pub accumulate: bool,
    pub set_flags: bool,
    pub rd_hi: Reg,
    pub rd_lo: Reg,
    pub rs: Reg,
    pub rm: Reg,
}

/// SWP, SWPB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Swap {
    pub byte: bool,
    pub rn: Reg,
    pub rd: Reg,
    pub rm: Reg,
}

/// BX: branch, switching to THUMB if bit 0 of Rm is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BranchExchange {
    pub rm: Reg,
}

/// LDRH, STRH, LDRSB, LDRSH.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HalfwordTransfer {
    pub load: bool,
    pub kind: HalfwordKind,
    pub indexing: Indexing,
    pub rn: Reg,
    pub rd: Reg,
    pub offset: HalfwordOffset,
}

/// LDR, STR, LDRB, STRB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SingleTransfer {
    pub load: bool,
    pub byte: bool,
    pub indexing: Indexing,
    pub rn: Reg,
    pub rd: Reg,
    pub offset: TransferOffset,
}

/// LDM, STM.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockTransfer {
    pub load: bool,
    /// P bit: increment/decrement before (true) or after (false) each transfer.
    pub pre_index: bool,
    /// U bit: addresses ascend (true) or descend (false).
    pub up: bool,
    /// S bit (the `^` suffix): with PC in a load, copy SPSR into CPSR; otherwise
    /// transfer the User-mode registers.
    pub psr_or_user: bool,
    pub writeback: bool,
    pub rn: Reg,
    /// Bit n set = Rn is in the list.
    pub registers: u16,
}

/// B, BL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Branch {
    pub link: bool,
    /// Sign-extended byte offset (the encoded 24-bit word offset * 4), relative to the
    /// pipelined PC (this instruction + 8).
    pub offset: i32,
}

/// SWI. The 24-bit comment field is ignored by the CPU; the GBA BIOS reads the function
/// number from it (bits 23–16).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Swi {
    pub comment: u32,
}

/// Undefined encodings, including all coprocessor instructions (no coprocessor on the GBA).
/// Executing one takes the undefined-instruction exception.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Undefined {
    /// The whole opcode, condition included, so it re-encodes exactly.
    pub opcode: u32,
}

/// Source operand of MSR.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MsrOperand {
    Immediate(RotatedImmediate),
    Register(Reg),
}

// ---------------------------------------------------------------------------------------------
// THUMB
// ---------------------------------------------------------------------------------------------

/// Format 3 operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThumbImmediateOp {
    Mov,
    Cmp,
    Add,
    Sub,
}

impl ThumbImmediateOp {
    /// The assembly mnemonic, without suffixes: `mov`, `cmp`, `add`, `sub`.
    pub const fn name(self) -> &'static str {
        match self {
            ThumbImmediateOp::Mov => "mov",
            ThumbImmediateOp::Cmp => "cmp",
            ThumbImmediateOp::Add => "add",
            ThumbImmediateOp::Sub => "sub",
        }
    }
}

/// Format 4 operations (bits 9–6). Different set from ARM's `AluOp`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThumbAluOp {
    And,
    Eor,
    Lsl,
    Lsr,
    Asr,
    Adc,
    Sbc,
    Ror,
    Tst,
    Neg,
    Cmp,
    Cmn,
    Orr,
    Mul,
    Bic,
    Mvn,
}

impl ThumbAluOp {
    /// The assembly mnemonic, without suffixes: `and`, `eor`, ..., `mvn`.
    pub const fn name(self) -> &'static str {
        use ThumbAluOp::*;
        match self {
            And => "and",
            Eor => "eor",
            Lsl => "lsl",
            Lsr => "lsr",
            Asr => "asr",
            Adc => "adc",
            Sbc => "sbc",
            Ror => "ror",
            Tst => "tst",
            Neg => "neg",
            Cmp => "cmp",
            Cmn => "cmn",
            Orr => "orr",
            Mul => "mul",
            Bic => "bic",
            Mvn => "mvn",
        }
    }
}

/// Format 5 operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThumbHiRegisterOp {
    Add,
    Cmp,
    Mov,
    Bx,
}

/// Format 2 second operand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThumbAddSubOperand {
    Register(Reg),
    /// 3-bit immediate.
    Immediate(u8),
}

/// Format 8 operations (H and S bits).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThumbSignedOp {
    /// STRH
    StoreHalfword,
    /// LDSB
    LoadSignedByte,
    /// LDRH
    LoadHalfword,
    /// LDSH
    LoadSignedHalfword,
}

impl ThumbSignedOp {
    /// The assembly mnemonic: `strh`, `ldrsb`, `ldrh`, `ldrsh`.
    pub const fn name(self) -> &'static str {
        match self {
            ThumbSignedOp::StoreHalfword => "strh",
            ThumbSignedOp::LoadSignedByte => "ldrsb",
            ThumbSignedOp::LoadHalfword => "ldrh",
            ThumbSignedOp::LoadSignedHalfword => "ldrsh",
        }
    }
}

/// THUMB formats, numbered as in the ARM7TDMI manual.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThumbInstruction {
    /// Format 1: LSL/LSR/ASR Rd, Rs, #offset. `op` is never `Ror`.
    MoveShifted { op: ShiftType, amount: u8, rs: Reg, rd: Reg },
    /// Format 2: ADD/SUB Rd, Rs, Rn/#imm3.
    AddSubtract { subtract: bool, operand: ThumbAddSubOperand, rs: Reg, rd: Reg },
    /// Format 3: MOV/CMP/ADD/SUB Rd, #imm8.
    Immediate { op: ThumbImmediateOp, rd: Reg, imm: u8 },
    /// Format 4: two-register ALU operations.
    Alu { op: ThumbAluOp, rs: Reg, rd: Reg },
    /// Format 5: ADD/CMP/MOV with high registers, and BX. Registers are full R0–R15.
    HiRegister { op: ThumbHiRegisterOp, rs: Reg, rd: Reg },
    /// Format 6: LDR Rd, [PC, #offset]. Byte offset (imm8 * 4), from PC with bit 1 cleared.
    PcRelativeLoad { rd: Reg, offset: u16 },
    /// Format 7: LDR/STR/LDRB/STRB Rd, [Rb, Ro].
    LoadStoreRegister { load: bool, byte: bool, ro: Reg, rb: Reg, rd: Reg },
    /// Format 8: STRH/LDSB/LDRH/LDSH Rd, [Rb, Ro].
    LoadStoreSigned { op: ThumbSignedOp, ro: Reg, rb: Reg, rd: Reg },
    /// Format 9: LDR/STR/LDRB/STRB Rd, [Rb, #offset]. Byte offset (imm5 * 4, or imm5 for byte).
    LoadStoreImmediate { load: bool, byte: bool, offset: u8, rb: Reg, rd: Reg },
    /// Format 10: LDRH/STRH Rd, [Rb, #offset]. Byte offset (imm5 * 2).
    LoadStoreHalfword { load: bool, offset: u8, rb: Reg, rd: Reg },
    /// Format 11: LDR/STR Rd, [SP, #offset]. Byte offset (imm8 * 4).
    SpRelative { load: bool, rd: Reg, offset: u16 },
    /// Format 12: ADD Rd, PC/SP, #offset. Byte offset (imm8 * 4); PC with bit 1 cleared.
    LoadAddress { from_sp: bool, rd: Reg, offset: u16 },
    /// Format 13: ADD SP, #±offset. Signed byte offset (imm7 * 4).
    AdjustSp { offset: i16 },
    /// Format 14: PUSH {Rlist, LR} / POP {Rlist, PC}.
    PushPop {
        pop: bool,
        /// R bit: also push LR / pop PC.
        include_lr_pc: bool,
        /// Bit n set = Rn (R0–R7) is in the list.
        registers: u8,
    },
    /// Format 15: LDMIA/STMIA Rb!, {Rlist}.
    MultipleTransfer { load: bool, rb: Reg, registers: u8 },
    /// Format 16: B<cond>. Signed byte offset (imm8 * 2), relative to PC (this + 4).
    /// `cond` is never `Al` or `Nv` (those encodings are undefined / SWI).
    ConditionalBranch { cond: Condition, offset: i16 },
    /// Format 17: SWI. The GBA BIOS function number.
    Swi { comment: u8 },
    /// Format 18: B. Signed byte offset (imm11 * 2), relative to PC (this + 4).
    Branch { offset: i16 },
    /// Format 19: BL, executed as two separate instructions.
    LongBranchLink {
        /// H bit. First half (false): LR = PC + (offset << 12). Second half (true):
        /// PC = LR + offset, LR = return address | 1.
        second_half: bool,
        /// First half: the sign-extended high part, already shifted (imm11 << 12).
        /// Second half: the low part as a byte offset (imm11 * 2).
        offset: i32,
    },
    /// Undefined encodings. Executing one takes the undefined-instruction exception.
    Undefined { opcode: u16 },
}
