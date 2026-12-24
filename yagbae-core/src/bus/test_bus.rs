//! Buses for tests:
//!
//! - `FlatMemory`: one flat chunk of memory mirrored across the whole address space, with no
//!   memory map. CPU tests run on it so they test only the CPU, and random addresses (fuzzing)
//!   always hit real memory.
//! - `Recording<B>`: wraps any bus, passes every access through, and records it.
//!
//! `TestBus` = `Recording<FlatMemory>`, the usual combination. It derefs to the memory, so
//! `bus.load_arm(...)`, `bus.peek32(...)` and friends work on it directly.

use std::ops::{Deref, DerefMut};

use super::{Access, Bus, Size, Timed};
use crate::bits::align;

/// One recorded bus cycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transaction {
    /// `addr` is the address as requested, before alignment.
    Read {
        addr: u32,
        size: Size,
        access: Access,
        value: u32,
    },
    Write {
        addr: u32,
        size: Size,
        access: Access,
        value: u32,
    },
    Internal {
        cycles: u32,
    },
}

// ---------------------------------------------------------------------------------------------
// FlatMemory
// ---------------------------------------------------------------------------------------------

/// Flat memory with no memory map.
///
/// - Size is a power of two; address `a` maps to byte `a & (size - 1)`.
/// - Little-endian, like the GBA.
/// - Misaligned halfword/word accesses are forced down to alignment (`bits::align`),
///   as the GBA's bus does. Rotating misaligned load results is the CPU's job.
/// - Every access costs a fixed `cycles_per_access`.
///
/// `load`/`peek*`/`poke*` set up and inspect memory without going through `Bus`.
pub struct FlatMemory {
    memory: Vec<u8>,
    mask: u32,
    pub cycles_per_access: u32,
}

impl FlatMemory {
    /// `size` bytes of zeroed memory, mirrored across the address space. Panics unless `size`
    /// is a power of two between 4 bytes and 4 GiB.
    pub fn new(size: usize) -> FlatMemory {
        assert!(size.is_power_of_two() && size >= 4, "size must be a power of two >= 4");
        assert!(size as u64 <= 1 << 32, "size must fit the 32-bit address space");
        FlatMemory { memory: vec![0; size], mask: (size as u64 - 1) as u32, cycles_per_access: 1 }
    }

    fn index(&self, addr: u32) -> usize {
        (addr & self.mask) as usize
    }

    /// Copy `bytes` into memory starting at `addr` (wrapping at the mirror boundary).
    pub fn load(&mut self, addr: u32, bytes: &[u8]) {
        for (i, &b) in bytes.iter().enumerate() {
            let at = self.index(addr.wrapping_add(i as u32));
            self.memory[at] = b;
        }
    }

    /// Store 32-bit ARM opcodes consecutively from `addr`.
    pub fn load_arm(&mut self, addr: u32, opcodes: &[u32]) {
        for (i, &op) in opcodes.iter().enumerate() {
            self.poke32(addr.wrapping_add(4 * i as u32), op);
        }
    }

    /// Store 16-bit THUMB opcodes consecutively from `addr`.
    pub fn load_thumb(&mut self, addr: u32, opcodes: &[u16]) {
        for (i, &op) in opcodes.iter().enumerate() {
            self.poke16(addr.wrapping_add(2 * i as u32), op);
        }
    }

    pub fn peek8(&self, addr: u32) -> u8 {
        self.memory[self.index(addr)]
    }

    pub fn peek16(&self, addr: u32) -> u16 {
        let addr = align(addr, Size::Half);
        u16::from_le_bytes([self.peek8(addr), self.peek8(addr + 1)])
    }

    pub fn peek32(&self, addr: u32) -> u32 {
        let addr = align(addr, Size::Word);
        u32::from_le_bytes([self.peek8(addr), self.peek8(addr + 1), self.peek8(addr + 2), self.peek8(addr + 3)])
    }

