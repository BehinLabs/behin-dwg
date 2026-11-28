//! ACIS/ASM binary (SAB) to text (SAT) conversion.
//!
//! DWG files from R2007 on keep their solids as SAB, while DXF before R2013
//! has to carry SAT text. The two hold the same records; SAT writes pointers as
//! `$n`, booleans as the word of the field they belong to (`forward`,
//! `reversed`, `single`, `double`, `in`, `out`, `forward_v`, `reverse_v`) and
//! range limits as `I` (infinite) or `F` followed by the value. SAB stores
//! all of those as plain booleans, so the words come from a per-record table.
//! Records that the table does not cover make the conversion fail, so a solid
//! is never written with a guessed word.
//!
//! The record layouts and tags follow the ACIS save-file format as the ODA and
//! ezdxf write it; the planar B-rep records (body … plane-surface,
//! straight-curve) were checked against the ODA File Converter's SAT for the
//! same solids.

use std::fmt::Write as _;

/// The tags of a SAB stream.
mod tag {
    pub const BYTE: u8 = 0x01;
    pub const CHAR: u8 = 0x02;
    pub const SHORT: u8 = 0x03;
    pub const INT: u8 = 0x04;
    pub const FLOAT: u8 = 0x05;
    pub const DOUBLE: u8 = 0x06;
    pub const STR: u8 = 0x07;
    pub const STR2: u8 = 0x08;
    pub const STR4: u8 = 0x09;
    pub const TRUE: u8 = 0x0A;
    pub const FALSE: u8 = 0x0B;
    pub const POINTER: u8 = 0x0C;
    pub const IDENT: u8 = 0x0D;
    pub const SUBIDENT: u8 = 0x0E;
    pub const SUBTYPE_START: u8 = 0x0F;
    pub const SUBTYPE_END: u8 = 0x10;
    pub const END: u8 = 0x11;
    pub const LITERAL: u8 = 0x12;
    pub const POSITION: u8 = 0x13;
    pub const VECTOR: u8 = 0x14;
}

const SIGNATURES: [&[u8]; 2] = [b"ACIS BinaryFile", b"ASM BinaryFile4"];

