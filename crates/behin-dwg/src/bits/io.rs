//! [`BitIo`]: one trait for both reading and writing, so each section and object
//! is described once (see the plan's "describe each object once" decision).
//!
//! Every method takes `&mut T`. A [`Decoder`] overwrites the value with what it
//! reads; an [`Encoder`] writes the current value. Composite encodings (thickness,
//! extrusion, colours, points) are default methods built on the primitives, using
//! [`BitIo::is_reading`] where the encoded form depends on the value.

use super::reader::BitReader;
use super::types::{CmColor, HandleRef, Point2, Point3};
use super::writer::BitWriter;
use crate::error::Result;
use crate::text::Codepage;
use crate::version::Version;

/// What a stream needs to know to interpret version-dependent codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ctx {
    /// DWG version the stream belongs to.
    pub version: Version,
    /// Codepage used for `T` (pre-R2007 text) strings.
    pub codepage: Codepage,
    /// Whether `T`/`TU` strings carry a NUL terminator (counted in their length). This
    /// depends on the application that wrote the file and on the section. Readers
    /// detect it (see [`Decoder::t_nul_seen`]).
    pub t_nul: bool,
}

impl Ctx {
    /// A context for `version` with the default codepage and NUL-terminated `T` strings.
    pub fn new(version: Version) -> Self {
        Ctx {
            version,
            codepage: Codepage::default(),
            t_nul: true,
        }
    }

    /// This context with `codepage` replaced.
    pub fn with_codepage(self, codepage: Codepage) -> Self {
        Ctx { codepage, ..self }
    }

    /// This context with `t_nul` replaced.
    pub fn with_t_nul(self, t_nul: bool) -> Self {
        Ctx { t_nul, ..self }
    }
}

/// The unparsed remainder of each stream of an object, kept verbatim.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rest {
    /// Unparsed remainder of the main data stream.
    pub data: BitWriter,
    /// Unparsed remainder of the string stream (R2007+).
    pub strings: BitWriter,
    /// Unparsed remainder of the handle stream.
    pub handles: BitWriter,
}

impl Rest {
    /// True when all three remainders are empty.
    pub fn is_empty(&self) -> bool {
        self.data.bit_len() == 0 && self.strings.bit_len() == 0 && self.handles.bit_len() == 0
    }
}

/// One description of a binary layout that both a [`Decoder`] and an [`Encoder`] implement. Method names are the spec's bit-code names (§2).
pub trait BitIo {
    /// The version, codepage and string conventions of this stream.
    fn ctx(&self) -> Ctx;
    /// True for a [`Decoder`] (values are overwritten), false for an [`Encoder`] (values are written).
    fn is_reading(&self) -> bool;

    /// Shorthand for `self.ctx().version`.
    fn version(&self) -> Version {
        self.ctx().version
    }

    /// (data stream, handle stream) positions in bits, for diagnostics.
    fn positions(&self) -> (u64, u64) {
        (0, 0)
    }

