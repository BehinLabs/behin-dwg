//! [`DxfIo`]: one description of an object's DXF tags, used for both writing
//! and reading (like [`crate::bits::BitIo`] for the binary format).
//!
//! The writer appends tags. The reader works on one object's tags with a
//! cursor: each call looks for its group code from the cursor to the end of the
//! current subclass (the next `100` tag), then anywhere unused in the subclass.
//! A missing tag leaves the field unchanged (its default), so files that omit
//! default values, or order tags differently, still read.

use crate::bits::{Handle, HandleRef, Point2, Point3};
use crate::dxf::tags::{Kind, Tag, Value, kind};
use crate::error::{Error, Result};
use crate::version::Version;

/// A table whose records are referenced by name in DXF.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NameTable {
    /// `LAYER` table.
    Layer,
    /// `LTYPE` table.
    Ltype,
    /// `STYLE` table.
    Style,
    /// `DIMSTYLE` table.
    DimStyle,
    /// `UCS` table.
    Ucs,
    /// `VIEW` table.
    View,
    /// `VPORT` table.
    Vport,
    /// `APPID` table.
    AppId,
    /// Block records (`BLOCK_RECORD` table).
    Block,
    /// Multiline styles, which are named by their dictionary key rather than a table.
    MlineStyle,
}

/// A numeric field type: converted from any numeric tag on reading, and
/// written as the type the group code calls for.
pub trait Num: Copy + PartialEq {
    /// The value as a 64-bit integer.
    fn to_i64(self) -> i64;
    /// The value as a double.
    fn to_f64(self) -> f64;
    /// The type's value for an integer.
    fn from_i64(v: i64) -> Self;
    /// The type's value for a double.
    fn from_f64(v: f64) -> Self;
}

macro_rules! num_int {
    ($($t:ty),*) => {$(
        impl Num for $t {
            fn to_i64(self) -> i64 { self as i64 }
            fn to_f64(self) -> f64 { self as f64 }
            fn from_i64(v: i64) -> Self { v as $t }
            fn from_f64(v: f64) -> Self { v as $t }
        }
    )*};
}
num_int!(i8, u8, i16, u16, i32, u32, i64, u64);

impl Num for bool {
    fn to_i64(self) -> i64 {
        self as i64
    }
    fn to_f64(self) -> f64 {
        self as i64 as f64
    }
    fn from_i64(v: i64) -> Self {
        v != 0
    }
    fn from_f64(v: f64) -> Self {
        v != 0.0
    }
}

impl Num for f64 {
    fn to_i64(self) -> i64 {
        self as i64
    }
    fn to_f64(self) -> f64 {
        self
    }
    fn from_i64(v: i64) -> Self {
        v as f64
    }
    fn from_f64(v: f64) -> Self {
        v
    }
}

/// The value a group code stores for a number.
pub fn num_value<T: Num>(code: i16, v: T) -> Value {
    match kind(code) {
        Kind::Real => Value::Real(v.to_f64()),
        Kind::Short => Value::Short(v.to_i64() as i16),
        Kind::Long => Value::Long(v.to_i64() as i32),
        Kind::LongLong => Value::LongLong(v.to_i64()),
        Kind::Bool => Value::Bool(v.to_i64() != 0),
        Kind::Handle => Value::Handle(v.to_i64() as u64),
        Kind::Str => Value::Str(v.to_i64().to_string()),
        Kind::Binary => Value::Binary(Vec::new()),
    }
}

fn value_num<T: Num>(v: &Value) -> Option<T> {
    Some(match v {
        Value::Real(x) => T::from_f64(*x),
        Value::Str(s) => {
            let s = s.trim();
            match s.parse::<i64>() {
                Ok(i) => T::from_i64(i),
                Err(_) => T::from_f64(s.parse().ok()?),
            }
        }
        other => T::from_i64(other.as_i64()?),
    })
}

/// The DWG reference code a DXF handle group code implies.
pub fn ref_code(code: i16) -> u8 {
    match code {
        330..=339 => HandleRef::SOFT_POINTER,
        350..=359 => HandleRef::SOFT_OWNER,
        360..=369 => HandleRef::HARD_OWNER,
        5 | 105 => 0,
        _ => HandleRef::HARD_POINTER,
    }
}

