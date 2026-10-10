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
    let _ = write!(out, "@{} {}", text.len(), text);
}

/// What the booleans of a record mean, in order.
#[derive(Clone, Copy, PartialEq)]
enum Words {
    /// No booleans.
    None,
    /// `reversed`/`forward`.
    Sense,
    /// `reverse_v`/`forward_v`, then four range limits.
    SurfaceV,
    /// Range limits only.
    Ranges,
    /// `reversed`/`forward`, `double`/`single`, and `in`/`out` when double.
    Face,
}

fn words_of(name: &str) -> Option<Words> {
    Some(match name {
        "face" => Words::Face,
        "coedge" | "edge" => Words::Sense,
        "plane-surface" | "cone-surface" | "sphere-surface" | "torus-surface" => Words::SurfaceV,
        "straight-curve" | "ellipse-curve" => Words::Ranges,
        "intcurve-curve" | "pcurve" | "spline-surface" | "wire" => return None,
        _ => Words::None,
    })
}

/// Converts a SAB file to SAT lines (without line breaks, in plain text).
/// `None` if the data is not SAB or has a record or token that cannot be
/// written faithfully.
pub fn to_sat(data: &[u8]) -> Option<Vec<String>> {
    let sig = SIGNATURES.iter().find(|s| data.starts_with(s))?;
    let mut r = Reader {
        data,
        pos: sig.len(),
    };
    let version = r.i32()?;
    let _records = r.i32()?;
    let entities = r.i32()?;
    let flags = r.i32()?;
    // Product, ACIS version and date strings, then units and tolerances.
    let mut header = String::new();
    for _ in 0..3 {
        if r.u8()? != tag::STR {
            return None;
        }
        let n = r.u8()? as usize;
        let s = std::str::from_utf8(r.take(n)?).ok()?;
        if !header.is_empty() {
            header.push(' ');
        }
        string(&mut header, s);
    }
    let mut tolerances = String::new();
    for _ in 0..3 {
        if r.u8()? != tag::DOUBLE {
            return None;
        }
        let _ = write!(tolerances, "{} ", real(r.f64()?));
    }

    let mut lines = Vec::new();
    let mut rec: Vec<String> = Vec::new();
    let mut name: Vec<String> = Vec::new();
    // State of the boolean words for the current record.
    let (mut bools, mut double_sided, mut pending_range) = (0usize, false, false);
    let mut words = Words::None;
    let mut closed = false;
    while r.pos < data.len() {
        let t = r.u8()?;
        match t {
            tag::IDENT | tag::SUBIDENT => {
                let n = r.u8()? as usize;
                let s = std::str::from_utf8(r.take(n)?).ok()?.to_string();
                name.push(s);
            }
            tag::END => {
                // A finite range limit is followed by its value.
                if pending_range {
                    return None;
                }
                let n = name.join("-");
                rec.insert(0, n);
                let mut line = rec.join(" ");
                line.push_str(" #");
                lines.push(line);
                rec.clear();
                name.clear();
                bools = 0;
                double_sided = false;
                pending_range = false;
                closed = false;
                words = Words::None;
            }
            _ => {
                if !name.is_empty() && rec.is_empty() && words == Words::None && !closed {
                    words = words_of(&name.join("-"))?;
                    closed = true;
                }
                let tok = match t {
                    tag::INT => r.i32()?.to_string(),
                    tag::POINTER => format!("${}", r.i32()?),
                    tag::DOUBLE => {
                        pending_range = false;
                        real(r.f64()?)
                    }
                    tag::POSITION | tag::VECTOR => {
                        let (x, y, z) = (r.f64()?, r.f64()?, r.f64()?);
                        format!("{} {} {}", real(x), real(y), real(z))
                    }
                    tag::STR => {
                        let n = r.u8()? as usize;
                        let mut s = String::new();
                        string(&mut s, std::str::from_utf8(r.take(n)?).ok()?);
                        s
                    }
                    tag::STR2 => {
                        let n = u16::from_le_bytes(r.take(2)?.try_into().ok()?) as usize;
                        let mut s = String::new();
                        string(&mut s, std::str::from_utf8(r.take(n)?).ok()?);
                        s
                    }
                    tag::STR4 => {
                        let n = r.i32()?.try_into().ok()?;
                        let mut s = String::new();
                        string(&mut s, std::str::from_utf8(r.take(n)?).ok()?);
                        s
                    }
                    // A literal text (transforms): written as is.
                    tag::LITERAL => {
                        let n = r.i32()?.try_into().ok()?;
                        std::str::from_utf8(r.take(n)?).ok()?.to_string()
                    }
                    tag::BYTE | tag::CHAR => r.u8()?.to_string(),
                    tag::SHORT => i16::from_le_bytes(r.take(2)?.try_into().ok()?).to_string(),
                    tag::FLOAT => real(f32::from_le_bytes(r.take(4)?.try_into().ok()?) as f64),
                    tag::SUBTYPE_START => "{".into(),
                    tag::SUBTYPE_END => "}".into(),
                    tag::TRUE | tag::FALSE => {
                        let v = t == tag::TRUE;
                        let k = bools;
                        bools += 1;
                        pending_range = false;
                        let range = |v: bool, pending: &mut bool| {
                            if v {
                                *pending = true;
                                "F"
                            } else {
                                "I"
                            }
                        };
                        match (words, k) {
                            (Words::Sense, 0) | (Words::Face, 0) => {
                                if v { "reversed" } else { "forward" }.to_string()
                            }
                            (Words::Face, 1) => {
                                double_sided = v;
                                if v { "double" } else { "single" }.to_string()
                            }
                            (Words::Face, 2) if double_sided => {
                                if v { "in" } else { "out" }.to_string()
                            }
                            (Words::SurfaceV, 0) => {
                                if v { "reverse_v" } else { "forward_v" }.to_string()
                            }
                            (Words::SurfaceV, 1..=4) | (Words::Ranges, 0..=3) => {
                                range(v, &mut pending_range).to_string()
                            }
                            _ => return None,
                        }
                    }
                    _ => return None,
                };
                rec.push(tok);
            }
        }
    }
    // The end marker has no terminator: "End of ACIS data".
    if !name.is_empty() {
        lines.push(name.join("-"));
    }
    if lines.is_empty() {
        return None;
    }
    let count = lines.len() - 1;
    let mut out = vec![
        format!("{version} {count} {entities} {flags} "),
        format!("{header} "),
        tolerances,
    ];
    out.extend(lines);
    Some(out)
}

