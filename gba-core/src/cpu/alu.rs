//! The ALU for data-processing instructions: result and N/Z/C/V for each `AluOp`.
//!
//! - Logical operations (AND, EOR, TST, TEQ, ORR, MOV, BIC, MVN): N and Z from the result,
//!   C = the barrel shifter's carry-out, V unchanged.
//! - Arithmetic operations (ADD, ADC, SUB, SBC, RSB, RSC, CMP, CMN): N and Z from the
//!   result, C = the adder's carry-out (for subtraction that means "no borrow"), V = signed
//!   overflow. All of them go through one add-with-carry, as in the hardware:
//!   `a - b` is `a + !b + 1`, `a - b - !C` is `a + !b + C`.

use super::instruction::AluOp;
use super::psr::Flags;

impl AluOp {
    /// Whether the operation writes Rd. TST, TEQ, CMP and CMN only set flags.
    pub const fn writes_result(self) -> bool {
        !matches!(self, AluOp::Tst | AluOp::Teq | AluOp::Cmp | AluOp::Cmn)
    }
}

/// `a + b + carry_in` as a 32-bit adder: the result, the carry out of bit 31, and signed
/// overflow.
pub fn add_with_carry(a: u32, b: u32, carry_in: bool) -> (u32, bool, bool) {
    let (partial, carry1) = a.overflowing_add(b);
    let (result, carry2) = partial.overflowing_add(carry_in as u32);
    let overflow = (!(a ^ b) & (a ^ result)) >> 31 != 0;
    (result, carry1 || carry2, overflow)
}

/// Run `op` on `a` (Rn) and `b` (the shifter operand). `shifter_carry` is the barrel shifter's
/// carry-out; `flags` are the current flags (ADC/SBC/RSC read C, logical operations keep V).
/// Returns the result (meaningless for TST/TEQ/CMP/CMN) and the flags it produces.
pub fn alu(op: AluOp, a: u32, b: u32, shifter_carry: bool, flags: Flags) -> (u32, Flags) {
    use AluOp::*;
    let logical = |value: u32| (value, Flags { n: value >> 31 != 0, z: value == 0, c: shifter_carry, v: flags.v });
    let arithmetic = |(value, c, v): (u32, bool, bool)| (value, Flags { n: value >> 31 != 0, z: value == 0, c, v });
    match op {
        And | Tst => logical(a & b),
        Eor | Teq => logical(a ^ b),
        Orr => logical(a | b),
        Mov => logical(b),
        Bic => logical(a & !b),
        Mvn => logical(!b),
        Add | Cmn => arithmetic(add_with_carry(a, b, false)),
        Adc => arithmetic(add_with_carry(a, b, flags.c)),
        Sub | Cmp => arithmetic(add_with_carry(a, !b, true)),
        Sbc => arithmetic(add_with_carry(a, !b, flags.c)),
        Rsb => arithmetic(add_with_carry(b, !a, true)),
        Rsc => arithmetic(add_with_carry(b, !a, flags.c)),
    }
}

#[cfg(test)]
mod tests;