/// One description of an object's DXF tags that both [`DxfWriter`] and [`DxfReader`] implement.
pub trait DxfIo {
    /// The DXF version being written or read.
    fn version(&self) -> Version;
    /// Name resolution for helpers that need more than one lookup.
    fn names(&self) -> &dyn Names;
    /// True for a [`DxfReader`] (values are overwritten), false for a [`DxfWriter`].
    fn is_reading(&self) -> bool;

    /// A subclass marker (`100`). Reading moves to that subclass if present.
    fn subclass(&mut self, name: &str) -> Result<()>;
    /// A string at group code `code`.
    fn str(&mut self, code: i16, v: &mut String) -> Result<()>;
    /// A number at group code `code`, written in the type that code calls for.
    fn num<T: Num>(&mut self, code: i16, v: &mut T) -> Result<()>;
    /// A 3D point at `code`, `code + 10`, `code + 20`.
    fn point(&mut self, code: i16, v: &mut Point3) -> Result<()>;
    /// A 2D point at `code`, `code + 10`.
    fn point2(&mut self, code: i16, v: &mut Point2) -> Result<()>;
    /// A handle written as hex.
    fn handle(&mut self, code: i16, v: &mut HandleRef) -> Result<()>;
    /// A reference written as the referenced record's name.
    fn name_ref(&mut self, code: i16, v: &mut HandleRef, table: NameTable) -> Result<()>;
    /// Binary data as a run of `code` tags (at most 127 bytes each).
    fn binary(&mut self, code: i16, v: &mut Vec<u8>) -> Result<()>;
    /// Reading: whether the next unread tag of the subclass has this code.
    /// Writing: `present`.
    fn has(&mut self, code: i16, present: bool) -> bool;
    /// Reading: whether an unread tag with this code is anywhere in the
    /// subclass. Writing: `present`.
    fn exists(&mut self, code: i16, present: bool) -> bool;
    /// Raw tags: written as they are; reading takes every unread tag from the
    /// cursor to the end of the subclass.
    fn raw_tags(&mut self, v: &mut Vec<Tag>) -> Result<()>;

    // Helpers.

    /// A number that is written only when it differs from `default` (and is
    /// `default` when absent on reading).
    fn num_or<T: Num>(&mut self, code: i16, v: &mut T, default: T) -> Result<()> {
        if self.is_reading() {
            if self.exists(code, false) {
                return self.num(code, v);
            }
            *v = default;
        } else if *v != default {
            self.num(code, v)?;
        }
        Ok(())
    }

    /// A point that is written only when it differs from `default` (and is
    /// `default` when absent on reading).
    fn point_or(&mut self, code: i16, v: &mut Point3, default: Point3) -> Result<()> {
        if self.is_reading() {
            if self.exists(code, false) {
                return self.point(code, v);
            }
            *v = default;
        } else if *v != default {
            self.point(code, v)?;
        }
        Ok(())
    }

    /// An angle stored in radians and written in degrees.
    fn angle(&mut self, code: i16, v: &mut f64) -> Result<()> {
        let mut d = v.to_degrees();
        self.num(code, &mut d)?;
        if self.is_reading() {
            *v = d.to_radians();
        }
        Ok(())
    }

    /// An angle in degrees, written only when not zero.
    fn angle_or0(&mut self, code: i16, v: &mut f64) -> Result<()> {
        if self.is_reading() || *v != 0.0 {
            self.angle(code, v)?;
        }
        Ok(())
    }

    /// A 2D point plus an elevation, written as a 3D point.
    fn point_elev(&mut self, code: i16, v: &mut Point2, elevation: &mut f64) -> Result<()> {
        let mut p = Point3::new(v.x, v.y, *elevation);
        self.point(code, &mut p)?;
        if self.is_reading() {
            *v = Point2 { x: p.x, y: p.y };
            *elevation = p.z;
        }
        Ok(())
    }

    /// A 2D point written with a zero Z.
    fn point2z(&mut self, code: i16, v: &mut Point2) -> Result<()> {
        let mut z = 0.0;
        self.point_elev(code, v, &mut z)
    }

    /// An ACI colour (`62`-style code): the index only.
    fn color_index(&mut self, code: i16, v: &mut crate::bits::CmColor) -> Result<()> {
        self.cm_color(code, 0, v)
    }

