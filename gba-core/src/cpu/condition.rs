//! Condition evaluation: whether an instruction's condition passes for the current flags.

use super::instruction::Condition;
use super::psr::Psr;

impl Psr {
    /// Whether `cond` passes with these flags.
    ///
    pub fn satisfies(&self, cond: Condition) -> bool {
        let code = cond as u32;
        let base = match code >> 1 {
            0b000 => self.z,                          // EQ / NE
            0b001 => self.c,                          // CS / CC
            0b010 => self.n,                          // MI / PL
            0b011 => self.v,                          // VS / VC
            0b100 => self.c && !self.z,               // HI / LS
            0b101 => self.n == self.v,                // GE / LT
            0b110 => !self.z && self.n == self.v,     // GT / LE
            _ => true,                                // AL / NV
        };
        base != (code & 1 == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Condition::*;

    /// The ARM7TDMI manual's condition table, one row per condition
    fn manual_table(cond: Condition, n: bool, z: bool, c: bool, v: bool) -> bool {
        match cond {
            Eq => z,
            Ne => !z,
            Cs => c,
            Cc => !c,
            Mi => n,
            Pl => !n,
            Vs => v,
            Vc => !v,
            Hi => c && !z,
            Ls => !c || z,
            Ge => n == v,
            Lt => n != v,
            Gt => !z && n == v,
            Le => z || n != v,
            Al => true,
            Nv => false,
        }
    }

    /// All 16 conditions x all 16 flag combinations.
    #[test]
    fn every_condition_against_every_flag_combination() {
        let conditions = [Eq, Ne, Cs, Cc, Mi, Pl, Vs, Vc, Hi, Ls, Ge, Lt, Gt, Le, Al, Nv];
        for cond in conditions {
            for flags in 0..16u32 {
                let (n, z, c, v) = (flags & 8 != 0, flags & 4 != 0, flags & 2 != 0, flags & 1 != 0);
                let mut psr = Psr::default();
                (psr.n, psr.z, psr.c, psr.v) = (n, z, c, v);
                assert_eq!(
                    psr.satisfies(cond),
                    manual_table(cond, n, z, c, v),
                    "{cond:?} with N={n} Z={z} C={c} V={v}"
                );
            }
        }
    }

    /// The `as u32` in `satisfies` relies on `Condition` declaring its variants in encoding
    /// order (EQ = 0b0000 ... NV = 0b1111).
    #[test]
    fn condition_variants_are_in_encoding_order() {
        let conditions = [Eq, Ne, Cs, Cc, Mi, Pl, Vs, Vc, Hi, Ls, Ge, Lt, Gt, Le, Al, Nv];
        for (code, cond) in conditions.into_iter().enumerate() {
            assert_eq!(cond as usize, code, "{cond:?}");
        }
    }
}