/// Whether `data` is an ACIS/ASM binary file.
pub fn is_sab(data: &[u8]) -> bool {
    SIGNATURES.iter().any(|s| data.starts_with(s))
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        let s = self.data.get(self.pos..end)?;
        self.pos = end;
        Some(s)
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn i32(&mut self) -> Option<i32> {
        Some(i32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn f64(&mut self) -> Option<f64> {
        Some(f64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
}

/// A real as ACIS writes it: shortest text that reads back identically, with
/// a three-digit exponent.
fn real(v: f64) -> String {
    if v == 0.0 {
        // Keep the sign of -0.0, which the files do have.
        return if v.is_sign_negative() { "-0" } else { "0" }.into();
    }
    let a = v.abs();
    if (1e-5..1e15).contains(&a) {
        return format!("{v}");
    }
    let s = format!("{v:e}");
    let (mantissa, exp) = s.split_once('e').unwrap_or((&s, "0"));
    let e: i32 = exp.parse().unwrap_or(0);
    format!("{mantissa}e{}{:03}", if e < 0 { '-' } else { '+' }, e.abs())
}

fn string(out: &mut String, text: &str) {
    let _ = write!(out, "@{} {}", text.chars().count(), text);
}

// ---------------------------------------------------------------------------
// The records, as values.

/// One value of a record. SAB and SAT hold the same values; they differ in
/// how a few kinds are written: SAB has tagged booleans where SAT has words,
/// and tags enumerations (written as names in SAT).
#[derive(Clone, Debug, PartialEq)]
enum Item {
    Ptr(i32),
    Int(i64),
    /// A 64-bit integer (tag 0x17).
    Long(i64),
    /// An enumeration value (tag 0x15): a name in SAT where it has one.
    Enum(i64),
    Real(f64),
    /// A position and a direction (SAB tags them differently).
    Pos([f64; 3]),
    Dir([f64; 3]),
    /// A text value (`@n text` in SAT), one char per byte.
    Str(String),
    /// A name inside a record (`nubs`, `cone`, ...).
    Word(String),
    Bool(bool),
    Open,
    Close,
}

/// Bytes as characters, one for one (the DWG text is not UTF-8).
fn latin1(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

struct Doc {
    version: i32,
    entities: i32,
    flags: i32,
    strings: [String; 3],
    tolerances: [f64; 3],
    /// Records: the name (parts joined by `-`) and its values.
    recs: Vec<(String, Vec<Item>)>,
    /// The end marker's name parts, joined by `-`.
    end: String,
}

fn read_sab(data: &[u8]) -> Option<Doc> {
    let sig = SIGNATURES.iter().find(|s| data.starts_with(s))?;
    let mut r = Reader {
        data,
        pos: sig.len(),
    };
    let version = r.i32()?;
    let _records = r.i32()?;
    let entities = r.i32()?;
    let flags = r.i32()?;
    let mut strings: [String; 3] = Default::default();
    for s in &mut strings {
        if r.u8()? != tag::STR {
            return None;
        }
        let n = r.u8()? as usize;
        *s = latin1(r.take(n)?);
    }
    let mut tolerances = [0.0; 3];
    for t in &mut tolerances {
        if r.u8()? != tag::DOUBLE {
            return None;
        }
        *t = r.f64()?;
    }
    let mut recs: Vec<(String, Vec<Item>)> = Vec::new();
    let mut name: Vec<String> = Vec::new();
    let mut items: Vec<Item> = Vec::new();
    let mut named = false;
    while r.pos < data.len() {
        let t = r.u8()?;
        match t {
            tag::IDENT | tag::SUBIDENT => {
                let n = r.u8()? as usize;
                let s = latin1(r.take(n)?);
                if named || !items.is_empty() {
                    items.push(Item::Word(s));
                } else {
                    name.push(s);
                }
            }
            tag::END => {
                recs.push((name.join("-"), std::mem::take(&mut items)));
                name.clear();
                named = false;
            }
            _ => {
                // The first value ends the name.
                named = true;
                let it = match t {
                    tag::BYTE | tag::CHAR => Item::Int(r.u8()? as i64),
                    tag::SHORT => Item::Int(i16::from_le_bytes(r.take(2)?.try_into().ok()?) as i64),
                    tag::INT => Item::Int(r.i32()? as i64),
                    0x15 | 0x16 => Item::Enum(r.i32()? as i64),
                    0x17 => Item::Long(i64::from_le_bytes(r.take(8)?.try_into().ok()?)),
                    tag::FLOAT => {
                        Item::Real(f32::from_le_bytes(r.take(4)?.try_into().ok()?) as f64)
                    }
                    tag::DOUBLE => Item::Real(r.f64()?),
                    tag::STR => {
                        let n = r.u8()? as usize;
                        Item::Str(latin1(r.take(n)?))
                    }
                    tag::STR2 => {
                        let n = u16::from_le_bytes(r.take(2)?.try_into().ok()?) as usize;
                        Item::Str(latin1(r.take(n)?))
                    }
                    tag::STR4 => {
                        let n = r.i32()?.try_into().ok()?;
                        Item::Str(latin1(r.take(n)?))
                    }
                    // A literal text: written as is.
                    tag::LITERAL => {
                        let n = r.i32()?.try_into().ok()?;
                        Item::Word(latin1(r.take(n)?))
                    }
                    tag::POINTER => Item::Ptr(r.i32()?),
                    tag::TRUE => Item::Bool(true),
                    tag::FALSE => Item::Bool(false),
                    tag::SUBTYPE_START => Item::Open,
                    tag::SUBTYPE_END => Item::Close,
                    tag::POSITION => Item::Pos([r.f64()?, r.f64()?, r.f64()?]),
                    tag::VECTOR => Item::Dir([r.f64()?, r.f64()?, r.f64()?]),
                    _ => return None,
                };
                items.push(it);
            }
        }
    }
    // The end marker has no terminator: "End of ACIS data".
    let end = name.join("-");
    if !items.is_empty() || end.is_empty() {
        return None;
    }
    Some(Doc {
        version,
        entities,
        flags,
        strings,
        tolerances,
        recs,
        end,
    })
}

// ---------------------------------------------------------------------------
// The grammar: one description of every record, read in both directions.

#[derive(Clone, Debug, PartialEq)]
enum Peek {
    Ptr,
    /// An integer or real (and in SAT an enumeration's number).
    Num,
    /// An enumeration value (SAB only: SAT writes it as a name).
    Enum,
    Str,
    Word(String),
    Flag,
    Open,
    Close,
    End,
}

/// The reading side and the writing side of a conversion, as the grammar
/// sees them: it asks for the next value of a kind and gets it written in
/// the other format. SAB to SAT and SAT to SAB are the same walk.
trait Io {
    fn ptr(&mut self) -> Option<()>;
    fn int(&mut self) -> Option<i64>;
    fn real(&mut self) -> Option<f64>;
    fn long(&mut self) -> Option<i64>;
    fn pos(&mut self) -> Option<()>;
    fn dir(&mut self) -> Option<()>;
    fn string(&mut self) -> Option<String>;
    /// Any name; returns it.
    fn word(&mut self) -> Option<String>;
    /// A boolean written as one of two words (false, true).
    fn flag(&mut self, words: [&str; 2]) -> Option<bool>;
    /// A range limit: `I`, or `F` and a real.
    fn range(&mut self) -> Option<()>;
    /// An enumeration; `words` names its values where SAT does.
    fn en(&mut self, words: &[&str]) -> Option<i64>;
    /// An enumeration with named values that are not 0, 1, 2 ...
    fn enp(&mut self, names: &[(i64, &str)]) -> Option<i64>;
    /// Whatever number comes next, as the SAB value has it (by its tag in
    /// SAB, by how it is written in SAT).
    fn auto(&mut self) -> Option<()>;
    fn open(&mut self) -> Option<()>;
    fn close(&mut self) -> Option<()>;
    /// The pair of booleans that ends a parametric intersection curve, which
    /// the text holds as the one word `surf1`.
    fn surface_pair(&mut self) -> Option<()>;
    /// One boolean, also `surf1` in the text (a blend curve's).
    fn surface_one(&mut self) -> Option<()>;
    fn peek(&self) -> Peek;
}

const SENSE: [&str; 2] = ["forward", "reversed"];
const REVERSE_V: [&str; 2] = ["forward_v", "reverse_v"];
const FORMS: [&str; 3] = ["open", "closed", "periodic"];
const SINGULAR: [&str; 4] = ["none", "low", "high", "both"];
const FIT: [&str; 2] = ["full", "summary"];
const SUMMARY_FORMS: [&str; 3] = ["OPEN", "CLOSED", "PERIODIC"];
const SUMMARY_SINGULAR: [&str; 2] = ["NON_SINGULAR", "SINGULAR_LOW"];
const EXTENSION: [&str; 2] = ["UNEXTENDED", "EXTENDED_G1"];
const CURVE_EXTENSION: [&str; 1] = ["EXTEND_213"];

fn header<I: Io>(io: &mut I) -> Option<()> {
    io.ptr()?;
    io.int()?;
    io.ptr()
}

fn ptrs<I: Io>(io: &mut I, n: usize) -> Option<()> {
    for _ in 0..n {
        io.ptr()?;
    }
    Some(())
}

fn ranges<I: Io>(io: &mut I, n: usize) -> Option<()> {
    for _ in 0..n {
        io.range()?;
    }
    Some(())
}

fn reals<I: Io>(io: &mut I, n: usize) -> Option<()> {
    for _ in 0..n {
        io.real()?;
    }
    Some(())
}

/// The body of a NURBS curve after `nubs`/`nurbs`: degree, form, knots as
/// (value, multiplicity), control points of `dim` coordinates (and a weight).
fn bs_curve<I: Io>(io: &mut I, rational: bool, dim: usize) -> Option<()> {
    let degree = io.int()?;
    io.en(&FORMS)?;
    let n = io.int()?;
    let mut total = 0i64;
    for _ in 0..n {
        io.real()?;
        total += io.int()?;
    }
    let ctrl = usize::try_from(total + 1 - degree).ok()?;
    reals(io, ctrl * (dim + rational as usize))
}

/// The body of a NURBS surface after `nubs`/`nurbs`.
fn bs_surface<I: Io>(io: &mut I, rational: bool) -> Option<()> {
    let du = io.int()?;
    let dv = io.int()?;
    if rational {
        // Which directions are rational.
        io.word()?;
    }
    io.en(&FORMS)?;
    io.en(&FORMS)?;
    io.en(&SINGULAR)?;
    io.en(&SINGULAR)?;
    let (nu, nv) = (io.int()?, io.int()?);
    let knots = |io: &mut I, n: i64| -> Option<i64> {
        let mut total = 0;
        for _ in 0..n {
            io.real()?;
            total += io.int()?;
        }
        Some(total)
    };
    let tu = knots(io, nu)?;
    let tv = knots(io, nv)?;
    let ctrl = usize::try_from(tu + 1 - du).ok()? * usize::try_from(tv + 1 - dv).ok()?;
    reals(io, ctrl * (3 + rational as usize))
}

/// `nubs` or `nurbs` and its curve body.
fn bs_curve_word<I: Io>(io: &mut I, dim: usize) -> Option<()> {
    match io.word()?.as_str() {
        "nubs" => bs_curve(io, false, dim),
        "nurbs" => bs_curve(io, true, dim),
        _ => None,
    }
}

/// A 2D curve slot of an intersection curve: `nullbs`, or one.
fn bs2<I: Io>(io: &mut I) -> Option<()> {
    match io.word()?.as_str() {
        "nullbs" => Some(()),
        "nubs" => bs_curve(io, false, 2),
        "nurbs" => bs_curve(io, true, 2),
        _ => None,
    }
}

/// Discontinuity information: three groups (a count and that many reals),
/// and in the newer data a closing integer.
fn disc<I: Io>(io: &mut I, closing: bool) -> Option<()> {
    for _ in 0..3 {
        let c = io.int()?;
        reals(io, usize::try_from(c).ok()?)?;
    }
    if closing && io.peek() == Peek::Num {
        io.int()?;
    }
    Some(())
}

/// A curve written inline in a spline surface: its name, fields and range.
fn curve_inline<I: Io>(io: &mut I) -> Option<()> {
    match io.word()?.as_str() {
        "intcurve" => {
            io.flag(SENSE)?;
            io.open()?;
            int_curve_sub(io)?;
            io.close()?;
            ranges(io, 2)
        }
        "straight" => {
            io.pos()?;
            io.dir()?;
            ranges(io, 2)
        }
        "ellipse" => {
            io.pos()?;
            io.dir()?;
            io.dir()?;
            io.real()?;
            ranges(io, 2)
        }
        _ => None,
    }
}

/// The surface that approximates a spline surface, in full: the fit, the
/// NURBS body, the fit tolerance, the discontinuities and a logical.
fn approximation<I: Io>(io: &mut I) -> Option<()> {
    io.en(&FIT)?;
    match io.word()?.as_str() {
        "nubs" => bs_surface(io, false)?,
        "nurbs" => bs_surface(io, true)?,
        _ => return None,
    }
    io.real()?;
    disc(io, false)?;
    disc(io, false)?;
    io.flag(["F", ""])?;
    Some(())
}

/// A support of a blend: its kind and the surface, then the curve on it.
fn blend_support<I: Io>(io: &mut I) -> Option<()> {
    if io.string()? != "blend_support_surface" {
        return None;
    }
    surface(io)?;
    if io.word()? != "null_curve" {
        return None;
    }
    match io.word()?.as_str() {
        "nullbs" => {}
        "nubs" => bs_curve(io, false, 2)?,
        "nurbs" => bs_curve(io, true, 2)?,
        _ => return None,
    }
    io.pos()?;
    if io.word()? != "nullbs" {
        return None;
    }
    io.int()?;
    if io.word()? != "nullbs" {
        return None;
    }
    Some(())
}

/// A surface written inline: its name, then its fields.
fn surface<I: Io>(io: &mut I) -> Option<()> {
    match io.word()?.as_str() {
        "null_surface" => Some(()),
        "cone" => {
            io.pos()?;
            io.dir()?;
            io.dir()?;
            io.real()?;
            ranges(io, 2)?;
            reals(io, 3)?;
            io.flag(SENSE)?;
            ranges(io, 4)
        }
        "plane" => {
            io.pos()?;
            io.dir()?;
            io.dir()?;
            io.flag(REVERSE_V)?;
            ranges(io, 4)
        }
        "torus" => {
            io.pos()?;
            io.dir()?;
            reals(io, 2)?;
            io.dir()?;
            io.flag(REVERSE_V)?;
            ranges(io, 4)
        }
        "sphere" => {
            io.pos()?;
            io.real()?;
            io.dir()?;
            io.dir()?;
            io.flag(REVERSE_V)?;
            ranges(io, 4)
        }
        "spline" => spline_body(io),
        _ => None,
    }
}

/// `forward { subtype } I I I I` of a spline surface.
fn spline_body<I: Io>(io: &mut I) -> Option<()> {
    io.flag(SENSE)?;
    io.open()?;
    spline_sub(io)?;
    io.close()?;
    ranges(io, 4)
}

/// The version stamp and fit type after a subtype's name.
fn fit<I: Io>(io: &mut I) -> Option<()> {
    // Older data has no version stamp before the fit type.
    if io.peek() == Peek::Num {
        io.int()?;
    }
    io.en(&FIT)?;
    Some(())
}

fn spline_sub<I: Io>(io: &mut I) -> Option<()> {
    let name = io.word()?;
    match name.as_str() {
        "ref" => {
            io.int()?;
            Some(())
        }
        "exact_spl_sur" | "exactsur" => {
            fit(io)?;
            match io.word()?.as_str() {
                "nubs" => bs_surface(io, false)?,
                "nurbs" => bs_surface(io, true)?,
                _ => return None,
            }
            io.real()?;
            disc(io, false)?;
            disc(io, false)?;
            // A plain logical (`F`), then the four range limits.
            io.flag(["F", ""])?;
            ranges(io, 4)?;
            io.en(&EXTENSION)?;
            Some(())
        }
        "rb_blend_spl_sur" => {
            // A rolling-ball blend: the two supports, the spine curve, the
            // radius range, then the surface that approximates it.
            io.int()?;
            blend_support(io)?;
            blend_support(io)?;
            match io.word()?.as_str() {
                "intcurve" => {
                    io.flag(SENSE)?;
                    io.open()?;
                    int_curve_sub(io)?;
                    io.close()?;
                    ranges(io, 2)?;
                }
                "ellipse" => {
                    io.pos()?;
                    io.dir()?;
                    io.dir()?;
                    io.real()?;
                    ranges(io, 2)?;
                }
                _ => return None,
            }
            reals(io, 2)?;
            io.enp(&[(-1, "no_radius")])?;
            ranges(io, 4)?;
            io.int()?;
            reals(io, 2)?;
            io.int()?;
            // The approximating surface: in full, or as a summary.
            if io.en(&FIT)? == 1 {
                for _ in 0..2 {
                    let n = io.int()?;
                    reals(io, usize::try_from(n).ok()?)?;
                }
                io.real()?;
                io.en(&SUMMARY_FORMS)?;
                io.en(&SUMMARY_FORMS)?;
                io.en(&SUMMARY_SINGULAR)?;
                io.en(&SUMMARY_SINGULAR)?;
                for _ in 0..9 {
                    io.int()?;
                }
                return Some(());
            }
            match io.word()?.as_str() {
                "nubs" => bs_surface(io, false)?,
                "nurbs" => bs_surface(io, true)?,
                _ => return None,
            }
            io.real()?;
            disc(io, false)?;
            disc(io, false)?;
            io.flag(["F", ""])?;
            for _ in 0..3 {
                io.int()?;
            }
            Some(())
        }
        "sum_spl_sur" => {
            // The sum of two curves.
            io.int()?;
            curve_inline(io)?;
            curve_inline(io)?;
            io.pos()?;
            approximation(io)
        }
        "rot_spl_sur" => {
            // A curve turned about an axis.
            io.int()?;
            curve_inline(io)?;
            io.pos()?;
            io.dir()?;
            approximation(io)
        }
        "pipe_spl_sur" => {
            // A circle of a radius moved along a curve.
            io.int()?;
            io.real()?;
            curve_inline(io)?;
            curve_inline(io)?;
            ranges(io, 2)?;
            approximation(io)
        }
        "cyl_spl_sur" => {
            // A cylinder over an intersection curve: the curve, its range,
            // the direction and a point, then the surface that approximates.
            io.int()?;
            if io.word()? != "intcurve" {
                return None;
            }
            io.flag(SENSE)?;
            io.open()?;
            int_curve_sub(io)?;
            io.close()?;
            ranges(io, 2)?;
            io.dir()?;
            io.pos()?;
            io.en(&FIT)?;
            match io.word()?.as_str() {
                "nubs" => bs_surface(io, false)?,
                "nurbs" => bs_surface(io, true)?,
                _ => return None,
            }
            io.real()?;
            disc(io, false)?;
            disc(io, false)?;
            io.flag(["F", ""])?;
            Some(())
        }
        _ => None,
    }
}

fn int_curve_sub<I: Io>(io: &mut I) -> Option<()> {
    let name = io.word()?;
    match name.as_str() {
        "ref" => {
            io.int()?;
            Some(())
        }
        "exact_int_cur" | "exactcur" | "int_int_cur" | "surfintcur" | "surf_int_cur"
        | "par_int_cur" | "blend_int_cur" | "off_int_cur" => {
            fit(io)?;
            bs_curve_word(io, 3)?;
            io.real()?;
            surface(io)?;
            surface(io)?;
            bs2(io)?;
            bs2(io)?;
            ranges(io, 2)?;
            disc(io, true)?;
            match name.as_str() {
                "exact_int_cur" | "exactcur" => {
                    ranges(io, 2)?;
                    // How the curve extends at each end.
                    io.en(&CURVE_EXTENSION)?;
                    io.en(&CURVE_EXTENSION)?;
                }
                // The curve lies on its first surface: the text says
                // `surf1`.
                "par_int_cur" => io.surface_pair()?,
                "blend_int_cur" => io.surface_one()?,
                // The offset distances.
                "off_int_cur" => reals(io, 2)?,
                _ => {}
            }
            Some(())
        }
        _ => None,
    }
}

/// A curve of a trimmed coedge, or of a pcurve: `intcurve`, `null_curve`.
fn param_curve_sub<I: Io>(io: &mut I) -> Option<()> {
    let name = io.word()?;
    match name.as_str() {
        "ref" => {
            io.int()?;
            Some(())
        }
        "exp_par_cur" | "exppc" => {
            bs_curve_word(io, 2)?;
            io.real()?;
            surface(io)
        }
        _ => None,
    }
}

/// The values of the tail of a record the grammar does not describe: as
/// they come, with no booleans (their words are not known).
fn tail<I: Io>(io: &mut I) -> Option<()> {
    loop {
        match io.peek() {
            Peek::End => return Some(()),
            Peek::Ptr => io.ptr()?,
            Peek::Num | Peek::Enum => io.auto()?,
            Peek::Str => {
                io.string()?;
            }
            // A literal text.
            Peek::Word(_) => {
                io.word()?;
            }
            _ => return None,
        }
    }
}

fn record<I: Io>(io: &mut I, name: &str) -> Option<()> {
    match name {
        "asmheader" => {
            io.ptr()?;
            io.int()?;
            io.string()?;
        }
        "body" | "lump" | "loop" => {
            header(io)?;
            ptrs(io, 3)?;
        }
        "shell" => {
            header(io)?;
            ptrs(io, 5)?;
        }
        // A wire body (the profile of a procedural surface): next, coedge,
        // owner, subshell, then the side, as the ODA writes it.
        "wire" => {
            header(io)?;
            ptrs(io, 4)?;
            io.flag(["out", "in"])?;
        }
        "face" => {
            header(io)?;
            ptrs(io, 5)?;
            io.flag(SENSE)?;
            if io.flag(["single", "double"])? {
                io.flag(["out", "in"])?;
            }
        }
        "vertex" => {
            header(io)?;
            io.ptr()?;
            if io.peek() == Peek::Ptr {
                io.ptr()?;
            } else {
                io.int()?;
                io.ptr()?;
            }
        }
        "tvertex-vertex" => {
            header(io)?;
            io.ptr()?;
            io.int()?;
            io.ptr()?;
            while io.peek() == Peek::Num {
                io.real()?;
            }
        }
        "point" => {
            header(io)?;
            io.pos()?;
        }
        "edge" | "tedge-edge" => {
            header(io)?;
            io.ptr()?;
            io.real()?;
            io.ptr()?;
            io.real()?;
            ptrs(io, 2)?;
            io.flag(SENSE)?;
            io.string()?;
            if name == "tedge-edge" {
                io.real()?;
                io.int()?;
            }
        }
        "coedge" => {
            header(io)?;
            ptrs(io, 4)?;
            io.flag(SENSE)?;
            io.ptr()?;
            if io.peek() == Peek::Ptr {
                io.ptr()?;
            } else {
                io.int()?;
                io.ptr()?;
            }
        }
        "tcoedge-coedge" => {
            header(io)?;
            ptrs(io, 4)?;
            io.flag(SENSE)?;
            io.ptr()?;
            io.int()?;
            io.ptr()?;
            reals(io, 2)?;
            io.ptr()?;
            io.int()?;
            match io.word()?.as_str() {
                "intcurve" => {
                    io.flag(SENSE)?;
                    io.open()?;
                    int_curve_sub(io)?;
                    io.close()?;
                    ranges(io, 2)?;
                }
                "null_curve" => {}
                _ => return None,
            }
        }
        "plane-surface" => {
            header(io)?;
            io.pos()?;
            io.dir()?;
            io.dir()?;
            io.flag(REVERSE_V)?;
            ranges(io, 4)?;
        }
        "cone-surface" => {
            header(io)?;
            io.pos()?;
            io.dir()?;
            io.dir()?;
            io.real()?;
            ranges(io, 2)?;
            reals(io, 3)?;
            io.flag(SENSE)?;
            ranges(io, 4)?;
        }
        "sphere-surface" => {
            header(io)?;
            io.pos()?;
            io.real()?;
            io.dir()?;
            io.dir()?;
            io.flag(REVERSE_V)?;
            ranges(io, 4)?;
        }
        "torus-surface" => {
            header(io)?;
            io.pos()?;
            io.dir()?;
            reals(io, 2)?;
            io.dir()?;
            io.flag(REVERSE_V)?;
            ranges(io, 4)?;
        }
        "straight-curve" => {
            header(io)?;
            io.pos()?;
            io.dir()?;
            ranges(io, 2)?;
        }
        "ellipse-curve" => {
            header(io)?;
            io.pos()?;
            io.dir()?;
            io.dir()?;
            io.real()?;
            ranges(io, 2)?;
        }
        "intcurve-curve" => {
            header(io)?;
            io.flag(SENSE)?;
            io.open()?;
            int_curve_sub(io)?;
            io.close()?;
            ranges(io, 2)?;
        }
        "spline-surface" => {
            header(io)?;
            spline_body(io)?;
        }
        "pcurve" => {
            header(io)?;
            io.int()?;
            if io.peek() == Peek::Ptr {
                io.ptr()?;
            } else {
                io.flag(SENSE)?;
                io.open()?;
                param_curve_sub(io)?;
                io.close()?;
            }
            reals(io, 2)?;
        }
        "transform" => {
            io.ptr()?;
            io.int()?;
            for _ in 0..4 {
                io.dir()?;
            }
            io.real()?;
            io.flag(["no_rotate", "rotate"])?;
            io.flag(["no_reflect", "reflect"])?;
            io.flag(["no_shear", "shear"])?;
        }
        "eye_refinement" => {
            io.ptr()?;
            io.int()?;
            // Field names, each followed by its value.
            while io.peek() == Peek::Str {
                let field = io.string()?;
                match field.as_str() {
                    "stol" | "ntol" | "dsil" | "flatness" | "pixarea" | "hmax" | "gridar" => {
                        io.real()?;
                    }
                    "end_fields" => break,
                    _ => {
                        io.int()?;
                    }
                }
            }
        }
        "rgb_color-st-attrib" => {
            io.ptr()?;
            io.int()?;
            ptrs(io, 3)?;
            while io.peek() == Peek::Num {
                io.real()?;
            }
        }
        n if n.ends_with("name_attrib-gen-attrib") => {
            // A named generic attribute: what it does when its owner is
            // split, merged, transformed and copied, its name and value.
            io.ptr()?;
            io.int()?;
            ptrs(io, 3)?;
            io.enp(&[(1, "keep"), (2, "copy")])?;
            io.enp(&[(1, "keep_kept"), (4, "keep_all")])?;
            io.enp(&[(1, "ignore")])?;
            io.enp(&[(2, "copy")])?;
            io.string()?;
            match n {
                "name_attrib-gen-attrib" => {}
                "integer_attrib-name_attrib-gen-attrib" => {
                    io.int()?;
                }
                "int64_attrib-name_attrib-gen-attrib" => {
                    io.long()?;
                }
                _ => return None,
            }
        }
        n if n.ends_with("-attrib") => {
            io.ptr()?;
            io.int()?;
            ptrs(io, 3)?;
            tail(io)?;
        }
        _ => {
            // Records of plain values.
            tail(io)?;
        }
    }
    if io.peek() == Peek::End {
        Some(())
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// SAB to SAT

struct ToSat<'a> {
    items: &'a [Item],
    at: usize,
    out: Vec<String>,
}

impl ToSat<'_> {
    fn next(&mut self) -> Option<&Item> {
        let it = self.items.get(self.at)?;
        self.at += 1;
        Some(it)
    }
}

impl Io for ToSat<'_> {
    fn ptr(&mut self) -> Option<()> {
        match self.next()? {
            Item::Ptr(p) => {
                let t = format!("${p}");
                self.out.push(t);
                Some(())
            }
            _ => None,
        }
    }
    fn int(&mut self) -> Option<i64> {
        match self.next()? {
            Item::Int(v) => {
                let v = *v;
                self.out.push(v.to_string());
                Some(v)
            }
            _ => None,
        }
    }
    fn long(&mut self) -> Option<i64> {
        match self.next()? {
            Item::Long(v) => {
                let v = *v;
                self.out.push(v.to_string());
                Some(v)
            }
            _ => None,
        }
    }
    fn real(&mut self) -> Option<f64> {
        match self.next()? {
            Item::Real(v) => {
                let v = *v;
                self.out.push(real(v));
                Some(v)
            }
            _ => None,
        }
    }
    fn pos(&mut self) -> Option<()> {
        match self.next()? {
            Item::Pos(v) => {
                let v = *v;
                self.out.extend(v.iter().map(|&x| real(x)));
                Some(())
            }
            _ => None,
        }
    }
    fn dir(&mut self) -> Option<()> {
        match self.next()? {
            Item::Dir(v) => {
                let v = *v;
                self.out.extend(v.iter().map(|&x| real(x)));
                Some(())
            }
            _ => None,
        }
    }
    fn string(&mut self) -> Option<String> {
        match self.next()? {
            Item::Str(s) => {
                let s = s.clone();
                let mut t = String::new();
                string(&mut t, &s);
                self.out.push(t);
                Some(s)
            }
            _ => None,
        }
    }
    fn word(&mut self) -> Option<String> {
        match self.next()? {
            Item::Word(w) => {
                let w = w.clone();
                self.out.push(w.clone());
                Some(w)
            }
            _ => None,
        }
    }
    fn flag(&mut self, words: [&str; 2]) -> Option<bool> {
        match self.next()? {
            Item::Bool(b) => {
                let b = *b;
                // An empty word is one no reference shows.
                if words[b as usize].is_empty() {
                    return None;
                }
                self.out.push(words[b as usize].to_string());
                Some(b)
            }
            _ => None,
        }
    }
    fn range(&mut self) -> Option<()> {
        match self.next()? {
            Item::Bool(false) => {
                self.out.push("I".into());
                Some(())
            }
            Item::Bool(true) => {
                self.out.push("F".into());
                self.real().map(|_| ())
            }
            _ => None,
        }
    }
    fn en(&mut self, words: &[&str]) -> Option<i64> {
        match self.next()? {
            Item::Enum(v) => {
                let v = *v;
                // With names given, a value they do not name is not known.
                let t = if words.is_empty() {
                    v.to_string()
                } else {
                    usize::try_from(v)
                        .ok()
                        .and_then(|i| words.get(i))?
                        .to_string()
                };
                self.out.push(t);
                Some(v)
            }
            _ => None,
        }
    }
    fn enp(&mut self, names: &[(i64, &str)]) -> Option<i64> {
        match self.next()? {
            Item::Enum(v) => {
                let v = *v;
                let w = names.iter().find(|n| n.0 == v)?.1;
                self.out.push(w.to_string());
                Some(v)
            }
            _ => None,
        }
    }
    fn auto(&mut self) -> Option<()> {
        match self.items.get(self.at)? {
            Item::Int(_) => self.int().map(|_| ()),
            Item::Real(_) => self.real().map(|_| ()),
            Item::Enum(_) => self.en(&[]).map(|_| ()),
            Item::Pos(_) => self.pos(),
            Item::Dir(_) => self.dir(),
            _ => None,
        }
    }
    fn open(&mut self) -> Option<()> {
        match self.next()? {
            Item::Open => {
                self.out.push("{".into());
                Some(())
            }
            _ => None,
        }
    }
    fn close(&mut self) -> Option<()> {
        match self.next()? {
            Item::Close => {
                self.out.push("}".into());
                Some(())
            }
            _ => None,
        }
    }
    fn surface_pair(&mut self) -> Option<()> {
        // (true, x): the second is not in the text, the ODA's neither.
        let first = self.next()?.clone();
        let second = self.next()?.clone();
        match (first, second) {
            (Item::Bool(true), Item::Bool(_)) => {
                self.out.push("surf1".into());
                Some(())
            }
            _ => None,
        }
    }
    fn surface_one(&mut self) -> Option<()> {
        match self.next()? {
            Item::Bool(true) => {
                self.out.push("surf1".into());
                Some(())
            }
            _ => None,
        }
    }
    fn peek(&self) -> Peek {
        match self.items.get(self.at) {
            None => Peek::End,
            Some(Item::Ptr(_)) => Peek::Ptr,
            Some(Item::Enum(_)) => Peek::Enum,
            Some(Item::Int(_) | Item::Long(_) | Item::Real(_) | Item::Pos(_) | Item::Dir(_)) => {
                Peek::Num
            }
            Some(Item::Str(_)) => Peek::Str,
            Some(Item::Word(w)) => Peek::Word(w.clone()),
            Some(Item::Bool(_)) => Peek::Flag,
            Some(Item::Open) => Peek::Open,
            Some(Item::Close) => Peek::Close,
        }
    }
}

/// Whether two SAB streams hold the same records with the same kinds of
/// values (a test of the conversions, which may write tags differently).
#[doc(hidden)]
pub fn same_records(a: &[u8], b: &[u8]) -> bool {
    match (read_sab(a), read_sab(b)) {
        (Some(x), Some(y)) => x.recs == y.recs && x.end == y.end,
        _ => false,
    }
}

/// Converts a SAB file to SAT lines (without line breaks, in plain text).
/// `None` if the data is not SAB or has a record or token that cannot be
/// written faithfully.
pub fn to_sat(data: &[u8]) -> Option<Vec<String>> {
    to_sat_why(data).ok()
}

/// [`to_sat`], with the record and value where it gave up.
pub fn to_sat_why(data: &[u8]) -> Result<Vec<String>, String> {
    let doc = read_sab(data).ok_or("not SAB, or a tag that is not known")?;
    let mut header = String::new();
    for s in &doc.strings {
        if !header.is_empty() {
            header.push(' ');
        }
        string(&mut header, s);
    }
    let mut tolerances = String::new();
    for t in doc.tolerances {
        let _ = write!(tolerances, "{} ", real(t));
    }
    let mut lines = Vec::new();
    for (name, items) in &doc.recs {
        let mut io = ToSat {
            items,
            at: 0,
            out: Vec::new(),
        };
        if record(&mut io, name).is_none() {
            let from = io.at.saturating_sub(3);
            let near: Vec<String> = items[from..(io.at + 3).min(items.len())]
                .iter()
                .map(|i| format!("{i:?}"))
                .collect();
            return Err(format!("{name} at value {}: {}", io.at, near.join(" ")));
        }
        let mut line = name.clone();
        for t in &io.out {
            line.push(' ');
            line.push_str(t);
        }
        line.push_str(" #");
        lines.push(line);
    }
    if lines.is_empty() {
        return Err("no records".into());
    }
    let count = lines.len();
    lines.push(doc.end.clone());
    let mut out = vec![
        format!("{} {} {} {} ", doc.version, count, doc.entities, doc.flags),
        format!("{header} "),
        tolerances,
    ];
    out.extend(lines);
    Ok(out)
}

// ---------------------------------------------------------------------------
// SAT to SAB

/// A token of SAT text.
#[derive(Clone, Debug, PartialEq)]
enum St {
    Ptr(i32),
    Str(String),
    Num(String),
    Word(String),
    Open,
    Close,
}

/// The three strings of the header line: each a length and its text, with
/// or without an `@` before the length.
fn header_strings(line: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut rest = line.trim_start();
    while !rest.is_empty() {
        let r = rest.strip_prefix('@').unwrap_or(rest);
        let (n, r) = r.split_once(' ')?;
        let n: usize = n.parse().ok()?;
        let end = r.char_indices().nth(n).map_or(r.len(), |(i, _)| i);
        out.push(r[..end].to_string());
        rest = r[end..].trim_start();
    }
    Some(out)
}

/// Splits a SAT record into tokens; a string `@n text` is one token.
fn sat_tokens(line: &str) -> Option<Vec<St>> {
    let mut out = Vec::new();
    let mut rest = line.trim_start();
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix('@') {
            let (n, r) = r.split_once(' ')?;
            let n: usize = n.parse().ok()?;
            // `n` counts bytes, one char each.
            let end = r.char_indices().nth(n).map_or(r.len(), |(i, _)| i);
            out.push(St::Str(r[..end].to_string()));
            rest = r[end..].trim_start();
            continue;
        }
        let end = rest.find(|c: char| c.is_whitespace()).unwrap_or(rest.len());
        let t = &rest[..end];
        rest = rest[end..].trim_start();
        out.push(match t {
            "{" => St::Open,
            "}" => St::Close,
            _ if t.starts_with('$') => St::Ptr(t[1..].parse().ok()?),
            _ if t
                .starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '+' || c == '.') =>
            {
                St::Num(t.to_string())
            }
            _ => St::Word(t.to_string()),
        });
    }
    Some(out)
}

struct ToSab<'a> {
    toks: &'a [St],
    at: usize,
    out: Vec<u8>,
}

impl ToSab<'_> {
    fn next(&mut self) -> Option<&St> {
        let t = self.toks.get(self.at)?;
        self.at += 1;
        Some(t)
    }
    fn num(&mut self) -> Option<f64> {
        match self.next()? {
            St::Num(t) => t.parse().ok(),
            _ => None,
        }
    }
    fn three(&mut self, t: u8) -> Option<()> {
        let v = [self.num()?, self.num()?, self.num()?];
        self.out.push(t);
        for x in v {
            self.out.extend_from_slice(&x.to_le_bytes());
        }
        Some(())
    }
}