    /// A CMC colour: index at `code` and, for a true colour from R2004, the RGB
    /// value at `code_rgb` (0: none).
    fn cm_color(&mut self, code: i16, code_rgb: i16, v: &mut crate::bits::CmColor) -> Result<()> {
        use crate::dxf::header::{cmc_from_index, cmc_index};
        let ver = self.version();
        let mut index = cmc_index(v);
        self.num(code, &mut index)?;
        let true_color = ver >= Version::R2004 && v.rgb >> 24 == 0xC2;
        let mut rgb = (v.rgb & 0xFF_FFFF) as i32;
        if code_rgb != 0 && ver >= Version::R2004 && (true_color || self.is_reading()) {
            if self.is_reading() && !self.exists(code_rgb, false) {
                *v = cmc_from_index(index, None, ver);
                return Ok(());
            }
            self.num(code_rgb, &mut rgb)?;
            if self.is_reading() {
                *v = cmc_from_index(index, Some(rgb as u32), ver);
            }
        } else if self.is_reading() {
            *v = cmc_from_index(index, None, ver);
        }
        Ok(())
    }

    /// A colour as its raw 32-bit word (method byte and value), as MLEADER,
    /// MLEADERSTYLE and table objects store it in DXF.
    /// Before R2004 the colour is an index only; the word is made from it.
    fn color_word(&mut self, code: i16, v: &mut crate::bits::CmColor) -> Result<()> {
        use crate::dxf::header::{cmc_from_index, cmc_index};
        let mut w = if v.rgb >> 24 >= 0xC0 {
            v.rgb
        } else {
            cmc_from_index(v.index, None, Version::R2004).rgb
        } as i32;
        self.num(code, &mut w)?;
        if self.is_reading() {
            let word = crate::bits::CmColor {
                rgb: w as u32,
                ..Default::default()
            };
            if self.version() >= Version::R2004 {
                *v = word;
            } else {
                *v = crate::bits::CmColor {
                    index: cmc_index(&word),
                    ..Default::default()
                };
            }
        }
        Ok(())
    }

    /// An extrusion (`210`), omitted when it is the Z axis (or, as some DWG
    /// fields store the default, zero).
    fn extrusion(&mut self, v: &mut Point3) -> Result<()> {
        if self.is_reading() {
            if !self.exists(210, false) {
                if *v == Point3::default() {
                    *v = Point3::Z_AXIS;
                }
                return Ok(());
            }
            return self.point(210, v);
        }
        if *v == Point3::default() {
            return Ok(());
        }
        // Normals within the geometric tolerance (1e-10) of the Z axis are the
        // Z axis, as AutoCAD and the ODA treat them. Writing the noise would
        // make readers rotate the entity out of its plane.
        const TOL: f64 = 1e-10;
        if v.x.abs() <= TOL && v.y.abs() <= TOL && (v.z - 1.0).abs() <= TOL {
            return Ok(());
        }
        self.point_or(210, v, Point3::Z_AXIS)
    }

    /// A by-name reference omitted when it names `default`; reading a missing
    /// tag resolves `default`.
    fn name_ref_or(
        &mut self,
        code: i16,
        v: &mut HandleRef,
        table: NameTable,
        default: &str,
    ) -> Result<()>;

    /// A string that is written only when not empty.
    fn str_opt(&mut self, code: i16, v: &mut String) -> Result<()> {
        if self.is_reading() || !v.is_empty() {
            self.str(code, v)?;
        }
        Ok(())
    }

    /// A handle that is written only when not null.
    fn handle_opt(&mut self, code: i16, v: &mut HandleRef) -> Result<()> {
        if self.is_reading() || !v.is_null() {
            self.handle(code, v)?;
        }
        Ok(())
    }

    /// An optional handle (absent ↔ `None`).
    fn handle_option(&mut self, code: i16, v: &mut Option<HandleRef>) -> Result<()> {
        if self.is_reading() {
            if self.exists(code, false) {
                let mut h = HandleRef::default();
                self.handle(code, &mut h)?;
                *v = Some(h);
            }
            return Ok(());
        }
        if let Some(h) = v
            && !h.is_null()
        {
            self.handle(code, h)?;
        }
        Ok(())
    }

