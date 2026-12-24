use super::unpredictable;

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    User,
    Fiq,
    Irq,
    Supervisor,
    Abort,
    Undefined,
    System,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reg{
    R0,
    R1,
    R2,
    R3,
    R4,
    R5,
    R6,
    R7,
    R8,
    R9,
    R10,
    R11,
    R12,
    SP,
    LR,
    PC,
    // Skipping CPSR and SPSR intentionally. They have wierd semantics
    // and get their own methods
}

impl Mode {
    /// Decode the mode from the CPSR/SPSR mode bits M[4:0].
    pub const fn from_bits(bits: u32) -> Option<Mode> {
        match bits & 0b11111 {
            0b10000 => Some(Mode::User),
            0b10001 => Some(Mode::Fiq),
            0b10010 => Some(Mode::Irq),
            0b10011 => Some(Mode::Supervisor),
            0b10111 => Some(Mode::Abort),
            0b11011 => Some(Mode::Undefined),
            0b11111 => Some(Mode::System),
            _ => None,
        }
    }

    /// The usual three-letter name: `usr`, `fiq`, `irq`, `svc`, `abt`, `und`, `sys`.
    pub const fn abbreviation(self) -> &'static str {
        match self {
            Mode::User => "usr",
            Mode::Fiq => "fiq",
            Mode::Irq => "irq",
            Mode::Supervisor => "svc",
            Mode::Abort => "abt",
            Mode::Undefined => "und",
            Mode::System => "sys",
        }
    }

    /// The M[4:0] encoding of this mode, for writing into the CPSR/SPSR.
    pub const fn bits(self) -> u32 {
        match self {
            Mode::User => 0b10000,
            Mode::Fiq => 0b10001,
            Mode::Irq => 0b10010,
            Mode::Supervisor => 0b10011,
            Mode::Abort => 0b10111,
            Mode::Undefined => 0b11011,
            Mode::System => 0b11111,
        }
    }
}

