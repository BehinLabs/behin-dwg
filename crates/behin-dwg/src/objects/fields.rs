//! Helpers for recurring field patterns in object bodies.

use crate::bits::{BitIo, HandleRef};
use crate::error::Result;

/// Bitwise equality for defaults, so `-0.0` is not mistaken for `0.0`.
pub trait SameBits {
    /// True when both values have identical bit patterns.
    fn same_bits(&self, other: &Self) -> bool;
}

impl SameBits for f64 {
    fn same_bits(&self, other: &Self) -> bool {
        self.to_bits() == other.to_bits()
    }
}

impl SameBits for i16 {
    fn same_bits(&self, other: &Self) -> bool {
        self == other
    }
}

impl SameBits for crate::bits::Point2 {
    fn same_bits(&self, o: &Self) -> bool {
        self.x.same_bits(&o.x) && self.y.same_bits(&o.y)
    }
}

/// A field that is stored only when `flags & bit` is clear (R2000+ TEXT-style
/// "data flags"). When absent, the value is `default`.
pub fn flagged<S: BitIo, T: Copy>(
    s: &mut S,
    flags: u8,
    bit: u8,
    v: &mut T,
    default: T,
    io: impl FnOnce(&mut S, &mut T) -> Result<()>,
) -> Result<()> {
    if flags & bit == 0 {
        io(s, v)
    } else {
        if s.is_reading() {
            *v = default;
        }
        Ok(())
    }
}

/// Data flags for writing: keep the flags as read, but clear any "absent" bit whose
/// value no longer equals its default.
pub fn writable_flags(stored: u8, checks: &[(u8, bool)]) -> u8 {
    checks.iter().fold(
        stored,
        |f, &(bit, is_default)| if is_default { f } else { f & !bit },
    )
}

/// Read/write `count` handles.
pub fn handles<S: BitIo>(s: &mut S, count: usize, v: &mut Vec<HandleRef>) -> Result<()> {
    if s.is_reading() {
        v.clear();
        for _ in 0..count {
            let mut h = HandleRef::default();
            s.handle(&mut h)?;
            v.push(h);
        }
    } else {
        v.resize(count, HandleRef::default());
        for h in v.iter_mut() {
            s.handle(h)?;
        }
    }
    Ok(())
}

/// Handles until the handle stream runs out (fewer than 8 bits left is padding).
pub fn handles_to_end<S: BitIo>(s: &mut S, v: &mut Vec<HandleRef>) -> Result<()> {
    if s.is_reading() {
        v.clear();
        while s.handles_remaining() >= 8 {
            let mut h = HandleRef::default();
            s.handle(&mut h)?;
            v.push(h);
        }
    } else {
        for h in v.iter_mut() {
            s.handle(h)?;
        }
    }
    Ok(())
}

/// Read/write a `Vec` of `count` items with `io`.
pub fn vec<S: BitIo, T: Default>(
    s: &mut S,
    count: usize,
    v: &mut Vec<T>,
    mut io: impl FnMut(&mut S, &mut T) -> Result<()>,
) -> Result<()> {
    if s.is_reading() {
        v.clear();
        for _ in 0..count {
            let mut item = T::default();
            io(s, &mut item)?;
            v.push(item);
        }
    } else {
        v.resize_with(count, T::default);
        for item in v.iter_mut() {
            io(s, item)?;
        }
    }
    Ok(())
}

/// A count written before a list: when writing, it is the list's length.
pub fn count_bl<S: BitIo>(s: &mut S, len: usize) -> Result<usize> {
    let mut n = len as i32;
    s.bl(&mut n)?;
    Ok(n.max(0) as usize)
}

/// Reads (or writes) a `BS` element count, clamping negative values to 0.
pub fn count_bs<S: BitIo>(s: &mut S, len: usize) -> Result<usize> {
    let mut n = len as i16;
    s.bs(&mut n)?;
    Ok(n as u16 as usize)
}