    /// A list with its count at `count_code`; `item` reads or writes one
    /// element.
    fn list<T: Default>(
        &mut self,
        count_code: i16,
        v: &mut Vec<T>,
        mut item: impl FnMut(&mut Self, &mut T) -> Result<()>,
    ) -> Result<()>
    where
        Self: Sized,
    {
        let mut n = v.len() as i64;
        self.num(count_code, &mut n)?;
        if self.is_reading() {
            v.clear();
            // Never trust a count for preallocation.
            for _ in 0..n.clamp(0, 1 << 24) {
                let mut x = T::default();
                item(self, &mut x)?;
                v.push(x);
            }
        } else {
            for x in v.iter_mut() {
                item(self, x)?;
            }
        }
        Ok(())
    }

    /// Repeated tags of one code with no count: written for each element,
    /// read while the next tag has this code.
    fn repeated<T: Default>(
        &mut self,
        code: i16,
        v: &mut Vec<T>,
        mut item: impl FnMut(&mut Self, &mut T) -> Result<()>,
    ) -> Result<()>
    where
        Self: Sized,
    {
        if self.is_reading() {
            v.clear();
            while self.has(code, false) {
                let mut x = T::default();
                item(self, &mut x)?;
                v.push(x);
            }
        } else {
            for x in v.iter_mut() {
                item(self, x)?;
            }
        }
        Ok(())
    }
}

/// Resolves references to names (writing) and names to handles (reading).
pub trait Names {
    /// The name of the record with `handle`, if it has one.
    fn name_of(&self, handle: u64) -> Option<String>;
    /// The handle of the record called `name` in `table`, if any.
    fn handle_of(&self, table: NameTable, name: &str) -> Option<u64>;
    /// The handle of the `i`th entry of a table (LTYPE indices of old
    /// MLINESTYLEs).
    fn nth(&self, _table: NameTable, _i: usize) -> Option<u64> {
        None
    }
    /// The position of a record in its table.
    fn index_of(&self, _table: NameTable, _handle: u64) -> Option<usize> {
        None
    }
}

/// No name resolution (names are written empty, never found).
pub struct NoNames;

impl Names for NoNames {
    fn name_of(&self, _: u64) -> Option<String> {
        None
    }
    fn handle_of(&self, _: NameTable, _: &str) -> Option<u64> {
        None
    }
}

/// Appends tags.
pub struct DxfWriter<'a> {
    /// The tags written so far.
    pub tags: Vec<Tag>,
    version: Version,
    names: &'a dyn Names,
    /// The handle of the object being written, for relative references.
    own: Handle,
}

impl<'a> DxfWriter<'a> {
    /// An empty writer for `version`, resolving names through `names`.
    pub fn new(version: Version, names: &'a dyn Names) -> Self {
        DxfWriter {
            tags: Vec::new(),
            version,
            names,
            own: Handle(0),
        }
    }

    /// Sets the handle of the object being written (the base of relative handle references).
    pub fn set_own(&mut self, h: Handle) {
        self.own = h;
    }

    /// Appends a tag.
    pub fn push(&mut self, code: i16, value: Value) {
        self.tags.push(Tag { code, value });
    }

    /// Appends a text tag.
    pub fn push_str(&mut self, code: i16, s: &str) {
        self.push(code, Value::Str(s.to_string()));
    }

    /// The absolute handle a reference points to.
    pub fn resolve(&self, h: &HandleRef) -> u64 {
        h.resolve(self.own).map_or(h.value, |x| x.0)
    }
}

