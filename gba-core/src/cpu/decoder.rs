//! Instruction decoding helpers: bit extraction, pattern matching and field decoding.
//!
//! All helpers take the opcode as `u32`. THUMB opcodes (`u16`) are passed as `op as u32`;
//!
//! Bit ranges are written the way the ARM manual writes them: `bits(op, 19, 16)` is Rn,
//! high bit first, both ends inclusive.
//!
//! Useful fact for decoding and for testing a decoder exhaustively: bits 27–20 plus bits 7–4
//! (12 bits) fully determine an ARM instruction's class, and bits 15–6 (10 bits) fully
//! determine a THUMB instruction's format.

use super::instruction::{
    AluOp, ArmInstruction, Condition, HalfwordKind, HalfwordOffset, Indexing, MsrOperand, PsrKind,
    RotatedImmediate, ShiftAmount, ShiftType, ShifterOperand, ThumbAddSubOperand, ThumbAluOp,
    ThumbHiRegisterOp, ThumbImmediateOp, ThumbInstruction, ThumbSignedOp, TransferOffset,
};
use super::registers::Reg;

/// Whether bit `n` (0 = least significant) is set.
#[inline]
pub const fn bit(op: u32, n: u32) -> bool {
    debug_assert!(n < 32);
    (op >> n) & 1 != 0
}

/// Bits `hi` down to `lo` (inclusive), shifted down to bit 0.
///
/// `bits(0b1101_0000, 7, 4) == 0b1101`
#[inline]
pub const fn bits(op: u32, hi: u32, lo: u32) -> u32 {
    debug_assert!(hi < 32 && lo <= hi);
    let width = hi - lo + 1;
    let mask = if width == 32 { u32::MAX } else { (1 << width) - 1 };
    (op >> lo) & mask
}

/// Whether the bits selected by `mask` equal `pattern`. 
///
/// For example ARM `BX` is `matches(op, 0x0FFF_FFF0, 0x012F_FF10)`.
#[inline]
pub const fn matches(op: u32, mask: u32, pattern: u32) -> bool {
    debug_assert!(pattern & !mask == 0, "pattern has bits outside the mask");
    op & mask == pattern
}

/// Sign-extend the low `width` bits of `value` to a full `i32`.
///
/// Branch offsets and some immediates are stored as narrow two's-complement fields,
/// e.g. the ARM `B`/`BL` offset is 24 bits: `sign_extend(bits(op, 23, 0), 24)`.
#[inline]
pub const fn sign_extend(value: u32, width: u32) -> i32 {
    debug_assert!(width >= 1 && width <= 32);
    let shift = 32 - width;
    ((value << shift) as i32) >> shift
}

/// A 4-bit register field whose lowest bit is `lo` (ARM: Rn at 16, Rd at 12, Rs at 8, Rm at 0).
#[inline]
pub const fn reg(op: u32, lo: u32) -> Reg {
    Reg::from_index(bits(op, lo + 3, lo))
}

/// A 3-bit register field whose lowest bit is `lo` (THUMB "low" registers, R0–R7).
#[inline]
pub const fn low_reg(op: u32, lo: u32) -> Reg {
    Reg::from_index(bits(op, lo + 2, lo))
}

/// The ARM condition field, bits 31–28.
#[inline]
pub const fn condition(op: u32) -> u32 {
    bits(op, 31, 28)
}

/// A bit field of an opcode: `width` bits starting at bit `lo`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Field {
    lo: u32,
    width: u32,
}

impl Field {
    pub const fn new(lo: u32, width: u32) -> Field {
        assert!(width >= 1 && lo + width <= 32);
        Field { lo, width }
    }

    /// A single-bit field.
    pub const fn bit(n: u32) -> Field {
        Field::new(n, 1)
    }

    /// The field's value, shifted down to bit 0.
    #[inline]
    pub const fn get(self, op: u32) -> u32 {
        bits(op, self.lo + self.width - 1, self.lo)
    }

    /// A single-bit field's value as a `bool`.
    #[inline]
    pub const fn flag(self, op: u32) -> bool {
        debug_assert!(self.width == 1);
        bit(op, self.lo)
    }

    /// `value` moved into the field's position, ready to be OR-ed into an opcode.
    #[inline]
    pub const fn put(self, value: u32) -> u32 {
        debug_assert!(self.width == 32 || value < (1 << self.width), "value does not fit the field");
        value << self.lo
    }

    /// `put` for a single-bit field.
    #[inline]
    pub const fn put_flag(self, set: bool) -> u32 {
        debug_assert!(self.width == 1);
        (set as u32) << self.lo
    }
}

// ---------------------------------------------------------------------------------------------
// Decode / encode
//
// - `decode(encode(instr)) == instr` must hold for every valid instruction value.
// - `encode(decode(op)) == op` holds only for canonical encodings. Several classes have bits
//   the hardware ignores ("should be zero/one" fields, e.g. Rn of MOV), and `encode` writes
//   the canonical value for those. `Undefined` keeps the raw opcode, so it always round-trips.
// ---------------------------------------------------------------------------------------------

// Lookup tables from encoded field value to enum variant. Each enum declares its variants in
// encoding order, so encoding is `variant as u32` and these arrays are the inverse.

const CONDITIONS: [Condition; 16] = {
    use Condition::*;
    [Eq, Ne, Cs, Cc, Mi, Pl, Vs, Vc, Hi, Ls, Ge, Lt, Gt, Le, Al, Nv]
};
const SHIFT_TYPES: [ShiftType; 4] = [ShiftType::Lsl, ShiftType::Lsr, ShiftType::Asr, ShiftType::Ror];
const THUMB_IMMEDIATE_OPS: [ThumbImmediateOp; 4] = {
    use ThumbImmediateOp::*;
    [Mov, Cmp, Add, Sub]
};
const THUMB_ALU_OPS: [ThumbAluOp; 16] = {
    use ThumbAluOp::*;
    [And, Eor, Lsl, Lsr, Asr, Adc, Sbc, Ror, Tst, Neg, Cmp, Cmn, Orr, Mul, Bic, Mvn]
};
const THUMB_HI_REGISTER_OPS: [ThumbHiRegisterOp; 4] = {
    use ThumbHiRegisterOp::*;
    [Add, Cmp, Mov, Bx]
};
/// Indexed by H:S (bits 11–10 of format 8).
const THUMB_SIGNED_OPS: [ThumbSignedOp; 4] = {
    use ThumbSignedOp::*;
    [StoreHalfword, LoadSignedByte, LoadHalfword, LoadSignedHalfword]
};

