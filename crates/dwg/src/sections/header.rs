//! `AcDb:Header` (§9): the drawing's header (system) variables.

use std::collections::BTreeMap;

use super::header_vars::{Cond, Ty, VARS};
use crate::bits::{
    BitIo, BitReader, BitWriter, CmColor, Ctx, Decoder, Encoder, HandleRef, Point2, Point3,
    append_string_stream, find_string_stream,
};
use crate::checksum::crc8;
use crate::container::FileInfo;
use crate::error::{Error, Result};
use crate::text::Codepage;
use crate::version::Version;

pub const START_SENTINEL: [u8; 16] = [
    0xCF, 0x7B, 0x1F, 0x23, 0xFD, 0xDE, 0x38, 0xA9, 0x5F, 0x7C, 0x68, 0xB8, 0x4E, 0x6D, 0x33, 0x5F,
];
pub const END_SENTINEL: [u8; 16] = [
    0x30, 0x84, 0xE0, 0xDC, 0x02, 0x21, 0xC7, 0x56, 0xA0, 0x83, 0x97, 0x47, 0xB1, 0x92, 0xCC, 0xA0,
];
const CRC_SEED: u16 = 0xC0C1;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Bool(bool),
    Byte(u8),
    Short(i16),
    Long(i32),
    LongLong(u64),
    Double(f64),
    Point2(Point2),
    Point3(Point3),
    Text(String),
    Handle(HandleRef),
    Color(CmColor),
}

impl Value {
    fn default_for(ty: Ty) -> Value {
        match ty {
            Ty::B => Value::Bool(false),
            Ty::BS => Value::Short(0),
            Ty::BL => Value::Long(0),
            Ty::BLL => Value::LongLong(0),
            Ty::BD => Value::Double(0.0),
            Ty::RC => Value::Byte(0),
            Ty::Rd2 => Value::Point2(Point2::default()),
            Ty::Bd3 => Value::Point3(Point3::default()),
            Ty::TV => Value::Text(String::new()),
            Ty::H | Ty::HData => Value::Handle(HandleRef::default()),
            Ty::CMC => Value::Color(CmColor::default()),
        }
    }

    /// Integer view of any integral value.
    pub fn as_i64(&self) -> Option<i64> {
        Some(match *self {
            Value::Bool(b) => b as i64,
            Value::Byte(v) => v as i64,
            Value::Short(v) => v as i64,
            Value::Long(v) => v as i64,
            Value::LongLong(v) => v as i64,
            _ => return None,
        })
    }

    /// Convert to the representation `ty` needs, if that loses nothing.
    fn coerce(&self, ty: Ty) -> Option<Value> {
        let int = self.as_i64();
        Some(match ty {
            Ty::B => Value::Bool(int? != 0),
            Ty::RC => Value::Byte(u8::try_from(int?).ok()?),
            Ty::BS => Value::Short(i16::try_from(int?).ok()?),
            Ty::BL => Value::Long(i32::try_from(int?).ok()?),
            Ty::BLL => Value::LongLong(u64::try_from(int?).ok()?),
            _ => return None,
        })
    }
}

fn io_value<S: BitIo>(s: &mut S, ty: Ty, v: &mut Value) -> Result<()> {
    match (ty, v) {
        (Ty::B, Value::Bool(x)) => s.b(x),
        (Ty::BS, Value::Short(x)) => s.bs(x),
        (Ty::BL, Value::Long(x)) => s.bl(x),
        (Ty::BLL, Value::LongLong(x)) => s.bll(x),
        (Ty::BD, Value::Double(x)) => s.bd(x),
        (Ty::RC, Value::Byte(x)) => s.rc(x),
        (Ty::Rd2, Value::Point2(p)) => s.rd2(p),
        (Ty::Bd3, Value::Point3(p)) => s.bd3(p),
        (Ty::TV, Value::Text(t)) => s.tv(t),
        (Ty::H, Value::Handle(h)) => s.handle(h),
        (Ty::HData, Value::Handle(h)) => s.data_handle(h),
        (Ty::CMC, Value::Color(c)) => s.cmc(c),
        (ty, v) => Err(Error::invalid(
            "header variable",
            format!("{v:?} cannot be stored as {ty:?}"),
        )),
    }
}

/// Header variables, keyed by name (see [`super::header_vars::VARS`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Header {
    pub vars: BTreeMap<&'static str, Value>,
    /// R2010+ with maintenance version > 3, and R2018+: the RL after the section size.
    pub size_hi: Option<i32>,
    /// Bits after the last known variable (before the string stream in R2007+),
    /// kept verbatim so the section can be written back unchanged.
    pub trailing: BitWriter,
}

