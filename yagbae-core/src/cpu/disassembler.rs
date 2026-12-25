//! Disassembly: an opcode as assembly text, for traces and debuggers.
//!
//! Syntax is UAL, as GNU `as` (`.syntax unified`) accepts it.
//! Validated by reassembling the output with `as` and comparing bits (see the tests).
//!
//! The instruction's address resolves what's PC-relative: branch targets are printed as
//! absolute addresses, and PC-relative loads get the address they read as a comment (`@`, so
//! the line still assembles). Information the syntax can't express (a nonzero should-be-zero
//! field) is also given as a comment.

use super::decoder::{decode_arm, decode_thumb};
use super::instruction::*;
use super::registers::Reg;
use crate::bits::one_positions;

/// The instruction `opcode`, at `address`, in ARM or THUMB state, as one line of assembly.
pub fn disassemble(address: u32, opcode: u32, thumb: bool) -> String {
    if thumb { thumb_text(address, opcode as u16) } else { arm_text(address, opcode) }
}

// ---------------------------------------------------------------------------------------------
// ARM
// ---------------------------------------------------------------------------------------------

fn arm_text(address: u32, opcode: u32) -> String {
    use ArmInstruction as A;
    let instruction = decode_arm(opcode);
    let c = instruction.cond().suffix();
    match instruction {
        A::DataProcessing(_, i) => data_processing(i, c),
        A::Mrs(_, i) => format!("mrs{c} {}, {}", i.rd.name(), i.psr.name()),
        A::Msr(_, i) => {
            let operand = match i.operand {
                MsrOperand::Immediate(imm) => immediate(imm.rotated()),
                MsrOperand::Register(rm) => rm.name().to_string(),
            };
            format!("msr{c} {}_{}, {operand}", i.psr.name(), msr_fields(i.field_mask))
        }
        A::Multiply(_, i) => {
            let s = if i.set_flags { "s" } else { "" };
            let (rd, rm, rs) = (i.rd.name(), i.rm.name(), i.rs.name());
            if i.accumulate {
                format!("mla{s}{c} {rd}, {rm}, {rs}, {}", i.rn.name())
            } else {
                // MUL has no Rn; a nonzero field (should be zero) is shown as a comment.
                let comment = if i.rn != Reg::R0 { format!("  @ rn field = {}", i.rn.name()) } else { String::new() };
                format!("mul{s}{c} {rd}, {rm}, {rs}{comment}")
            }
        }
        A::MultiplyLong(_, i) => {
            let sign = if i.signed { "s" } else { "u" };
            let op = if i.accumulate { "mlal" } else { "mull" };
            let s = if i.set_flags { "s" } else { "" };
            format!("{sign}{op}{s}{c} {}, {}, {}, {}", i.rd_lo.name(), i.rd_hi.name(), i.rm.name(), i.rs.name())
        }
        A::Swap(_, i) => {
            let b = if i.byte { "b" } else { "" };
            format!("swp{b}{c} {}, {}, [{}]", i.rd.name(), i.rm.name(), i.rn.name())
        }
        A::BranchExchange(_, i) => format!("bx{c} {}", i.rm.name()),
        A::HalfwordTransfer(_, i) => {
            let name = match (i.load, i.kind) {
                (true, HalfwordKind::UnsignedHalfword) => "ldrh",
                (true, HalfwordKind::SignedByte) => "ldrsb",
                (true, HalfwordKind::SignedHalfword) => "ldrsh",
                (false, HalfwordKind::UnsignedHalfword) => "strh",
                // A store with a signed kind has no mnemonic (unpredictable).
                (false, _) => return format!(".word {opcode:#010x}  @ store with a signed kind"),
            };
            let offset = Offset::from(i.offset);
            // Post-indexing always writes back; W set as well is unpredictable, and has no syntax.
            let comment = if !i.indexing.pre_index && i.indexing.writeback {
                "  @ W bit set (post-indexed)".to_string()
            } else {
                pc_relative(address, i.rn, i.indexing, &offset)
            };
            format!("{name}{c} {}, {}{comment}", i.rd.name(), address_mode(i.rn, i.indexing, &offset))
        }
        A::SingleTransfer(_, i) => {
            let name = if i.load { "ldr" } else { "str" };
            let b = if i.byte { "b" } else { "" };
            // Post-indexed with W set: the User-mode variant (LDRT / STRT).
            let user = !i.indexing.pre_index && i.indexing.writeback;
            let t = if user { "t" } else { "" };
            let offset = Offset::from(i.offset);
            let comment = pc_relative(address, i.rn, i.indexing, &offset);
            format!("{name}{b}{t}{c} {}, {}{comment}", i.rd.name(), address_mode(i.rn, i.indexing, &offset))
        }
        A::BlockTransfer(_, i) => {
            let name = if i.load { "ldm" } else { "stm" };
            let mode = match (i.pre_index, i.up) {
                (false, true) => "ia",
                (true, true) => "ib",
                (false, false) => "da",
                (true, false) => "db",
            };
            let bang = if i.writeback { "!" } else { "" };
            let caret = if i.psr_or_user { "^" } else { "" };
            format!("{name}{mode}{c} {}{bang}, {}{caret}", i.rn.name(), register_list(i.registers))
        }
        A::Branch(_, i) => {
            let l = if i.link { "l" } else { "" };
            let target = address.wrapping_add(8).wrapping_add(i.offset as u32);
            format!("b{l}{c} {target:#x}")
        }
        A::Swi(_, i) => swi(c, i.comment, i.comment >> 16),
        A::Undefined(..) => format!(".word {opcode:#010x}"),
    }
}