    /// `B`: a single bit.
    fn b(&mut self, v: &mut bool) -> Result<()>;
    /// `BB`: two bits.
    fn bb(&mut self, v: &mut u8) -> Result<()>;
    /// `3B`: 1 to 3 bits, yielding 0, 2, 6 or 7.
    fn b3(&mut self, v: &mut u8) -> Result<()>;
    /// `BS`: bit short (signed 16-bit).
    fn bs(&mut self, v: &mut i16) -> Result<()>;
    /// `BL`: bit long (signed 32-bit).
    fn bl(&mut self, v: &mut i32) -> Result<()>;
    /// `BLL`: bit long long (unsigned 64-bit).
    fn bll(&mut self, v: &mut u64) -> Result<()>;
    /// `BD`: bit double.
    fn bd(&mut self, v: &mut f64) -> Result<()>;
    /// `DD`: bit double with default; when the code says "same as default" the value is `default`.
    fn dd(&mut self, v: &mut f64, default: f64) -> Result<()>;
    /// `RC`: raw byte.
    fn rc(&mut self, v: &mut u8) -> Result<()>;
    /// `RS`: raw little-endian 16-bit integer.
    fn rs(&mut self, v: &mut i16) -> Result<()>;
    /// `RL`: raw little-endian 32-bit integer.
    fn rl(&mut self, v: &mut i32) -> Result<()>;
    /// `RLL`: raw little-endian 64-bit integer.
    fn rll(&mut self, v: &mut u64) -> Result<()>;
    /// `RD`: raw little-endian IEEE double.
    fn rd(&mut self, v: &mut f64) -> Result<()>;
    /// `MC`: signed modular char (variable-length, 7 bits per byte).
    fn mc(&mut self, v: &mut i64) -> Result<()>;
    /// `MC`, unsigned form.
    fn umc(&mut self, v: &mut u64) -> Result<()>;
    /// `MS`: modular short (unsigned; used for object sizes).
    fn ms(&mut self, v: &mut u32) -> Result<()>;
    /// `OT`: object type code.
    fn ot(&mut self, v: &mut u16) -> Result<()>;
    /// Raw bytes; when reading, `v` is replaced by `n` bytes from the stream.
    fn bytes(&mut self, v: &mut Vec<u8>, n: usize) -> Result<()>;
    /// Handle reference, routed to the handle stream when there is one.
    fn handle(&mut self, v: &mut HandleRef) -> Result<()>;
    /// Handle reference that always lives in the main data stream (e.g. `HANDSEED`).
    fn data_handle(&mut self, v: &mut HandleRef) -> Result<()>;
    /// `T`: codepage text in the data stream.
    fn t(&mut self, v: &mut String) -> Result<()>;
    /// `TU`: UTF-16 text, routed to the string stream when there is one.
    fn tu(&mut self, v: &mut String) -> Result<()>;
    /// A 16-byte section sentinel; `what` names it for errors.
    fn sentinel(&mut self, s: &[u8; 16], what: &'static str) -> Result<()>;
    /// Reading: take everything left in each stream. Writing: append it back.
    fn rest(&mut self, r: &mut Rest) -> Result<()>;
    /// Reading: bits left in the handle stream. Writing: 0.
    fn handles_remaining(&self) -> u64;
    /// Reading: take the rest of the data stream as opaque bits. Writing: emit them.
    fn opaque_data(&mut self, v: &mut BitWriter) -> Result<()>;

    /// `TV`: `T` before R2007, `TU` from R2007.
    fn tv(&mut self, v: &mut String) -> Result<()> {
        if self.version().has_string_stream() {
            self.tu(v)
        } else {
            self.t(v)
        }
    }

    /// `2BD`: two bit doubles.
    fn bd2(&mut self, p: &mut Point2) -> Result<()> {
        self.bd(&mut p.x)?;
        self.bd(&mut p.y)
    }

    /// `3BD`: three bit doubles.
    fn bd3(&mut self, p: &mut Point3) -> Result<()> {
        self.bd(&mut p.x)?;
        self.bd(&mut p.y)?;
        self.bd(&mut p.z)
    }

    /// `2RD`: two raw doubles.
    fn rd2(&mut self, p: &mut Point2) -> Result<()> {
        self.rd(&mut p.x)?;
        self.rd(&mut p.y)
    }

    /// `3RD`: three raw doubles.
    fn rd3(&mut self, p: &mut Point3) -> Result<()> {
        self.rd(&mut p.x)?;
        self.rd(&mut p.y)?;
        self.rd(&mut p.z)
    }

    /// `2DD`: each coordinate defaults to the matching coordinate of `default`.
    fn dd2(&mut self, p: &mut Point2, default: Point2) -> Result<()> {
        self.dd(&mut p.x, default.x)?;
        self.dd(&mut p.y, default.y)
    }

    /// `3DD`.
    fn dd3(&mut self, p: &mut Point3, default: Point3) -> Result<()> {
        self.dd(&mut p.x, default.x)?;
        self.dd(&mut p.y, default.y)?;
        self.dd(&mut p.z, default.z)
    }

    /// `BT` (§2.10).
    fn bt(&mut self, v: &mut f64) -> Result<()> {
        if self.version() >= Version::R2000 {
            let mut zero = !self.is_reading() && v.to_bits() == 0.0f64.to_bits();
            self.b(&mut zero)?;
            if zero {
                *v = 0.0;
                return Ok(());
            }
        }
        self.bd(v)
    }

    /// `BE` (§2.8).
    fn be(&mut self, p: &mut Point3) -> Result<()> {
        if self.version() >= Version::R2000 {
            let mut z = !self.is_reading() && p.bits_eq(&Point3::Z_AXIS);
            self.b(&mut z)?;
            if z {
                *p = Point3::Z_AXIS;
                return Ok(());
            }
        }
        self.bd3(p)
    }

    /// `CMC` (§2.11).
    fn cmc(&mut self, c: &mut CmColor) -> Result<()> {
        if self.version() < Version::R2004 {
            return self.bs(&mut c.index);
        }
        self.tc(c)
    }

    /// `TC` (§2): a true colour, always in the R2004+ `CMC` form.
    fn tc(&mut self, c: &mut CmColor) -> Result<()> {
        self.bs(&mut c.index)?;
        let mut rgb = c.rgb as i32;
        self.bl(&mut rgb)?;
        c.rgb = rgb as u32;
        self.rc(&mut c.flags)?;
        if c.flags & 1 != 0 {
            self.tv(&mut c.name)?;
        }
        if c.flags & 2 != 0 {
            self.tv(&mut c.book)?;
        }
        Ok(())
    }
}

// ---- Decoder ---------------------------------------------------------------

/// Reads values from up to three streams: main data, strings (R2007+) and handles.
/// A missing string or handle stream means those values are inline in `data`.
pub struct Decoder<'a> {
    /// The main data stream.
    pub data: BitReader<'a>,
    /// The string stream (R2007+), if the object has one.
    pub strings: Option<BitReader<'a>>,
    /// The handle stream, if the object has one.
    pub handles: Option<BitReader<'a>>,
    /// Version, codepage and string conventions.
    pub ctx: Ctx,
    /// Whether the first non-empty `T` string read was NUL-terminated.
    pub t_nul_seen: Option<bool>,
    /// The stored form of every `T`/`TU` string read, in order (see [`StrStyle`]).
    pub t_styles: Vec<StrStyle>,
}