    pub fn poke8(&mut self, addr: u32, value: u8) {
        let at = self.index(addr);
        self.memory[at] = value;
    }

    pub fn poke16(&mut self, addr: u32, value: u16) {
        self.load(align(addr, Size::Half), &value.to_le_bytes());
    }

    pub fn poke32(&mut self, addr: u32, value: u32) {
        self.load(align(addr, Size::Word), &value.to_le_bytes());
    }

    fn timed<T>(&self, value: T) -> Timed<T> {
        Timed { value, cycles: self.cycles_per_access }
    }
}

impl Bus for FlatMemory {
    fn read8(&mut self, addr: u32, _access: Access) -> Timed<u8> {
        self.timed(self.peek8(addr))
    }

    fn read16(&mut self, addr: u32, _access: Access) -> Timed<u16> {
        self.timed(self.peek16(addr))
    }

    fn read32(&mut self, addr: u32, _access: Access) -> Timed<u32> {
        self.timed(self.peek32(addr))
    }

    fn write8(&mut self, addr: u32, data: u8, _access: Access) -> Timed<()> {
        self.poke8(addr, data);
        self.timed(())
    }

    fn write16(&mut self, addr: u32, data: u16, _access: Access) -> Timed<()> {
        self.poke16(addr, data);
        self.timed(())
    }

    fn write32(&mut self, addr: u32, data: u32, _access: Access) -> Timed<()> {
        self.poke32(addr, data);
        self.timed(())
    }

    fn internal_cycles(&mut self, _cycles: u32) {}
}

// ---------------------------------------------------------------------------------------------
// Recording
// ---------------------------------------------------------------------------------------------

/// Wraps any bus: every access is passed through to `inner` and appended to `transactions`,
/// so a test can check exactly which accesses happened, in order, and what they cost.
pub struct Recording<B: Bus> {
    pub inner: B,
    pub transactions: Vec<Transaction>,
    cycles: u64,
}

impl<B: Bus> Recording<B> {
    /// Record every access to `inner`.
    pub fn wrap(inner: B) -> Recording<B> {
        Recording { inner, transactions: Vec::new(), cycles: 0 }
    }

    /// Total cycles of everything recorded, as reported by the inner bus.
    pub fn total_cycles(&self) -> u64 {
        self.cycles
    }

    fn record<T>(&mut self, transaction: Transaction, timed: Timed<T>) -> Timed<T> {
        self.transactions.push(transaction);
        self.cycles += timed.cycles as u64;
        timed
    }
}

impl<B: Bus> Bus for Recording<B> {
    fn read8(&mut self, addr: u32, access: Access) -> Timed<u8> {
        let t = self.inner.read8(addr, access);
        let value = t.value as u32;
        self.record(Transaction::Read { addr, size: Size::Byte, access, value }, t)
    }

    fn read16(&mut self, addr: u32, access: Access) -> Timed<u16> {
        let t = self.inner.read16(addr, access);
        let value = t.value as u32;
        self.record(Transaction::Read { addr, size: Size::Half, access, value }, t)
    }

    fn read32(&mut self, addr: u32, access: Access) -> Timed<u32> {
        let t = self.inner.read32(addr, access);
        let value = t.value;
        self.record(Transaction::Read { addr, size: Size::Word, access, value }, t)
    }

    fn write8(&mut self, addr: u32, data: u8, access: Access) -> Timed<()> {
        let t = self.inner.write8(addr, data, access);
        self.record(Transaction::Write { addr, size: Size::Byte, access, value: data as u32 }, t)
    }

    fn write16(&mut self, addr: u32, data: u16, access: Access) -> Timed<()> {
        let t = self.inner.write16(addr, data, access);
        self.record(Transaction::Write { addr, size: Size::Half, access, value: data as u32 }, t)
    }

    fn write32(&mut self, addr: u32, data: u32, access: Access) -> Timed<()> {
        let t = self.inner.write32(addr, data, access);
        self.record(Transaction::Write { addr, size: Size::Word, access, value: data }, t)
    }

