mod alu;
mod block_transfer;
mod branch;
mod condition;
mod data_processing;
mod decoder;
mod disassembler;
pub use disassembler::disassemble;
mod exception;
mod instruction;
mod multiply;
pub(crate) mod psr;
mod psr_transfer;
pub(crate) mod registers;
#[cfg(test)]
mod sanity_checks;
mod shifter;
mod snapshot;
#[cfg(test)]
mod test_asm;
#[cfg(test)]
mod test_harness;
#[cfg(test)]
mod thumb_arm_equivalence;
mod thumb;
mod transfer;
mod unpredictable;

use crate::bus::{Bus, Access};
use decoder::decode_arm;
use exception::Exception;
use instruction::{ArmInstruction, Condition};
use psr::Psr;
use registers::{Mode, Reg, RegisterAccess, RegisterFile};

/// Where the BIOS jumps to start the cartridge: the start of GamePak ROM.
pub(crate) const CARTRIDGE_ENTRY: u32 = 0x0800_0000;

/// The stack pointers the BIOS sets up before jumping to the cartridge, all at the top of IWRAM
/// (GBATEK "BIOS RAM Usage"). System mode's is shared with User mode.
const BIOS_STACKS: [(Mode, u32); 3] = [(Mode::System, 0x0300_7F00), (Mode::Irq, 0x0300_7FA0), (Mode::Supervisor, 0x0300_7FE0)];

/// The ARM7TDMI core.
///
/// Pipeline model: `pipeline[0]` is the next opcode to execute, `pipeline[1]` the one fetched
/// after it. R15 always holds the address of the *next fetch*, which is the executing
/// instruction + 8 (ARM) or + 4 (THUMB), so instructions read PC with no special case.
///
/// A new `CPU` must be `reset` before stepping, to fill the pipeline from the reset vector.
#[derive(serde::Serialize, serde::Deserialize, Clone, Default, Debug)]
pub struct CPU {
    registers: RegisterFile,
    pipeline: [u32; 2],
    /// Access type of the next instruction fetch: `Seq` after a fetch, `NonSeq` after a data
    /// access (loads/stores set this) or a pipeline flush.
    next_fetch: Access,
    /// Set by `flush_pipeline`. If in a step, the step doesn't also advance PC.
    pipeline_flushed: bool,
}

impl CPU {
    /// Power-on reset: registers to their reset state (SVC mode, ARM state, IRQ/FIQ masked,
    /// PC = 0) and the pipeline refilled from the reset vector. On hardware, reset behaves like
    /// a branch to 0, so it reuses `flush_pipeline`: the first `step` then executes the
    /// instruction at address 0.
    pub fn reset<B: Bus>(&mut self, bus: &mut B) {
        self.registers = RegisterFile::default();
        self.flush_pipeline(bus);
    }

    /// Start as if the BIOS had just run and jumped to the cartridge, for running without a BIOS
    /// image: System mode, ARM state, IRQ and FIQ enabled; the BIOS's stack pointers
    /// (`BIOS_STACKS`); LR the entry point (the BIOS jumps there with `bx lr`); the pipeline
    /// filled from `CARTRIDGE_ENTRY`.
    pub fn skip_bios<B: Bus>(&mut self, bus: &mut B) {
        self.registers = RegisterFile::default();
        for (mode, sp) in BIOS_STACKS {
            self.registers.write(Reg::SP, mode, sp);
        }
        self.registers.write(Reg::LR, Mode::System, CARTRIDGE_ENTRY);
        self.registers.set_cpsr(Mode::System.bits()); // only the mode bits: I and F clear, ARM state
        self.set_pc(CARTRIDGE_ENTRY);
        self.flush_pipeline(bus);
    }

    /// The address of the instruction the next `step` executes (`pipeline[0]`): PC minus the
    /// two instructions it runs ahead.
    pub fn next_instruction_address(&self) -> u32 {
        self.pc().wrapping_sub(2 * self.instruction_size())
    }

    /// The opcode the next `step` executes (`pipeline[0]`), raw.
    pub fn next_opcode(&self) -> u32 {
        self.pipeline[0]
    }

    /// The CPSR, raw.
    pub fn cpsr(&self) -> u32 {
        self.registers.cpsr()
    }

    /// Whether a `step` with the IRQ line at `irq` takes the interrupt instead of executing an
    /// instruction: the line is asserted and the CPSR's I bit doesn't mask it. `step` decides
    /// with this too, so callers (the trace) can't disagree with it.
    pub fn takes_irq(&self, irq: bool) -> bool {
        irq && !self.status_register().irq_disabled
    }

