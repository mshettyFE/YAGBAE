//! ARM7TDMI exception table: for each exception, the mode it enters, its vector address,
//! the link register value it saves, and which interrupts it masks.
//!
//! The table is complete; the GBA takes only some of these — no MMU (so no aborts), FIQ
//! hardwired off (`interrupts.md`), and Reset is `CPU::reset` — hence the `#[allow]`.
//!

use super::registers::Mode;

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exception {
    Reset,
    Undefined,
    Swi,
    PrefetchAbort,
    DataAbort,
    Irq,
    Fiq,
}

impl Exception {
    /// Every exception, highest priority first (deals with ties).
    #[allow(dead_code)]
    pub const BY_PRIORITY: [Exception; 7] = [
        Exception::Reset,
        Exception::DataAbort,
        Exception::Fiq,
        Exception::Irq,
        Exception::PrefetchAbort,
        Exception::Undefined,
        Exception::Swi,
    ];

    /// The mode the exception enters.
    pub const fn mode(self) -> Mode {
        match self {
            Exception::Reset => Mode::Supervisor,
            Exception::Undefined => Mode::Undefined,
            Exception::Swi => Mode::Supervisor,
            Exception::PrefetchAbort => Mode::Abort,
            Exception::DataAbort => Mode::Abort,
            Exception::Irq => Mode::Irq,
            Exception::Fiq => Mode::Fiq,
        }
    }

    /// The address execution continues at. (`0x14` is reserved and has no exception.)
    pub const fn vector(self) -> u32 {
        match self {
            Exception::Reset => 0x00,
            Exception::Undefined => 0x04,
            Exception::Swi => 0x08,
            Exception::PrefetchAbort => 0x0C,
            Exception::DataAbort => 0x10,
            Exception::Irq => 0x18,
            Exception::Fiq => 0x1C,
        }
    }

    /// Whether entering this exception sets the CPSR's F bit, masking further FIQs.
    pub const fn masks_fiq_on_entry(self) -> bool {
        matches!(self, Exception::Reset | Exception::Fiq)
    }

    /// What to add to an instruction address to get the saved LR, or `None` for Reset
    /// (which saves no meaningful LR). The instruction address it is added to:
    ///
    /// | Exception           | Added to                                 | ARM | THUMB |
    /// |---------------------|------------------------------------------|-----|-------|
    /// | Undefined, SWI      | the undefined / SWI instruction          | +4  | +2    |
    /// | Prefetch abort      | the instruction whose fetch aborted      | +4  | +4    |
    /// | Data abort          | the load/store that aborted              | +8  | +8    |
    /// | IRQ, FIQ            | the next instruction that would have run | +4  | +4    |
    ///
    /// The offsets are chosen so the same `return_instruction` works from either state.
    pub const fn link_offset(self, thumb: bool) -> Option<u32> {
        match self {
            Exception::Reset => None,
            Exception::Undefined | Exception::Swi => Some(if thumb { 2 } else { 4 }),
            Exception::PrefetchAbort => Some(4),
            Exception::DataAbort => Some(8),
            Exception::Irq | Exception::Fiq => Some(4),
        }
    }

    /// The instruction a handler conventionally returns with. Each one writes PC and copies
    /// SPSR into CPSR (the `S` bit with Rd = PC). Documentation only: the CPU recognizes
    /// these by their encoding, not through this function.
    #[allow(dead_code)]
    pub const fn return_instruction(self) -> Option<&'static str> {
        match self {
            Exception::Reset => None,
            Exception::Undefined | Exception::Swi => Some("MOVS PC, LR"),
            Exception::PrefetchAbort | Exception::Irq | Exception::Fiq => Some("SUBS PC, LR, #4"),
            Exception::DataAbort => Some("SUBS PC, LR, #8"),
        }
    }
}