/// What a token of a record is, for turning SAT text into SAB.
#[derive(Clone, Copy, PartialEq)]
enum K {
    Ptr,
    Int,
    Dbl,
    Str,
    /// Three reals (a position or a direction).
    Pos,
    Dir,
    /// `reversed`/`forward`.
    Sense,
    /// `double`/`single`, then `in`/`out` when double.
    Sides,
    /// `reverse_v`/`forward_v`.
    ReverseV,
    /// `I`, or `F` and a real.
    Range,
}

/// The token layouts of the record types converted from SAT (the variants as
/// they appear in the samples; see [`words_of`] for the booleans).
fn layouts(name: &str) -> Option<Vec<Vec<K>>> {
    use K::*;
    let base = [Ptr, Int, Ptr];
    let with = |rest: &[K]| -> Vec<K> { base.iter().chain(rest).copied().collect() };
    Some(match name {
        "asmheader" => vec![vec![Ptr, Int, Str]],
        "body" | "lump" => vec![with(&[Ptr, Ptr, Ptr])],
        "shell" => vec![with(&[Ptr, Ptr, Ptr, Ptr, Ptr])],
        "face" => vec![with(&[Ptr, Ptr, Ptr, Ptr, Ptr, Sense, Sides])],
        "loop" => vec![with(&[Ptr, Ptr, Ptr])],
        "plane-surface" => vec![with(&[Pos, Dir, Dir, ReverseV, Range, Range, Range, Range])],
        "coedge" => vec![with(&[Ptr, Ptr, Ptr, Ptr, Sense, Ptr, Ptr])],
        "edge" => vec![with(&[Ptr, Dbl, Ptr, Dbl, Ptr, Ptr, Sense, Str])],
        "vertex" => vec![with(&[Ptr, Ptr]), with(&[Ptr, Int, Ptr])],
        "straight-curve" => vec![with(&[Pos, Dir, Range, Range])],
        "point" => vec![with(&[Pos])],
        // Attributes: three pointers, then integers.
        n if n.ends_with("-attrib") => {
            vec![[Ptr, Int, Ptr, Ptr, Ptr].to_vec()]
        }
        _ => return None,
    })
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

/// Splits a SAT record into tokens; a string `@n text` is one token whose text
/// is prefixed with `@`.
fn split_tokens(line: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut rest = line.trim_start();
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix('@') {
            let (n, r) = r.split_once(' ')?;
            let n: usize = n.parse().ok()?;
            let text = r.get(..n)?;
            out.push(format!("@{text}"));
            rest = r[n..].trim_start();
        } else {
            let (t, r) = rest.split_once(' ').unwrap_or((rest, ""));
            out.push(t.to_string());
            rest = r.trim_start();
        }
    }
    Some(out)
}