    fn internal_cycles(&mut self, cycles: u32) {
        self.inner.internal_cycles(cycles);
        self.transactions.push(Transaction::Internal { cycles });
        self.cycles += cycles as u64;
    }

    // Fetches are forwarded as fetches (so a wrapped bus that treats them specially still
    // does), and logged as reads: the log records what moved on the bus.
    fn fetch16(&mut self, addr: u32, access: Access) -> Timed<u16> {
        let t = self.inner.fetch16(addr, access);
        let value = t.value as u32;
        self.record(Transaction::Read { addr, size: Size::Half, access, value }, t)
    }

    fn fetch32(&mut self, addr: u32, access: Access) -> Timed<u32> {
        let t = self.inner.fetch32(addr, access);
        let value = t.value;
        self.record(Transaction::Read { addr, size: Size::Word, access, value }, t)
    }
}

/// Lets a recording bus be used as its inner bus for setup and inspection
/// (`bus.load_arm(...)`, `bus.peek32(...)`).
impl<B: Bus> Deref for Recording<B> {
    type Target = B;
    fn deref(&self) -> &B {
        &self.inner
    }
}

impl<B: Bus> DerefMut for Recording<B> {
    fn deref_mut(&mut self) -> &mut B {
        &mut self.inner
    }
}

// ---------------------------------------------------------------------------------------------
// FetchLog
// ---------------------------------------------------------------------------------------------

/// Wraps any bus and notes which reads were instruction fetches (`fetch16` / `fetch32`) and
/// which were data reads (`read8` / `read16` / `read32`), by address.
pub struct FetchLog<B: Bus> {
    pub inner: B,
    pub fetches: Vec<u32>,
    pub data_reads: Vec<u32>,
}

impl<B: Bus> FetchLog<B> {
    pub fn wrap(inner: B) -> FetchLog<B> {
        FetchLog { inner, fetches: Vec::new(), data_reads: Vec::new() }
    }
}

impl<B: Bus> Bus for FetchLog<B> {
    fn read8(&mut self, addr: u32, access: Access) -> Timed<u8> {
        self.data_reads.push(addr);
        self.inner.read8(addr, access)
    }
    fn read16(&mut self, addr: u32, access: Access) -> Timed<u16> {
        self.data_reads.push(addr);
        self.inner.read16(addr, access)
    }
    fn read32(&mut self, addr: u32, access: Access) -> Timed<u32> {
        self.data_reads.push(addr);
        self.inner.read32(addr, access)
    }
    fn write8(&mut self, addr: u32, data: u8, access: Access) -> Timed<()> {
        self.inner.write8(addr, data, access)
    }
    fn write16(&mut self, addr: u32, data: u16, access: Access) -> Timed<()> {
        self.inner.write16(addr, data, access)
    }
    fn write32(&mut self, addr: u32, data: u32, access: Access) -> Timed<()> {
        self.inner.write32(addr, data, access)
    }
    fn internal_cycles(&mut self, cycles: u32) {
        self.inner.internal_cycles(cycles);
    }
    fn fetch16(&mut self, addr: u32, access: Access) -> Timed<u16> {
        self.fetches.push(addr);
        self.inner.fetch16(addr, access)
    }
    fn fetch32(&mut self, addr: u32, access: Access) -> Timed<u32> {
        self.fetches.push(addr);
        self.inner.fetch32(addr, access)
    }
}

impl<B: Bus> Deref for FetchLog<B> {
    type Target = B;
    fn deref(&self) -> &B {
        &self.inner
    }
}

impl<B: Bus> DerefMut for FetchLog<B> {
    fn deref_mut(&mut self) -> &mut B {
        &mut self.inner
    }
}

// ---------------------------------------------------------------------------------------------
// TestBus
// ---------------------------------------------------------------------------------------------

/// Recorded flat memory: what CPU tests run on.
pub type TestBus = Recording<FlatMemory>;