    /// Execute exactly one instruction, or take a pending interrupt instead.
    ///
    /// Interrupts are only taken at instruction boundaries, as on hardware. Time advances
    /// inside the instruction through `bus` (each access and each internal cycle), so devices
    /// see accurate time even mid-instruction; scheduler events run between calls to `step`.
    ///
    /// `irq` is the state of the nIRQ line (true = asserted)
    pub fn step<B: Bus>(&mut self, bus: &mut B, irq: bool) {
        let psr = self.status_register();
        if self.takes_irq(irq) {
            // The instruction in pipeline[0] hasn't run yet; it's where the handler returns to.
            let next_instruction = self.pc().wrapping_sub(2 * self.instruction_size());
            self.take_exception(bus, Exception::Irq, next_instruction);
            return;
        }

        // On hardware, the next instruction is fetched in the first cycle of this
        // one, before any of its data accesses. PC itself only advances after execution, so
        // the instruction still reads PC as its own address + 8 / + 4.
        let opcode = self.pipeline[0];
        self.pipeline[0] = self.pipeline[1];
        self.pipeline[1] = self.fetch(bus, self.pc());
        self.pipeline_flushed = false;

        self.execute(bus, opcode, psr.thumb);

        if !self.pipeline_flushed {
            let next = self.pc().wrapping_add(self.instruction_size());
            self.set_pc(next);
        }
    }

    /// Decode and execute one opcode (ARM or THUMB according to `thumb`).
    fn execute<B: Bus>(&mut self, bus: &mut B, opcode: u32, thumb: bool) {
        if thumb {
            self.execute_thumb(bus, opcode as u16);
            return;
        }
        let instruction = decode_arm(opcode);
        if instruction.cond() == Condition::Nv {
            unpredictable::nv_condition(opcode);
        }
        // A failing condition does nothing beyond the fetch `step` already made.
        if !self.status_register().flags.satisfies(instruction.cond()) {
            return;
        }
        use ArmInstruction as A;
        match instruction {
            A::DataProcessing(_, i) => self.execute_data_processing(bus, i),
            A::Mrs(_, i) => self.execute_mrs(bus, i),
            A::Msr(_, i) => self.execute_msr(i),
            A::Multiply(_, i) => self.execute_multiply(bus, i),
            A::MultiplyLong(_, i) => self.execute_multiply_long(bus, i),
            A::Swap(_, i) => self.execute_swap(bus, i),
            A::BranchExchange(_, i) => self.execute_branch_exchange(bus, i),
            A::HalfwordTransfer(_, i) => self.execute_halfword_transfer(bus, i),
            A::SingleTransfer(_, i) => self.execute_single_transfer(bus, i),
            A::BlockTransfer(_, i) => self.execute_block_transfer(bus, i),
            A::Branch(_, i) => self.execute_branch(bus, i),
            A::Swi(..) => {
                let this_instruction = self.pc().wrapping_sub(8);
                self.take_exception(bus, Exception::Swi, this_instruction);
            }
            A::Undefined(..) => {
                let this_instruction = self.pc().wrapping_sub(8);
                self.take_exception(bus, Exception::Undefined, this_instruction);
            }
        }

    }

    /// A general-purpose register in the current mode's bank. PC reads as the next fetch
    /// address (this instruction + 8 / + 4).
    fn read_reg(&self, reg: Reg) -> u32 {
        self.registers.read(reg, self.mode())
    }

    /// Write a general-purpose register in the current mode's bank. Writing PC does not flush
    /// the pipeline by itself; callers do that.
    fn write_reg(&mut self, reg: Reg, value: u32) {
        let mode = self.mode();
        self.registers.write(reg, mode, value);
    }

    /// Write back a load/store's base register (single and block transfers). PC as the base with
    /// writeback is unpredictable; the writeback is skipped, since writing PC here would bypass
    /// the pipeline refill.
    fn write_back_base(&mut self, rn: Reg, value: u32) {
        if rn == Reg::PC {
            unpredictable::writeback_to_pc();
        } else {
            self.write_reg(rn, value);
        }
    }

    /// Write the result registers of an instruction for which a PC destination is
    /// unpredictable (multiplies, SWP, MRS). A PC destination is treated as a branch, so the
    /// pipeline is refilled and stays consistent with PC.
    fn write_results<B: Bus>(&mut self, bus: &mut B, results: &[(Reg, u32)]) {
        for &(reg, value) in results {
            self.write_reg(reg, value);
        }
        if results.iter().any(|&(reg, _)| reg == Reg::PC) {
            unpredictable::pc_as_destination();
            self.flush_pipeline(bus);
        }
    }

