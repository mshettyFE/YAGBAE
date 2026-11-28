//! Executing ARM loads and stores: LDR/STR/LDRB/STRB, LDRH/STRH/LDRSB/LDRSH, SWP/SWPB.
//!
//! Addressing: address = Rn ± offset (PC reads as + 8). Pre-indexed accesses use that address
//! and write it back only with W; post-indexed accesses use Rn and always write back.
//!
//! ARM7TDMI behavior that isn't obvious:
//! - Misaligned LDR reads the aligned word and rotates it right by 8 * (address & 3).
//!   Misaligned LDRH rotates the halfword right by 8; misaligned LDRSH behaves like LDRSB of
//!   the addressed byte. 
//! - STR of PC stores this instruction + 12.
//! - LDR with writeback and Rd = Rn: the loaded value wins over the written-back address.
//! - LDR into PC branches; on ARMv4 bit 0 does not switch to THUMB.
//!
//! Timing: loads are a non-sequential read plus one internal cycle, stores a non-sequential
//! write, SWP a read, a write and an internal cycle. All of them make the next fetch
//! non-sequential.

use super::instruction::{HalfwordKind, HalfwordOffset, HalfwordTransfer, Indexing, SingleTransfer, Swap, TransferOffset};
use super::registers::Reg;
use super::shifter::shift_by_immediate;
use super::unpredictable;
use super::CPU;
use crate::bus::{Access, Bus, Size, Width};

impl CPU {
    pub(super) fn execute_single_transfer<B: Bus>(&mut self, bus: &mut B, instruction: SingleTransfer) {
        let SingleTransfer { load, byte, indexing, rn, rd, offset } = instruction;
        let offset = match offset {
            TransferOffset::Immediate(n) => n as u32,
            TransferOffset::Register { rm, shift, amount } => {
                // The shifter's carry-out is unused: loads/stores don't set flags.
                let carry = self.status_register().flags.c;
                shift_by_immediate(shift, self.read_reg(rm), amount, carry).value
            }
        };
        let (addr, writeback) = self.transfer_address(rn, indexing, offset);

        if load {
            let value = if byte {
                bus.read8(addr, Access::NonSeq).value as u32
            } else {
                rotate_misaligned(bus.read32(addr, Access::NonSeq).value, addr)
            };
            self.finish_load(bus, rn, writeback, rd, value);
        } else {
            let value = self.store_value(rd);
            if byte {
                bus.write8(addr, value as u8, Access::NonSeq);
            } else {
                bus.write32(addr, value, Access::NonSeq);
            }
            self.finish_store(rn, writeback);
        }
    }

    pub(super) fn execute_halfword_transfer<B: Bus>(&mut self, bus: &mut B, instruction: HalfwordTransfer) {
        let HalfwordTransfer { load, kind, indexing, rn, rd, offset } = instruction;
        let offset = match offset {
            HalfwordOffset::Immediate(n) => n as u32,
            HalfwordOffset::Register(rm) => self.read_reg(rm),
        };
        let (addr, writeback) = self.transfer_address(rn, indexing, offset);

        if load {
            let value = match kind {
                HalfwordKind::UnsignedHalfword => {
                    rotate_misaligned(bus.read16(addr, Access::NonSeq).value, addr)
                }
                HalfwordKind::SignedByte => bus.read8(addr, Access::NonSeq).value as i8 as i32 as u32,
                HalfwordKind::SignedHalfword if addr & 1 != 0 => {
                    bus.read8(addr, Access::NonSeq).value as i8 as i32 as u32
                }
                HalfwordKind::SignedHalfword => bus.read16(addr, Access::NonSeq).value as i16 as i32 as u32,
            };
            self.finish_load(bus, rn, writeback, rd, value);
        } else {
            match kind {
                HalfwordKind::UnsignedHalfword => {
                    let value = self.store_value(rd);
                    bus.write16(addr, value as u16, Access::NonSeq);
                }
                signed => unpredictable::signed_halfword_store(signed),
            }
            self.finish_store(rn, writeback);
        }
    }

    pub(super) fn execute_swap<B: Bus>(&mut self, bus: &mut B, instruction: Swap) {
        let Swap { byte, rn, rd, rm } = instruction;
        let addr = self.read_reg(rn);
        let source = self.read_reg(rm); // read before the write, so Rd = Rm works
        let old = if byte {
            let old = bus.read8(addr, Access::NonSeq).value as u32;
            bus.write8(addr, source as u8, Access::NonSeq);
            old
        } else {
            let old = rotate_misaligned(bus.read32(addr, Access::NonSeq).value, addr);
            bus.write32(addr, source, Access::NonSeq);
            old
        };
        bus.internal_cycles(1);
        self.next_fetch = Access::NonSeq;
        self.write_results(bus, &[(rd, old)]);
    }

    /// The address to access, and the address to write back to Rn (if any).
    fn transfer_address(&self, rn: Reg, indexing: Indexing, offset: u32) -> (u32, Option<u32>) {
        let base = self.read_reg(rn);
        let offset_addr = if indexing.up { base.wrapping_add(offset) } else { base.wrapping_sub(offset) };
        if indexing.pre_index {
            (offset_addr, indexing.writeback.then_some(offset_addr))
        } else {
            (base, Some(offset_addr))
        }
    }

    /// The value a store writes from Rd: PC stores this instruction + 12.
    fn store_value(&self, rd: Reg) -> u32 {
        let value = self.read_reg(rd);
        if rd == Reg::PC { value.wrapping_add(4) } else { value }
    }

    /// Shared by the load executors (and THUMB's PC-relative load): timing, writeback, Rd.
    pub(super) fn finish_load<B: Bus>(&mut self, bus: &mut B, rn: Reg, writeback: Option<u32>, rd: Reg, value: u32) {
        bus.internal_cycles(1);
        self.next_fetch = Access::NonSeq;
        if let Some(addr) = writeback {
            self.write_back_base(rn, addr); // before Rd, so a loaded Rd = Rn wins
        }
        self.write_reg(rd, value);
        if rd == Reg::PC {
            self.flush_pipeline(bus);
        }
    }

    fn finish_store(&mut self, rn: Reg, writeback: Option<u32>) {
        self.next_fetch = Access::NonSeq;
        if let Some(addr) = writeback {
            self.write_back_base(rn, addr);
        }
    }

}

/// A misaligned load's result, as the ARM7TDMI gives it: the bus returns the aligned `value`
/// (a word, or a halfword widened to 32 bits), and the CPU rotates it right by 8 bits for each
/// byte `addr` is past alignment, so the addressed byte ends up in bits 0–7. A word at `+ 3`
/// rotates by 24; a halfword at `+ 1` by 8 (the other byte lands in bits 24–31).
fn rotate_misaligned<T: Width>(value: T, addr: u32) -> u32 {
    // Only halfword and word loads rotate: a byte can't be misaligned.
    debug_assert!(T::SIZE != Size::Byte, "byte loads never rotate");
    let misalignment = addr & (T::SIZE.bytes() - 1);
    value.to_u32().rotate_right(u8::BITS * misalignment)
}

#[cfg(test)]
mod tests;