/// An instruction format's identifying bits: an opcode is in the format if
/// `op & mask == pattern`. The encoder starts from `pattern` and ORs the fields in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub mask: u32,
    pub pattern: u32,
}

impl Format {
    pub const fn new(mask: u32, pattern: u32) -> Format {
        assert!(pattern & !mask == 0, "pattern has bits outside the mask");
        Format { mask, pattern }
    }

    #[inline]
    pub const fn matches(self, op: u32) -> bool {
        matches(op, self.mask, self.pattern)
    }
}

// THUMB formats, numbered as in the ARM7TDMI manual. Some overlap (format 2 lies inside
// format 1's pattern, format 17 inside 16's), so decode_thumb checks them in a fixed order.
/// Format 1: 000 Op offset5 Rs Rd (Op != 11: that is format 2, checked first)
const T_FMT_MOVE_SHIFTED: Format = Format::new(0xE000, 0x0000);
/// Format 2: 00011 I Op Rn/imm3 Rs Rd
const T_FMT_ADD_SUBTRACT: Format = Format::new(0xF800, 0x1800);
/// Format 3: 001 Op Rd imm8
const T_FMT_IMMEDIATE: Format = Format::new(0xE000, 0x2000);
/// Format 4: 010000 Op Rs Rd
const T_FMT_ALU: Format = Format::new(0xFC00, 0x4000);
/// Format 5: 010001 Op H1 H2 Rs/Hs Rd/Hd
const T_FMT_HI_REGISTER: Format = Format::new(0xFC00, 0x4400);
/// Format 6: 01001 Rd imm8
const T_FMT_PC_RELATIVE_LOAD: Format = Format::new(0xF800, 0x4800);
/// Format 7: 0101 L B 0 Ro Rb Rd
const T_FMT_LOAD_STORE_REGISTER: Format = Format::new(0xF200, 0x5000);
/// Format 8: 0101 H S 1 Ro Rb Rd
const T_FMT_LOAD_STORE_SIGNED: Format = Format::new(0xF200, 0x5200);
/// Format 9: 011 B L offset5 Rb Rd
const T_FMT_LOAD_STORE_IMMEDIATE: Format = Format::new(0xE000, 0x6000);
/// Format 10: 1000 L offset5 Rb Rd
const T_FMT_LOAD_STORE_HALFWORD: Format = Format::new(0xF000, 0x8000);
/// Format 11: 1001 L Rd imm8
const T_FMT_SP_RELATIVE: Format = Format::new(0xF000, 0x9000);
/// Format 12: 1010 SP Rd imm8
const T_FMT_LOAD_ADDRESS: Format = Format::new(0xF000, 0xA000);
/// Format 13: 10110000 S imm7
const T_FMT_ADJUST_SP: Format = Format::new(0xFF00, 0xB000);
/// Format 14: 1011 L 10 R Rlist
const T_FMT_PUSH_POP: Format = Format::new(0xF600, 0xB400);
/// Format 15: 1100 L Rb Rlist
const T_FMT_MULTIPLE_TRANSFER: Format = Format::new(0xF000, 0xC000);
/// Format 16: 1101 Cond soffset8 (Cond 1110 is undefined, 1111 is format 17)
const T_FMT_CONDITIONAL_BRANCH: Format = Format::new(0xF000, 0xD000);
/// Format 17: 11011111 value8
const T_FMT_SWI: Format = Format::new(0xFF00, 0xDF00);
/// Format 18: 11100 offset11
const T_FMT_BRANCH: Format = Format::new(0xF800, 0xE000);
/// Format 19: 1111 H offset11
const T_FMT_LONG_BRANCH_LINK: Format = Format::new(0xF000, 0xF000);

// THUMB fields. Named after the manual's field names; where several formats put the same kind
// of field in the same place, they share a constant.

/// Rd in most formats.
const T_RD: Field = Field::new(0, 3);
/// Rs, or Rb (the base register) in the load/store formats.
const T_RS: Field = Field::new(3, 3);
/// Ro (offset register) in formats 7/8; Rn or the 3-bit immediate in format 2.
const T_RO: Field = Field::new(6, 3);
/// Rd or Rb in the formats with an 8-bit immediate (3, 6, 11, 12, 15).
const T_RD_HIGH: Field = Field::new(8, 3);
/// Format 5: Rs/Hs as a full 4-bit register number (H2 is its top bit).
const T_HS: Field = Field::new(3, 4);
/// Format 5: H1, the top bit of Rd/Hd.
const T_H1: Field = Field::bit(7);

const T_IMM5: Field = Field::new(6, 5);
const T_IMM7: Field = Field::new(0, 7);
const T_IMM8: Field = Field::new(0, 8);
const T_IMM11: Field = Field::new(0, 11);
/// Formats 1 and 3: the 2-bit operation.
const T_OP_11: Field = Field::new(11, 2);
/// Format 4: the ALU operation.
const T_ALU_OP: Field = Field::new(6, 4);
/// Format 5: the operation.
const T_HI_OP: Field = Field::new(8, 2);
/// Format 8: H:S.
const T_HS_BITS: Field = Field::new(10, 2);
/// Format 16: condition.
const T_COND: Field = Field::new(8, 4);

/// L: load (formats 7, 9, 10, 11, 14, 15); SP (format 12); H (format 19).
const T_BIT_11: Field = Field::bit(11);
/// B: byte (format 7); I: immediate operand (format 2).
const T_BIT_10: Field = Field::bit(10);
/// Op: subtract (format 2).
const T_BIT_9: Field = Field::bit(9);
/// B: byte (format 9).
const T_BIT_12: Field = Field::bit(12);
/// R: include LR/PC (format 14).
const T_BIT_8: Field = Field::bit(8);
/// S: negative offset (format 13).
const T_BIT_7: Field = Field::bit(7);

/// A 3-bit register field's value as a `Reg`.
fn get_low(field: Field, op: u32) -> Reg {
    Reg::from_index(field.get(op))
}

/// Put a register into a 3-bit field, checking it really is R0–R7.
fn put_low(field: Field, reg: Reg) -> u32 {
    let n = reg as u32;
    debug_assert!(n < 8, "{reg:?} does not fit a 3-bit THUMB register field");
    field.put(n)
}