impl Io for ToSab<'_> {
    fn ptr(&mut self) -> Option<()> {
        match self.next()? {
            St::Ptr(p) => {
                let p = *p;
                self.out.push(tag::POINTER);
                self.out.extend_from_slice(&p.to_le_bytes());
                Some(())
            }
            _ => None,
        }
    }
    fn int(&mut self) -> Option<i64> {
        match self.next()? {
            St::Num(t) => {
                let v: i32 = t.parse().ok()?;
                self.out.push(tag::INT);
                self.out.extend_from_slice(&v.to_le_bytes());
                Some(v as i64)
            }
            _ => None,
        }
    }
    fn real(&mut self) -> Option<f64> {
        let v = self.num()?;
        put_f64(&mut self.out, tag::DOUBLE, v);
        Some(v)
    }
    fn long(&mut self) -> Option<i64> {
        match self.next()? {
            St::Num(t) => {
                let v: i64 = t.parse().ok()?;
                self.out.push(0x17);
                self.out.extend_from_slice(&v.to_le_bytes());
                Some(v)
            }
            _ => None,
        }
    }
    fn pos(&mut self) -> Option<()> {
        self.three(tag::POSITION)
    }
    fn dir(&mut self) -> Option<()> {
        self.three(tag::VECTOR)
    }
    fn string(&mut self) -> Option<String> {
        match self.next()? {
            St::Str(s) => {
                let s = s.clone();
                let b: Vec<u8> = s.chars().map(|c| c as u32 as u8).collect();
                if b.len() < 256 {
                    put_str(&mut self.out, &b);
                } else {
                    self.out.push(tag::STR4);
                    self.out.extend_from_slice(&(b.len() as i32).to_le_bytes());
                    self.out.extend_from_slice(&b);
                }
                Some(s)
            }
            _ => None,
        }
    }
    fn word(&mut self) -> Option<String> {
        match self.next()? {
            St::Word(w) => {
                let w = w.clone();
                self.out.push(tag::IDENT);
                self.out.push(w.len() as u8);
                self.out.extend_from_slice(w.as_bytes());
                Some(w)
            }
            _ => None,
        }
    }
    fn flag(&mut self, words: [&str; 2]) -> Option<bool> {
        match self.next()? {
            St::Word(w) => {
                let b = if w == words[0] {
                    false
                } else if w == words[1] {
                    true
                } else {
                    return None;
                };
                self.out.push(if b { tag::TRUE } else { tag::FALSE });
                Some(b)
            }
            _ => None,
        }
    }
    fn range(&mut self) -> Option<()> {
        match self.next()? {
            St::Word(w) if w == "I" => {
                self.out.push(tag::FALSE);
                Some(())
            }
            St::Word(w) if w == "F" => {
                self.out.push(tag::TRUE);
                self.real().map(|_| ())
            }
            _ => None,
        }
    }
    fn en(&mut self, words: &[&str]) -> Option<i64> {
        let v = match self.next()? {
            St::Word(w) => words.iter().position(|x| x == w)? as i64,
            St::Num(t) => t.parse().ok()?,
            _ => return None,
        };
        self.out.push(0x15);
        self.out.extend_from_slice(&(v as i32).to_le_bytes());
        Some(v)
    }
    fn enp(&mut self, names: &[(i64, &str)]) -> Option<i64> {
        match self.next()? {
            St::Word(w) => {
                let v = names.iter().find(|n| n.1 == w)?.0;
                self.out.push(0x15);
                self.out.extend_from_slice(&(v as i32).to_le_bytes());
                Some(v)
            }
            _ => None,
        }
    }
    fn auto(&mut self) -> Option<()> {
        match self.toks.get(self.at)? {
            St::Num(t) if t.parse::<i32>().is_ok() => self.int().map(|_| ()),
            St::Num(_) => self.real().map(|_| ()),
            _ => None,
        }
    }
    fn open(&mut self) -> Option<()> {
        match self.next()? {
            St::Open => {
                self.out.push(tag::SUBTYPE_START);
                Some(())
            }
            _ => None,
        }
    }
    fn close(&mut self) -> Option<()> {
        match self.next()? {
            St::Close => {
                self.out.push(tag::SUBTYPE_END);
                Some(())
            }
            _ => None,
        }
    }
    fn surface_pair(&mut self) -> Option<()> {
        match self.next()? {
            St::Word(w) if w == "surf1" => {
                self.out.push(tag::TRUE);
                self.out.push(tag::FALSE);
                Some(())
            }
            _ => None,
        }
    }
    fn surface_one(&mut self) -> Option<()> {
        match self.next()? {
            St::Word(w) if w == "surf1" => {
                self.out.push(tag::TRUE);
                Some(())
            }
            _ => None,
        }
    }
    fn peek(&self) -> Peek {
        match self.toks.get(self.at) {
            None => Peek::End,
            Some(St::Ptr(_)) => Peek::Ptr,
            Some(St::Num(_)) => Peek::Num,
            Some(St::Str(_)) => Peek::Str,
            Some(St::Word(w)) => Peek::Word(w.clone()),
            Some(St::Open) => Peek::Open,
            Some(St::Close) => Peek::Close,
        }
    }
}