impl<'a> Decoder<'a> {
    /// A decoder over separate data, string and handle streams.
    pub fn split(
        data: BitReader<'a>,
        strings: Option<BitReader<'a>>,
        handles: Option<BitReader<'a>>,
        ctx: Ctx,
    ) -> Self {
        Decoder {
            data,
            strings,
            handles,
            ctx,
            t_nul_seen: None,
            t_styles: Vec::new(),
        }
    }

    /// A single-stream decoder (everything inline).
    pub fn new(data: BitReader<'a>, ctx: Ctx) -> Self {
        Decoder {
            data,
            strings: None,
            handles: None,
            ctx,
            t_nul_seen: None,
            t_styles: Vec::new(),
        }
    }
}

macro_rules! decode_prims {
    ($($name:ident: $t:ty),* $(,)?) => {
        $(fn $name(&mut self, v: &mut $t) -> Result<()> {
            *v = self.data.$name()?;
            Ok(())
        })*
    };
}

impl BitIo for Decoder<'_> {
    fn ctx(&self) -> Ctx {
        self.ctx
    }

    fn positions(&self) -> (u64, u64) {
        (
            self.data.position(),
            self.handles.as_ref().map_or(0, |h| h.position()),
        )
    }

    fn is_reading(&self) -> bool {
        true
    }

    decode_prims!(b: bool, bb: u8, b3: u8, bs: i16, bl: i32, bll: u64, bd: f64, rc: u8, rs: i16,
        rl: i32, rll: u64, rd: f64, mc: i64, umc: u64, ms: u32);

    fn dd(&mut self, v: &mut f64, default: f64) -> Result<()> {
        *v = self.data.dd(default)?;
        Ok(())
    }

    fn ot(&mut self, v: &mut u16) -> Result<()> {
        *v = self.data.ot(self.ctx.version)?;
        Ok(())
    }

    fn bytes(&mut self, v: &mut Vec<u8>, n: usize) -> Result<()> {
        *v = self.data.bytes(n)?;
        Ok(())
    }

    fn handle(&mut self, v: &mut HandleRef) -> Result<()> {
        *v = self.handles.as_mut().unwrap_or(&mut self.data).handle()?;
        Ok(())
    }

    fn data_handle(&mut self, v: &mut HandleRef) -> Result<()> {
        *v = self.data.handle()?;
        Ok(())
    }

    fn t(&mut self, v: &mut String) -> Result<()> {
        let bytes = self.data.t_bytes()?;
        if let Some(&last) = bytes.last() {
            self.t_nul_seen.get_or_insert(last == 0);
        }
        self.t_styles
            .push(StrStyle::of(bytes.last().map(|&b| b == 0)));
        *v = self.ctx.codepage.decode(&bytes);
        Ok(())
    }

    fn tu(&mut self, v: &mut String) -> Result<()> {
        let mut units = self.strings.as_mut().unwrap_or(&mut self.data).tu_units()?;
        if let Some(&last) = units.last() {
            self.t_nul_seen.get_or_insert(last == 0);
        }
        self.t_styles
            .push(StrStyle::of(units.last().map(|&u| u == 0)));
        while units.last() == Some(&0) {
            units.pop();
        }
        *v = String::from_utf16_lossy(&units);
        Ok(())
    }

    fn sentinel(&mut self, s: &[u8; 16], what: &'static str) -> Result<()> {
        self.data.sentinel(s, what)
    }

    fn handles_remaining(&self) -> u64 {
        self.handles.as_ref().unwrap_or(&self.data).remaining_bits()
    }

    fn opaque_data(&mut self, v: &mut BitWriter) -> Result<()> {
        *v = self.data.take_bits(self.data.remaining_bits())?;
        Ok(())
    }

    fn rest(&mut self, r: &mut Rest) -> Result<()> {
        let take = |rd: &mut BitReader| rd.take_bits(rd.remaining_bits());
        r.data = take(&mut self.data)?;
        r.strings = match &mut self.strings {
            Some(st) => take(st)?,
            None => BitWriter::new(),
        };
        r.handles = match &mut self.handles {
            Some(h) => take(h)?,
            None => BitWriter::new(),
        };
        Ok(())
    }
}