/// Decode a 16-bit THUMB opcode. Never fails: unrecognized encodings become
/// `ThumbInstruction::Undefined`.
///
/// Formats are checked in an order where no earlier pattern can match a later format's
/// encodings (e.g. format 2 before format 1, which shares bits 15–13 = 000).
pub fn decode_thumb(op: u16) -> ThumbInstruction {
    use ThumbInstruction::*;
    let op = op as u32;
    let rd = get_low(T_RD, op);
    let rs = get_low(T_RS, op);
    let ro = get_low(T_RO, op);
    let imm8 = T_IMM8.get(op);
    let imm5 = T_IMM5.get(op);

    if T_FMT_ADD_SUBTRACT.matches(op) {
        // Format 2
        let operand = if T_BIT_10.flag(op) {
            ThumbAddSubOperand::Immediate(T_RO.get(op) as u8)
        } else {
            ThumbAddSubOperand::Register(ro)
        };
        AddSubtract { subtract: T_BIT_9.flag(op), operand, rs, rd }
    } else if T_FMT_MOVE_SHIFTED.matches(op) {
        // Format 1 (Op != 11, which is format 2)
        MoveShifted { op: SHIFT_TYPES[T_OP_11.get(op) as usize], amount: imm5 as u8, rs, rd }
    } else if T_FMT_IMMEDIATE.matches(op) {
        // Format 3
        Immediate {
            op: THUMB_IMMEDIATE_OPS[T_OP_11.get(op) as usize],
            rd: get_low(T_RD_HIGH, op),
            imm: imm8 as u8,
        }
    } else if T_FMT_ALU.matches(op) {
        // Format 4
        Alu { op: THUMB_ALU_OPS[T_ALU_OP.get(op) as usize], rs, rd }
    } else if T_FMT_HI_REGISTER.matches(op) {
        // Format 5. H1/H2 extend Rd/Rs to R8–R15. The manual
        // calls H1 = H2 = 0 (for ADD/CMP/MOV) and H1 = 1 (for BX) "undefined", but the
        // ARM7TDMI executes them normally, so they decode like any other combination.
        HiRegister {
            op: THUMB_HI_REGISTER_OPS[T_HI_OP.get(op) as usize],
            rs: Reg::from_index(T_HS.get(op)),
            rd: Reg::from_index(((T_H1.flag(op) as u32) << 3) | T_RD.get(op)),
        }
    } else if T_FMT_PC_RELATIVE_LOAD.matches(op) {
        // Format 6
        PcRelativeLoad { rd: get_low(T_RD_HIGH, op), offset: (imm8 * 4) as u16 }
    } else if T_FMT_LOAD_STORE_REGISTER.matches(op) {
        // Format 7
        LoadStoreRegister { load: T_BIT_11.flag(op), byte: T_BIT_10.flag(op), ro, rb: rs, rd }
    } else if T_FMT_LOAD_STORE_SIGNED.matches(op) {
        // Format 8
        LoadStoreSigned { op: THUMB_SIGNED_OPS[T_HS_BITS.get(op) as usize], ro, rb: rs, rd }
    } else if T_FMT_LOAD_STORE_IMMEDIATE.matches(op) {
        // Format 9
        let byte = T_BIT_12.flag(op);
        let offset = if byte { imm5 } else { imm5 * 4 };
        LoadStoreImmediate { load: T_BIT_11.flag(op), byte, offset: offset as u8, rb: rs, rd }
    } else if T_FMT_LOAD_STORE_HALFWORD.matches(op) {
        // Format 10
        LoadStoreHalfword { load: T_BIT_11.flag(op), offset: (imm5 * 2) as u8, rb: rs, rd }
    } else if T_FMT_SP_RELATIVE.matches(op) {
        // Format 11
        SpRelative { load: T_BIT_11.flag(op), rd: get_low(T_RD_HIGH, op), offset: (imm8 * 4) as u16 }
    } else if T_FMT_LOAD_ADDRESS.matches(op) {
        // Format 12
        LoadAddress { from_sp: T_BIT_11.flag(op), rd: get_low(T_RD_HIGH, op), offset: (imm8 * 4) as u16 }
    } else if T_FMT_ADJUST_SP.matches(op) {
        // Format 13
        let magnitude = (T_IMM7.get(op) * 4) as i16;
        AdjustSp { offset: if T_BIT_7.flag(op) { -magnitude } else { magnitude } }
    } else if T_FMT_PUSH_POP.matches(op) {
        // Format 14
        PushPop { pop: T_BIT_11.flag(op), include_lr_pc: T_BIT_8.flag(op), registers: imm8 as u8 }
    } else if T_FMT_MULTIPLE_TRANSFER.matches(op) {
        // Format 15
        MultipleTransfer { load: T_BIT_11.flag(op), rb: get_low(T_RD_HIGH, op), registers: imm8 as u8 }
    } else if T_FMT_SWI.matches(op) {
        // Format 17 (checked before format 16, which has the same prefix)
        Swi { comment: imm8 as u8 }
    } else if T_FMT_CONDITIONAL_BRANCH.matches(op) && T_COND.get(op) != 0b1110 {
        // Format 16 (Cond = 1110 is undefined, 1111 is SWI)
        ConditionalBranch {
            cond: CONDITIONS[T_COND.get(op) as usize],
            offset: (sign_extend(imm8, 8) * 2) as i16,
        }
    } else if T_FMT_BRANCH.matches(op) {
        // Format 18
        Branch { offset: (sign_extend(T_IMM11.get(op), 11) * 2) as i16 }
    } else if T_FMT_LONG_BRANCH_LINK.matches(op) {
        // Format 19
        let second_half = T_BIT_11.flag(op);
        let imm11 = T_IMM11.get(op);
        let offset = if second_half { (imm11 * 2) as i32 } else { sign_extend(imm11, 11) << 12 };
        LongBranchLink { second_half, offset }
    } else {
        // 1011 patterns other than formats 13/14, 1101 1110, and 11101 (BLX on ARMv5)
        Undefined { opcode: op as u16 }
    }
}

