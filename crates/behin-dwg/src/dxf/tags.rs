//! DXF group codes and values, and the ASCII and binary DXF encodings.
//!
//! A DXF file is a flat list of (group code, value) tags. The code decides the
//! value's type (see [`kind`]); the type ranges follow the DXF reference.

use crate::error::{Error, Result};
use crate::text::Codepage;

/// The value type a group code carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Text (group codes outside the other ranges).
    Str,
    /// Double-precision number (for example 10 to 59, 110 to 149, 210 to 239).
    Real,
    /// 16-bit integer (for example 60 to 79, 170 to 179, 270 to 289).
    Short,
    /// 32-bit integer (for example 90 to 99, 420 to 429).
    Long,
    /// 64-bit integer (160 to 169).
    LongLong,
    /// 290–299: stored as 0/1 (one byte in binary DXF).
    Bool,
    /// A hexadecimal handle string.
    Handle,
    /// Hexadecimal text in ASCII DXF, a length-prefixed chunk in binary DXF.
    Binary,
}

/// The value type that group code `code` carries.
pub fn kind(code: i16) -> Kind {
    match code {
        5 | 105 | 320..=369 | 390..=399 | 480..=481 | 1005 => Kind::Handle,
        10..=59 | 110..=149 | 210..=239 | 460..=469 | 1010..=1059 => Kind::Real,
        60..=79 | 170..=179 | 270..=289 | 370..=389 | 400..=409 | 1060..=1070 => Kind::Short,
        90..=99 | 420..=429 | 440..=459 | 1071 => Kind::Long,
        160..=169 => Kind::LongLong,
        290..=299 => Kind::Bool,
        310..=319 | 1004 => Kind::Binary,
        _ => Kind::Str,
    }
}

/// The value of a tag, typed by its group code (see [`Kind`]).
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// Text.
    Str(String),
    /// Double-precision number.
    Real(f64),
    /// 16-bit integer.
    Short(i16),
    /// 32-bit integer.
    Long(i32),
    /// 64-bit integer.
    LongLong(i64),
    /// Boolean (group codes 290 to 299).
    Bool(bool),
    /// Handle (hexadecimal in the file).
    Handle(u64),
    /// Binary data.
    Binary(Vec<u8>),
}

impl Value {
    /// The text, for a [`Value::Str`].
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    /// The number as a double, for any numeric variant.
    pub fn as_f64(&self) -> Option<f64> {
        match *self {
            Value::Real(x) => Some(x),
            Value::Short(v) => Some(v as f64),
            Value::Long(v) => Some(v as f64),
            Value::LongLong(v) => Some(v as f64),
            _ => None,
        }
    }

    /// The integer, for an integer, boolean or handle variant.
    pub fn as_i64(&self) -> Option<i64> {
        match *self {
            Value::Short(v) => Some(v as i64),
            Value::Long(v) => Some(v as i64),
            Value::LongLong(v) => Some(v),
            Value::Bool(b) => Some(b as i64),
            Value::Handle(h) => Some(h as i64),
            _ => None,
        }
    }

    /// The handle, for a [`Value::Handle`].
    pub fn as_handle(&self) -> Option<u64> {
        match *self {
            Value::Handle(h) => Some(h),
            _ => None,
        }
    }
}

/// One DXF (group code, value) pair.
#[derive(Debug, Clone, PartialEq)]
pub struct Tag {
    /// The group code.
    pub code: i16,
    /// The value.
    pub value: Value,
}

impl Tag {
    /// A tag with the given code and value.
    pub fn new(code: i16, value: Value) -> Tag {
        Tag { code, value }
    }
    /// A text tag.
    pub fn str(code: i16, s: impl Into<String>) -> Tag {
        Tag::new(code, Value::Str(s.into()))
    }
    /// True when the tag has group code `code` and the text value `s`.
    pub fn is(&self, code: i16, s: &str) -> bool {
        self.code == code && self.value.as_str() == Some(s)
    }
}

/// How strings are encoded: UTF-8 (R2007+) or a codepage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextEncoding {
    /// UTF-8 (R2007 and later).
    Utf8,
    /// Text in this codepage (before R2007).
    Codepage(Codepage),
}