impl DxfIo for DxfWriter<'_> {
    fn version(&self) -> Version {
        self.version
    }
    fn names(&self) -> &dyn Names {
        self.names
    }
    fn is_reading(&self) -> bool {
        false
    }
    fn subclass(&mut self, name: &str) -> Result<()> {
        self.push_str(100, name);
        Ok(())
    }
    fn str(&mut self, code: i16, v: &mut String) -> Result<()> {
        self.push_str(code, v);
        Ok(())
    }
    fn num<T: Num>(&mut self, code: i16, v: &mut T) -> Result<()> {
        self.push(code, num_value(code, *v));
        Ok(())
    }
    fn point(&mut self, code: i16, v: &mut Point3) -> Result<()> {
        self.push(code, Value::Real(v.x));
        self.push(code + 10, Value::Real(v.y));
        self.push(code + 20, Value::Real(v.z));
        Ok(())
    }
    fn point2(&mut self, code: i16, v: &mut Point2) -> Result<()> {
        self.push(code, Value::Real(v.x));
        self.push(code + 10, Value::Real(v.y));
        Ok(())
    }
    fn handle(&mut self, code: i16, v: &mut HandleRef) -> Result<()> {
        let h = self.resolve(v);
        self.push(code, Value::Handle(h));
        Ok(())
    }
    fn name_ref(&mut self, code: i16, v: &mut HandleRef, _table: NameTable) -> Result<()> {
        let h = self.resolve(v);
        let name = if h == 0 {
            String::new()
        } else {
            self.names.name_of(h).unwrap_or_default()
        };
        self.push(code, Value::Str(name));
        Ok(())
    }
    fn name_ref_or(
        &mut self,
        code: i16,
        v: &mut HandleRef,
        _table: NameTable,
        default: &str,
    ) -> Result<()> {
        let h = self.resolve(v);
        let name = if h == 0 {
            String::new()
        } else {
            self.names.name_of(h).unwrap_or_default()
        };
        if !name.eq_ignore_ascii_case(default) {
            self.push(code, Value::Str(name));
        }
        Ok(())
    }
    fn binary(&mut self, code: i16, v: &mut Vec<u8>) -> Result<()> {
        for chunk in v.chunks(127) {
            self.push(code, Value::Binary(chunk.to_vec()));
        }
        Ok(())
    }
    fn has(&mut self, _code: i16, present: bool) -> bool {
        present
    }
    fn exists(&mut self, _code: i16, present: bool) -> bool {
        present
    }
    fn raw_tags(&mut self, v: &mut Vec<Tag>) -> Result<()> {
        self.tags.extend(v.iter().cloned());
        Ok(())
    }
}

/// Reads one object's tags.
pub struct DxfReader<'a> {
    tags: &'a [Tag],
    used: Vec<bool>,
    cursor: usize,
    /// The current subclass: tags `sub.0 .. sub.1`.
    sub: (usize, usize),
    version: Version,
    names: &'a dyn Names,
    /// Names that could not be resolved, for warnings.
    pub unresolved: Vec<(NameTable, String)>,
}

impl<'a> DxfReader<'a> {
    /// A reader over one object's `tags`, resolving names through `names`.
    pub fn new(tags: &'a [Tag], version: Version, names: &'a dyn Names) -> Self {
        let end = Self::subclass_end(tags, 0);
        DxfReader {
            tags,
            used: vec![false; tags.len()],
            cursor: 0,
            sub: (0, end),
            version,
            names,
            unresolved: Vec::new(),
        }
    }

    fn subclass_end(tags: &[Tag], from: usize) -> usize {
        tags[from..]
            .iter()
            .position(|t| t.code == 100)
            .map_or(tags.len(), |i| from + i)
    }

    /// The index of the next unused tag with `code` in the subclass: from the
    /// cursor first, then from the subclass start.
    fn find(&self, code: i16) -> Option<usize> {
        let (start, end) = self.sub;
        let ahead =
            (self.cursor.max(start)..end).find(|&i| !self.used[i] && self.tags[i].code == code);
        ahead.or_else(|| (start..end).find(|&i| !self.used[i] && self.tags[i].code == code))
    }

    fn take(&mut self, code: i16) -> Option<&'a Value> {
        let i = self.find(code)?;
        self.used[i] = true;
        self.cursor = i + 1;
        Some(&self.tags[i].value)
    }

    /// Tags that were not consumed (for diagnostics).
    pub fn unused(&self) -> impl Iterator<Item = &Tag> {
        self.tags
            .iter()
            .zip(&self.used)
            .filter(|(_, u)| !**u)
            .map(|(t, _)| t)
    }

    fn bad(&self, code: i16) -> Error {
        Error::invalid("DXF", format!("group {code}: unexpected value type"))
    }
}