/// Encode a THUMB instruction to its canonical 16-bit opcode.
///
/// Values with no encoding (e.g. `MoveShifted` with `Ror`, a high register in a 3-bit field,
/// an offset that isn't a multiple of its scale) are caught by `debug_assert!`s.
pub fn encode_thumb(instr: ThumbInstruction) -> u16 {
    use ThumbInstruction::*;
    let op = match instr {
        MoveShifted { op, amount, rs, rd } => {
            debug_assert!(op != ShiftType::Ror);
            T_FMT_MOVE_SHIFTED.pattern | T_OP_11.put(op as u32) | T_IMM5.put(amount as u32) | put_low(T_RS, rs) | put_low(T_RD, rd)
        }
        AddSubtract { subtract, operand, rs, rd } => {
            let (immediate, field) = match operand {
                ThumbAddSubOperand::Register(rn) => (false, put_low(T_RO, rn)),
                ThumbAddSubOperand::Immediate(imm) => (true, T_RO.put(imm as u32)),
            };
            T_FMT_ADD_SUBTRACT.pattern | T_BIT_10.put_flag(immediate) | T_BIT_9.put_flag(subtract) | field
                | put_low(T_RS, rs) | put_low(T_RD, rd)
        }
        Immediate { op, rd, imm } => {
            T_FMT_IMMEDIATE.pattern | T_OP_11.put(op as u32) | put_low(T_RD_HIGH, rd) | T_IMM8.put(imm as u32)
        }
        Alu { op, rs, rd } => T_FMT_ALU.pattern | T_ALU_OP.put(op as u32) | put_low(T_RS, rs) | put_low(T_RD, rd),
        HiRegister { op, rs, rd } => {
            let rd = rd as u32;
            T_FMT_HI_REGISTER.pattern | T_HI_OP.put(op as u32) | T_H1.put_flag(rd >= 8) | T_HS.put(rs as u32) | T_RD.put(rd & 0b111)
        }
        PcRelativeLoad { rd, offset } => T_FMT_PC_RELATIVE_LOAD.pattern | put_low(T_RD_HIGH, rd) | T_IMM8.put(scaled(offset as u32, 4)),
        LoadStoreRegister { load, byte, ro, rb, rd } => {
            T_FMT_LOAD_STORE_REGISTER.pattern | T_BIT_11.put_flag(load) | T_BIT_10.put_flag(byte)
                | put_low(T_RO, ro) | put_low(T_RS, rb) | put_low(T_RD, rd)
        }
        LoadStoreSigned { op, ro, rb, rd } => {
            T_FMT_LOAD_STORE_SIGNED.pattern | T_HS_BITS.put(op as u32) | put_low(T_RO, ro) | put_low(T_RS, rb) | put_low(T_RD, rd)
        }
        LoadStoreImmediate { load, byte, offset, rb, rd } => {
            let imm5 = scaled(offset as u32, if byte { 1 } else { 4 });
            T_FMT_LOAD_STORE_IMMEDIATE.pattern | T_BIT_12.put_flag(byte) | T_BIT_11.put_flag(load) | T_IMM5.put(imm5)
                | put_low(T_RS, rb) | put_low(T_RD, rd)
        }
        LoadStoreHalfword { load, offset, rb, rd } => {
            T_FMT_LOAD_STORE_HALFWORD.pattern | T_BIT_11.put_flag(load) | T_IMM5.put(scaled(offset as u32, 2))
                | put_low(T_RS, rb) | put_low(T_RD, rd)
        }
        SpRelative { load, rd, offset } => {
            T_FMT_SP_RELATIVE.pattern | T_BIT_11.put_flag(load) | put_low(T_RD_HIGH, rd) | T_IMM8.put(scaled(offset as u32, 4))
        }
        LoadAddress { from_sp, rd, offset } => {
            T_FMT_LOAD_ADDRESS.pattern | T_BIT_11.put_flag(from_sp) | put_low(T_RD_HIGH, rd) | T_IMM8.put(scaled(offset as u32, 4))
        }
        AdjustSp { offset } => {
            T_FMT_ADJUST_SP.pattern | T_BIT_7.put_flag(offset < 0) | T_IMM7.put(scaled(offset.unsigned_abs() as u32, 4))
        }
        PushPop { pop, include_lr_pc, registers } => {
            T_FMT_PUSH_POP.pattern | T_BIT_11.put_flag(pop) | T_BIT_8.put_flag(include_lr_pc) | T_IMM8.put(registers as u32)
        }
        MultipleTransfer { load, rb, registers } => {
            T_FMT_MULTIPLE_TRANSFER.pattern | T_BIT_11.put_flag(load) | put_low(T_RD_HIGH, rb) | T_IMM8.put(registers as u32)
        }
        ConditionalBranch { cond, offset } => {
            debug_assert!(!matches!(cond, Condition::Al | Condition::Nv));
            T_FMT_CONDITIONAL_BRANCH.pattern | T_COND.put(cond as u32) | signed_scaled(offset as i32, 2, 8)
        }
        Swi { comment } => T_FMT_SWI.pattern | T_IMM8.put(comment as u32),
        Branch { offset } => T_FMT_BRANCH.pattern | signed_scaled(offset as i32, 2, 11),
        LongBranchLink { second_half, offset } => {
            let imm11 = if second_half {
                T_IMM11.put(scaled(offset as u32, 2))
            } else {
                signed_scaled(offset, 1 << 12, 11)
            };
            T_FMT_LONG_BRANCH_LINK.pattern | T_BIT_11.put_flag(second_half) | imm11
        }
        Undefined { opcode } => opcode as u32,
    };
    op as u16
}

/// An unsigned byte offset in units of `scale` bytes (the field's range is checked by `put`).
fn scaled(offset: u32, scale: u32) -> u32 {
    debug_assert!(offset % scale == 0, "offset {offset} is not a multiple of {scale}");
    offset / scale
}

/// Encode a signed byte offset as a `width`-bit two's-complement field of `scale`-byte units.
fn signed_scaled(offset: i32, scale: i32, width: u32) -> u32 {
    debug_assert!(offset % scale == 0, "offset {offset} is not a multiple of {scale}");
    let field = offset / scale;
    debug_assert!(
        field >= -(1 << (width - 1)) && field < (1 << (width - 1)),
        "offset {offset} does not fit {width} signed bits after / {scale}"
    );
    (field as u32) & ((1 << width) - 1)
}

// ---------------------------------------------------------------------------------------------
// ARM
// ---------------------------------------------------------------------------------------------

// ARM instruction classes, as in the ARM7TDMI manual's encoding table. Several share encoding
// space with data processing (bits 27–26 = 00), so decode_arm checks them in a fixed order