// ---- Encoder ---------------------------------------------------------------

/// Writes values to up to three streams, mirroring [`Decoder`].
pub struct Encoder {
    /// The main data stream.
    pub data: BitWriter,
    /// The string stream (R2007+), if written.
    pub strings: Option<BitWriter>,
    /// The handle stream, if written.
    pub handles: Option<BitWriter>,
    /// Version, codepage and string conventions.
    pub ctx: Ctx,
    /// Per-string stored forms to reproduce, in order (from [`Decoder::t_styles`]).
    /// Strings beyond the plan use `ctx.t_nul`.
    pub t_plan: Vec<StrStyle>,
    t_next: usize,
}

impl Encoder {
    /// Whether the next string gets a NUL terminator.
    fn next_nul(&mut self, empty: bool) -> bool {
        let planned = self.t_plan.get(self.t_next).copied();
        self.t_next += 1;
        match planned {
            Some(StrStyle::Nul) => true,
            Some(StrStyle::Bare) if !empty => false,
            Some(StrStyle::Empty) if empty => false,
            _ => self.ctx.t_nul && !empty,
        }
    }
}

/// How a string was stored: empty (length 0), without a terminator, or with a
/// NUL counted in the length (possibly a lone NUL for an empty string).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrStyle {
    /// Length 0: no characters and no terminator.
    Empty,
    /// Characters without a terminator.
    Bare,
    /// Characters followed by a NUL counted in the length (a lone NUL for an empty string).
    Nul,
}

