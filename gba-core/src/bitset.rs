//! Sets of an enum's members, stored as a register's bits: `BitSet<E>`.
//!
//! For registers that are sets rather than layouts: each bit says whether one thing is in, as
//! `IE` / `IF` do for interrupt sources and `KEYINPUT` / `KEYCNT` for keys. (Layouts, where
//! bits group into values, are `Field`s.) The member's enum discriminant is its bit, so the
//! type can't drift from the register.

use std::fmt;
use std::marker::PhantomData;

use crate::bits::one_positions;

/// An enum whose members are bits of a 16-bit register.
pub trait Member: Copy + fmt::Debug + 'static {
    /// Every member, in bit order: `ALL[n]` is the member at bit `n`. The members are bits
    /// `0..ALL.len()`; any higher bits a register has are "no member".
    const ALL: &'static [Self];

    /// The member's bit position (its discriminant).
    fn position(self) -> u32;
}

/// A set of `E`s, as a register holds them: bit `n` set = `E::ALL[n]` in the set. 
pub struct BitSet<E> {
    bits: u16,
    member: PhantomData<E>,
}

/// By hand, and without an `E: Serialize` bound: only `bits` is stored (`PhantomData` isn't).
impl<E> serde::Serialize for BitSet<E> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serde::Serialize::serialize(&self.bits, serializer)
    }
}

impl<'de, E> serde::Deserialize<'de> for BitSet<E> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(BitSet::from_bits(<u16 as serde::Deserialize>::deserialize(deserializer)?))
    }
}

// By hand rather than derived, as for `Field`: a derive would require `E: Default` etc., which
// a plain enum doesn't have.
impl<E> Clone for BitSet<E> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<E> Copy for BitSet<E> {}
impl<E> PartialEq for BitSet<E> {
    fn eq(&self, other: &Self) -> bool {
        self.bits == other.bits
    }
}
impl<E> Eq for BitSet<E> {}
impl<E> Default for BitSet<E> {
    /// The empty set.
    fn default() -> Self {
        BitSet::from_bits(0)
    }
}

/// The members, then the raw bits: `{VBlank, Dma0} (0xc101)`.
impl<E: Member> fmt::Debug for BitSet<E> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_set().entries(self.iter()).finish()?;
        write!(f, " ({:#06x})", self.bits)
    }
}

impl<E> BitSet<E> {
    /// From a raw register value.
    pub const fn from_bits(bits: u16) -> BitSet<E> {
        BitSet { bits, member: PhantomData }
    }

    /// The raw register value.
    pub const fn bits(self) -> u16 {
        self.bits
    }

    /// Remove every member of `other`.
    pub const fn remove_all(&mut self, other: BitSet<E>) {
        self.bits &= !other.bits;
    }

    pub const fn intersection(self, other: BitSet<E>) -> BitSet<E> {
        BitSet::from_bits(self.bits & other.bits)
    }

    pub const fn is_empty(self) -> bool {
        self.bits == 0
    }
}

impl<E: Member> BitSet<E> {
    /// `member`'s bit, alone.
    fn bit(member: E) -> u16 {
        1 << member.position()
    }

    pub fn insert(&mut self, member: E) {
        self.bits |= Self::bit(member);
    }

    pub fn contains(self, member: E) -> bool {
        self.bits & Self::bit(member) != 0
    }

    /// The members in the set, in bit order. Bits with no member are skipped.
    pub fn iter(self) -> impl Iterator<Item = E> {
        one_positions(self.bits as u32).filter_map(|n| E::ALL.get(n as usize).copied())
    }
}

/// The set of the members given, e.g. `[Button::A, Button::Start].into_iter().collect()`.
impl<E: Member> FromIterator<E> for BitSet<E> {
    fn from_iter<I: IntoIterator<Item = E>>(members: I) -> BitSet<E> {
        let mut set = BitSet::default();
        for member in members {
            set.insert(member);
        }
        set
    }
}

#[cfg(test)]
mod tests;