/// BX Rm: 0001 0010 (1111 1111 1111) 0001 Rm. Like every ARM class, identified by bits 27–20
/// and 7–4 only; the should-be-one bits 19–8 are ignored on decode.
const A_FMT_BRANCH_EXCHANGE: Format = Format::new(0x0FF0_00F0, 0x0120_0010);
/// BX's should-be-one bits 19–8, written by the encoder.
const A_BX_SBO: Field = Field::new(8, 12);
/// MUL/MLA: 000000 A S Rd Rn Rs 1001 Rm
const A_FMT_MULTIPLY: Format = Format::new(0x0FC0_00F0, 0x0000_0090);
/// UMULL/UMLAL/SMULL/SMLAL: 00001 U A S RdHi RdLo Rs 1001 Rm
const A_FMT_MULTIPLY_LONG: Format = Format::new(0x0F80_00F0, 0x0080_0090);
/// SWP/SWPB: 00010 B 00 Rn Rd (0000) 1001 Rm. Bits 11–8 should be zero; decode ignores them.
const A_FMT_SWAP: Format = Format::new(0x0FB0_00F0, 0x0100_0090);
/// LDRH/STRH/LDRSB/LDRSH: 000 P U I W L Rn Rd offset_hi 1 S H 1 offset_lo, with SH != 00.
/// Also matches the leftover extension-space encodings (SH = 00), which are undefined.
const A_FMT_HALFWORD_TRANSFER: Format = Format::new(0x0E00_0090, 0x0000_0090);
/// MRS: 00010 R 00 (1111) Rd (0000 0000 0000). Should-be bits are ignored on decode.
const A_FMT_MRS: Format = Format::new(0x0FB0_00F0, 0x0100_0000);
/// MSR, register: 00010 R 10 fields (1111) (0000) 0000 Rm.
const A_FMT_MSR_REGISTER: Format = Format::new(0x0FB0_00F0, 0x0120_0000);
/// MSR, immediate: 00110 R 10 fields (1111) rotate imm8.
const A_FMT_MSR_IMMEDIATE: Format = Format::new(0x0FB0_0000, 0x0320_0000);
/// The PSR-transfer space: compare opcodes (TST/TEQ/CMP/CMN) with S = 0. Anything here that
/// isn't MRS/MSR/BX is undefined.
const A_FMT_PSR_SPACE: Format = Format::new(0x0D90_0000, 0x0100_0000);
/// AND...MVN: 00 I opcode S Rn Rd operand2
const A_FMT_DATA_PROCESSING: Format = Format::new(0x0C00_0000, 0x0000_0000);
/// Undefined: 011 xxxx ... xxx1 xxxx (register-offset LDR/STR space with bit 4 set).
const A_FMT_UNDEFINED: Format = Format::new(0x0E00_0010, 0x0600_0010);
/// LDR/STR/LDRB/STRB: 01 I P U B W L Rn Rd offset
const A_FMT_SINGLE_TRANSFER: Format = Format::new(0x0C00_0000, 0x0400_0000);
/// LDM/STM: 100 P U S W L Rn Rlist
const A_FMT_BLOCK_TRANSFER: Format = Format::new(0x0E00_0000, 0x0800_0000);
/// B/BL: 101 L offset24
const A_FMT_BRANCH: Format = Format::new(0x0E00_0000, 0x0A00_0000);
/// SWI: 1111 comment24
const A_FMT_SWI: Format = Format::new(0x0F00_0000, 0x0F00_0000);

// ARM fields.

const A_COND: Field = Field::new(28, 4);
const A_RN: Field = Field::new(16, 4);
const A_RD: Field = Field::new(12, 4);
const A_RS: Field = Field::new(8, 4);
const A_RM: Field = Field::new(0, 4);
/// Data processing opcode.
const A_OPCODE: Field = Field::new(21, 4);
/// Shift by immediate: amount.
const A_SHIFT_AMOUNT: Field = Field::new(7, 5);
const A_SHIFT_TYPE: Field = Field::new(5, 2);
/// Rotated immediate.
const A_ROTATE: Field = Field::new(8, 4);
const A_IMM8: Field = Field::new(0, 8);
/// Single data transfer immediate offset.
const A_IMM12: Field = Field::new(0, 12);
/// Branch offset; SWI comment.
const A_IMM24: Field = Field::new(0, 24);
/// Halfword transfer immediate offset, split in two.
const A_HALF_IMM_HI: Field = Field::new(8, 4);
const A_HALF_IMM_LO: Field = Field::new(0, 4);
/// Halfword transfer S:H.
const A_SH: Field = Field::new(5, 2);
/// MSR field mask (f, s, x, c).
const A_PSR_FIELDS: Field = Field::new(16, 4);
/// Bits that should be one in MRS (19–16) and MSR (15–12); the encoder sets them.
const A_MRS_SBO: Field = Field::new(16, 4);
const A_MSR_SBO: Field = Field::new(12, 4);
const A_REGISTER_LIST: Field = Field::new(0, 16);

/// I: immediate operand (data processing, MSR) / register offset (single transfer).
const A_BIT_25: Field = Field::bit(25);
/// P: pre-index; L: link (branch).
const A_BIT_24: Field = Field::bit(24);
/// U: up / add offset; long multiply: signed.
const A_BIT_23: Field = Field::bit(23);
/// B: byte; R: SPSR (MRS/MSR); S: PSR/user (block transfer); I: immediate (halfword); signed (long multiply).
const A_BIT_22: Field = Field::bit(22);
/// W: writeback; A: accumulate (multiply).
const A_BIT_21: Field = Field::bit(21);
/// S: set flags; L: load.
const A_BIT_20: Field = Field::bit(20);
/// Data processing: shift amount comes from Rs.
const A_BIT_4: Field = Field::bit(4);

const ALU_OPS: [AluOp; 16] = {
    use AluOp::*;
    [And, Eor, Sub, Rsb, Add, Adc, Sbc, Rsc, Tst, Teq, Cmp, Cmn, Orr, Mov, Bic, Mvn]
};
/// Indexed by S:H - 1 (S:H = 00 is not a halfword transfer).
const HALFWORD_KINDS: [HalfwordKind; 3] =
    [HalfwordKind::UnsignedHalfword, HalfwordKind::SignedByte, HalfwordKind::SignedHalfword];

fn get_reg(field: Field, op: u32) -> Reg {
    Reg::from_index(field.get(op))
}

fn put_reg(field: Field, reg: Reg) -> u32 {
    field.put(reg as u32)
}

fn psr_kind(op: u32) -> PsrKind {
    if A_BIT_22.flag(op) { PsrKind::Spsr } else { PsrKind::Cpsr }
}

