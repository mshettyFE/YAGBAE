//! System bus: address decode, wait states and device routing

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access{
    NonSeq,
    Seq
}

pub struct Timed<T> {
      pub value: T,
      pub cycles: u32,
}

pub trait Bus{
    fn read8(&mut self, addr: u32, access: Access) -> Timed<u8>;
    fn read16(&mut self, addr: u32, access: Access) -> Timed<u16>;
    fn read32(&mut self, addr: u32, access: Access) -> Timed<u32>;
    fn write8(&mut self, addr: u32, data: u8, access: Access) -> Timed<()>;
    fn write16(&mut self, addr: u32, data: u16, access: Access) -> Timed<()>;
    fn write32(&mut self, addr: u32, data: u32, access: Access) -> Timed<()>;
    fn internal_cycles(&mut self, cycles: u64 ); 
}