/// `swi` text, with the BIOS call named when it's one the GBA has. `comment` is the raw field as
/// disassembled; `number` is the function number the BIOS reads (`bits 23-16` in ARM state, the
/// whole byte in THUMB).
fn swi(c: &str, comment: u32, number: u32) -> String {
    match swi_name(number) {
        Some(name) => format!("swi{c} {comment:#x}  @ {name}"),
        None => format!("swi{c} {comment:#x}"),
    }
}

/// The name of GBA SWI `number` (`0x00`-`0x2A`), or `None` for the invalid ones (`2Bh` and up
/// crash to garbage addresses). GBATEK, "BIOS Function Summary", GBA column.
fn swi_name(number: u32) -> Option<&'static str> {
    Some(match number {
        0x00 => "SoftReset",
        0x01 => "RegisterRamReset",
        0x02 => "Halt",
        0x03 => "Stop",
        0x04 => "IntrWait",
        0x05 => "VBlankIntrWait",
        0x06 => "Div",
        0x07 => "DivArm",
        0x08 => "Sqrt",
        0x09 => "ArcTan",
        0x0A => "ArcTan2",
        0x0B => "CpuSet",
        0x0C => "CpuFastSet",
        0x0D => "GetBiosChecksum",
        0x0E => "BgAffineSet",
        0x0F => "ObjAffineSet",
        0x10 => "BitUnPack",
        0x11 => "LZ77UnCompWram",
        0x12 => "LZ77UnCompVram",
        0x13 => "HuffUnComp",
        0x14 => "RLUnCompWram",
        0x15 => "RLUnCompVram",
        0x16 => "Diff8bitUnFilterWram",
        0x17 => "Diff8bitUnFilterVram",
        0x18 => "Diff16bitUnFilter",
        0x19 => "SoundBias",
        0x1A => "SoundDriverInit",
        0x1B => "SoundDriverMode",
        0x1C => "SoundDriverMain",
        0x1D => "SoundDriverVSync",
        0x1E => "SoundChannelClear",
        0x1F => "MidiKey2Freq",
        0x20 => "SoundWhatever0",
        0x21 => "SoundWhatever1",
        0x22 => "SoundWhatever2",
        0x23 => "SoundWhatever3",
        0x24 => "SoundWhatever4",
        0x25 => "MultiBoot",
        0x26 => "HardReset",
        0x27 => "CustomHalt",
        0x28 => "SoundDriverVSyncOff",
        0x29 => "SoundDriverVSyncOn",
        0x2A => "SoundGetJumpList",
        _ => return None,
    })
}