impl DxfIo for DxfReader<'_> {
    fn version(&self) -> Version {
        self.version
    }
    fn names(&self) -> &dyn Names {
        self.names
    }
    fn is_reading(&self) -> bool {
        true
    }
    fn subclass(&mut self, name: &str) -> Result<()> {
        let at = (self.sub.1..self.tags.len())
            .chain(0..self.sub.1)
            .find(|&i| !self.used[i] && self.tags[i].is(100, name));
        if let Some(i) = at {
            self.used[i] = true;
            self.sub = (i + 1, Self::subclass_end(self.tags, i + 1));
            self.cursor = i + 1;
        }
        Ok(())
    }
    fn str(&mut self, code: i16, v: &mut String) -> Result<()> {
        if let Some(val) = self.take(code) {
            *v = match val {
                Value::Str(s) => s.clone(),
                Value::Handle(h) => format!("{h:X}"),
                other => match other.as_f64() {
                    Some(x) => x.to_string(),
                    None => return Err(self.bad(code)),
                },
            };
        }
        Ok(())
    }
    fn num<T: Num>(&mut self, code: i16, v: &mut T) -> Result<()> {
        if let Some(val) = self.take(code) {
            *v = value_num(val).ok_or_else(|| self.bad(code))?;
        }
        Ok(())
    }
    fn point(&mut self, code: i16, v: &mut Point3) -> Result<()> {
        if self.find(code).is_none() {
            return Ok(());
        }
        let mut c = [v.x, v.y, v.z];
        for (k, x) in c.iter_mut().enumerate() {
            // Only take y and z right after x, so that repeated points stay paired.
            let want = code + 10 * k as i16;
            if k > 0 && !self.has(want, false) {
                if k == 2 {
                    *x = 0.0;
                }
                continue;
            }
            self.num(want, x)?;
        }
        *v = Point3::new(c[0], c[1], c[2]);
        Ok(())
    }
    fn point2(&mut self, code: i16, v: &mut Point2) -> Result<()> {
        if self.find(code).is_none() {
            return Ok(());
        }
        self.num(code, &mut v.x)?;
        if self.has(code + 10, false) {
            self.num(code + 10, &mut v.y)?;
        }
        // A 2D point may be written with a Z; skip it.
        if self.has(code + 20, false) {
            self.take(code + 20);
        }
        Ok(())
    }
    fn handle(&mut self, code: i16, v: &mut HandleRef) -> Result<()> {
        if let Some(val) = self.take(code) {
            let h = match val {
                Value::Handle(h) => *h,
                Value::Str(s) => u64::from_str_radix(s.trim(), 16).unwrap_or(0),
                other => other.as_i64().unwrap_or(0) as u64,
            };
            *v = HandleRef::new(ref_code(code), h);
        }
        Ok(())
    }
    fn name_ref(&mut self, code: i16, v: &mut HandleRef, table: NameTable) -> Result<()> {
        if let Some(val) = self.take(code) {
            let name = val.as_str().unwrap_or_default();
            let h = if name.is_empty() {
                0
            } else {
                match self.names.handle_of(table, name) {
                    Some(h) => h,
                    None => {
                        self.unresolved.push((table, name.to_string()));
                        0
                    }
                }
            };
            *v = HandleRef::new(HandleRef::HARD_POINTER, h);
        }
        Ok(())
    }
    fn name_ref_or(
        &mut self,
        code: i16,
        v: &mut HandleRef,
        table: NameTable,
        default: &str,
    ) -> Result<()> {
        if self.find(code).is_some() {
            return self.name_ref(code, v, table);
        }
        if let Some(h) = self.names.handle_of(table, default) {
            *v = HandleRef::new(HandleRef::HARD_POINTER, h);
        }
        Ok(())
    }
    fn binary(&mut self, code: i16, v: &mut Vec<u8>) -> Result<()> {
        if self.find(code).is_none() {
            return Ok(());
        }
        v.clear();
        let mut first = true;
        while first || self.has(code, false) {
            first = false;
            match self.take(code) {
                Some(Value::Binary(b)) => v.extend_from_slice(b),
                Some(_) => return Err(self.bad(code)),
                None => break,
            }
        }
        Ok(())
    }
    fn has(&mut self, code: i16, _present: bool) -> bool {
        let (start, end) = self.sub;
        (self.cursor.max(start)..end)
            .find(|&i| !self.used[i])
            .is_some_and(|i| self.tags[i].code == code)
    }
    fn raw_tags(&mut self, v: &mut Vec<Tag>) -> Result<()> {
        v.clear();
        let (start, end) = self.sub;
        for i in self.cursor.max(start)..end {
            if !self.used[i] {
                self.used[i] = true;
                v.push(self.tags[i].clone());
            }
        }
        self.cursor = end;
        Ok(())
    }
    fn exists(&mut self, code: i16, _present: bool) -> bool {
        self.find(code).is_some()
    }
}
