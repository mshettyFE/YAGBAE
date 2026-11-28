//! Named bit fields of opcodes and registers: `Field<T>`. See `design/bit.md`.
//!
//! A field is a position and a width (`Field::new(lo, width)`), defined once as a constant and
//! then used to read (`get`, `flag`) and write (`put`, `put_flag`) those bits of a `T`. Built on
//! `bits::bit` / `bits::bits`.

use std::fmt;
use std::marker::PhantomData;

use crate::bits::{bit, bits, merge_bits};
use crate::bus::Width;

/// A bit field of a `T`: `width` bits starting at bit `lo`, of an opcode or a register. 
/// `T` is the register's width (`u16`, or `u32` by default, which opcodes use) Enables compile time
/// sanity checks in `Field::new(lo, width)`.
pub(crate) struct Field<T = u32> {
    lo: u32,
    width: u32,
    register: PhantomData<T>,
}

// By hand rather than derived: a derive would require `T: Clone` etc. for some member in Field.
// `PhantomData` provides T to satisfy the compiler without allocating any memory.
impl<T> Clone for Field<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Field<T> {}
impl<T> PartialEq for Field<T> {
    fn eq(&self, other: &Self) -> bool {
        (self.lo, self.width) == (other.lo, other.width)
    }
}
impl<T> Eq for Field<T> {}
impl<T> fmt::Debug for Field<T> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Field {{ lo: {}, width: {} }}", self.lo, self.width)
    }
}

impl<T: Width> Field<T> {
    pub(crate) const fn new(lo: u32, width: u32) -> Field<T> {
        assert!(width >= 1 && lo + width <= T::SIZE.bytes() * u8::BITS, "the field doesn't fit its register");
        Field { lo, width, register: PhantomData }
    }

    /// A single-bit field.
    pub(crate) const fn bit(n: u32) -> Field<T> {
        Field::new(n, 1)
    }

    /// The bits the field covers, as a `u32` whatever `T` is. What the typed `mask` (below)
    /// is built from.
    const fn mask_bits(self) -> u32 {
        let ones = if self.width == 32 { u32::MAX } else { (1 << self.width) - 1 };
        ones << self.lo
    }

    /// The field's value, shifted down to bit 0.
    #[inline]
    pub(crate) fn get(self, value: T) -> T {
        T::from_u32(bits(value.to_u32(), self.lo + self.width - 1, self.lo))
    }

    /// A single-bit field's value as a `bool`.
    #[inline]
    pub(crate) fn flag(self, value: T) -> bool {
        debug_assert!(self.width == 1);
        bit(value.to_u32(), self.lo)
    }

    /// `value` moved into the field's position, zeros elsewhere: a piece for building an opcode
    /// or register value from scratch, OR-ed with other pieces. To change a field of a value that
    /// already exists, use `set`: OR-ing can't clear bits.
    #[inline]
    pub(crate) fn put(self, value: T) -> T {
        let value = value.to_u32();
        debug_assert!(self.width == 32 || value < (1 << self.width), "value does not fit the field");
        T::from_u32(value << self.lo)
    }

    /// `put` for a single-bit field.
    #[inline]
    pub(crate) fn put_flag(self, set: bool) -> T {
        debug_assert!(self.width == 1);
        T::from_u32((set as u32) << self.lo)
    }

    /// Replace this field's bits in `register` with `value`; every other bit stays as it was.
    /// Writes by the program come with a byte mask instead (`ByteMask::merge_writable`).
    #[inline]
    pub(crate) fn set(self, register: &mut T, value: T) {
        let merged = merge_bits(register.to_u32(), self.put(value).to_u32(), self.mask_bits());
        *register = T::from_u32(merged);
    }

    /// `set` for a single-bit field.
    #[inline]
    pub(crate) fn set_flag(self, register: &mut T, on: bool) {
        debug_assert!(self.width == 1);
        self.set(register, T::from_u32(on as u32));
    }
}

/// `mask`, typed as the register: one inherent impl per width. A `const fn` in the generic
/// `impl<T: Width>` can't make a `T` (that takes `Width::from_u32`, a trait method), but an
/// impl on a concrete `Field<u16>` can just cast. So register masks combine fields in `const`s,
/// in the register's own type: `const WRITABLE: u16 = A.mask() | B.mask()`.
macro_rules! typed_mask {
    ($($t:ty),*) => {$(
        impl Field<$t> {
            /// The bits the field covers, as a mask of the register's type.
            pub(crate) const fn mask(self) -> $t {
                self.mask_bits() as $t
            }
        }
    )*};
}
typed_mask!(u8, u16, u32);

#[cfg(test)]
mod tests;