impl TextEncoding {
    fn decode(self, b: &[u8]) -> String {
        match self {
            TextEncoding::Utf8 => String::from_utf8_lossy(b).into_owned(),
            TextEncoding::Codepage(cp) => {
                if b.is_empty() {
                    String::new()
                } else {
                    cp.decode(b)
                }
            }
        }
    }

    /// Characters the codepage cannot hold are written as `\U+XXXX`, as
    /// AutoCAD does.
    fn encode(self, s: &str) -> Vec<u8> {
        match self {
            TextEncoding::Utf8 => s.as_bytes().to_vec(),
            TextEncoding::Codepage(cp) => {
                if cp.can_encode(s) {
                    return cp.encode(s);
                }
                let mut out = Vec::new();
                let mut buf = [0u8; 4];
                for c in s.chars() {
                    let one = c.encode_utf8(&mut buf);
                    if cp.can_encode(one) {
                        out.extend(cp.encode(one));
                    } else {
                        let mut units = [0u16; 2];
                        for u in c.encode_utf16(&mut units) {
                            out.extend(format!("\\U+{u:04X}").bytes());
                        }
                    }
                }
                out
            }
        }
    }
}

/// The 22 bytes that start a binary DXF file.
pub const BINARY_SENTINEL: &[u8; 22] = b"AutoCAD Binary DXF\r\n\x1a\0";

/// The text encoding a file's header declares: UTF-8 from R2007 (AC1021),
/// otherwise `$DWGCODEPAGE`.
fn declared_encoding(tags: &[Tag]) -> TextEncoding {
    let var = |name: &str| {
        tags.iter()
            .take(2000)
            .position(|t| t.is(9, name))
            .and_then(|i| tags.get(i + 1))
            .and_then(|t| t.value.as_str())
    };
    if var("$ACADVER").is_some_and(|v| v >= "AC1021") {
        return TextEncoding::Utf8;
    }
    TextEncoding::Codepage(
        var("$DWGCODEPAGE")
            .and_then(Codepage::from_name)
            .unwrap_or_default(),
    )
}

fn parse_err(line: usize, what: impl Into<String>) -> Error {
    Error::invalid("DXF", format!("line {line}: {}", what.into()))
}

fn hex_decode(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

/// A numeric value that could not be parsed and was replaced.
#[derive(Debug, Clone, PartialEq)]
pub struct Repair {
    /// The line of the value (1-based).
    pub line: usize,
    /// Group code of the repaired value.
    pub code: i16,
    /// The text as written (empty for an empty value).
    pub text: String,
    /// What it was read as.
    pub used: String,
    /// The object it is in: `TYPE` and its handle, if known.
    pub context: String,
}

impl std::fmt::Display for Repair {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {}: group {}", self.line, self.code)?;
        if !self.context.is_empty() {
            write!(f, " of {}", self.context)?;
        }
        write!(f, ": {:?} read as {}", self.text, self.used)
    }
}

thread_local! {
    /// Numeric values the last [`read`] on this thread repaired: how many,
    /// and the first few in detail.
    static REPAIRS: std::cell::RefCell<(usize, Vec<Repair>)> =
        const { std::cell::RefCell::new((0, Vec::new())) };
}

/// How many details of repairs are kept.
const REPAIRS_KEPT: usize = 50;

/// The repairs of the last [`read`] on this thread: the total, and the first
/// `REPAIRS_KEPT`.
pub fn repairs() -> (usize, Vec<Repair>) {
    REPAIRS.with(|r| r.borrow().clone())
}

/// How many malformed numeric values the last [`read`] on this thread repaired.
pub fn repaired_values() -> usize {
    REPAIRS.with(|r| r.borrow().0)
}

