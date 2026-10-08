//! Locating and building the R2007+ string stream (§20.1).
//!
//! In R2007+ objects (and the header and classes sections) all `TU` strings are
//! gathered at the end of the data stream. The last bit before the handle stream
//! says whether strings are present. If they are, the 16 bits before it hold the
//! string-stream size in bits. When the 0x8000 bit of that size is set, another 16
//! bits before it hold bits 15–30. The strings sit immediately before the size field(s).

use super::reader::BitReader;
use super::writer::BitWriter;
use crate::error::{Error, Result};

/// Bit range `[start, end)` of the string stream that ends before `endbit`, or `None`
/// if the presence flag is clear.
pub fn find_string_stream(data: &[u8], endbit: u64) -> Result<Option<(u64, u64)>> {
    let bad = || Error::invalid("string stream", format!("does not fit before bit {endbit}"));
    let flag = endbit.checked_sub(1).ok_or_else(bad)?;
    let mut r = BitReader::new(data);
    r.set_position(flag)?;
    if !r.b()? {
        return Ok(None);
    }
    let mut size_at = flag.checked_sub(16).ok_or_else(bad)?;
    r.set_position(size_at)?;
    let mut size = r.rs()? as u16 as u64;
    if size & 0x8000 != 0 {
        size_at = size_at.checked_sub(16).ok_or_else(bad)?;
        r.set_position(size_at)?;
        let hi = r.rs()? as u16 as u64;
        size = (size & 0x7FFF) | (hi << 15);
    }
    let start = size_at.checked_sub(size).ok_or_else(bad)?;
    Ok(Some((start, size_at)))
}

/// Append a string stream (or just the absent flag) to `data`, producing the layout
/// [`find_string_stream`] expects to find before the handle stream.
pub fn append_string_stream(data: &mut BitWriter, strings: Option<&BitWriter>) {
    let Some(strings) = strings.filter(|s| s.bit_len() > 0) else {
        data.b(false);
        return;
    };
    let size = strings.bit_len();
    data.append(strings);
    if size >= 0x8000 {
        data.rs((size >> 15) as u16 as i16);
        data.rs(((size & 0x7FFF) | 0x8000) as u16 as i16);
    } else {
        data.rs(size as i16);
    }
    data.b(true);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_small_and_large() {
        for n in [0u64, 5, 0x7FFF, 0x8000, 0x12345] {
            let mut data = BitWriter::new();
            data.bits(0b101, 3);
            let mut s = BitWriter::new();
            for i in 0..n {
                s.b(i % 3 == 0);
            }
            append_string_stream(&mut data, Some(&s));
            let end = data.bit_len();
            let bytes = data.into_bytes();
            let found = find_string_stream(&bytes, end).unwrap();
            if n == 0 {
                assert_eq!(found, None);
            } else {
                assert_eq!(found, Some((3, 3 + n)));
            }
        }
    }
}