fn rotated_immediate(op: u32) -> RotatedImmediate {
    RotatedImmediate { value: A_IMM8.get(op) as u8, rotate: A_ROTATE.get(op) as u8 }
}

fn put_rotated_immediate(imm: RotatedImmediate) -> u32 {
    A_ROTATE.put(imm.rotate as u32) | A_IMM8.put(imm.value as u32)
}

fn indexing(op: u32) -> Indexing {
    Indexing { pre_index: A_BIT_24.flag(op), up: A_BIT_23.flag(op), writeback: A_BIT_21.flag(op) }
}

fn put_indexing(indexing: Indexing) -> u32 {
    A_BIT_24.put_flag(indexing.pre_index) | A_BIT_23.put_flag(indexing.up) | A_BIT_21.put_flag(indexing.writeback)
}

/// Decode a 32-bit ARM opcode. Never fails: unrecognized encodings become
/// `ArmInstruction::Undefined`.
pub fn decode_arm(op: u32) -> ArmInstruction {
    use ArmInstruction::*;
    let cond = CONDITIONS[A_COND.get(op) as usize];
    let (rn, rd, rs, rm) = (get_reg(A_RN, op), get_reg(A_RD, op), get_reg(A_RS, op), get_reg(A_RM, op));

    if A_FMT_BRANCH_EXCHANGE.matches(op) {
        BranchExchange { cond, rm }
    } else if A_FMT_MULTIPLY.matches(op) {
        // Rd and Rn are at 16 and 12 here, the reverse of most classes.
        Multiply { cond, accumulate: A_BIT_21.flag(op), set_flags: A_BIT_20.flag(op), rd: rn, rn: rd, rs, rm }
    } else if A_FMT_MULTIPLY_LONG.matches(op) {
        MultiplyLong {
            cond,
            signed: A_BIT_22.flag(op),
            accumulate: A_BIT_21.flag(op),
            set_flags: A_BIT_20.flag(op),
            rd_hi: rn,
            rd_lo: rd,
            rs,
            rm,
        }
    } else if A_FMT_SWAP.matches(op) {
        Swap { cond, byte: A_BIT_22.flag(op), rn, rd, rm }
    } else if A_FMT_HALFWORD_TRANSFER.matches(op) {
        match A_SH.get(op) {
            0 => Undefined { cond, opcode: op }, // extension space not used by ARMv4T
            sh => HalfwordTransfer {
                cond,
                load: A_BIT_20.flag(op),
                kind: HALFWORD_KINDS[sh as usize - 1],
                indexing: indexing(op),
                rn,
                rd,
                offset: if A_BIT_22.flag(op) {
                    HalfwordOffset::Immediate(((A_HALF_IMM_HI.get(op) << 4) | A_HALF_IMM_LO.get(op)) as u8)
                } else {
                    HalfwordOffset::Register(rm) // bits 11–8 should be zero; ignored
                },
            },
        }
    } else if A_FMT_MRS.matches(op) {
        Mrs { cond, psr: psr_kind(op), rd }
    } else if A_FMT_MSR_REGISTER.matches(op) {
        Msr { cond, psr: psr_kind(op), field_mask: A_PSR_FIELDS.get(op) as u8, operand: MsrOperand::Register(rm) }
    } else if A_FMT_MSR_IMMEDIATE.matches(op) {
        Msr {
            cond,
            psr: psr_kind(op),
            field_mask: A_PSR_FIELDS.get(op) as u8,
            operand: MsrOperand::Immediate(rotated_immediate(op)),
        }
    } else if A_FMT_PSR_SPACE.matches(op) {
        Undefined { cond, opcode: op }
    } else if A_FMT_DATA_PROCESSING.matches(op) {
        let operand2 = if A_BIT_25.flag(op) {
            ShifterOperand::Immediate(rotated_immediate(op))
        } else {
            let amount = if A_BIT_4.flag(op) {
                ShiftAmount::Register(rs) // bit 7 is 0 here: bit 7 = 1 was the extension space
            } else {
                ShiftAmount::Immediate(A_SHIFT_AMOUNT.get(op) as u8)
            };
            ShifterOperand::Register { rm, shift: SHIFT_TYPES[A_SHIFT_TYPE.get(op) as usize], amount }
        };
        DataProcessing {
            cond,
            op: ALU_OPS[A_OPCODE.get(op) as usize],
            set_flags: A_BIT_20.flag(op),
            rn,
            rd,
            operand2,
        }
    } else if A_FMT_UNDEFINED.matches(op) {
        Undefined { cond, opcode: op }
    } else if A_FMT_SINGLE_TRANSFER.matches(op) {
        // Note the I bit is inverted relative to data processing: 1 means register offset.
        let offset = if A_BIT_25.flag(op) {
            TransferOffset::Register {
                rm,
                shift: SHIFT_TYPES[A_SHIFT_TYPE.get(op) as usize],
                amount: A_SHIFT_AMOUNT.get(op) as u8,
            }
        } else {
            TransferOffset::Immediate(A_IMM12.get(op) as u16)
        };
        SingleTransfer { cond, load: A_BIT_20.flag(op), byte: A_BIT_22.flag(op), indexing: indexing(op), rn, rd, offset }
    } else if A_FMT_BLOCK_TRANSFER.matches(op) {
        BlockTransfer {
            cond,
            load: A_BIT_20.flag(op),
            pre_index: A_BIT_24.flag(op),
            up: A_BIT_23.flag(op),
            psr_or_user: A_BIT_22.flag(op),
            writeback: A_BIT_21.flag(op),
            rn,
            registers: A_REGISTER_LIST.get(op) as u16,
        }
    } else if A_FMT_BRANCH.matches(op) {
        Branch { cond, link: A_BIT_24.flag(op), offset: sign_extend(A_IMM24.get(op), 24) * 4 }
    } else if A_FMT_SWI.matches(op) {
        Swi { cond, comment: A_IMM24.get(op) }
    } else {
        // Coprocessor data transfer / data operation / register transfer: no coprocessor.
        Undefined { cond, opcode: op }
    }
}