fn put_name(out: &mut Vec<u8>, name: &str) {
    let parts: Vec<&str> = name.split('-').collect();
    for (i, p) in parts.iter().enumerate() {
        out.push(if i + 1 == parts.len() {
            tag::IDENT
        } else {
            tag::SUBIDENT
        });
        out.push(p.len() as u8);
        out.extend_from_slice(p.as_bytes());
    }
}

/// Converts SAT text (plain, without line breaks) to a SAB file. `None` if
/// a record has no known layout.
pub fn from_sat(lines: &[String]) -> Option<Vec<u8>> {
    let mut it = lines.iter();
    let head: Vec<i32> = it
        .next()?
        .split_whitespace()
        .map(|t| t.parse().ok())
        .collect::<Option<_>>()?;
    let [version, _, entities, flags] = head[..] else {
        return None;
    };
    let strings = header_strings(it.next()?)?;
    let tolerances: Vec<f64> = it
        .next()?
        .split_whitespace()
        .map(|t| t.parse().ok())
        .collect::<Option<_>>()?;
    if strings.len() != 3 || tolerances.len() != 3 {
        return None;
    }
    // ASM data (ending "End-of-ASM-data") keeps its own file signature.
    let asm = lines
        .iter()
        .rev()
        .find(|l| !l.trim().is_empty())
        .is_some_and(|l| l.trim().starts_with("End-of-ASM"));
    let mut out = if asm {
        b"ASM BinaryFile4".to_vec()
    } else {
        b"ACIS BinaryFile".to_vec()
    };
    for v in [version, 0, entities, flags] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for s in &strings {
        let b: Vec<u8> = s.chars().map(|c| c as u32 as u8).collect();
        put_str(&mut out, &b);
    }
    for &t in &tolerances {
        put_f64(&mut out, tag::DOUBLE, t);
    }
    // A record may run over several lines, up to its `#`.
    let mut pending = String::new();
    for line in it {
        let t = line.trim();
        if pending.is_empty() && t.starts_with("End-of-") {
            let parts: Vec<&str> = t.split('-').collect();
            put_end(&mut out, &parts);
            return Some(out);
        }
        pending.push_str(t);
        pending.push(' ');
        let Some(body) = pending.trim_end().strip_suffix('#') else {
            continue;
        };
        let toks = sat_tokens(body)?;
        let (St::Word(name), args) = toks.split_first()? else {
            return None;
        };
        let mut io = ToSab {
            toks: args,
            at: 0,
            out: Vec::new(),
        };
        record(&mut io, name)?;
        put_name(&mut out, name);
        out.extend_from_slice(&io.out);
        out.push(tag::END);
        pending.clear();
    }
    // Some writers (Inventor) leave out the closing marker: the records are
    // all there, so supply it.
    if !pending.is_empty() {
        return None;
    }
    let end = if asm {
        "End-of-ASM-data"
    } else {
        "End-of-ACIS-data"
    };
    let parts: Vec<&str> = end.split('-').collect();
    put_end(&mut out, &parts);
    Some(out)
}

