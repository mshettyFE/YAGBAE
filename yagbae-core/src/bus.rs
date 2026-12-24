//! System bus: address routing

#[cfg(test)]
pub mod test_bus;

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Access {
    NonSeq,
    #[default]
    Seq,
}

/// The size of something on the bus: an access (how much it moves) or a device's data bus
/// (how much it can move at once).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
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

/// The value types a bus access moves: `u8`, `u16`, `u32`.
pub trait Width: Copy {
    const SIZE: Size;
    /// The low `SIZE` bytes of `value`.
    fn from_u32(value: u32) -> Self;
    fn to_u32(self) -> u32;
}

impl Width for u8 {
    const SIZE: Size = Size::Byte;
    fn from_u32(value: u32) -> u8 {
        value as u8
    }
    fn to_u32(self) -> u32 {
        self as u32
    }
}

impl Width for u16 {
    const SIZE: Size = Size::Half;
    fn from_u32(value: u32) -> u16 {
        value as u16
    }
    fn to_u32(self) -> u32 {
        self as u32
    }
}

impl Width for u32 {
    const SIZE: Size = Size::Word;
    fn from_u32(value: u32) -> u32 {
        value
    }
    fn to_u32(self) -> u32 {
        self
    }
}

pub struct Timed<T> {
    pub value: T,
    /// The access's cycle cost. Time is advanced inside the access itself; only tests read it back.
    #[cfg(test)]
    pub cycles: u32,
}

pub trait Bus {
    fn read8(&mut self, addr: u32, access: Access) -> Timed<u8>;
    fn read16(&mut self, addr: u32, access: Access) -> Timed<u16>;
    fn read32(&mut self, addr: u32, access: Access) -> Timed<u32>;
    fn write8(&mut self, addr: u32, data: u8, access: Access) -> Timed<()>;
    fn write16(&mut self, addr: u32, data: u16, access: Access) -> Timed<()>;
    fn write32(&mut self, addr: u32, data: u32, access: Access) -> Timed<()>;
    fn internal_cycles(&mut self, cycles: u32);

    /// An instruction fetch (THUMB). The CPU fetches through these and nothing else, so a bus
    /// can tell code fetches from data reads: the GamePak prefetch buffer, open bus (the last
    /// fetched opcode) and BIOS read protection all depend on it, and a profile can separate
    /// "this code ran" from "this data was read". By default, the same as a read.
    fn fetch16(&mut self, addr: u32, access: Access) -> Timed<u16> {
        self.read16(addr, access)
    }

    /// An instruction fetch (ARM). See `fetch16`.
    fn fetch32(&mut self, addr: u32, access: Access) -> Timed<u32> {
        self.read32(addr, access)
    }
}