    /// Read one instruction at `addr` (a word in ARM state, a halfword in THUMB), using and
    /// then updating `next_fetch`. Does not change PC.
    fn fetch<B: Bus>(&mut self, bus: &mut B, addr: u32) -> u32 {
        let access = self.next_fetch;
        self.next_fetch = Access::Seq;
        if self.status_register().thumb {
            bus.fetch16(addr, access).value as u32
        } else {
            bus.fetch32(addr, access).value
        }
    }

    /// Take an exception: the entry sequence, then refill the pipeline from the vector.
    /// `instruction_addr` is as for `enter_exception`.
    fn take_exception<B: Bus>(&mut self, bus: &mut B, exception: Exception, instruction_addr: u32) {
        self.enter_exception(exception, instruction_addr);
        self.flush_pipeline(bus);
    }

    /// Enter an exception: the ARM7TDMI's mechanical entry sequence.
    ///
    /// `instruction_addr` is the address `Exception::link_offset` is relative to: the
    /// undefined/SWI instruction, the aborted instruction, or (for IRQ/FIQ) the next
    /// instruction that would have run. Ignored for Reset.
    ///
    /// No registers are pushed: the handler saves what it uses itself. Flushing the pipeline before
    /// the exception/refilling the instruction pipeline after the PC write is up to the caller.
    fn enter_exception(&mut self, exception: Exception, instruction_addr: u32) {
        let old = self.status_register();
        let mode = exception.mode();

        // Save the CPSR into the target mode's SPSR.
        self.registers.set_spsr(mode, old.to_bits());

        // Return address into the target mode's LR. Uses the state (ARM/THUMB) the
        // exception was taken from, so this must also happen before the CPSR changes.
        if let Some(offset) = exception.link_offset(old.thumb) {
            self.registers.write(Reg::LR, mode, instruction_addr.wrapping_add(offset));
        }

        // Switch mode, mask IRQs (and FIQs for Reset/FIQ), and enter ARM state.
        let mut new = old;
        new.mode = mode;
        new.irq_disabled = true;
        new.fiq_disabled |= exception.masks_fiq_on_entry();
        new.thumb = false;
        self.set_status_register(new);

        // Jump to the vector.
        self.registers.write(Reg::PC, mode, exception.vector());
    }

    /// Discard the two prefetched instructions and refill the pipeline from the current PC.
    ///
    /// Call after every write to PC: branches, `BX`, data processing with Rd = PC, `LDM` with
    /// PC, exception entry and exception return. For an exception return, restore CPSR from
    /// SPSR first, so the refill fetches in the restored state (ARM or THUMB).
    ///
    /// The refill is a non-sequential fetch at PC then a sequential one at PC + 4 (ARM) or
    /// PC + 2 (THUMB). PC is
    /// first forced to alignment (the low bits are ignored, as on hardware), and afterwards
    /// points at the next fetch: the target + 8 (ARM) or + 4 (THUMB).
    fn flush_pipeline<B: Bus>(&mut self, bus: &mut B) {
        let size = self.instruction_size();
        let target = self.pc() & !(size - 1);
        self.next_fetch = Access::NonSeq;
        self.pipeline[0] = self.fetch(bus, target);
        self.pipeline[1] = self.fetch(bus, target.wrapping_add(size));
        self.set_pc(target.wrapping_add(2 * size));
        self.pipeline_flushed = true;
    }

    /// 4 in ARM state, 2 in THUMB state.
    fn instruction_size(&self) -> u32 {
        if self.status_register().thumb { 2 } else { 4 }
    }

    /// R15: the address of the next fetch. PC isn't banked, so the mode doesn't matter.
    fn pc(&self) -> u32 {
        self.registers.read(Reg::PC, self.mode())
    }

    fn set_pc(&mut self, value: u32) {
        let mode = self.mode();
        self.registers.write(Reg::PC, mode, value);
    }

    /// The CPSR, decoded.
    fn status_register(&self) -> Psr {
        // Model::default OK, bc I expect the mode bits to always be well defined
        Psr::from_bits(self.registers.cpsr(), Mode::default())
    }

    /// Replace the CPSR. This is also how the mode changes.
    fn set_status_register(&mut self, psr: Psr) {
        self.registers.set_cpsr(psr.to_bits());
    }

