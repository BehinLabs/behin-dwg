//! §28 Extended entity data: typed items decoded from an application's raw
//! EED bytes (see [`crate::objects::Eed`]).
//!
//! Each item is a one-byte code (DXF group code − 1000) and a value. Unlike the
//! rest of the object, EED values are not bit-coded.

use crate::bits::{BitReader, BitWriter, Point3};
use crate::error::{Error, Result};
use crate::text::Codepage;
use crate::version::Version;

/// One typed item of extended entity data; the doc on each variant gives its DXF group code.
#[derive(Debug, Clone, PartialEq)]
pub enum EedItem {
    /// 1000. Up to R2004 the codepage is stored with the string.
    String {
        /// Codepage number stored with the string (up to R2004).
        codepage: i16,
        /// The decoded text.
        value: String,
    },
    /// 1002: `{` (false) or `}` (true).
    Brace(bool),
    /// 1003: layer handle (8 bytes, most significant first).
    Layer(u64),
    /// 1004.
    Binary(Vec<u8>),
    /// 1005: entity handle.
    Handle(u64),
    /// 1010–1013 (code 10–13).
    Point(u8, Point3),
    /// 1040–1042 (code 40–42).
    Real(u8, f64),
    /// 1070.
    Short(i16),
    /// 1071.
    Long(i32),
}

impl EedItem {
    fn code(&self) -> u8 {
        match self {
            EedItem::String { .. } => 0,
            EedItem::Brace(_) => 2,
            EedItem::Layer(_) => 3,
            EedItem::Binary(_) => 4,
            EedItem::Handle(_) => 5,
            EedItem::Point(c, _) | EedItem::Real(c, _) => *c,
            EedItem::Short(_) => 70,
            EedItem::Long(_) => 71,
        }
    }
}

fn handle8(r: &mut BitReader) -> Result<u64> {
    Ok(u64::from_be_bytes(r.array::<8>()?))
}

/// Decode all items. `codepage` is used for pre-R2007 strings whose stored
/// codepage is not one we map specially.
pub fn decode(data: &[u8], version: Version, codepage: Codepage) -> Result<Vec<EedItem>> {
    let mut r = BitReader::new(data);
    let mut items = Vec::new();
    while r.remaining_bytes() > 0 {
        let code = r.rc()?;
        items.push(match code {
            0 => {
                if version.has_string_stream() {
                    let n = r.rs()? as u16 as usize;
                    r.check_bytes(n as u64 * 2)?;
                    let units: Vec<u16> = (0..n)
                        .map(|_| r.rs().map(|u| u as u16))
                        .collect::<Result<_>>()?;
                    EedItem::String {
                        codepage: 0,
                        value: String::from_utf16_lossy(&units),
                    }
                } else {
                    let n = r.rc()? as usize;
                    // The codepage is stored most significant byte first (found
                    // by reading our output in the ODA: 0x1E00 is not a codepage).
                    let cp = r.rs()?.swap_bytes();
                    let bytes = r.bytes(n)?;
                    EedItem::String {
                        codepage: cp,
                        value: codepage.decode(&bytes),
                    }
                }
            }
            2 => EedItem::Brace(r.rc()? != 0),
            3 => EedItem::Layer(handle8(&mut r)?),
            4 => {
                let n = r.rc()? as usize;
                EedItem::Binary(r.bytes(n)?)
            }
            5 => EedItem::Handle(handle8(&mut r)?),
            10..=13 => EedItem::Point(code, r.rd3()?),
            40..=42 => EedItem::Real(code, r.rd()?),
            70 => EedItem::Short(r.rs()?),
            71 => EedItem::Long(r.rl()?),
            c => {
                return Err(Error::invalid(
                    "EED",
                    format!("unknown item code {c} (DXF {})", 1000 + c as u32),
                ));
            }
        });
    }
    Ok(items)
}

/// Encode items back into raw EED bytes.
pub fn encode(items: &[EedItem], version: Version, codepage: Codepage) -> Result<Vec<u8>> {
    let mut w = BitWriter::new();
    for item in items {
        w.rc(item.code());
        match item {
            EedItem::String {
                codepage: cp,
                value,
            } => {
                if version.has_string_stream() {
                    let units: Vec<u16> = value.encode_utf16().collect();
                    w.rs(units.len() as i16);
                    for u in units {
                        w.rs(u as i16);
                    }
                } else {
                    let bytes = codepage.encode(value);
                    let n = u8::try_from(bytes.len())
                        .map_err(|_| Error::invalid("EED", "string longer than 255 bytes"))?;
                    w.rc(n);
                    w.rs(cp.swap_bytes());
                    w.bytes(&bytes);
                }
            }
            EedItem::Brace(close) => w.rc(*close as u8),
            EedItem::Layer(h) | EedItem::Handle(h) => w.bytes(&h.to_be_bytes()),
            EedItem::Binary(b) => {
                let n = u8::try_from(b.len())
                    .map_err(|_| Error::invalid("EED", "binary chunk longer than 255 bytes"))?;
                w.rc(n);
                w.bytes(b);
            }
            EedItem::Point(_, p) => w.rd3(*p),
            EedItem::Real(_, x) => w.rd(*x),
            EedItem::Short(x) => w.rs(*x),
            EedItem::Long(x) => w.rl(*x),
        }
    }
    Ok(w.into_bytes())
}