fn put_end(out: &mut Vec<u8>, parts: &[&str]) {
    for (i, p) in parts.iter().enumerate() {
        out.push(if i + 1 == parts.len() {
            tag::IDENT
        } else {
            tag::SUBIDENT
        });
        out.push(p.len() as u8);
        out.extend_from_slice(p.as_bytes());
    }
}

fn put_str(out: &mut Vec<u8>, s: &[u8]) {
    out.push(tag::STR);
    out.push(s.len() as u8);
    out.extend_from_slice(s);
}

fn put_f64(out: &mut Vec<u8>, tag_byte: u8, v: f64) {
    out.push(tag_byte);
    out.extend_from_slice(&v.to_le_bytes());
}

/// An empty SAB file, as AutoCAD and the ODA store after the solid's data.
pub fn empty_sab(version: i32, strings: [&str; 3], tolerances: [f64; 3], asm: bool) -> Vec<u8> {
    let mut out = if asm {
        b"ASM BinaryFile4".to_vec()
    } else {
        b"ACIS BinaryFile".to_vec()
    };
    for v in [version, 0, 1, 0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for s in strings {
        put_str(&mut out, s.as_bytes());
    }
    for t in tolerances {
        put_f64(&mut out, tag::DOUBLE, t);
    }
    for (i, p) in ["End", "of", if asm { "ASM" } else { "ACIS" }, "data"]
        .iter()
        .enumerate()
    {
        out.push(if i == 3 { tag::IDENT } else { tag::SUBIDENT });
        out.push(p.len() as u8);
        out.extend_from_slice(p.as_bytes());
    }
    out
}

/// An empty SAB file with the version, strings and tolerances of `sab`.
pub fn empty_like(sab: &[u8]) -> Option<Vec<u8>> {
    let sig = SIGNATURES.iter().find(|s| sab.starts_with(s))?;
    let mut r = Reader {
        data: sab,
        pos: sig.len(),
    };
    let version = r.i32()?;
    r.take(12)?;
    let mut strings = Vec::new();
    for _ in 0..3 {
        if r.u8()? != tag::STR {
            return None;
        }
        let n = r.u8()? as usize;
        strings.push(String::from_utf8(r.take(n)?.to_vec()).ok()?);
    }
    let mut tol = [0.0; 3];
    for t in &mut tol {
        if r.u8()? != tag::DOUBLE {
            return None;
        }
        *t = r.f64()?;
    }
    Some(empty_sab(
        version,
        [&strings[0], &strings[1], &strings[2]],
        tol,
        sig.starts_with(b"ASM"),
    ))
}

/// The DWG/DXF character encoding of an SAT text line (§20.4.41): every
/// character but the space is replaced by 159 − c.
pub fn encode_line(line: &str) -> Vec<u8> {
    line.chars()
        .map(|c| c as u32 as u8)
        .map(|c| if c == b' ' { c } else { 159u8.wrapping_sub(c) })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(b: &mut Vec<u8>, text: &str) {
        b.push(tag::STR);
        b.push(text.len() as u8);
        b.extend(text.as_bytes());
    }

    fn id(b: &mut Vec<u8>, t: u8, text: &str) {
        b.push(t);
        b.push(text.len() as u8);
        b.extend(text.as_bytes());
    }

    fn ptr(b: &mut Vec<u8>, v: i32) {
        b.push(tag::POINTER);
        b.extend(v.to_le_bytes());
    }

    fn dbl(b: &mut Vec<u8>, v: f64) {
        b.push(tag::DOUBLE);
        b.extend(v.to_le_bytes());
    }

    #[test]
    fn converts_a_face() {
        let mut b = b"ACIS BinaryFile".to_vec();
        for v in [21200i32, 0, 1, 26] {
            b.extend(v.to_le_bytes());
        }
        s(&mut b, "Autodesk AutoCAD");
        s(&mut b, "ASM 223.0.1.1930 OSX");
        s(&mut b, "Mon Jun 18 11:09:39 2018");
        dbl(&mut b, 1.0);
        dbl(&mut b, 1e-6);
        dbl(&mut b, 1e-10);
        // face $-1 -1 $-1 $-1 $5 $3 $-1 $6 forward double out #
        id(&mut b, tag::IDENT, "face");
        ptr(&mut b, -1);
        b.push(tag::INT);
        b.extend((-1i32).to_le_bytes());
        for p in [-1, -1, 5, 3, -1, 6] {
            ptr(&mut b, p);
        }
        b.extend([tag::FALSE, tag::TRUE, tag::FALSE, tag::END]);
        // plane-surface: root, normal, u axis, forward_v, I I I I
        id(&mut b, tag::IDENT, "plane");
        id(&mut b, tag::IDENT, "surface");
        ptr(&mut b, -1);
        b.push(tag::INT);
        b.extend((-1i32).to_le_bytes());
        ptr(&mut b, -1);
        for (k, v) in [[1.5, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]]
            .into_iter()
            .enumerate()
        {
            // The root is a position, the axes are directions.
            b.push(if k == 0 { tag::POSITION } else { tag::VECTOR });
            for x in v {
                b.extend(f64::to_le_bytes(x));
            }
        }
        b.extend([tag::FALSE, tag::FALSE, tag::TRUE]);
        dbl(&mut b, 2.5);
        b.extend([tag::FALSE, tag::FALSE, tag::END]);
        id(&mut b, tag::SUBIDENT, "End");
        id(&mut b, tag::SUBIDENT, "of");
        id(&mut b, tag::SUBIDENT, "ACIS");
        id(&mut b, tag::IDENT, "data");

        let lines = to_sat(&b).unwrap();
        assert_eq!(lines[0], "21200 2 1 26 ");
        assert_eq!(
            lines[1],
            "@16 Autodesk AutoCAD @20 ASM 223.0.1.1930 OSX @24 Mon Jun 18 11:09:39 2018 "
        );
        assert_eq!(lines[2], "1 1e-006 1e-010 ");
        assert_eq!(
            lines[3],
            "face $-1 -1 $-1 $-1 $5 $3 $-1 $6 forward double out #"
        );
        assert_eq!(
            lines[4],
            "plane-surface $-1 -1 $-1 1.5 0 0 0 0 1 1 0 0 forward_v I F 2.5 I I #"
        );
        assert_eq!(lines[5], "End-of-ACIS-data");
        // The encoding keeps spaces and is its own inverse.
        let e = encode_line("face $-1");
        assert_eq!(e[4], b' ');
        assert_eq!(encode_line(&String::from_utf8(e).unwrap()), b"face $-1");
    }

    /// Records of an Autodesk Inventor SAT file (ACIS 7, `Toro.sat`): the
    /// surfaces and curves of the B-rep primitives, and an intersection
    /// curve with its two cones. They go to SAB and back unchanged.
    const INVENTOR: &str = "\
700 0 1 0           \n\
30 Autodesk Inventor 13.1.0.27800 18 ASM 214.0.1.700 NT 24 Sat May 23 15:38:12 2009 \n\
1 9.9999999999999995e-007 1e-010 \n\
body $-1 -1 $-1 $1 $-1 $-1 #\n\
cone-surface $-1 -1 $-1 -1103.5871855981109 -524.99999999999977 49.981616802203831 -0.70710678118654757 0.70710678118654757 0 0 0 335 1 I I 0 1 335 forward I I I I #\n\
torus-surface $-1 -1 $-1 -1153.0846602811694 -475.50252531694133 49.981616802203831 0.70710678118654746 -0.70710678118654757 0 305 30 0 0 -1 forward_v I I I I #\n\
sphere-surface $-1 -1 $-1 255.00000000000011 200 1609.3195679926405 50 1 0 0 0 0 1 forward_v I I I I #\n\
ellipse-curve $-1 -1 $-1 -1174.2978637167657 -454.2893218813449 49.981616802203831 0.70710678118654746 -0.70710678118654757 0 -1.3140400873548495e-013 -1.3140400873548495e-013 305 1 I I #\n\
straight-curve $-1 -1 $-1 -623.70683673886481 -84.79967208819258 1274.8516771482875 3.1352994589328551 8.9632468785385289 -3.1352994589328582 F -4.8575474207333107 F 9.5160661103581372 #\n\
intcurve-curve $-1 -1 $-1 forward { surfintcur full nubs 3 open 5 \n\
\t0 3 0.18829572170793368 2 0.37659144341586737 2 0.56768831867402159 2 0.75878519393217592 3 \n\
\t-638.44343953871874 -105.54493345552081 1282.5172121362762 \n\
\t-637.99962226642515 -105.54493345552076 1282.9610294085696 \n\
\t-637.4549379018963 -105.6223379321102 1283.3619245592836 \n\
\t-636.29480627058808 -105.93354184210162 1283.9386402890511 \n\
\t-635.6792785089383 -106.16705321499904 1284.1144543458877 \n\
\t-634.53969571081473 -106.70243301001747 1284.2329401420493 \n\
\t-633.93969718352537 -107.04147826349762 1284.1803922184336 \n\
\t-632.85892888745661 -107.77483244597919 1283.8254157927422 \n\
\t-632.37804901510515 -108.16893171770992 1283.5228894245279 \n\
\t-632.00909815116074 -108.53431678905359 1283.1539385605836 \n\
\t0.0024204799168443987 \n\
\tcone -627.24237064479757 -84.79967208819258 1271.3161432423549 0.31352994589328559 0.89632468785385289 -0.31352994589328576 0.25918828036534475 1.5676497294664435 4.7408117196346282 1 I I 0 1 5 forward I I I I \n\
\tcone -599.47961799571715 0 1208.1980515339467 0.70710678118654757 0 0.70710678118654757 93.691648507217565 0 -93.691648507217565 1 I I 0 1 132.50000000000003 forward I I I I \n\
\tnullbs \n\
\tnullbs \n\
\tI I \n\
\t0 \n\
\t0 \n\
\t0 \n\
\t} I I #\n\
End-of-ACIS-data\n";

    /// Whether two SAT texts have the same records, numbers compared as
    /// numbers (the exponent digits and trailing zeros are the writer's).
    fn same_sat(a: &[String], b: &[String]) -> bool {
        let words = |ls: &[String]| -> Vec<String> {
            ls.iter()
                .skip(3)
                .flat_map(|l| l.split_whitespace().map(str::to_string).collect::<Vec<_>>())
                .collect()
        };
        let (x, y) = (words(a), words(b));
        x.len() == y.len()
            && x.iter().zip(&y).all(|(p, q)| {
                p == q || matches!((p.parse::<f64>(), q.parse::<f64>()), (Ok(a), Ok(b)) if a == b)
            })
    }

    #[test]
    fn inventor_primitives_and_an_intersection_curve_round_trip() {
        let lines: Vec<String> = INVENTOR.lines().map(str::to_string).collect();
        let sab = from_sat(&lines).expect("SAB from the SAT text");
        assert!(is_sab(&sab));
        let back = to_sat(&sab).expect("SAT text from the SAB");
        assert!(same_sat(&lines, &back), "{back:#?}");
        // And the SAB reads as the records it has.
        let recs = crate::acis::parse(&sab).unwrap();
        assert_eq!(
            recs.iter().filter(|r| r.name == "intcurve-curve").count(),
            1
        );
        assert_eq!(recs.iter().filter(|r| r.name == "cone-surface").count(), 1);
    }

    #[test]
    fn transforms_and_references_round_trip() {
        let sat = [
            "700 0 1 0 ",
            "@8 Acme CAD @8 ACIS 7.0 @24 Mon Jan 01 00:00:00 2024 ",
            "1 9.9999999999999995e-07 1e-10 ",
            "transform $-1 -1 1 0 0 0 1 0 0 0 1 10 20 30 1 no_rotate no_reflect no_shear #",
            "spline-surface $-1 -1 $-1 forward { ref 3 } I I I I #",
            "intcurve-curve $-1 -1 $-1 reversed { ref 7 } F 0 F 1 #",
            "End-of-ACIS-data",
        ];
        let lines: Vec<String> = sat.iter().map(|s| s.to_string()).collect();
        let sab = from_sat(&lines).expect("SAB");
        let back = to_sat(&sab).expect("SAT");
        assert!(same_sat(&lines, &back), "{back:#?}");
    }

    /// Records the ODA File Converter writes (ACIS 21500): a parametric and
    /// an exact intersection curve, the words that end them (`surf1`,
    /// `EXTEND_213`).
    #[test]
    fn intersection_curves_as_the_oda_writes_them_round_trip() {
        let sat = [
            "21500 3 2 24 ",
            "@33 Open Design Alliance ACIS Builder @14 ACIS 215.00 NT @24 Thu Oct 15 13:57:19 2026 ",
            "1 9.9999999999999995e-007 1e-010 ",
            "intcurve-curve $-1 -1 $-1 forward { par_int_cur 21700 full nubs 3 open 3 0 3 0.48677745129830785 2 1 3 -8.8817841970012523e-015 -2.2204460492503131e-015 3.3999999999999941 0.034903617920961416 -2.2204460492503131e-015 3.3999999999999941 0.3566756760175922 -1.3322676295501878e-015 3.642734330888556 0.50780754023604757 -1.3322676295501878e-015 3.5549440464894277 0.50782305172774578 -1.7763568394002505e-015 3.3882773798227617 0.43026476506023759 -1.7763568394002505e-015 3.0999999999999948 0 spline forward { ref 1 } I I I I null_surface nubs 1 open 2 0 1 1 1 8.3712116620896688e-016 6.9388939039072284e-016 0 1 nullbs I I 0 1 0.48677745129830752 0 0 surf1 } I I #",
            "intcurve-curve $-1 -1 $-1 forward { exact_int_cur 20900 full nurbs 2 open 2 0 2 1594.9386169633867 2 21712.692544687896 -2607.4610252239759 667.88280881033211 1 21712.692544687896 -2678.4201025355565 605.12614687217433 1.3803382944123497 21712.692544687896 -2749.3791798471366 667.88280881033211 1 0 null_surface null_surface nullbs nullbs I I 0 0 0 0 F 1 F 0 EXTEND_213 EXTEND_213 } I I #",
            "End-of-ACIS-data",
        ];
        let lines: Vec<String> = sat.iter().map(|s| s.to_string()).collect();
        let sab = from_sat(&lines).expect("SAB");
        let back = to_sat(&sab).expect("SAT");
        assert!(same_sat(&lines, &back), "{back:#?}");
    }

    #[test]
    fn generic_attributes_and_transforms_as_the_oda_writes_them_round_trip() {
        let sat = [
            "21500 3 2 24 ",
            "@33 Open Design Alliance ACIS Builder @14 ACIS 215.00 NT @24 Thu Oct 15 13:57:19 2026 ",
            "1 9.9999999999999995e-007 1e-010 ",
            "name_attrib-gen-attrib $-1 -1 $-1 $2 $1 keep keep_kept ignore copy @23 52069494ah solo molote2 #",
            "int64_attrib-name_attrib-gen-attrib $-1 -1 $-1 $33 $21 copy keep_all ignore copy @18 AcProfileEdgeIndex 8 #",
            "End-of-ACIS-data",
        ];
        let lines: Vec<String> = sat.iter().map(|s| s.to_string()).collect();
        let sab = from_sat(&lines).expect("SAB");
        let back = to_sat(&sab).expect("SAT");
        assert!(same_sat(&lines, &back), "{back:#?}");
    }

    #[test]
    fn refuses_unknown_booleans() {
        let mut b = b"ACIS BinaryFile".to_vec();
        for v in [21200i32, 0, 1, 26] {
            b.extend(v.to_le_bytes());
        }
        s(&mut b, "a");
        s(&mut b, "b");
        s(&mut b, "c");
        for _ in 0..3 {
            dbl(&mut b, 1.0);
        }
        id(&mut b, tag::IDENT, "mystery");
        b.extend([tag::TRUE, tag::END]);
        assert!(to_sat(&b).is_none());
    }
}