fn data_processing(i: DataProcessing, c: &str) -> String {
    use AluOp::*;
    let name = i.op.name();
    let operand2 = match i.operand2 {
        ShifterOperand::Immediate(imm) => immediate(imm.rotated()),
        ShifterOperand::Register { rm, shift, amount: ShiftAmount::Immediate(n) } => shifted_by_immediate(rm, shift, n),
        ShifterOperand::Register { rm, shift, amount: ShiftAmount::Register(rs) } => format!("{}, {} {}", rm.name(), shift.name(), rs.name()),
    };
    let (rd, rn) = (i.rd.name(), i.rn.name());
    match i.op {
        // Compares always set flags (the S bit is what makes them compares), and have no Rd. A
        // nonzero Rd field can't be written in the syntax; with Rd = PC it even matters (CPSR =
        // SPSR, see `unpredictable::compare_with_pc_destination`), so it's given as a comment.
        Tst | Teq | Cmp | Cmn => {
            let comment = if i.rd != Reg::R0 { format!("  @ rd field = {rd}") } else { String::new() };
            format!("{name}{c} {rn}, {operand2}{comment}")
        }
        // MOV and MVN have no Rn.
        Mov | Mvn => {
            let s = if i.set_flags { "s" } else { "" };
            let comment = if i.rn != Reg::R0 { format!("  @ rn field = {rn}") } else { String::new() };
            format!("{name}{s}{c} {rd}, {operand2}{comment}")
        }
        _ => {
            let s = if i.set_flags { "s" } else { "" };
            format!("{name}{s}{c} {rd}, {rn}, {operand2}")
        }
    }
}

/// `rm`, shifted by an immediate amount. Amount 0 means: no shift (LSL), 32 (LSR, ASR), RRX
/// (ROR).
fn shifted_by_immediate(rm: Reg, shift: ShiftType, amount: u8) -> String {
    let rm = rm.name();
    match (shift, amount) {
        (ShiftType::Lsl, 0) => rm.to_string(),
        (ShiftType::Ror, 0) => format!("{rm}, rrx"),
        (ShiftType::Lsr | ShiftType::Asr, 0) => format!("{rm}, {} #32", shift.name()),
        _ => format!("{rm}, {} #{amount}", shift.name()),
    }
}

/// A load/store offset, before its sign (which comes from the U bit): what formatting an
/// address needs from either instruction class's offset type, so `address_mode` and
/// `pc_relative` are written once for both.
enum Offset {
    Immediate(u32),
    /// The register operand, already formatted (with its shift, if any).
    Register(String),
}

/// LDR / STR / LDRB / STRB: 12-bit immediate, or a register shifted by an immediate.
impl From<TransferOffset> for Offset {
    fn from(offset: TransferOffset) -> Offset {
        match offset {
            TransferOffset::Immediate(imm) => Offset::Immediate(imm as u32),
            TransferOffset::Register { rm, shift, amount } => Offset::Register(shifted_by_immediate(rm, shift, amount)),
        }
    }
}

/// LDRH / STRH / LDRSB / LDRSH: 8-bit immediate, or an unshifted register.
impl From<HalfwordOffset> for Offset {
    fn from(offset: HalfwordOffset) -> Offset {
        match offset {
            HalfwordOffset::Immediate(imm) => Offset::Immediate(imm as u32),
            HalfwordOffset::Register(rm) => Offset::Register(rm.name().to_string()),
        }
    }
}

/// `[rn, #±imm]`, `[rn, ±rm]!`, `[rn], #±imm`, ... `[rn]` alone for a zero offset added, with
/// no writeback.
fn address_mode(rn: Reg, indexing: Indexing, offset: &Offset) -> String {
    let rn = rn.name();
    let sign = if indexing.up { "" } else { "-" };
    let offset = match offset {
        Offset::Immediate(0) if indexing.up && indexing.pre_index && !indexing.writeback => return format!("[{rn}]"),
        Offset::Immediate(imm) => format!("#{sign}{}", hex(*imm)),
        Offset::Register(rm) => format!("{sign}{rm}"),
    };
    if indexing.pre_index {
        let bang = if indexing.writeback { "!" } else { "" };
        format!("[{rn}, {offset}]{bang}")
    } else {
        format!("[{rn}], {offset}")
    }
}