fn note_repair(line: usize, code: i16, text: &str, used: String, tags: &[Tag]) {
    REPAIRS.with(|r| {
        let mut r = r.borrow_mut();
        r.0 += 1;
        if r.1.len() >= REPAIRS_KEPT {
            return;
        }
        // The enclosing object: its type (the last 0 group) and handle (the
        // last 5 or 105 after it).
        let context = tags
            .iter()
            .rposition(|t| t.code == 0)
            .map(|i| {
                let kind = tags[i].value.as_str().unwrap_or("").to_string();
                let handle = tags[i..]
                    .iter()
                    .find(|t| t.code == 5 || t.code == 105)
                    .map(|t| match &t.value {
                        Value::Handle(h) => format!(" {h:X}"),
                        Value::Str(s) => format!(" {s}"),
                        _ => String::new(),
                    })
                    .unwrap_or_default();
                // Table records and blocks have a name (group 2).
                let name = tags[i..]
                    .iter()
                    .find(|t| t.code == 2)
                    .and_then(|t| t.value.as_str())
                    .map(|n| format!(" {n:?}"))
                    .unwrap_or_default();
                format!("{kind}{handle}{name}")
            })
            .unwrap_or_default();
        r.1.push(Repair {
            line,
            code,
            text: text.to_string(),
            used,
            context,
        });
    });
}

/// A real from text that real writers produce but `f64::from_str` rejects:
/// empty values, a comma as the decimal separator, Fortran `D` exponents,
/// C-runtime `1.#INF` / `-1.#IND`, trailing junk. The second field says the
/// text was not a clean number.
fn lenient_real(t: &str) -> (f64, bool) {
    // Empty, or C-runtime "1.#INF", "-1.#IND", "1.#QNAN": no number.
    if t.is_empty() || t.contains('#') {
        return (0.0, true);
    }
    if let Ok(v) = t.parse::<f64>()
        && v.is_finite()
    {
        return (v, false);
    }
    let fixed: String = t
        .chars()
        .map(|c| match c {
            ',' => '.',
            'D' | 'd' => 'e',
            c => c,
        })
        .collect();
    if let Ok(v) = fixed.parse::<f64>()
        && v.is_finite()
    {
        return (v, true);
    }
    // The longest numeric prefix ("12.5abc" → 12.5); nothing usable is 0.
    let mut end = 0;
    for (i, _) in fixed.char_indices().chain([(fixed.len(), ' ')]) {
        if i > 0 && fixed[..i].parse::<f64>().is_ok_and(f64::is_finite) {
            end = i;
        }
    }
    (fixed[..end].parse().unwrap_or(0.0), true)
}

/// Read every tag of an ASCII or binary DXF file.
pub fn read(data: &[u8]) -> Result<(Vec<Tag>, TextEncoding)> {
    read_with_progress(data, &mut |_| {})
}

/// [`read`], reporting the fraction of the text read (0 to 1, as it goes).
pub fn read_with_progress(
    data: &[u8],
    progress: &mut dyn FnMut(f64),
) -> Result<(Vec<Tag>, TextEncoding)> {
    let parse = |enc, progress: &mut dyn FnMut(f64)| {
        REPAIRS.with(|r| *r.borrow_mut() = (0, Vec::new()));
        if data.starts_with(BINARY_SENTINEL) {
            read_binary(data, enc)
        } else {
            read_ascii(data, enc, progress)
        }
    };
    // Parse once to find the declared encoding, again if it is not the guess.
    let guess = TextEncoding::Codepage(Codepage::ANSI_1252);
    let tags = parse(guess, progress)?;
    let enc = declared_encoding(&tags);
    let tags = if enc == guess {
        tags
    } else {
        parse(enc, progress)?
    };
    Ok((tags, enc))
}

