//! A `Bus` for CPU tests: one flat chunk of memory mirrored across the whole address space,
//! with every access recorded.
//!
//! - Memory size is a power of two; address `a` maps to byte `a & (size - 1)`.
//! - Little-endian, like the GBA.
//! - Misaligned halfword/word accesses are forced down to alignment (`addr & !1` /
//!   `addr & !3`), as the GBA's bus does. Rotating misaligned load results is the CPU's job.
//! - Every access costs a fixed `cycles_per_access`, and is appended to `transactions`, so a
//!   test can check exactly which accesses an instruction made, in order.
//!
//! `load`/`peek*`/`poke*` set up and inspect memory without being recorded.

use super::{Access, Bus, Timed};

/// Size of a bus access.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Width {
    Byte,
    Half,
    Word,
}

/// One recorded bus cycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transaction {
    /// `addr` is the address as requested, before alignment.
    Read { addr: u32, width: Width, access: Access, value: u32 },
    Write { addr: u32, width: Width, access: Access, value: u32 },
    Internal { cycles: u32 },
}

pub struct TestBus {
    memory: Vec<u8>,
    mask: u32,
    pub cycles_per_access: u32,
    pub transactions: Vec<Transaction>,
}

impl TestBus {
    /// `size` bytes of zeroed memory, mirrored across the address space. Panics unless `size`
    /// is a power of two between 4 bytes and 4 GiB.
    pub fn new(size: usize) -> TestBus {
        assert!(size.is_power_of_two() && size >= 4, "size must be a power of two >= 4");
        assert!(size as u64 <= 1 << 32, "size must fit the 32-bit address space");
        TestBus {
            memory: vec![0; size],
            mask: (size as u64 - 1) as u32,
            cycles_per_access: 1,
            transactions: Vec::new(),
        }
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
        let addr = addr & !1;
        u16::from_le_bytes([self.peek8(addr), self.peek8(addr + 1)])
    }

    pub fn peek32(&self, addr: u32) -> u32 {
        let addr = addr & !3;
        u32::from_le_bytes([self.peek8(addr), self.peek8(addr + 1), self.peek8(addr + 2), self.peek8(addr + 3)])
    }

    pub fn poke8(&mut self, addr: u32, value: u8) {
        let at = self.index(addr);
        self.memory[at] = value;
    }

    pub fn poke16(&mut self, addr: u32, value: u16) {
        self.load(addr & !1, &value.to_le_bytes());
    }

    pub fn poke32(&mut self, addr: u32, value: u32) {
        self.load(addr & !3, &value.to_le_bytes());
    }

    /// Total cycles of all recorded transactions.
    pub fn total_cycles(&self) -> u64 {
        self.transactions
            .iter()
            .map(|t| match *t {
                Transaction::Internal { cycles } => cycles as u64,
                _ => self.cycles_per_access as u64,
            })
            .sum()
    }

    fn timed<T>(&self, value: T) -> Timed<T> {
        Timed { value, cycles: self.cycles_per_access }
    }
}

impl Bus for TestBus {
    fn read8(&mut self, addr: u32, access: Access) -> Timed<u8> {
        let value = self.peek8(addr);
        self.transactions.push(Transaction::Read { addr, width: Width::Byte, access, value: value as u32 });
        self.timed(value)
    }

    fn read16(&mut self, addr: u32, access: Access) -> Timed<u16> {
        let value = self.peek16(addr);
        self.transactions.push(Transaction::Read { addr, width: Width::Half, access, value: value as u32 });
        self.timed(value)
    }

    fn read32(&mut self, addr: u32, access: Access) -> Timed<u32> {
        let value = self.peek32(addr);
        self.transactions.push(Transaction::Read { addr, width: Width::Word, access, value });
        self.timed(value)
    }

    fn write8(&mut self, addr: u32, data: u8, access: Access) -> Timed<()> {
        self.poke8(addr, data);
        self.transactions.push(Transaction::Write { addr, width: Width::Byte, access, value: data as u32 });
        self.timed(())
    }

    fn write16(&mut self, addr: u32, data: u16, access: Access) -> Timed<()> {
        self.poke16(addr, data);
        self.transactions.push(Transaction::Write { addr, width: Width::Half, access, value: data as u32 });
        self.timed(())
    }

    fn write32(&mut self, addr: u32, data: u32, access: Access) -> Timed<()> {
        self.poke32(addr, data);
        self.transactions.push(Transaction::Write { addr, width: Width::Word, access, value: data });
        self.timed(())
    }

    fn internal_cycles(&mut self, cycles: u32) {
        self.transactions.push(Transaction::Internal { cycles });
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
                Transaction::Read { addr: 0, width: Width::Word, access: Access::NonSeq, value: 0xE3A0_0001 },
                Transaction::Write { addr: 0x41, width: Width::Byte, access: Access::NonSeq, value: 0x7F },
                Transaction::Internal { cycles: 2 },
            ]
        );
        assert_eq!(bus.total_cycles(), 3 + 3 + 2);
    }
}