impl Header {
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.vars.get(name)
    }

    pub fn handle(&self, name: &str) -> Option<HandleRef> {
        match self.vars.get(name)? {
            Value::Handle(h) => Some(*h),
            _ => None,
        }
    }

    pub fn f64(&self, name: &str) -> Option<f64> {
        match self.vars.get(name)? {
            Value::Double(d) => Some(*d),
            _ => None,
        }
    }

    pub fn int(&self, name: &str) -> Option<i64> {
        self.vars.get(name)?.as_i64()
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        match self.vars.get(name)? {
            Value::Text(t) => Some(t),
            _ => None,
        }
    }

    /// Read or write every variable present in this version, in spec order.
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let version = s.version();
        for var in VARS.iter().filter(|v| v.present_in(version)) {
            if let Cond::IfEq(other, want) = var.cond
                && self.int(other) != Some(want as i64)
            {
                continue;
            }
            let mut value = if s.is_reading() {
                Value::default_for(var.ty)
            } else {
                match self.vars.get(var.name) {
                    Some(v) => v.coerce(var.ty).unwrap_or_else(|| v.clone()),
                    None => Value::default_for(var.ty),
                }
            };
            io_value(s, var.ty, &mut value)
                .map_err(|e| Error::invalid("header variable", format!("{}: {e}", var.name)))?;
            if s.is_reading() {
                self.vars.insert(var.name, value);
            }
        }
        Ok(())
    }

    fn has_size_hi(version: Version, info: &FileInfo) -> bool {
        version >= Version::R2018 || (version >= Version::R2010 && info.maint_version > 3)
    }

    /// Parse the header section, starting at its sentinel.
    pub fn read(section: &[u8], version: Version, info: &FileInfo) -> Result<Header> {
        let ctx = Ctx {
            version,
            codepage: Codepage(info.codepage),
        };
        let mut r = BitReader::new(section);
        r.sentinel(&START_SENTINEL, "header section")?;
        let size = r.rl()? as u32 as u64;
        let size_hi = if Self::has_size_hi(version, info) {
            Some(r.rl()?)
        } else {
            None
        };
        let data_start = r.position();
        let data_end = data_start + size * 8;
        let crc_at = (data_end / 8) as usize;
        if crc_at + 2 + 16 > section.len() {
            return Err(Error::invalid(
                "header section",
                format!("size {size} exceeds section"),
            ));
        }
        let stored = u16::from_le_bytes([section[crc_at], section[crc_at + 1]]);
        let computed = crc8(CRC_SEED, &section[16..crc_at]);
        if stored != computed {
            return Err(Error::Checksum {
                what: "header section",
                expected: stored as u64,
                computed: computed as u64,
            });
        }
        BitReader::new(&section[crc_at + 2..]).sentinel(&END_SENTINEL, "header section end")?;

        let mut data = BitReader::with_end(section, data_end);
        data.set_position(data_start)?;
        let mut dec = if version.has_string_stream() {
            // The bit size counts from the start of the data, and the handle stream
            // follows immediately; strings sit just before it.
            let bit_size = data.rl()? as u32 as u64;
            let endbit = data_start + bit_size;
            if endbit > data_end {
                return Err(Error::invalid(
                    "header section",
                    "bit size past end of data",
                ));
            }
            let strings = find_string_stream(section, endbit)?.map(|(s, e)| {
                let mut sr = BitReader::with_end(section, e);
                sr.set_position(s)
                    .expect("string stream start within bounds");
                sr
            });
            let mut handles = BitReader::with_end(section, data_end);
            handles.set_position(endbit)?;
            data.set_end(endbit);
            Decoder {
                data,
                strings,
                handles: Some(handles),
                ctx,
            }
        } else {
            Decoder::new(data, ctx)
        };
        let mut header = Header {
            vars: BTreeMap::new(),
            size_hi,
            trailing: BitWriter::new(),
        };
        header.io(&mut dec)?;
        header.trailing = dec.data.take_bits(dec.data.remaining_bits())?;
        Ok(header)
    }

    /// Serialise the header section, including sentinels and CRC.
    pub fn write(&self, version: Version, info: &FileInfo) -> Result<Vec<u8>> {
        let ctx = Ctx {
            version,
            codepage: Codepage(info.codepage),
        };
        let mut enc = if version.has_string_stream() {
            Encoder::split(ctx)
        } else {
            Encoder::new(ctx)
        };
        if version.has_string_stream() {
            enc.data.rl(0); // bit size, patched below
        }
        self.clone().io(&mut enc)?;
        enc.data.append(&self.trailing);
        let mut data = enc.data;
        if version.has_string_stream() {
            append_string_stream(&mut data, enc.strings.as_ref());
            let bit_size = data.bit_len();
            data.patch_bits(0, (bit_size as u32).swap_bytes() as u64, 32);
            data.append(enc.handles.as_ref().expect("split encoder has handles"));
        }
        data.align_to_byte();
        let data = data.into_bytes();

        let mut out = BitWriter::new();
        out.bytes(&START_SENTINEL);
        out.rl(data.len() as i32);
        if Self::has_size_hi(version, info) {
            out.rl(self.size_hi.unwrap_or(0));
        }
        out.bytes(&data);
        let crc = crc8(CRC_SEED, &out.as_bytes()[16..]);
        out.rs(crc as i16);
        out.bytes(&END_SENTINEL);
        Ok(out.into_bytes())
    }
}