fn read_ascii(data: &[u8], enc: TextEncoding, progress: &mut dyn FnMut(f64)) -> Result<Vec<Tag>> {
    let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    let mut lines = data
        .split(|&b| b == b'\n')
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l));
    let mut tags = Vec::new();
    let mut n = 0usize;
    let start = data.as_ptr() as usize;
    while let Some(code_line) = lines.next() {
        if n.is_multiple_of(8192) && !data.is_empty() {
            let at = (code_line.as_ptr() as usize).saturating_sub(start);
            progress(at as f64 / data.len() as f64);
        }
        n += 1;
        let code_text = String::from_utf8_lossy(code_line);
        let code_text = code_text.trim();
        if code_text.is_empty() && tags.last().is_some_and(|t: &Tag| t.is(0, "EOF")) {
            break;
        }
        let code: i16 = code_text
            .parse()
            .map_err(|_| parse_err(n, format!("bad group code {code_text:?}")))?;
        let raw = lines.next().ok_or_else(|| parse_err(n, "missing value"))?;
        n += 1;
        let trimmed = || String::from_utf8_lossy(raw).trim().to_string();
        let value = match kind(code) {
            Kind::Str => Value::Str(caret_decode(enc.decode(raw))),
            Kind::Real => {
                let t = trimmed();
                let (v, repaired) = lenient_real(&t);
                if repaired {
                    note_repair(n, code, &t, v.to_string(), &tags);
                }
                Value::Real(v)
            }
            Kind::Short | Kind::Long | Kind::LongLong | Kind::Bool => {
                let t = trimmed();
                // Some writers leave integers empty or malformed (a colour
                // group 62 with no value has been seen): the default, BYLAYER
                // for 62.
                let v: i64 = match t.parse::<i64>() {
                    Ok(v) => v,
                    Err(_) => {
                        let hex = t
                            .strip_prefix("0x")
                            .or_else(|| t.strip_prefix("0X"))
                            .and_then(|h| i64::from_str_radix(h, 16).ok());
                        let (f, repaired) = lenient_real(&t);
                        // "1.0" is a real written as an integer, not damage.
                        let damaged = repaired || t.parse::<f64>().is_err();
                        let used = match hex {
                            Some(h) => h,
                            None if t.is_empty() || !f.is_finite() => {
                                if code == 62 {
                                    256
                                } else {
                                    0
                                }
                            }
                            None if damaged && f == 0.0 && code == 62 => 256,
                            None => f as i64,
                        };
                        if damaged && hex.is_none() {
                            note_repair(n, code, &t, used.to_string(), &tags);
                        }
                        used
                    }
                };
                match kind(code) {
                    Kind::Short => Value::Short(v as i16),
                    Kind::Long => Value::Long(v as i32),
                    Kind::LongLong => Value::LongLong(v),
                    _ => Value::Bool(v != 0),
                }
            }
            // R13/R14 DIMSTYLE stores block names under group 5, so a value
            // that is not a hex handle stays a string.
            Kind::Handle => {
                let t = trimmed();
                match u64::from_str_radix(&t, 16) {
                    Ok(h) if !t.is_empty() => Value::Handle(h),
                    _ => Value::Str(enc.decode(raw)),
                }
            }
            Kind::Binary => {
                let t = trimmed();
                Value::Binary(hex_decode(&t).ok_or_else(|| parse_err(n, "bad binary data"))?)
            }
        };
        let eof = code == 0 && value.as_str() == Some("EOF");
        tags.push(Tag { code, value });
        if eof {
            break;
        }
    }
    Ok(tags)
}

fn read_binary(data: &[u8], enc: TextEncoding) -> Result<Vec<Tag>> {
    let mut at = BINARY_SENTINEL.len();
    let mut tags = Vec::new();
    let err = |at: usize| Error::invalid("binary DXF", format!("truncated at byte {at}"));
    let take = |at: &mut usize, n: usize| -> Result<&[u8]> {
        let s = data.get(*at..*at + n).ok_or_else(|| err(*at))?;
        *at += n;
        Ok(s)
    };
    while at < data.len() {
        let c = take(&mut at, 2)?;
        let code = i16::from_le_bytes([c[0], c[1]]);
        let value = match kind(code) {
            Kind::Real => Value::Real(f64::from_le_bytes(take(&mut at, 8)?.try_into().unwrap())),
            Kind::Short => Value::Short(i16::from_le_bytes(take(&mut at, 2)?.try_into().unwrap())),
            Kind::Long => Value::Long(i32::from_le_bytes(take(&mut at, 4)?.try_into().unwrap())),
            Kind::LongLong => {
                Value::LongLong(i64::from_le_bytes(take(&mut at, 8)?.try_into().unwrap()))
            }
            Kind::Bool => Value::Bool(take(&mut at, 1)?[0] != 0),
            Kind::Binary => {
                let n = take(&mut at, 1)?[0] as usize;
                Value::Binary(take(&mut at, n)?.to_vec())
            }
            Kind::Str | Kind::Handle => {
                let len = data[at..]
                    .iter()
                    .position(|&b| b == 0)
                    .ok_or_else(|| err(at))?;
                let s = take(&mut at, len + 1)?;
                let s = &s[..len];
                if kind(code) == Kind::Handle {
                    let t = String::from_utf8_lossy(s);
                    match u64::from_str_radix(t.trim(), 16) {
                        Ok(h) if !t.trim().is_empty() => Value::Handle(h),
                        _ => Value::Str(enc.decode(s)),
                    }
                } else {
                    Value::Str(enc.decode(s))
                }
            }
        };
        let eof = code == 0 && value.as_str() == Some("EOF");
        tags.push(Tag { code, value });
        if eof {
            break;
        }
    }
    Ok(tags)
}