impl Reg {
    /// The assembly name: `r0`–`r12`, then `sp`, `lr`, `pc`.
    pub const fn name(self) -> &'static str {
        const NAMES: [&str; 16] = ["r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10", "r11", "r12", "sp", "lr", "pc"];
        NAMES[self as usize]
    }

    /// Convert a 4-bit register field from an instruction encoding (0 = R0 ... 15 = PC).
    pub const fn from_index(index: u32) -> Reg {
        match index & 0b1111 {
            0 => Reg::R0,
            1 => Reg::R1,
            2 => Reg::R2,
            3 => Reg::R3,
            4 => Reg::R4,
            5 => Reg::R5,
            6 => Reg::R6,
            7 => Reg::R7,
            8 => Reg::R8,
            9 => Reg::R9,
            10 => Reg::R10,
            11 => Reg::R11,
            12 => Reg::R12,
            13 => Reg::SP,
            14 => Reg::LR,
            _ => Reg::PC,
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct RegisterFile {
      base: [u32; 16],   // R0–R15 as seen by User/System
      fiq:  [u32; 7],    // R8_fiq–R14_fiq
      irq:  [u32; 2],    // R13_irq, R14_irq
      svc:  [u32; 2],
      abt:  [u32; 2],
      und:  [u32; 2],
      cpsr: u32,
      spsr: [u32; 5],    // fiq, irq, svc, abt, und
}

/// The ARM7TDMI's state right after a hardware reset: Supervisor mode, ARM state, IRQs and
/// FIQs masked, every other register zero (PC = 0, the reset vector at the start of the BIOS).
///
/// The hardware leaves the non-CPSR registers undefined after reset; choosing 0
impl Default for RegisterFile {
    fn default() -> Self {
        RegisterFile {
            base: [0; 16],
            fiq: [0; 7],
            irq: [0; 2],
            svc: [0; 2],
            abt: [0; 2],
            und: [0; 2],
            cpsr: super::psr::I.mask() | super::psr::F.mask() | Mode::Supervisor.bits(), // 0b1101_0011
            spsr: [0; 5],
        }
    }
}

/// The CPU's view of the register file. Banking is resolved by the implementation;
pub trait RegisterAccess {
    fn read(&self, reg: Reg, mode: Mode) -> u32;
    fn write(&mut self, reg: Reg, mode: Mode, data: u32);

    /// The CPSR is shared by all modes, so it takes no mode.
    fn cpsr(&self) -> u32;
    fn set_cpsr(&mut self, value: u32);

    /// SPSR of the given mode. USR/SYS have no SPSR: see `unpredictable`.
    fn spsr(&self, mode: Mode) -> u32;
    fn set_spsr(&mut self, mode: Mode, value: u32);
}


impl RegisterFile{
    // deal with non-status registers
    fn slot_mut(&mut self, reg: Reg, mode: Mode) -> &mut u32 {
      let r = reg as usize;
      match (mode, r) {
          (Mode::Fiq, 8..=14)  => &mut self.fiq[r - 8],
          (Mode::Irq, 13..=14) => &mut self.irq[r - 13],
          (Mode::Supervisor, 13..=14) => &mut self.svc[r - 13],
          (Mode::Abort, 13..=14) => &mut self.abt[r - 13],
          (Mode::Undefined, 13..=14) => &mut self.und[r - 13],
          _ => &mut self.base[r],
      }
    }

    fn slot(&self, reg: Reg, mode: Mode) -> & u32 {
      let r = reg as usize;
      match (mode, r) {
          (Mode::Fiq, 8..=14)  => &self.fiq[r - 8],
          (Mode::Irq, 13..=14) => &self.irq[r - 13],
          (Mode::Supervisor, 13..=14) => &self.svc[r - 13],
          (Mode::Abort, 13..=14) => &self.abt[r - 13],
          (Mode::Undefined, 13..=14) => &self.und[r - 13],
          _ => &self.base[r],
      }
    }

    /// Index into `spsr` for a mode, or `None` for USR/SYS, which have no SPSR.
    const fn spsr_index(mode: Mode) -> Option<usize> {
        match mode {
            Mode::Fiq => Some(0),
            Mode::Irq => Some(1),
            Mode::Supervisor => Some(2),
            Mode::Abort => Some(3),
            Mode::Undefined => Some(4),
            Mode::User | Mode::System => None,
        }
    }
}

impl RegisterAccess for RegisterFile {
    fn read(&self, reg: Reg, mode: Mode) -> u32 {
        *self.slot(reg, mode)
    }

    fn write(&mut self, reg: Reg, mode: Mode, data: u32) {
        *self.slot_mut(reg, mode) = data;
    }

    //cpsr/set_cpsr/spsr/set_spsr seperate from read/write because you probably want
    // the semantics from Psr struct instead of the raw value
    // Breaking it out forces you to think carefully before using these
    fn cpsr(&self) -> u32 {
        self.cpsr
    }

    fn set_cpsr(&mut self, value: u32) {
        self.cpsr = value;
    }

    fn spsr(&self, mode: Mode) -> u32 {
        match Self::spsr_index(mode) {
            Some(i) => self.spsr[i],
            None => unpredictable::spsr_read_without_spsr(mode),
        }
    }

    fn set_spsr(&mut self, mode: Mode, value: u32) {
        match Self::spsr_index(mode) {
            Some(i) => self.spsr[i] = value,
            None => unpredictable::spsr_write_without_spsr(mode, value),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    const ALL_MODES: [Mode; 7] = [
        Mode::User,
        Mode::Fiq,
        Mode::Irq,
        Mode::Supervisor,
        Mode::Abort,
        Mode::Undefined,
        Mode::System,
    ];

    /// Which physical register `(mode, reg)` refers to, written straight from the ARM7TDMI manual

    fn physical_register(mode: Mode, reg: Reg) -> (&'static str, u32) {
        let r = reg as u32;
        let bank = match (mode, r) {
            (_, 0..=7) | (_, 15) => "shared",
            (Mode::Fiq, 8..=14) => "fiq",
            (_, 8..=12) => "shared",
            (Mode::User | Mode::System, 13..=14) => "usr",
            (Mode::Irq, 13..=14) => "irq",
            (Mode::Supervisor, 13..=14) => "svc",
            (Mode::Abort, 13..=14) => "abt",
            (Mode::Undefined, 13..=14) => "und",
            _ => unreachable!("register index out of range: {r}"),
        };
        (bank, r)
    }

    /// A value unique to each (mode, register) pair.
    fn test_value(mode: Mode, reg: Reg) -> u32 {
        0xA500_0000 | (mode.bits() << 8) | reg as u32
    }

    #[test]
    fn single_write_reads_back_in_same_mode() {
        for mode in ALL_MODES {
            for i in 0..16 {
                let reg = Reg::from_index(i);
                let mut regs = RegisterFile::default();
                regs.write(reg, mode, test_value(mode, reg));
                assert_eq!(regs.read(reg, mode), test_value(mode, reg), "{mode:?} {reg:?}");
            }
        }
    }

    /// Write every (mode, register) pair, then read every pair back. Each read must return the
    /// last value written to the same physical register
    #[test]
    fn banking_matches_arm7tdmi_table() {
        let mut regs = RegisterFile::default();
        let mut expected: HashMap<(&str, u32), u32> = HashMap::new();

        for mode in ALL_MODES {
            for i in 0..16 {
                let reg = Reg::from_index(i);
                regs.write(reg, mode, test_value(mode, reg));
                expected.insert(physical_register(mode, reg), test_value(mode, reg));
            }
        }

        for mode in ALL_MODES {
            for i in 0..16 {
                let reg = Reg::from_index(i);
                assert_eq!(
                    regs.read(reg, mode),
                    expected[&physical_register(mode, reg)],
                    "{mode:?} {reg:?} reads the wrong physical register"
                );
            }
        }
    }

    /// Each exception mode has its own SPSR: writing all five, then reading them back, must
    /// return each mode's own value (no two modes share a slot).
    #[test]
    fn each_exception_mode_has_its_own_spsr() {
        const EXCEPTION_MODES: [Mode; 5] = [Mode::Fiq, Mode::Irq, Mode::Supervisor, Mode::Abort, Mode::Undefined];
        let mut regs = RegisterFile::default();

        for mode in EXCEPTION_MODES {
            regs.set_spsr(mode, 0x5A00_0000 | mode.bits());
        }
        for mode in EXCEPTION_MODES {
            assert_eq!(regs.spsr(mode), 0x5A00_0000 | mode.bits(), "{mode:?} SPSR");
        }
    }
}