/// For a load/store at a fixed offset from PC: the address it accesses, as a comment.
fn pc_relative(address: u32, rn: Reg, indexing: Indexing, offset: &Offset) -> String {
    match offset {
        Offset::Immediate(imm) if rn == Reg::PC && indexing.pre_index && !indexing.writeback => {
            let pc = address.wrapping_add(8);
            let target = if indexing.up { pc.wrapping_add(*imm) } else { pc.wrapping_sub(*imm) };
            format!("  @ {target:#010x}")
        }
        _ => String::new(),
    }
}

/// MSR's field mask (f, s, x, c from bit 3 down) as the suffix after `cpsr_` / `spsr_`.
fn msr_fields(mask: u8) -> String {
    [(8, 'f'), (4, 's'), (2, 'x'), (1, 'c')].into_iter().filter(|&(bit, _)| mask & bit != 0).map(|(_, name)| name).collect()
}

// ---------------------------------------------------------------------------------------------
// THUMB
// ---------------------------------------------------------------------------------------------

fn thumb_text(address: u32, opcode: u16) -> String {
    use ThumbInstruction as T;
    // PC as THUMB instructions read it: this instruction + 4.
    let pc = address.wrapping_add(4);
    match decode_thumb(opcode) {
        T::MoveShifted { op, amount, rs, rd } => match (op, amount) {
            (ShiftType::Lsl, 0) => format!("movs {}, {}", rd.name(), rs.name()),
            (_, 0) => format!("{}s {}, {}, #32", op.name(), rd.name(), rs.name()),
            _ => format!("{}s {}, {}, #{amount}", op.name(), rd.name(), rs.name()),
        },
        T::AddSubtract { subtract, operand, rs, rd } => {
            let name = if subtract { "subs" } else { "adds" };
            let operand = match operand {
                ThumbAddSubOperand::Register(rn) => rn.name().to_string(),
                ThumbAddSubOperand::Immediate(imm) => immediate(imm as u32),
            };
            format!("{name} {}, {}, {operand}", rd.name(), rs.name())
        }
        T::Immediate { op, rd, imm } => {
            let s = flags_suffix(op == ThumbImmediateOp::Cmp);
            format!("{}{s} {}, {}", op.name(), rd.name(), immediate(imm as u32))
        }
        T::Alu { op, rs, rd } => {
            use ThumbAluOp::*;
            let name = [op.name(), flags_suffix(matches!(op, Tst | Cmp | Cmn))].concat();
            // MUL is Rd = Rs * Rd: UAL names Rd twice.
            if op == Mul { format!("{name} {}, {}, {}", rd.name(), rs.name(), rd.name()) } else { format!("{name} {}, {}", rd.name(), rs.name()) }
        }
        T::HiRegister { op, rs, rd } => match op {
            ThumbHiRegisterOp::Add => format!("add {}, {}", rd.name(), rs.name()),
            ThumbHiRegisterOp::Cmp => format!("cmp {}, {}", rd.name(), rs.name()),
            ThumbHiRegisterOp::Mov => format!("mov {}, {}", rd.name(), rs.name()),
            // BX has no Rd; a nonzero field (should be zero) is shown as a comment.
            ThumbHiRegisterOp::Bx if rd != Reg::R0 => format!("bx {}  @ rd field = {}", rs.name(), rd.name()),
            ThumbHiRegisterOp::Bx => format!("bx {}", rs.name()),
        },
        T::PcRelativeLoad { rd, offset } => {
            let target = (pc & !2).wrapping_add(offset as u32);
            format!("ldr {}, [pc, #{}]  @ {target:#010x}", rd.name(), hex(offset as u32))
        }
        T::LoadStoreRegister { load, byte, ro, rb, rd } => {
            let name = if load { "ldr" } else { "str" };
            let b = if byte { "b" } else { "" };
            format!("{name}{b} {}, [{}, {}]", rd.name(), rb.name(), ro.name())
        }
        T::LoadStoreSigned { op, ro, rb, rd } => format!("{} {}, [{}, {}]", op.name(), rd.name(), rb.name(), ro.name()),
        T::LoadStoreImmediate { load, byte, offset, rb, rd } => {
            let name = if load { "ldr" } else { "str" };
            let b = if byte { "b" } else { "" };
            format!("{name}{b} {}, {}", rd.name(), thumb_offset(rb, offset as u32))
        }
        T::LoadStoreHalfword { load, offset, rb, rd } => {
            let name = if load { "ldrh" } else { "strh" };
            format!("{name} {}, {}", rd.name(), thumb_offset(rb, offset as u32))
        }
        T::SpRelative { load, rd, offset } => {
            let name = if load { "ldr" } else { "str" };
            format!("{name} {}, {}", rd.name(), thumb_offset(Reg::SP, offset as u32))
        }
        T::LoadAddress { from_sp, rd, offset } => {
            if from_sp {
                format!("add {}, sp, #{}", rd.name(), hex(offset as u32))
            } else {
                let target = (pc & !2).wrapping_add(offset as u32);
                format!("add {}, pc, #{}  @ {target:#010x}", rd.name(), hex(offset as u32))
            }
        }
        T::AdjustSp { offset } => {
            if offset >= 0 {
                format!("add sp, #{}", hex(offset as u32))
            } else {
                format!("sub sp, #{}", hex(offset.unsigned_abs() as u32))
            }
        }
        T::PushPop { pop, include_lr_pc, registers } => {
            let mut list = registers as u16;
            if include_lr_pc {
                list |= if pop { 1 << 15 } else { 1 << 14 };
            }
            format!("{} {}", if pop { "pop" } else { "push" }, register_list(list))
        }
        T::MultipleTransfer { load, rb, registers } => {
            // A load with Rb in the list doesn't write back, and UAL then has no `!`.
            let bang = if load && registers & (1 << (rb as u8)) != 0 { "" } else { "!" };
            format!("{}ia {}{bang}, {}", if load { "ldm" } else { "stm" }, rb.name(), register_list(registers as u16))
        }
        T::ConditionalBranch { cond: condition, offset } => {
            format!("b{} {:#x}", condition.suffix(), pc.wrapping_add(offset as i32 as u32))
        }
        T::Swi { comment } => swi("", comment as u32, comment as u32),
        T::Branch { offset } => format!("b {:#x}", pc.wrapping_add(offset as i32 as u32)),
        // BL is two instructions; each half is shown for what it does on its own.
        T::LongBranchLink { second_half: false, offset } => format!("bl (1/2): lr = pc + {offset:#x}"),
        T::LongBranchLink { second_half: true, offset } => format!("bl (2/2): pc = lr + {offset:#x}"),
        T::Undefined { opcode } => format!(".short {opcode:#06x}"),
    }
}

/// THUMB's low-register data operations always set the flags, which UAL marks with an `s`
/// suffix (`ands`, `movs`), except on compares: they only set flags, so it's implied (`cmp`).
fn flags_suffix(compare: bool) -> &'static str {
    if compare { "" } else { "s" }
}

/// `[rb, #offset]`, or `[rb]` for 0.
fn thumb_offset(rb: Reg, offset: u32) -> String {
    if offset == 0 { format!("[{}]", rb.name()) } else { format!("[{}, #{}]", rb.name(), hex(offset)) }
}

// ---------------------------------------------------------------------------------------------
// Shared
// ---------------------------------------------------------------------------------------------

/// `{r0, r4, lr}`: bit n set = Rn listed.
fn register_list(registers: u16) -> String {
    let names: Vec<&str> = one_positions(registers as u32).map(|n| Reg::from_index(n).name()).collect();
    ["{", &names.join(", "), "}"].concat()
}

/// `#n`, in hex unless it's a single digit.
fn immediate(value: u32) -> String {
    format!("#{}", hex(value))
}

fn hex(value: u32) -> String {
    if value < 10 { value.to_string() } else { format!("{value:#x}") }
}

#[cfg(test)]
mod tests;