impl TestBus {
    /// Recorded flat memory of `size` bytes (see `FlatMemory::new`).
    pub fn new(size: usize) -> TestBus {
        Recording::wrap(FlatMemory::new(size))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn little_endian_and_mirrored() {
        let mut bus = TestBus::new(0x100);
        bus.poke32(0x10, 0x1122_3344);
        assert_eq!(bus.peek8(0x10), 0x44);
        assert_eq!(bus.peek8(0x13), 0x11);
        assert_eq!(bus.peek16(0x12), 0x1122);
        // The same bytes appear at every multiple of the size.
        assert_eq!(bus.peek32(0x110), 0x1122_3344);
        assert_eq!(bus.peek32(0x0800_0010), 0x1122_3344);
        assert_eq!(bus.peek32(0xFFFF_FF10), 0x1122_3344);
    }

    #[test]
    fn misaligned_accesses_are_forced_down() {
        let mut bus = TestBus::new(0x100);
        bus.poke32(0x20, 0xAABB_CCDD);
        assert_eq!(bus.read32(0x23, Access::NonSeq).value, 0xAABB_CCDD);
        assert_eq!(bus.read16(0x21, Access::NonSeq).value, 0xCCDD);
        bus.write16(0x23, 0x1234, Access::NonSeq);
        assert_eq!(bus.peek32(0x20), 0x1234_CCDD);
    }

    #[test]
    fn records_every_access_in_order() {
        let mut bus = TestBus::new(0x100);
        bus.cycles_per_access = 3;
        bus.load_arm(0, &[0xE3A0_0001]);
        let fetched = bus.read32(0, Access::NonSeq);
        bus.write8(0x41, 0x7F, Access::NonSeq);
        bus.internal_cycles(2);

        assert_eq!(fetched.value, 0xE3A0_0001);
        assert_eq!(fetched.cycles, 3);
        assert_eq!(
            bus.transactions,
            [
                Transaction::Read { addr: 0, size: Size::Word, access: Access::NonSeq, value: 0xE3A0_0001 },
                Transaction::Write { addr: 0x41, size: Size::Byte, access: Access::NonSeq, value: 0x7F },
                Transaction::Internal { cycles: 2 },
            ]
        );
        assert_eq!(bus.total_cycles(), 3 + 3 + 2);
    }

    /// FlatMemory on its own records nothing; recording is entirely the wrapper's job.
    #[test]
    fn flat_memory_alone_is_just_memory() {
        let mut memory = FlatMemory::new(0x100);
        memory.write32(0x10, 0xCAFE_F00D, Access::NonSeq);
        assert_eq!(memory.read32(0x10, Access::Seq).value, 0xCAFE_F00D);
        assert_eq!(memory.peek32(0x10), 0xCAFE_F00D);
    }

    /// The wrapper works over any bus, including another recording one: both layers see the
    /// same accesses.
    #[test]
    fn recording_wraps_any_bus() {
        let mut outer = Recording::wrap(TestBus::new(0x100));
        outer.read8(0x05, Access::NonSeq);
        assert_eq!(outer.transactions, outer.inner.transactions);
        assert_eq!(outer.transactions.len(), 1);
    }

    /// Recording forwards fetches as fetches, so a wrapped bus still sees them as such (and
    /// logs them as reads, like any read on the bus).
    #[test]
    fn recording_forwards_fetches() {
        let mut bus = Recording::wrap(FetchLog::wrap(FlatMemory::new(0x100)));
        bus.fetch32(0x10, Access::NonSeq);
        bus.fetch16(0x20, Access::Seq);
        bus.read32(0x30, Access::NonSeq);
        assert_eq!((bus.inner.fetches.clone(), bus.inner.data_reads.clone()), (vec![0x10, 0x20], vec![0x30]));
        assert!(matches!(bus.transactions[0], Transaction::Read { addr: 0x10, size: Size::Word, .. }));
    }
}
