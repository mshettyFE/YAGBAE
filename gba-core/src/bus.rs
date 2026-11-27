//! System bus: address routing

#[cfg(test)]
pub mod test_bus;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Access{
    NonSeq,
    #[default] 
    Seq
}

/// The size of something on the bus: an access (how much it moves) or a device's data bus
/// (how much it can move at once).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    Byte,
    Half,
    Word,
}

impl Size {
    pub const fn bytes(self) -> u32 {
        match self {
            Size::Byte => 1,
            Size::Half => 2,
            Size::Word => 4,
        }
    }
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
    fn internal_cycles(&mut self, cycles: u32);
}