/// A real as DXF text: the shortest form that reads back exactly, always with a
/// decimal point, exponents as `1.0E-10`.
pub fn format_real(x: f64) -> String {
    if !x.is_finite() {
        return if x.is_nan() {
            "0.0".into()
        } else if x > 0.0 {
            "1.0E+308".into()
        } else {
            "-1.0E+308".into()
        };
    }
    let s = format!("{x:?}");
    match s.split_once('e') {
        None => s,
        Some((m, e)) => {
            let m = if m.contains('.') {
                m.to_string()
            } else {
                format!("{m}.0")
            };
            let (sign, digits) = match e.strip_prefix('-') {
                Some(d) => ('-', d),
                None => ('+', e),
            };
            format!("{m}E{sign}{digits:0>2}")
        }
    }
}

/// ASCII DXF caret encoding: control characters as `^@`…`^_`, a caret as `^ `.
fn caret_encode(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.chars().any(|c| (c as u32) < 0x20 || c == '^') {
        return std::borrow::Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len() + 4);
    for c in s.chars() {
        match c {
            '^' => out.push_str("^ "),
            c if (c as u32) < 0x20 => {
                out.push('^');
                out.push(char::from(c as u8 + 0x40));
            }
            c => out.push(c),
        }
    }
    std::borrow::Cow::Owned(out)
}

fn caret_decode(s: String) -> String {
    if !s.contains('^') {
        return s;
    }
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '^' {
            match it.peek().copied() {
                Some(' ') => {
                    it.next();
                    out.push('^');
                    continue;
                }
                Some(n) if ('@'..='_').contains(&n) => {
                    it.next();
                    out.push(char::from(n as u8 - 0x40));
                    continue;
                }
                _ => {}
            }
        }
        out.push(c);
    }
    out
}

fn hex_upper(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect()
}

/// Write tags as ASCII DXF (CRLF line ends, like AutoCAD).
pub fn write_ascii(tags: &[Tag], enc: TextEncoding) -> Vec<u8> {
    let mut out = Vec::with_capacity(tags.len() * 16);
    for t in tags {
        out.extend(format!("{:>3}\r\n", t.code).bytes());
        match &t.value {
            Value::Str(s) => out.extend(enc.encode(&caret_encode(s))),
            Value::Real(x) => out.extend(format_real(*x).bytes()),
            Value::Short(v) => out.extend(format!("{v:>6}").bytes()),
            Value::Long(v) => out.extend(format!("{v:>9}").bytes()),
            Value::LongLong(v) => out.extend(v.to_string().bytes()),
            Value::Bool(b) => out.extend(format!("{:>6}", *b as u8).bytes()),
            Value::Handle(h) => out.extend(format!("{h:X}").bytes()),
            Value::Binary(b) => out.extend(hex_upper(b).bytes()),
        }
        out.extend_from_slice(b"\r\n");
    }
    out
}