impl StrStyle {
    fn of(last_is_nul: Option<bool>) -> StrStyle {
        match last_is_nul {
            None => StrStyle::Empty,
            Some(false) => StrStyle::Bare,
            Some(true) => StrStyle::Nul,
        }
    }
}

impl Encoder {
    /// A single-stream encoder (everything inline).
    pub fn new(ctx: Ctx) -> Self {
        Encoder {
            data: BitWriter::new(),
            strings: None,
            handles: None,
            ctx,
            t_plan: Vec::new(),
            t_next: 0,
        }
    }

    /// An encoder with separate string (R2007+ only) and handle streams.
    pub fn split(ctx: Ctx) -> Self {
        Encoder {
            data: BitWriter::new(),
            strings: ctx.version.has_string_stream().then(BitWriter::new),
            handles: Some(BitWriter::new()),
            ctx,
            t_plan: Vec::new(),
            t_next: 0,
        }
    }
}

macro_rules! encode_prims {
    ($($name:ident: $t:ty),* $(,)?) => {
        $(fn $name(&mut self, v: &mut $t) -> Result<()> {
            self.data.$name(*v);
            Ok(())
        })*
    };
}

impl BitIo for Encoder {
    fn ctx(&self) -> Ctx {
        self.ctx
    }

    fn is_reading(&self) -> bool {
        false
    }

    encode_prims!(b: bool, bb: u8, bs: i16, bl: i32, bd: f64, rc: u8, rs: i16, rl: i32, rll: u64,
        rd: f64, mc: i64, umc: u64, ms: u32);

    fn b3(&mut self, v: &mut u8) -> Result<()> {
        self.data.b3(*v)
    }

    fn bll(&mut self, v: &mut u64) -> Result<()> {
        self.data.bll(*v)
    }

    fn dd(&mut self, v: &mut f64, default: f64) -> Result<()> {
        self.data.dd(*v, default);
        Ok(())
    }

    fn ot(&mut self, v: &mut u16) -> Result<()> {
        self.data.ot(*v, self.ctx.version);
        Ok(())
    }

    fn bytes(&mut self, v: &mut Vec<u8>, n: usize) -> Result<()> {
        debug_assert_eq!(
            v.len(),
            n,
            "byte field length disagrees with its declared size"
        );
        self.data.bytes(v);
        Ok(())
    }

    fn handle(&mut self, v: &mut HandleRef) -> Result<()> {
        // A null reference without a code (as built from DXF) is written as a
        // hard pointer; AutoCAD and the ODA readers do not accept code 0.
        let h = if v.code == 0 && v.value == 0 {
            HandleRef::new(HandleRef::HARD_POINTER, 0)
        } else {
            *v
        };
        self.handles.as_mut().unwrap_or(&mut self.data).handle(h);
        Ok(())
    }

    fn data_handle(&mut self, v: &mut HandleRef) -> Result<()> {
        self.data.handle(*v);
        Ok(())
    }

    fn t(&mut self, v: &mut String) -> Result<()> {
        let mut bytes = self.ctx.codepage.encode(v);
        if self.next_nul(bytes.is_empty()) {
            bytes.push(0);
        }
        self.data.t_bytes(&bytes)
    }

    fn tu(&mut self, v: &mut String) -> Result<()> {
        let nul = self.next_nul(v.is_empty());
        self.strings.as_mut().unwrap_or(&mut self.data).tu(v, nul)
    }

    fn sentinel(&mut self, s: &[u8; 16], _what: &'static str) -> Result<()> {
        self.data.bytes(s);
        Ok(())
    }

    fn handles_remaining(&self) -> u64 {
        0
    }

    fn opaque_data(&mut self, v: &mut BitWriter) -> Result<()> {
        self.data.append(v);
        Ok(())
    }

    fn rest(&mut self, r: &mut Rest) -> Result<()> {
        self.data.append(&r.data);
        if let Some(st) = &mut self.strings {
            st.append(&r.strings);
        }
        if let Some(h) = &mut self.handles {
            h.append(&r.handles);
        }
        Ok(())
    }
}