/// Converts SAT text (plain, without line breaks) to a SAB file. `None` if a
/// record has no known layout.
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
    let strings = split_tokens(it.next()?)?;
    let tolerances: Vec<f64> = it
        .next()?
        .split_whitespace()
        .map(|t| t.parse().ok())
        .collect::<Option<_>>()?;
    if strings.len() != 3 || tolerances.len() != 3 || strings.iter().any(|s| !s.starts_with('@')) {
        return None;
    }
    let mut out = b"ACIS BinaryFile".to_vec();
    for v in [version, 0, entities, flags] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for s in &strings {
        put_str(&mut out, &s.as_bytes()[1..]);
    }
    for &t in &tolerances {
        put_f64(&mut out, tag::DOUBLE, t);
    }
    for line in it {
        let Some(body) = line.trim_end().strip_suffix('#') else {
            // The end marker: "End-of-ACIS-data".
            let parts: Vec<&str> = line.trim().split('-').collect();
            if parts.first() != Some(&"End") || parts.len() < 2 {
                return None;
            }
            for (i, p) in parts.iter().enumerate() {
                out.push(if i + 1 == parts.len() {
                    tag::IDENT
                } else {
                    tag::SUBIDENT
                });
                out.push(p.len() as u8);
                out.extend_from_slice(p.as_bytes());
            }
            return Some(out);
        };
        let toks = split_tokens(body)?;
        let (name, args) = toks.split_first()?;
        let variants = layouts(name)?;
        let mut done = false;
        for layout in &variants {
            if let Some(bytes) = encode_record(name, layout, args) {
                out.extend_from_slice(&bytes);
                done = true;
                break;
            }
        }
        if !done {
            return None;
        }
    }
    // No end marker.
    None
}

/// One record of `args` laid out as `layout`, or `None` if it does not fit.
fn encode_record(name: &str, layout: &[K], args: &[String]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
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
    let attrib = name.ends_with("-attrib");
    let mut i = 0;
    let next = |i: &mut usize| -> Option<&String> {
        let t = args.get(*i)?;
        *i += 1;
        Some(t)
    };
    let real = |t: &str| t.parse::<f64>().ok();
    let mut double_sided = false;
    for &k in layout {
        match k {
            K::Ptr => {
                let t = next(&mut i)?;
                let v: i32 = t.strip_prefix('$')?.parse().ok()?;
                out.push(tag::POINTER);
                out.extend_from_slice(&v.to_le_bytes());
            }
            K::Int => {
                let v: i32 = next(&mut i)?.parse().ok()?;
                out.push(tag::INT);
                out.extend_from_slice(&v.to_le_bytes());
            }
            K::Dbl => put_f64(&mut out, tag::DOUBLE, real(next(&mut i)?)?),
            K::Str => {
                let t = next(&mut i)?;
                put_str(&mut out, t.strip_prefix('@')?.as_bytes());
            }
            K::Pos | K::Dir => {
                out.push(if k == K::Pos {
                    tag::POSITION
                } else {
                    tag::VECTOR
                });
                for _ in 0..3 {
                    out.extend_from_slice(&real(next(&mut i)?)?.to_le_bytes());
                }
            }
            K::Sense => match next(&mut i)?.as_str() {
                "forward" => out.push(tag::FALSE),
                "reversed" => out.push(tag::TRUE),
                _ => return None,
            },
            K::Sides => {
                match next(&mut i)?.as_str() {
                    "single" => out.push(tag::FALSE),
                    "double" => {
                        out.push(tag::TRUE);
                        double_sided = true;
                    }
                    _ => return None,
                }
                if double_sided {
                    match next(&mut i)?.as_str() {
                        "in" => out.push(tag::TRUE),
                        "out" => out.push(tag::FALSE),
                        _ => return None,
                    }
                }
            }
            K::ReverseV => match next(&mut i)?.as_str() {
                "forward_v" => out.push(tag::FALSE),
                "reverse_v" => out.push(tag::TRUE),
                _ => return None,
            },
            K::Range => match next(&mut i)?.as_str() {
                "I" => out.push(tag::FALSE),
                "F" => {
                    out.push(tag::TRUE);
                    put_f64(&mut out, tag::DOUBLE, real(next(&mut i)?)?);
                }
                _ => return None,
            },
        }
    }
    if attrib {
        // Integers to the end.
        while let Some(t) = args.get(i) {
            let v: i32 = t.parse().ok()?;
            out.push(tag::INT);
            out.extend_from_slice(&v.to_le_bytes());
            i += 1;
        }
    }
    if i != args.len() {
        return None;
    }
    out.push(tag::END);
    Some(out)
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
    line.bytes()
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
        for v in [[1.5, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]] {
            b.push(tag::POSITION);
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