/// Encode an ARM instruction to its canonical 32-bit opcode. "Should be one" fields are
/// written as ones and "should be zero" fields as zeros.
///
/// Values with no encoding (e.g. a compare without S, which would be MRS/MSR space) are caught
/// by `debug_assert!`s.
pub fn encode_arm(instr: ArmInstruction) -> u32 {
    use ArmInstruction::*;
    let body = match instr {
        BranchExchange { rm, .. } => {
            A_FMT_BRANCH_EXCHANGE.pattern | A_BX_SBO.put(0xFFF) | put_reg(A_RM, rm)
        }
        Multiply { accumulate, set_flags, rd, rn, rs, rm, .. } => {
            A_FMT_MULTIPLY.pattern | A_BIT_21.put_flag(accumulate)
                | A_BIT_20.put_flag(set_flags) | put_reg(A_RN, rd) | put_reg(A_RD, rn)
                | put_reg(A_RS, rs) | put_reg(A_RM, rm)
        }
        MultiplyLong { signed, accumulate, set_flags, rd_hi, rd_lo, rs, rm, .. } => {
            A_FMT_MULTIPLY_LONG.pattern | A_BIT_22.put_flag(signed)
                | A_BIT_21.put_flag(accumulate) | A_BIT_20.put_flag(set_flags) | put_reg(A_RN, rd_hi)
                | put_reg(A_RD, rd_lo) | put_reg(A_RS, rs) | put_reg(A_RM, rm)
        }
        Swap { byte, rn, rd, rm, .. } => {
            A_FMT_SWAP.pattern | A_BIT_22.put_flag(byte)
                | put_reg(A_RN, rn) | put_reg(A_RD, rd) | put_reg(A_RM, rm)
        }
        HalfwordTransfer { load, kind, indexing, rn, rd, offset, .. } => {
            let offset = match offset {
                HalfwordOffset::Immediate(imm) => {
                    A_BIT_22.put_flag(true) | A_HALF_IMM_HI.put(imm as u32 >> 4) | A_HALF_IMM_LO.put(imm as u32 & 0xF)
                }
                HalfwordOffset::Register(rm) => put_reg(A_RM, rm),
            };
            A_FMT_HALFWORD_TRANSFER.pattern | put_indexing(indexing)
                | A_BIT_20.put_flag(load) | A_SH.put(kind as u32 + 1) | put_reg(A_RN, rn) | put_reg(A_RD, rd) | offset
        }
        Mrs { psr, rd, .. } => {
            A_FMT_MRS.pattern | A_BIT_22.put_flag(psr == PsrKind::Spsr)
                | A_MRS_SBO.put(0xF) | put_reg(A_RD, rd)
        }
        Msr { psr, field_mask, operand, .. } => {
            let (format, operand) = match operand {
                MsrOperand::Register(rm) => (A_FMT_MSR_REGISTER, put_reg(A_RM, rm)),
                MsrOperand::Immediate(imm) => (A_FMT_MSR_IMMEDIATE, put_rotated_immediate(imm)),
            };
            format.pattern | A_BIT_22.put_flag(psr == PsrKind::Spsr)
                | A_PSR_FIELDS.put(field_mask as u32) | A_MSR_SBO.put(0xF) | operand
        }
        DataProcessing { op, set_flags, rn, rd, operand2, .. } => {
            debug_assert!(
                set_flags || !matches!(op, AluOp::Tst | AluOp::Teq | AluOp::Cmp | AluOp::Cmn),
                "{op:?} without S is MRS/MSR space"
            );
            let operand2 = match operand2 {
                ShifterOperand::Immediate(imm) => A_BIT_25.put_flag(true) | put_rotated_immediate(imm),
                ShifterOperand::Register { rm, shift, amount } => {
                    let amount = match amount {
                        ShiftAmount::Immediate(n) => A_SHIFT_AMOUNT.put(n as u32),
                        ShiftAmount::Register(rs) => A_BIT_4.put_flag(true) | put_reg(A_RS, rs),
                    };
                    A_SHIFT_TYPE.put(shift as u32) | amount | put_reg(A_RM, rm)
                }
            };
            A_FMT_DATA_PROCESSING.pattern | A_OPCODE.put(op as u32)
                | A_BIT_20.put_flag(set_flags) | put_reg(A_RN, rn) | put_reg(A_RD, rd) | operand2
        }
        SingleTransfer { load, byte, indexing, rn, rd, offset, .. } => {
            let offset = match offset {
                TransferOffset::Immediate(imm) => A_IMM12.put(imm as u32),
                TransferOffset::Register { rm, shift, amount } => {
                    A_BIT_25.put_flag(true) | A_SHIFT_AMOUNT.put(amount as u32) | A_SHIFT_TYPE.put(shift as u32)
                        | put_reg(A_RM, rm)
                }
            };
            A_FMT_SINGLE_TRANSFER.pattern | put_indexing(indexing)
                | A_BIT_22.put_flag(byte) | A_BIT_20.put_flag(load) | put_reg(A_RN, rn) | put_reg(A_RD, rd) | offset
        }
        BlockTransfer { load, pre_index, up, psr_or_user, writeback, rn, registers, .. } => {
            A_FMT_BLOCK_TRANSFER.pattern | A_BIT_24.put_flag(pre_index)
                | A_BIT_23.put_flag(up) | A_BIT_22.put_flag(psr_or_user) | A_BIT_21.put_flag(writeback)
                | A_BIT_20.put_flag(load) | put_reg(A_RN, rn) | A_REGISTER_LIST.put(registers as u32)
        }
        Branch { link, offset, .. } => {
            A_FMT_BRANCH.pattern | A_BIT_24.put_flag(link) | signed_scaled(offset, 4, 24)
        }
        Swi { comment, .. } => A_FMT_SWI.pattern | A_IMM24.put(comment),
        Undefined { opcode, .. } => {
            debug_assert!(A_COND.get(opcode) == instr.cond() as u32, "Undefined cond doesn't match its opcode");
            opcode
        }
    };
    body | A_COND.put(instr.cond() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bit_and_bits() {
        assert!(bit(0b1000, 3));
        assert!(!bit(0b1000, 2));
        assert!(bit(0x8000_0000, 31));
        assert_eq!(bits(0b1101_0000, 7, 4), 0b1101);
        assert_eq!(bits(0xDEAD_BEEF, 31, 0), 0xDEAD_BEEF);
        assert_eq!(bits(0xDEAD_BEEF, 31, 28), 0xD);
        assert_eq!(bits(0xDEAD_BEEF, 0, 0), 1);
    }

    #[test]
    fn matches_bx() {
        // BX R3, condition AL
        assert!(matches(0xE12F_FF13, 0x0FFF_FFF0, 0x012F_FF10));
        // MOV R0, R1 is not BX
        assert!(!matches(0xE1A0_0001, 0x0FFF_FFF0, 0x012F_FF10));
    }

    #[test]
    fn sign_extension() {
        assert_eq!(sign_extend(0x00_0001, 24), 1);
        assert_eq!(sign_extend(0xFF_FFFF, 24), -1);
        assert_eq!(sign_extend(0x80_0000, 24), -0x80_0000);
        assert_eq!(sign_extend(0b0111, 4), 7);
        assert_eq!(sign_extend(0b1000, 4), -8);
        assert_eq!(sign_extend(0xFFFF_FFFF, 32), -1);
    }

    #[test]
    fn register_fields() {
        // ADD R1, R2, R3 (cond AL): Rn = R2 at bits 19–16, Rd = R1 at 15–12, Rm = R3 at 3–0
        let op = 0xE082_1003;
        assert_eq!(reg(op, 16), Reg::R2);
        assert_eq!(reg(op, 12), Reg::R1);
        assert_eq!(reg(op, 0), Reg::R3);
        assert_eq!(condition(op), 0b1110);
        // THUMB ADD R0, R1, R2 (format 2: 0001100 Rn Rs Rd): Rd bits 2–0, Rs 5–3, Rn 8–6
        let t = 0b0001_1000_1000_1000u32;
        assert_eq!(low_reg(t, 0), Reg::R0);
        assert_eq!(low_reg(t, 3), Reg::R1);
        assert_eq!(low_reg(t, 6), Reg::R2);
    }

    // -----------------------------------------------------------------------------------------
    // Brute-force round trips. For every opcode tested:
    //     decode(encode(decode(op))) == decode(op)
    // This holds for any opcode, including non-canonical ones with "don't care" bits set,
    // because those bits are already dropped by the first decode.
    // -----------------------------------------------------------------------------------------

    use crate::cpu::instruction::{ArmInstruction, ThumbInstruction};

    /// Deterministic xorshift32, so a failing opcode is reproducible.
    fn xorshift(state: &mut u32) -> u32 {
        *state ^= *state << 13;
        *state ^= *state >> 17;
        *state ^= *state << 5;
        *state
    }

    /// Whether `op` is in the ARM data-processing class rather than one of the classes that
    /// share its encoding space (bits 27–26 = 00).
    fn is_arm_data_processing(op: u32) -> bool {
        let immediate = bit(op, 25);
        let set_flags = bit(op, 20);
        let opcode = bits(op, 24, 21);
        let compare_opcode = (0b1000..=0b1011).contains(&opcode); // TST, TEQ, CMP, CMN
        bits(op, 27, 26) == 0b00
            // bits 7 and 4 both set with a register operand: multiply, swap, halfword transfer
            && !(!immediate && bit(op, 7) && bit(op, 4))
            // compare opcodes without S: MRS, MSR, BX
            && !(compare_opcode && !set_flags)
    }

    /// ARM class 1, data processing. Every combination of the class-determining bits
    /// (25–20 and 7–4) that is data processing, each with random values in all other bits
    /// (condition, registers, immediates, shift amounts).
    #[test]
    fn arm_data_processing_roundtrip() {
        let mut rng = 0xCAFE_F00D;
        let mut tested = 0;
        for class_bits in 0..(1u32 << 10) {
            let high = bits(class_bits, 9, 4); // -> bits 25–20
            let low = bits(class_bits, 3, 0); // -> bits 7–4
            for _ in 0..256 {
                let random = xorshift(&mut rng) & 0xF00F_FF0F; // keep bits 27–20 and 7–4 clear
                let op = random | (high << 20) | (low << 4);
                if !is_arm_data_processing(op) {
                    continue;
                }
                let instr = decode_arm(op);
                assert!(
                    matches!(instr, ArmInstruction::DataProcessing { .. }),
                    "{op:#010x} should be data processing, decoded as {instr:?}"
                );
                assert_eq!(decode_arm(encode_arm(instr)), instr, "{op:#010x} decoded as {instr:?}");
                tested += 1;
            }
        }
        assert!(tested > 100_000, "only {tested} opcodes tested");
    }

    /// THUMB format 1, move shifted register: all 6144 opcodes (bits 15–13 = 000, op != 11).
    /// The format has no "don't care" bits, so the encoding must also round-trip exactly.
    #[test]
    fn thumb_move_shifted_roundtrip_exhaustive() {
        for op in 0x0000..=0x17FFu16 {
            let instr = decode_thumb(op);
            assert!(
                matches!(instr, ThumbInstruction::MoveShifted { .. }),
                "{op:#06x} should be format 1, decoded as {instr:?}"
            );
            assert_eq!(decode_thumb(encode_thumb(instr)), instr, "{op:#06x} decoded as {instr:?}");
            assert_eq!(encode_thumb(instr), op, "{op:#06x} decoded as {instr:?}");
        }
    }

    /// Every THUMB opcode. Each must survive decode -> encode -> decode unchanged, and
    /// re-encode to exactly the original opcode, except the few with two encodings of the
    /// same instruction (listed below).
    #[test]
    fn thumb_roundtrip_exhaustive() {
        let mut not_exact = Vec::new();
        for op in 0..=u16::MAX {
            let instr = decode_thumb(op);
            let reencoded = encode_thumb(instr);
            assert_eq!(decode_thumb(reencoded), instr, "{op:#06x} decoded as {instr:?}");
            if reencoded != op {
                not_exact.push(op);
            }
        }
        // ADD SP, #-0 (S = 1, imm7 = 0) is the same instruction as ADD SP, #0.
        assert_eq!(not_exact, [0xB080], "opcodes that don't re-encode exactly");
    }

    /// Every ARM class: all 4096 combinations of the class-determining bits (27–20 and 7–4),
    /// each with random values in all other bits. Should-be-zero/one bits are dropped by
    /// decode, so only decode -> encode -> decode is required to be unchanged.
    #[test]
    fn arm_roundtrip_every_class() {
        let mut rng = 0x1234_5678;
        for class_bits in 0..(1u32 << 12) {
            for _ in 0..64 {
                let random = xorshift(&mut rng) & 0xF00F_FF0F;
                let op = random | (bits(class_bits, 11, 4) << 20) | (bits(class_bits, 3, 0) << 4);
                let instr = decode_arm(op);
                assert_eq!(decode_arm(encode_arm(instr)), instr, "{op:#010x} decoded as {instr:?}");
            }
        }
    }
}