/// Write tags as binary DXF.
pub fn write_binary(tags: &[Tag], enc: TextEncoding) -> Vec<u8> {
    let mut out = BINARY_SENTINEL.to_vec();
    for t in tags {
        out.extend_from_slice(&t.code.to_le_bytes());
        match &t.value {
            Value::Str(s) => {
                out.extend(enc.encode(s).into_iter().filter(|&b| b != 0));
                out.push(0);
            }
            Value::Real(x) => out.extend_from_slice(&x.to_le_bytes()),
            Value::Short(v) => out.extend_from_slice(&v.to_le_bytes()),
            Value::Long(v) => out.extend_from_slice(&v.to_le_bytes()),
            Value::LongLong(v) => out.extend_from_slice(&v.to_le_bytes()),
            Value::Bool(b) => out.push(*b as u8),
            Value::Handle(h) => {
                out.extend(format!("{h:X}").bytes());
                out.push(0);
            }
            Value::Binary(b) => {
                // Chunks are at most 127 bytes (callers split longer data).
                out.push(b.len().min(255) as u8);
                out.extend_from_slice(&b[..b.len().min(255)]);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn malformed_numbers_are_repaired_not_fatal() {
        let doc = |v: &str, code: i16| format!("  0\nLINE\n{code:>3}\n{v}\n  0\nEOF\n");
        let value = |v: &str, code: i16| read(doc(v, code).as_bytes()).unwrap().0[1].value.clone();
        let real = |v: &str| match value(v, 40) {
            Value::Real(r) => r,
            other => panic!("{other:?}"),
        };
        assert_eq!(real("2.5"), 2.5);
        assert_eq!(real(""), 0.0);
        assert_eq!(real("1,5"), 1.5);
        assert_eq!(real("1D+2"), 100.0);
        assert_eq!(real("1.#INF"), 0.0);
        assert_eq!(real("-1.#IND"), 0.0);
        assert_eq!(real("12.5abc"), 12.5);
        assert_eq!(real("abc"), 0.0);
        assert!(matches!(value("", 62), Value::Short(256)));
        assert!(matches!(value("7", 62), Value::Short(7)));
        assert!(matches!(value("1.0", 70), Value::Short(1)));
        assert!(matches!(value("0x1F", 70), Value::Short(31)));
        assert!(matches!(value("abc", 70), Value::Short(0)));
        // Clean values are not counted as repairs.
        read(doc("1.0", 70).as_bytes()).unwrap();
        assert_eq!(repaired_values(), 0);
        read(doc("abc", 70).as_bytes()).unwrap();
        assert_eq!(repaired_values(), 1);
    }

    use super::*;

    #[test]
    fn reals() {
        for (x, s) in [
            (0.0, "0.0"),
            (1.0, "1.0"),
            (-2680430.068109198, "-2680430.068109198"),
            (1e-10, "1.0E-10"),
            (1.5e20, "1.5E+20"),
            (0.1, "0.1"),
        ] {
            assert_eq!(format_real(x), s);
            assert_eq!(s.parse::<f64>().unwrap(), x);
        }
    }

    fn sample() -> Vec<Tag> {
        vec![
            Tag::str(0, "SECTION"),
            Tag::str(2, "HEADER"),
            Tag::str(9, "$ACADVER"),
            Tag::str(1, "AC1015"),
            Tag::str(9, "$DWGCODEPAGE"),
            Tag::str(3, "ANSI_1252"),
            Tag::new(10, Value::Real(1.25)),
            Tag::new(70, Value::Short(-3)),
            Tag::new(90, Value::Long(123456)),
            Tag::new(160, Value::LongLong(1 << 40)),
            Tag::new(290, Value::Bool(true)),
            Tag::new(5, Value::Handle(0x1F)),
            Tag::new(310, Value::Binary(vec![0, 0xAB, 0xFF])),
            Tag::str(1, "Ø 1€ Ω"),
            Tag::str(1, "a^b\nc\r"),
            Tag::str(0, "ENDSEC"),
            Tag::str(0, "EOF"),
        ]
    }

    #[test]
    fn caret() {
        assert_eq!(caret_encode("a^b\nc"), "a^ b^Jc");
        assert_eq!(caret_decode("a^ b^Jc^Z".into()), "a^b\nc\u{1a}");
        assert_eq!(caret_decode("x^".into()), "x^");
    }

    #[test]
    fn ascii_roundtrip() {
        let enc = TextEncoding::Codepage(Codepage::ANSI_1252);
        let bytes = write_ascii(&sample(), enc);
        let (tags, e) = read(&bytes).unwrap();
        assert_eq!(e, enc);
        let mut want = sample();
        // Ω is not in 1252, so it is escaped.
        want[13] = Tag::str(1, "Ø 1€ \\U+03A9");
        assert_eq!(tags, want);
    }

    #[test]
    fn binary_roundtrip() {
        let enc = TextEncoding::Utf8;
        let mut s = sample();
        s[3] = Tag::str(1, "AC1032");
        let bytes = write_binary(&s, enc);
        let (tags, e) = read(&bytes).unwrap();
        assert_eq!(e, TextEncoding::Utf8);
        assert_eq!(tags, s);
    }
}
