//! Executing ARM multiplies: MUL, MLA, UMULL, SMULL, UMLAL, SMLAL.
//!
//! - MUL: Rd = Rm * Rs (low 32 bits). MLA: Rd = Rm * Rs + Rn.
//! - (U|S)MULL: RdHi:RdLo = Rm * Rs (64-bit). (U|S)MLAL: RdHi:RdLo += Rm * Rs.
//! - With S: N and Z from the result (bit 31 / bit 63, and zero over 32 / 64 bits). C and V
//!   are architecturally meaningless on ARMv4; they are left unchanged here bc need empirical
//!   evidence .
//!
//! Timing: the multiplier stops early depending on Rs (`multiplier_cycles`); MUL takes m
//! internal cycles, MLA and MULL m + 1, MLAL m + 2. The next fetch stays sequential.

use super::registers::Reg;
use super::CPU;
use crate::bus::Bus;

/// m: how many 8-bit steps the ARM7TDMI's multiplier needs for multiplier `rs`. It stops once
/// the remaining upper bytes of Rs are all zeros (or, for signed multiplies, all ones):
/// m = 1 if Rs[31:8] are all the same, 2 if Rs[31:16] are, 3 if Rs[31:24] are, else 4.
/// UMULL/UMLAL are unsigned, so only all zeros count for them.
pub fn multiplier_cycles(rs: u32, signed: bool) -> u32 {
    let leading = if signed { rs.leading_zeros().max(rs.leading_ones()) } else { rs.leading_zeros() };
    match leading {
        24..=32 => 1,
        16..=23 => 2,
        8..=15 => 3,
        _ => 4,
    }
}

impl CPU {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn execute_multiply<B: Bus>(
        &mut self,
        bus: &mut B,
        accumulate: bool,
        set_flags: bool,
        rd: Reg,
        rn: Reg,
        rs: Reg,
        rm: Reg,
    ) {
        let multiplier = self.read_reg(rs);
        let mut result = self.read_reg(rm).wrapping_mul(multiplier);
        if accumulate {
            result = result.wrapping_add(self.read_reg(rn));
        }
        // MUL and MLA count as signed for the early termination (all ones counts).
        let m = multiplier_cycles(multiplier, true);
        let cycles = if accumulate { m + 1 } else { m };
        bus.internal_cycles(cycles);

        self.write_reg(rd, result);
        if set_flags {
            self.set_nz(result >> 31 != 0, result == 0);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn execute_multiply_long<B: Bus>(
        &mut self,
        bus: &mut B,
        signed: bool,
        accumulate: bool,
        set_flags: bool,
        rd_hi: Reg,
        rd_lo: Reg,
        rs: Reg,
        rm: Reg,
    ) {
        let (a, b) = (self.read_reg(rm), self.read_reg(rs));
        // Widen to 64 bits first (sign-extending for signed); the product then always fits.
        let product = if signed {
            (i64::from(a.cast_signed()) * i64::from(b.cast_signed())).cast_unsigned()
        } else {
            u64::from(a) * u64::from(b)
        };
        let result = if accumulate {
            let old = ((self.read_reg(rd_hi) as u64) << 32) | self.read_reg(rd_lo) as u64;
            product.wrapping_add(old)
        } else {
            product
        };
        let m = multiplier_cycles(b, signed);
        let cycles = if accumulate { m + 2 } else { m + 1 };
        bus.internal_cycles(cycles);

        self.write_reg(rd_lo, result as u32);
        self.write_reg(rd_hi, (result >> 32) as u32);
        if set_flags {
            self.set_nz(result >> 63 != 0, result == 0);
        }
    }

    /// Set N and Z, leaving C and V unchanged.
    fn set_nz(&mut self, n: bool, z: bool) {
        let mut psr = self.status_register();
        psr.flags.n = n;
        psr.flags.z = z;
        self.set_status_register(psr);
    }
}

#[cfg(test)]
mod tests;