    /// The current mode: which register bank to pass to `registers.read`/`write`.
    fn mode(&self) -> Mode {
        self.status_register().mode
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// IRQ taken from User mode in THUMB state: checks all four entry steps, and that the
    /// state the exception was taken from (THUMB) decides the link offset.
    #[test]
    fn irq_entry_from_user_thumb() {
        let mut cpu = CPU::default();
        let mut psr = cpu.status_register();
        psr.mode = Mode::User;
        psr.thumb = true;
        psr.irq_disabled = false;
        psr.fiq_disabled = false;
        psr.flags.z = true;
        cpu.set_status_register(psr);
        let cpsr_before = cpu.registers.cpsr();

        // Next instruction that would have run.
        cpu.enter_exception(Exception::Irq, 0x0800_0102);

        let after = cpu.status_register();
        assert_eq!(after.mode, Mode::Irq);
        assert!(after.irq_disabled, "IRQs masked");
        assert!(!after.fiq_disabled, "FIQ mask unchanged");
        assert!(!after.thumb, "handler runs in ARM state");
        assert!(after.flags.z, "flags preserved");

        assert_eq!(cpu.registers.spsr(Mode::Irq), cpsr_before, "SPSR_irq = old CPSR");
        assert_eq!(cpu.registers.read(Reg::LR, Mode::Irq), 0x0800_0106, "LR_irq = next + 4");
        assert_eq!(cpu.registers.read(Reg::LR, Mode::User), 0, "User LR untouched");
        assert_eq!(cpu.registers.read(Reg::PC, Mode::Irq), 0x18, "PC = IRQ vector");
    }

    use crate::bus::test_bus::{TestBus, Transaction};
use crate::bus::Size;
    use test_asm::*;

    fn fetch_read(addr: u32, size: Size, access: Access, value: u32) -> Transaction {
        Transaction::Read { addr, size, access, value }
    }

    /// Reset fills the pipeline from the reset vector with one N and one S fetch, leaving PC at
    /// the next fetch address (0 + 8).
    #[test]
    fn reset_fills_pipeline_from_vector() {
        let mut bus = TestBus::new(0x1000);
        bus.load_arm(0, &[nop(), mov(Reg::R0, imm(1))]);
        let mut cpu = CPU::default();
        cpu.reset(&mut bus);

        assert_eq!(cpu.pipeline, [nop(), mov(Reg::R0, imm(1))]);
        assert_eq!(cpu.pc(), 8);
        assert_eq!(cpu.mode(), Mode::Supervisor);
        assert_eq!(
            bus.transactions,
            [
                fetch_read(0, Size::Word, Access::NonSeq, nop()),
                fetch_read(4, Size::Word, Access::Seq, mov(Reg::R0, imm(1))),
            ]
        );
    }

    /// A flush in THUMB state fetches halfwords and forces PC to halfword alignment.
    #[test]
    fn flush_in_thumb_fetches_halfwords() {
        let mut bus = TestBus::new(0x1000);
        bus.load_thumb(0x100, &[t_mov(Reg::R0, 1), t_nop()]);
        let mut cpu = CPU::default();
        let mut psr = cpu.status_register();
        psr.thumb = true;
        cpu.set_status_register(psr);
        cpu.set_pc(0x101);

        cpu.flush_pipeline(&mut bus);

        assert_eq!(cpu.pipeline, [t_mov(Reg::R0, 1) as u32, t_nop() as u32]);
        assert_eq!(cpu.pc(), 0x104);
        assert_eq!(
            bus.transactions,
            [
                fetch_read(0x100, Size::Half, Access::NonSeq, t_mov(Reg::R0, 1) as u32),
                fetch_read(0x102, Size::Half, Access::Seq, t_nop() as u32),
            ]
        );
    }

    /// A pending, unmasked IRQ is taken instead of executing: LR points 4 past the instruction
    /// that would have run, and the pipeline is refilled from the IRQ vector.
    #[test]
    fn step_takes_unmasked_irq() {
        let mut bus = TestBus::new(0x1000);
        bus.load_arm(0x18, &[nop(), nop()]);
        let mut cpu = CPU::default();
        cpu.reset(&mut bus);
        let mut psr = cpu.status_register();
        psr.irq_disabled = false;
        cpu.set_status_register(psr);
        bus.transactions.clear();

        cpu.step(&mut bus, true);

        // Pipeline held the instructions at 0 and 4; the one at 0 is next to run.
        assert_eq!(cpu.registers.read(Reg::LR, Mode::Irq), 0 + 4);
        assert_eq!(cpu.mode(), Mode::Irq);
        assert_eq!(cpu.pc(), 0x18 + 8);
        assert_eq!(
            bus.transactions,
            [
                fetch_read(0x18, Size::Word, Access::NonSeq, nop()),
                fetch_read(0x1C, Size::Word, Access::Seq, nop()),
            ]
        );
    }

    /// A masked IRQ is ignored (reset leaves IRQs masked): the instruction executes instead.
    #[test]
    fn step_ignores_masked_irq() {
        let mut bus = TestBus::new(0x1000);
        bus.load_arm(0, &[mov(Reg::R0, imm(7))]);
        let mut cpu = CPU::default();
        cpu.reset(&mut bus);
        cpu.step(&mut bus, true);
        assert_eq!(cpu.mode(), Mode::Supervisor);
        assert_eq!(cpu.read_reg(Reg::R0), 7);
    }

    /// The normal path of `step`: execute pipeline[0], fetch one instruction sequentially at
    /// PC, advance PC by 4.
    #[test]
    fn step_fetches_and_advances() {
        let mut bus = TestBus::new(0x1000);
        bus.load_arm(0, &[nop(), nop(), nop(), nop()]);
        let mut cpu = CPU::default();
        cpu.reset(&mut bus);
        bus.transactions.clear();

        cpu.step(&mut bus, false);
        assert_eq!(cpu.pc(), 12);
        cpu.step(&mut bus, false);
        assert_eq!(cpu.pc(), 16);
        assert_eq!(
            bus.transactions,
            [
                fetch_read(8, Size::Word, Access::Seq, nop()),
                fetch_read(12, Size::Word, Access::Seq, nop()),
            ]
        );
    }

    /// The CPU fetches instructions through `fetch*`, and nothing else does: an `ldr` is a fetch
    /// (the prefetch at PC) plus a data read. In both states.
    #[test]
    fn fetches_go_through_fetch_and_data_through_read() {
        use crate::bus::test_bus::{FetchLog, FlatMemory};
        const LDR_R0_R1: u32 = 0xE591_0000; // ldr r0, [r1]
        let mut bus = FetchLog::wrap(FlatMemory::new(0x1000));
        bus.load_arm(0, &[LDR_R0_R1, nop(), nop()]);
        let mut cpu = CPU::default();
        cpu.reset(&mut bus); // refill: two fetches
        cpu.write_reg(Reg::R1, 0x800);
        cpu.step(&mut bus, false);
        assert_eq!(bus.fetches, [0, 4, 8], "the refill, then the step's prefetch");
        assert_eq!(bus.data_reads, [0x800], "only the load's data");

        const T_LDR_R0_R1: u16 = 0x6808; // ldr r0, [r1]
        let mut bus = FetchLog::wrap(FlatMemory::new(0x1000));
        bus.load_thumb(0x100, &[T_LDR_R0_R1, t_nop(), t_nop()]);
        let mut cpu = CPU::default();
        cpu.reset(&mut bus);
        let mut psr = cpu.status_register();
        psr.thumb = true;
        cpu.set_status_register(psr);
        cpu.set_pc(0x100);
        cpu.flush_pipeline(&mut bus);
        bus.fetches.clear();
        cpu.write_reg(Reg::R1, 0x800);
        cpu.step(&mut bus, false);
        assert_eq!(bus.fetches, [0x104], "THUMB: the prefetch, as a halfword fetch");
        assert_eq!(bus.data_reads, [0x800]);
    }

    /// Condition NV is treated as "never": the instruction does nothing, and PC advances as for
    /// any failed condition. (Unpredictable on ARMv4, so it panics under `strict`.)
    #[cfg(not(feature = "strict"))]
    #[test]
    fn nv_condition_never_executes() {
        const MOVNV_R0_1: u32 = 0xF3A0_0001; // mov r0, #1, with condition NV
        let mut bus = TestBus::new(0x1000);
        bus.load_arm(0, &[MOVNV_R0_1, nop(), nop()]);
        let mut cpu = CPU::default();
        cpu.reset(&mut bus);
        cpu.step(&mut bus, false);
        assert_eq!(cpu.read_reg(Reg::R0), 0, "didn't run");
        assert_eq!(cpu.pc(), 12, "advanced past it");
    }

    #[cfg(feature = "strict")]
    #[test]
    #[should_panic(expected = "condition NV")]
    fn nv_condition_is_flagged_under_strict() {
        let mut bus = TestBus::new(0x1000);
        bus.load_arm(0, &[0xF3A0_0001]);
        let mut cpu = CPU::default();
        cpu.reset(&mut bus);
        cpu.step(&mut bus, false);
    }
}
