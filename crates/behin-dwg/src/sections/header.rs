//! `AcDb:Header` (§9): the drawing's header (system) variables.

use std::collections::BTreeMap;

use super::framed::{self, Frame, Sentinels};
use super::header_vars::{Cond, Ty, VARS, Var};
use crate::bits::{BitIo, CmColor, Ctx, HandleRef, Point2, Point3, Rest};
use crate::container::FileInfo;
use crate::error::{Error, Result};
use crate::text::Codepage;
use crate::version::Version;

const SENTINELS: Sentinels = Sentinels {
    start: [
        0xCF, 0x7B, 0x1F, 0x23, 0xFD, 0xDE, 0x38, 0xA9, 0x5F, 0x7C, 0x68, 0xB8, 0x4E, 0x6D, 0x33,
        0x5F,
    ],
    end: [
        0x30, 0x84, 0xE0, 0xDC, 0x02, 0x21, 0xC7, 0x56, 0xA0, 0x83, 0x97, 0x47, 0xB1, 0x92, 0xCC,
        0xA0,
    ],
    what: "header section",
};

/// The value of one header variable; which variant is used follows from the variable's [`Ty`].
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// `B`.
    Bool(bool),
    /// `RC`: one raw byte.
    Byte(u8),
    /// `BS`.
    Short(i16),
    /// `BL`.
    Long(i32),
    /// `BLL`.
    LongLong(u64),
    /// `BD`.
    Double(f64),
    /// `2RD` point.
    Point2(Point2),
    /// `3BD` point.
    Point3(Point3),
    /// `TV` text.
    Text(String),
    /// Handle reference, as stored.
    Handle(HandleRef),
    /// `CMC` color.
    Color(CmColor),
}

impl Value {
    pub(crate) fn default_for(ty: Ty) -> Value {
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

/// Read or write a set of named values described by a [`Var`] table, in table
/// order. Shared by the header and DIMSTYLE.
pub fn io_table<S: BitIo>(
    vars: &mut BTreeMap<&'static str, Value>,
    table: &'static [Var],
    s: &mut S,
    what: &'static str,
) -> Result<()> {
    let version = s.version();
    for var in table.iter().filter(|v| v.present_in(version)) {
        if let Cond::IfEq(other, want) = var.cond
            && vars.get(other).and_then(Value::as_i64) != Some(want as i64)
        {
            continue;
        }
        let mut value = if s.is_reading() {
            Value::default_for(var.ty)
        } else {
            match vars.get(var.name) {
                Some(v) => v.coerce(var.ty).unwrap_or_else(|| v.clone()),
                None => Value::default_for(var.ty),
            }
        };
        io_value(s, var.ty, &mut value)
            .map_err(|e| Error::invalid(what, format!("{}: {e}", var.name)))?;
        if s.is_reading() {
            vars.insert(var.name, value);
        }
    }
    Ok(())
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
#[derive(Debug, Clone, PartialEq)]
pub struct Header {
    /// The variables stored for the file's version, by name.
    pub vars: BTreeMap<&'static str, Value>,
    /// Framing values kept for writing the section back.
    pub frame: Frame,
    /// Bits left in each stream after the last known variable, kept verbatim so
    /// the section can be written back unchanged.
    pub rest: Rest,
    /// Whether `T` strings were NUL-terminated (see [`Ctx::t_nul`]).
    pub t_nul: bool,
}

impl Header {
    /// The value of variable `name`, if present.
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.vars.get(name)
    }

    /// The handle reference of variable `name`; `None` if absent or not a handle.
    pub fn handle(&self, name: &str) -> Option<HandleRef> {
        match self.vars.get(name)? {
            Value::Handle(h) => Some(*h),
            _ => None,
        }
    }

    /// The double value of variable `name`; `None` if absent or not a double.
    pub fn f64(&self, name: &str) -> Option<f64> {
        match self.vars.get(name)? {
            Value::Double(d) => Some(*d),
            _ => None,
        }
    }

    /// The integer value of variable `name` (see [`Value::as_i64`]); `None` if absent or not an integer.
    pub fn int(&self, name: &str) -> Option<i64> {
        self.vars.get(name)?.as_i64()
    }

    /// The text of variable `name`; `None` if absent or not text.
    pub fn text(&self, name: &str) -> Option<&str> {
        match self.vars.get(name)? {
            Value::Text(t) => Some(t),
            _ => None,
        }
    }

    /// Read or write every variable present in this version, in spec order.
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        io_table(&mut self.vars, VARS, s, "header variable")
    }

    /// Parse the header section, starting at its sentinel.
    pub fn read(section: &[u8], version: Version, info: &FileInfo) -> Result<Header> {
        let ctx = Ctx::new(version).with_codepage(Codepage(info.codepage));
        let (mut dec, frame) = framed::open(section, &SENTINELS, ctx, info)?;
        let mut header = Header {
            frame,
            ..Header::default()
        };
        header.io(&mut dec)?;
        dec.rest(&mut header.rest)?;
        header.t_nul = dec.t_nul_seen.unwrap_or(true);
        Ok(header)
    }

    /// Serialise the header section, including sentinels and CRC.
    pub fn write(&self, version: Version, info: &FileInfo) -> Result<Vec<u8>> {
        let ctx = Ctx::new(version)
            .with_codepage(Codepage(info.codepage))
            .with_t_nul(self.t_nul);
        let mut enc = framed::encoder(ctx);
        let mut this = self.clone();
        this.io(&mut enc)?;
        enc.rest(&mut this.rest)?;
        Ok(framed::finish(enc, &SENTINELS, info, &self.frame))
    }
}

impl Default for Header {
    fn default() -> Self {
        Header {
            vars: BTreeMap::new(),
            frame: Frame::default(),
            rest: Rest::default(),
            t_nul: true,
        }
    }
}
