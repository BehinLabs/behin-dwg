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
        return "0".into();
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
