//! AutoCAD R11 and R12 DWG files (`AC1009`), read only.
//!
//! The format predates the object map and the bit streams of R13: a fixed
//! header, header variables, then byte-aligned records (entities, table
//! entries) each ending in a 2-byte checksum. The records are decoded into
//! the tags of an R12 DXF file, which [`crate::dxf::read`] already turns into
//! a drawing (it adds handles, block records and the two space blocks).
//!
//! Entity record: `type RC, flags RC, size RS, layer RS, options RS`, then in
//! this order whatever the flags announce (extra byte and extended data,
//! colour, linetype, elevation, thickness, handle), then the entity's own
//! fields (some chosen by the options word), then the checksum.

use crate::drawing::Drawing;
use crate::dxf::read::{ReadOptions, read_tags_owned};
use crate::dxf::tags::{Tag, Value};
use crate::error::{Error, Result};
use crate::text::Codepage;

/// Whether `file` is an R11/R12 DWG.
pub fn is_r12(file: &[u8]) -> bool {
    file.starts_with(b"AC1009")
}

/// Read an R11/R12 DWG as a drawing (in the model of R2000).
pub fn read(file: &[u8]) -> Result<Drawing> {
    let tags = to_tags(file)?;
    let (drawing, _) = read_tags_owned(tags, &ReadOptions::default())?;
    Ok(drawing)
}

fn bad(msg: impl Into<String>) -> Error {
    Error::invalid("R12 DWG", msg.into())
}

/// A cursor over a byte slice; every read is `None` past the end.
#[derive(Clone)]
struct Rd<'a> {
    d: &'a [u8],
    p: usize,
}

impl<'a> Rd<'a> {
    fn at(d: &'a [u8], p: usize) -> Self {
        Rd { d, p }
    }
    fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let b = self.d.get(self.p..self.p.checked_add(n)?)?;
        self.p += n;
        Some(b)
    }
    fn u8(&mut self) -> Option<u8> {
        self.bytes(1).map(|b| b[0])
    }
    fn u16(&mut self) -> Option<u16> {
        self.bytes(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    fn i16(&mut self) -> Option<i16> {
        self.u16().map(|v| v as i16)
    }
    fn u32(&mut self) -> Option<u32> {
        self.bytes(4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn f64(&mut self) -> Option<f64> {
        self.bytes(8)
            .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
    }
    fn pt2(&mut self) -> Option<[f64; 2]> {
        Some([self.f64()?, self.f64()?])
    }
    fn pt3(&mut self) -> Option<[f64; 3]> {
        Some([self.f64()?, self.f64()?, self.f64()?])
    }
    /// A fixed-width, NUL-padded string field.
    fn fixed(&mut self, n: usize) -> Option<String> {
        let b = self.bytes(n)?;
        let end = b.iter().position(|&c| c == 0).unwrap_or(n);
        Some(Codepage::default().decode(&b[..end]))
    }
    /// A string stored as a 2-byte length and its characters.
    fn counted(&mut self) -> Option<String> {
        let n = self.u16()? as usize;
        let b = self.bytes(n)?;
        let end = b.iter().position(|&c| c == 0).unwrap_or(n);
        Some(Codepage::default().decode(&b[..end]))
    }
}

fn real(code: i16, v: f64) -> Tag {
    Tag::new(code, Value::Real(v))
}
fn short(code: i16, v: i64) -> Tag {
    Tag::new(
        code,
        Value::Short(v.clamp(i16::MIN as i64, i16::MAX as i64) as i16),
    )
}
fn text(code: i16, s: impl Into<String>) -> Tag {
    Tag::str(code, s)
}
fn point(out: &mut Vec<Tag>, code: i16, p: [f64; 3]) {
    out.push(real(code, p[0]));
    out.push(real(code + 10, p[1]));
    out.push(real(code + 20, p[2]));
}

/// A table of the file header: entry size, entry count and where the entries are.
#[derive(Debug, Clone, Copy, Default)]
struct TableLoc {
    size: usize,
    count: usize,
    addr: usize,
}

fn table_at(file: &[u8], at: usize) -> Option<TableLoc> {
    let mut r = Rd::at(file, at);
    let size = r.u16()? as usize;
    let count = r.u16()? as usize;
    let _flags = r.u16()?;
    let addr = r.u32()? as usize;
    Some(TableLoc { size, count, addr })
}

/// The entries of a table: each record without its 2-byte checksum.
fn entries<'a>(file: &'a [u8], t: TableLoc) -> impl Iterator<Item = &'a [u8]> + 'a {
    (0..t.count).map_while(move |i| {
        let at = t.addr.checked_add(i.checked_mul(t.size)?)?;
        let rec = file.get(at..at.checked_add(t.size)?)?;
        rec.get(..t.size.checked_sub(2)?)
    })
}

#[derive(Default)]
struct Names {
    layers: Vec<String>,
    ltypes: Vec<String>,
    styles: Vec<String>,
    dimstyles: Vec<String>,
    /// The block table: name, flags, offset into the blocks region.
    blocks: Vec<(String, u8, u32)>,
}

impl Names {
    fn layer(&self, i: u16) -> &str {
        self.layers.get(i as usize).map_or("0", |s| s)
    }
    fn ltype(&self, i: i16) -> Option<String> {
        match i {
            0x7ffe => Some("BYBLOCK".into()),
            0x7fff => None,
            i => self.ltypes.get(usize::try_from(i).ok()?).cloned(),
        }
    }
    fn style(&self, i: u8) -> &str {
        self.styles.get(i as usize).map_or("STANDARD", |s| s)
    }
    fn dimstyle(&self, i: u16) -> Option<&str> {
        self.dimstyles.get(i as usize).map(|s| s.as_str())
    }
    fn block(&self, i: u16) -> Option<&str> {
        self.blocks.get(i as usize).map(|b| b.0.as_str())
    }
}

/// The header tags, the table tags, the names the entities use and six counts.
type HeaderTables = (Vec<Tag>, Vec<Tag>, Names, [usize; 6]);

/// The header fields and tables as DXF tags, plus the names the entities use.
fn header_and_tables(file: &[u8]) -> Result<HeaderTables> {
    if file.len() < 0x6cf {
        return Err(bad("file too short"));
    }
    let u32_at = |o: usize| u32::from_le_bytes(file[o..o + 4].try_into().unwrap()) as usize;
    let regions = [
        u32_at(0x14),
        u32_at(0x18),
        u32_at(0x1c),
        u32_at(0x20) & 0x3fff_ffff,
        u32_at(0x24),
        u32_at(0x28) & 0x7fff_ffff,
    ];
    if regions[0] >= file.len() || regions[1] > file.len() || regions[0] > regions[1] {
        return Err(bad("entity region outside the file"));
    }

    // Header variables (fixed offsets; the first ones of the block).
    let mut header = vec![
        Tag::new(9, Value::Str("$ACADVER".into())),
        text(1, "AC1009"),
    ];
    let var3 = |header: &mut Vec<Tag>, name: &str, o: usize| {
        if let Some(p) = Rd::at(file, o).pt3() {
            header.push(text(9, name));
            point(header, 10, p);
        }
    };
    let var2 = |header: &mut Vec<Tag>, name: &str, o: usize| {
        if let Some(p) = Rd::at(file, o).pt2() {
            header.push(text(9, name));
            header.push(real(10, p[0]));
            header.push(real(20, p[1]));
        }
    };
    let var1 = |header: &mut Vec<Tag>, name: &str, o: usize| {
        if let Some(v) = Rd::at(file, o).f64() {
            header.push(text(9, name));
            header.push(real(40, v));
        }
    };
    var3(&mut header, "$INSBASE", 0x5e);
    var3(&mut header, "$EXTMIN", 0x78);
    var3(&mut header, "$EXTMAX", 0x90);
    var2(&mut header, "$LIMMIN", 0xa8);
    var2(&mut header, "$LIMMAX", 0xb8);
    var1(&mut header, "$LTSCALE", 0x132);
    var1(&mut header, "$TEXTSIZE", 0x13a);
    var1(&mut header, "$TRACEWID", 0x142);
    for (name, o) in [
        ("$DIMSCALE", 0x1a3),
        ("$DIMASZ", 0x1ab),
        ("$DIMEXO", 0x1b3),
        ("$DIMDLI", 0x1bb),
        ("$DIMEXE", 0x1c3),
        ("$DIMTP", 0x1cb),
        ("$DIMTM", 0x1d3),
        ("$DIMTXT", 0x1db),
        ("$DIMCEN", 0x1e3),
        ("$DIMTSZ", 0x1eb),
    ] {
        var1(&mut header, name, o);
    }

    // Tables: the first five descriptors follow the region addresses.
    let block_t = table_at(file, 0x2c).ok_or_else(|| bad("no block table"))?;
    let layer_t = table_at(file, 0x36).ok_or_else(|| bad("no layer table"))?;
    let style_t = table_at(file, 0x40).ok_or_else(|| bad("no style table"))?;
    let ltype_t = table_at(file, 0x4a).ok_or_else(|| bad("no linetype table"))?;

    let mut names = Names::default();
    let mut tables = Vec::new();
    let table = |name: &str, count: usize, tables: &mut Vec<Tag>| {
        tables.push(text(0, "TABLE"));
        tables.push(text(2, name));
        tables.push(short(70, count as i64));
    };

    // Linetypes. Entries are fixed: flags, name, used, description, alignment,
    // dash count, pattern length, twelve dashes.
    table("LTYPE", ltype_t.count, &mut tables);
    for rec in entries(file, ltype_t) {
        let mut r = Rd::at(rec, 0);
        let (Some(flags), Some(name), Some(_used), Some(desc)) =
            (r.u8(), r.fixed(32), r.u16(), r.fixed(48))
        else {
            continue;
        };
        let align = r.u8().unwrap_or(0x41);
        let n = (r.u8().unwrap_or(0) as usize).min(12);
        let len = r.f64().unwrap_or(0.0);
        tables.push(text(0, "LTYPE"));
        tables.push(text(2, name.clone()));
        tables.push(short(70, (flags & 0x10) as i64));
        tables.push(text(3, desc));
        tables.push(short(72, align as i64));
        tables.push(short(73, n as i64));
        tables.push(real(40, len));
        for _ in 0..n {
            tables.push(real(49, r.f64().unwrap_or(0.0)));
        }
        names.ltypes.push(name);
    }
    tables.push(text(0, "ENDTAB"));

    // Layers: flags, name, used, colour (negative: off), linetype index.
    table("LAYER", layer_t.count, &mut tables);
    for rec in entries(file, layer_t) {
        let mut r = Rd::at(rec, 0);
        let (Some(flags), Some(name), Some(_used)) = (r.u8(), r.fixed(32), r.u16()) else {
            continue;
        };
        let color = r.i16().unwrap_or(7);
        let lt = r.i16().unwrap_or(0);
        let lt_name = usize::try_from(lt)
            .ok()
            .and_then(|i| names.ltypes.get(i))
            .cloned()
            .unwrap_or_else(|| "CONTINUOUS".into());
        tables.push(text(0, "LAYER"));
        tables.push(text(2, name.clone()));
        tables.push(short(70, (flags & 0x07) as i64));
        tables.push(short(62, if color == 0 { 7 } else { color as i64 }));
        tables.push(text(6, lt_name));
        names.layers.push(name);
    }
    tables.push(text(0, "ENDTAB"));

    // Text styles.
    table("STYLE", style_t.count, &mut tables);
    for rec in entries(file, style_t) {
        let mut r = Rd::at(rec, 0);
        let (Some(flags), Some(name), Some(_used)) = (r.u8(), r.fixed(32), r.u16()) else {
            continue;
        };
        let size = r.f64().unwrap_or(0.0);
        let width = r.f64().unwrap_or(1.0);
        let oblique = r.f64().unwrap_or(0.0);
        let gen_flags = r.u8().unwrap_or(0);
        let last = r.f64().unwrap_or(size);
        let font = r.fixed(64).unwrap_or_default();
        let big = r.fixed(64).unwrap_or_default();
        tables.push(text(0, "STYLE"));
        tables.push(text(2, name.clone()));
        tables.push(short(70, (flags & 0x04) as i64));
        tables.push(real(40, size));
        tables.push(real(41, width));
        tables.push(real(50, oblique.to_degrees()));
        tables.push(short(71, gen_flags as i64));
        tables.push(real(42, last));
        tables.push(text(3, font));
        tables.push(text(4, big));
        names.styles.push(name);
    }
    tables.push(text(0, "ENDTAB"));

    // Blocks: flags, name, used, offset in the blocks region.
    let mut anon: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
    for rec in entries(file, block_t) {
        let mut r = Rd::at(rec, 0);
        let (Some(flags), Some(name), Some(_used), Some(off)) =
            (r.u8(), r.fixed(32), r.u16(), r.u32())
        else {
            continue;
        };
        // Anonymous blocks are stored as `*D`, `*U`, ...: number them.
        let name = if name.len() == 2 && name.starts_with('*') {
            let n = anon.entry(name.clone()).or_insert(0);
            *n += 1;
            format!("{name}{n}")
        } else {
            name
        };
        names.blocks.push((name, flags, off & 0x3fff_ffff));
    }

    // The dimension style table's descriptor sits among the header variables.
    if let Some(t) = (0x5e..0x6c0).find_map(|o| {
        table_at(file, o).filter(|t| {
            t.size == 324
                && t.count < 10_000
                && t.addr >= regions[1]
                && t.addr + t.count * t.size <= file.len()
                && file.get(o + 4..o + 6) == Some(&[0, 0])
        })
    }) {
        for rec in entries(file, t) {
            let mut r = Rd::at(rec, 0);
            if let (Some(_), Some(name)) = (r.u8(), r.fixed(32)) {
                names.dimstyles.push(name);
            }
        }
    }

    if !names.dimstyles.is_empty() {
        table("DIMSTYLE", names.dimstyles.len(), &mut tables);
        for n in &names.dimstyles {
            tables.push(text(0, "DIMSTYLE"));
            tables.push(text(2, n.clone()));
            tables.push(short(70, 0));
        }
        tables.push(text(0, "ENDTAB"));
    }

    Ok((header, tables, names, regions))
}

/// What an entity record holds before its own fields.
struct Common {
    ty: u8,
    flags: u8,
    layer: u16,
    opts: u16,
    extra: u8,
    color: Option<u8>,
    ltype: Option<i16>,
    elevation: Option<f64>,
    thickness: Option<f64>,
    handle: Option<u64>,
}

/// Decode the common part of the record at `at`; returns it, the record's
/// size and a cursor on its own fields (limited to before the checksum).
fn common<'a>(file: &'a [u8], at: usize) -> Option<(Common, usize, Rd<'a>)> {
    let mut r = Rd::at(file, at);
    let ty = r.u8()?;
    let flags = r.u8()?;
    let size = r.u16()? as usize;
    if size < 10 || at.checked_add(size)? > file.len() {
        return None;
    }
    // Reads past the checksum are errors: cut the record there.
    let mut r = Rd::at(&file[..at + size - 2], at + 4);
    let layer = r.u16()?;
    let opts = r.u16()?;
    let mut c = Common {
        ty,
        flags,
        layer,
        opts,
        extra: 0,
        color: None,
        ltype: None,
        elevation: None,
        thickness: None,
        handle: None,
    };
    if flags & 0x40 != 0 {
        c.extra = r.u8()?;
        if c.extra & 2 != 0 {
            let n = r.u16()? as usize;
            r.bytes(n)?; // extended data
        }
    }
    if flags & 1 != 0 {
        c.color = Some(r.u8()?);
    }
    if flags & 2 != 0 {
        c.ltype = Some(r.i16()?);
    }
    // Lines and 3D faces use the elevation bit for "all Z are zero".
    if flags & 4 != 0 && !matches!(ty, 1 | 21 | 22) {
        c.elevation = Some(r.f64()?);
    }
    if flags & 8 != 0 {
        c.thickness = Some(r.f64()?);
    }
    if flags & 0x20 != 0 {
        let n = r.u8()? as usize;
        let h = r.bytes(n)?;
        c.handle = Some(h.iter().fold(0u64, |a, &b| (a << 8) | b as u64));
    }
    if c.extra & 4 != 0 {
        r.u16()?; // viewport / paper space id
    }
    Some((c, size, r))
}

/// Which sort of polyline the vertices that follow belong to.
#[derive(Default, Clone, Copy)]
struct PolyState {
    /// DXF 70 of the POLYLINE.
    flags: u8,
    elevation: f64,
}

struct Emit<'a> {
    names: &'a Names,
    out: Vec<Tag>,
    poly: PolyState,
}

impl Emit<'_> {
    /// The tags every entity starts with.
    fn start(&mut self, name: &str, c: &Common, paper: bool) {
        self.out.push(text(0, name));
        if let Some(h) = c.handle {
            self.out.push(Tag::new(5, Value::Handle(h)));
        }
        if paper {
            self.out.push(short(67, 1));
        }
        self.out.push(text(8, self.names.layer(c.layer)));
        if let Some(l) = c.ltype.and_then(|l| self.names.ltype(l)) {
            self.out.push(text(6, l));
        }
        if let Some(col) = c.color {
            self.out.push(short(62, col as i64));
        }
        if let Some(t) = c.thickness {
            self.out.push(real(39, t));
        }
    }

    fn extrusion(&mut self, r: &mut Rd) -> Option<()> {
        let e = r.pt3()?;
        if e != [0.0, 0.0, 1.0] {
            point(&mut self.out, 210, e);
        }
        Some(())
    }

    /// A text-like entity's optional fields, `shift` 0 for TEXT, 1 for the
    /// attribute entities (whose option bit 0 is taken by the flags byte).
    fn text_fields(&mut self, c: &Common, r: &mut Rd, shift: u32) -> Option<()> {
        let bit = |n: u32| c.opts & (1 << (n + shift)) != 0;
        if bit(0) {
            self.out.push(real(50, r.f64()?.to_degrees()));
        }
        if bit(1) {
            self.out.push(real(41, r.f64()?));
        }
        if bit(2) {
            self.out.push(real(51, r.f64()?.to_degrees()));
        }
        if bit(3) {
            let s = self.names.style(r.u8()?).to_string();
            self.out.push(text(7, s));
        }
        if bit(4) {
            self.out.push(short(71, r.u8()? as i64));
        }
        if bit(5) {
            self.out.push(short(72, r.u8()? as i64));
        }
        if bit(6) {
            let p = r.pt2()?;
            point(&mut self.out, 11, [p[0], p[1], c.elevation.unwrap_or(0.0)]);
        }
        if bit(7) {
            self.extrusion(r)?;
        }
        if bit(8) {
            self.out
                .push(short(if shift == 1 { 74 } else { 73 }, r.u8()? as i64));
        }
        Some(())
    }

    /// Decode and emit one entity; `None` when it is damaged.
    fn entity(&mut self, c: &Common, r: &mut Rd, paper: bool) -> Option<()> {
        let z = c.elevation.unwrap_or(0.0);
        let two_d = |r: &mut Rd| -> Option<[f64; 3]> {
            let p = r.pt2()?;
            Some([p[0], p[1], z])
        };
        match c.ty {
            1 => {
                // LINE: 2D when its Z values are zero.
                let flat = c.flags & 4 != 0;
                let (a, b) = if flat {
                    let a = r.pt2()?;
                    let b = r.pt2()?;
                    ([a[0], a[1], 0.0], [b[0], b[1], 0.0])
                } else {
                    (r.pt3()?, r.pt3()?)
                };
                self.start("LINE", c, paper);
                point(&mut self.out, 10, a);
                point(&mut self.out, 11, b);
                if c.opts & 1 != 0 {
                    self.extrusion(r)?;
                }
            }
            2 => {
                let p = r.pt3()?;
                self.start("POINT", c, paper);
                point(&mut self.out, 10, p);
                if c.opts & 1 != 0 {
                    self.extrusion(r)?;
                }
                if c.opts & 2 != 0 {
                    self.out.push(real(50, r.f64()?.to_degrees()));
                }
            }
            3 => {
                let p = two_d(r)?;
                let radius = r.f64()?;
                self.start("CIRCLE", c, paper);
                point(&mut self.out, 10, p);
                self.out.push(real(40, radius));
                if c.opts & 1 != 0 {
                    self.extrusion(r)?;
                }
            }
            8 => {
                let p = two_d(r)?;
                let radius = r.f64()?;
                let a0 = r.f64()?;
                let a1 = r.f64()?;
                self.start("ARC", c, paper);
                point(&mut self.out, 10, p);
                self.out.push(real(40, radius));
                self.out.push(real(50, a0.to_degrees()));
                self.out.push(real(51, a1.to_degrees()));
                if c.opts & 1 != 0 {
                    self.extrusion(r)?;
                }
            }
            9 | 11 => {
                let name = if c.ty == 9 { "TRACE" } else { "SOLID" };
                let mut p = [[0.0; 3]; 4];
                for q in &mut p {
                    *q = two_d(r)?;
                }
                self.start(name, c, paper);
                for (i, q) in p.iter().enumerate() {
                    point(&mut self.out, 10 + i as i16, *q);
                }
                if c.opts & 1 != 0 {
                    self.extrusion(r)?;
                }
            }
            7 => {
                let p = two_d(r)?;
                let height = r.f64()?;
                let value = r.counted()?;
                self.start("TEXT", c, paper);
                point(&mut self.out, 10, p);
                self.out.push(real(40, height));
                self.out.push(text(1, value));
                self.text_fields(c, r, 0)?;
            }
            14 => {
                let block = r.u16()?;
                let p = two_d(r)?;
                let mut scale = [1.0, 1.0, 1.0];
                if c.opts & 1 != 0 {
                    scale[0] = r.f64()?;
                }
                if c.opts & 2 != 0 {
                    scale[1] = r.f64()?;
                }
                let rotation = if c.opts & 4 != 0 { r.f64()? } else { 0.0 };
                if c.opts & 8 != 0 {
                    scale[2] = r.f64()?;
                }
                let cols = if c.opts & 0x10 != 0 { r.i16()? } else { 1 };
                let rows = if c.opts & 0x20 != 0 { r.i16()? } else { 1 };
                let (dx, dy) = if c.opts & 0x40 != 0 {
                    (r.f64()?, r.f64()?)
                } else {
                    (0.0, 0.0)
                };
                self.start("INSERT", c, paper);
                if c.flags & 0x80 != 0 {
                    self.out.push(short(66, 1));
                }
                self.out
                    .push(text(2, self.names.block(block).unwrap_or("*U0")));
                point(&mut self.out, 10, p);
                for (i, s) in scale.iter().enumerate() {
                    if *s != 1.0 {
                        self.out.push(real(41 + i as i16, *s));
                    }
                }
                if rotation != 0.0 {
                    self.out.push(real(50, rotation.to_degrees()));
                }
                if cols != 1 || rows != 1 {
                    self.out.push(short(70, cols as i64));
                    self.out.push(short(71, rows as i64));
                    self.out.push(real(44, dx));
                    self.out.push(real(45, dy));
                }
                if c.opts & 0x100 != 0 {
                    self.extrusion(r)?;
                }
            }
            15 | 16 => {
                let p = two_d(r)?;
                let height = r.f64()?;
                let value = r.counted()?;
                let prompt = if c.ty == 15 { Some(r.counted()?) } else { None };
                let tag = r.counted()?;
                let flags = r.u8()?;
                self.start(if c.ty == 15 { "ATTDEF" } else { "ATTRIB" }, c, paper);
                point(&mut self.out, 10, p);
                self.out.push(real(40, height));
                self.out.push(text(1, value));
                if let Some(pr) = prompt {
                    self.out.push(text(3, pr));
                }
                self.out.push(text(2, tag));
                self.out.push(short(70, flags as i64));
                self.text_fields(c, r, 1)?;
            }
            17 => {
                self.start("SEQEND", c, paper);
            }
            19 => {
                let mut flag = 0u8;
                let mut widths = (None, None);
                let mut ext = None;
                let mut counts = [None; 5];
                if c.opts & 1 != 0 {
                    flag = r.u8()?;
                }
                if c.opts & 2 != 0 {
                    widths.0 = Some(r.f64()?);
                }
                if c.opts & 4 != 0 {
                    widths.1 = Some(r.f64()?);
                }
                if c.opts & 8 != 0 {
                    ext = Some(r.pt3()?);
                }
                for (i, bit) in [0x10u16, 0x20, 0x40, 0x80, 0x100].into_iter().enumerate() {
                    if c.opts & bit != 0 {
                        counts[i] = Some(r.i16()?);
                    }
                }
                self.poly = PolyState {
                    flags: flag,
                    elevation: z,
                };
                self.start("POLYLINE", c, paper);
                self.out.push(short(66, 1));
                point(&mut self.out, 10, [0.0, 0.0, z]);
                self.out.push(short(70, flag as i64));
                if let Some(w) = widths.0 {
                    self.out.push(real(40, w));
                }
                if let Some(w) = widths.1 {
                    self.out.push(real(41, w));
                }
                for (code, v) in [71, 72, 73, 74, 75].into_iter().zip(counts) {
                    if let Some(v) = v {
                        self.out.push(short(code, v as i64));
                    }
                }
                if let Some(e) = ext
                    && e != [0.0, 0.0, 1.0]
                {
                    point(&mut self.out, 210, e);
                }
            }
            20 => {
                // Face records of polyface meshes have no coordinates.
                let p = if c.opts & 0x4000 == 0 {
                    Some(r.pt2()?)
                } else {
                    None
                };
                let mut w = (None, None, None);
                if c.opts & 1 != 0 {
                    w.0 = Some(r.f64()?);
                }
                if c.opts & 2 != 0 {
                    w.1 = Some(r.f64()?);
                }
                if c.opts & 4 != 0 {
                    w.2 = Some(r.f64()?);
                }
                let flag = if c.opts & 8 != 0 { r.u8()? } else { 0 };
                let tangent = if c.opts & 0x10 != 0 {
                    Some(r.f64()?)
                } else {
                    None
                };
                let mut idx = [None; 4];
                for (i, bit) in [0x20u16, 0x40, 0x80, 0x100].into_iter().enumerate() {
                    if c.opts & bit != 0 {
                        idx[i] = Some(r.i16()?);
                    }
                }
                // 3D polylines and meshes keep each vertex's own Z; the Z of a
                // 2D polyline's vertices is its elevation.
                let own = self.poly.flags & (8 | 16 | 64) != 0;
                let vz = c
                    .elevation
                    .unwrap_or(if own { 0.0 } else { self.poly.elevation });
                self.start("VERTEX", c, paper);
                let p = p.unwrap_or([0.0, 0.0]);
                point(&mut self.out, 10, [p[0], p[1], vz]);
                if let Some(v) = w.0 {
                    self.out.push(real(40, v));
                }
                if let Some(v) = w.1 {
                    self.out.push(real(41, v));
                }
                if let Some(v) = w.2 {
                    self.out.push(real(42, v));
                }
                self.out.push(short(70, flag as i64));
                if let Some(t) = tangent {
                    self.out.push(real(50, t.to_degrees()));
                }
                for (code, v) in [71, 72, 73, 74].into_iter().zip(idx) {
                    if let Some(v) = v {
                        self.out.push(short(code, v as i64));
                    }
                }
            }
            22 => {
                let flat = c.flags & 4 != 0;
                let mut p = [[0.0; 3]; 4];
                for q in &mut p {
                    *q = if flat {
                        let a = r.pt2()?;
                        [a[0], a[1], 0.0]
                    } else {
                        r.pt3()?
                    };
                }
                let edges = if c.opts & 1 != 0 { r.i16()? } else { 0 };
                self.start("3DFACE", c, paper);
                for (i, q) in p.iter().enumerate() {
                    point(&mut self.out, 10 + i as i16, *q);
                }
                if edges != 0 {
                    self.out.push(short(70, edges as i64));
                }
            }
            23 => {
                let block = r.u16()?;
                let def = r.pt3()?;
                let mid = r.pt2()?;
                let flag = if c.opts & 2 != 0 { r.u8()? } else { 0 };
                let label = if c.opts & 4 != 0 {
                    Some(r.counted()?)
                } else {
                    None
                };
                let p13 = if c.opts & 8 != 0 {
                    Some(r.pt3()?)
                } else {
                    None
                };
                let p14 = if c.opts & 0x10 != 0 {
                    Some(r.pt3()?)
                } else {
                    None
                };
                let p15 = if c.opts & 0x20 != 0 {
                    Some(r.pt3()?)
                } else {
                    None
                };
                // Bit 0x40 holds angles whose layout is not known; what
                // follows it cannot be placed, and the block draws the
                // dimension anyway.
                let rotation = if c.opts & 0x140 == 0x100 {
                    Some(r.f64()?)
                } else {
                    None
                };
                let style = if c.opts & 0x8240 == 0x8000 {
                    Some(r.u16()?)
                } else {
                    None
                };
                self.start("DIMENSION", c, paper);
                self.out
                    .push(text(2, self.names.block(block).unwrap_or("*D0")));
                point(&mut self.out, 10, def);
                point(&mut self.out, 11, [mid[0], mid[1], def[2]]);
                self.out.push(short(70, flag as i64));
                if let Some(l) = label {
                    self.out.push(text(1, l));
                }
                if let Some(n) = style.and_then(|i| self.names.dimstyle(i)) {
                    self.out.push(text(3, n));
                }
                if let Some(p) = p13 {
                    point(&mut self.out, 13, p);
                }
                if let Some(p) = p14 {
                    point(&mut self.out, 14, p);
                }
                if let Some(p) = p15 {
                    point(&mut self.out, 15, p);
                }
                if let Some(a) = rotation {
                    self.out.push(real(50, a.to_degrees()));
                }
            }
            _ => {} // SHAPE, LOAD, VIEWPORT and the rest are not drawn
        }
        Some(())
    }
}

/// Walk the records from `start` to `end`, emitting each entity. `blocks`
/// is set in the blocks region, where BLOCK records open a definition.
fn walk(file: &[u8], start: usize, end: usize, names: &Names, blocks: bool, em: &mut Emit) {
    let end = end.min(file.len());
    let mut p = start;
    let mut open = false;
    while p + 4 <= end {
        // A damaged record is skipped by its size; a bad size ends the walk.
        let size = file
            .get(p + 2..p + 4)
            .map_or(0, |b| u16::from_le_bytes([b[0], b[1]]) as usize);
        if size < 10 || p + size > file.len() {
            break;
        }
        let at = p - start;
        let here = p;
        p += size;
        let Some((c, _, mut r)) = common(file, here) else {
            continue;
        };
        match c.ty {
            12 if blocks => {
                let entry = names
                    .blocks
                    .iter()
                    .find(|b| b.2 as usize == at)
                    .or_else(|| names.blocks.iter().find(|b| b.2 as usize == at + 16));
                let (name, flags) = entry.map_or(("*U0".into(), 0), |b| (b.0.clone(), b.1));
                let base = r.pt2().map(|b| [b[0], b[1], c.elevation.unwrap_or(0.0)]);
                if let Some(base) = base {
                    em.out.push(text(0, "BLOCK"));
                    em.out.push(text(8, names.layer(c.layer)));
                    em.out.push(text(2, name.clone()));
                    em.out.push(short(70, (flags & 0x3f) as i64));
                    point(&mut em.out, 10, base);
                    em.out.push(text(3, name));
                    open = true;
                }
            }
            13 if blocks => {
                if open {
                    em.out.push(text(0, "ENDBLK"));
                    em.out.push(text(8, names.layer(c.layer)));
                    open = false;
                }
            }
            _ => {
                let paper = !blocks && c.extra & 4 != 0;
                let mark = em.out.len();
                if em.entity(&c, &mut r, paper).is_none() {
                    em.out.truncate(mark);
                }
            }
        }
    }
}

/// An R12 DWG as the tags of an R12 DXF file.
pub fn to_tags(file: &[u8]) -> Result<Vec<Tag>> {
    if !is_r12(file) {
        return Err(bad("not an AC1009 file"));
    }
    let (header, tables, names, regions) = header_and_tables(file)?;
    let [ent_start, ent_end, blk_start, blk_size, ext_start, ext_size] = regions;
    let mut em = Emit {
        names: &names,
        out: Vec::new(),
        poly: PolyState::default(),
    };

    let mut blocks = Vec::new();
    if blk_start != 0 && blk_size != 0 {
        walk(file, blk_start, blk_start + blk_size, &names, true, &mut em);
        blocks = std::mem::take(&mut em.out);
    }
    em.poly = PolyState::default();
    walk(file, ent_start, ent_end, &names, false, &mut em);
    if ext_start != 0 && ext_size != 0 {
        walk(
            file,
            ext_start,
            ext_start + ext_size,
            &names,
            false,
            &mut em,
        );
    }
    let entities = std::mem::take(&mut em.out);

    let mut tags = Vec::new();
    let section = |name: &str, body: Vec<Tag>, tags: &mut Vec<Tag>| {
        tags.push(text(0, "SECTION"));
        tags.push(text(2, name));
        tags.extend(body);
        tags.push(text(0, "ENDSEC"));
    };
    section("HEADER", header, &mut tags);
    section("TABLES", tables, &mut tags);
    section("BLOCKS", blocks, &mut tags);
    section("ENTITIES", entities, &mut tags);
    tags.push(text(0, "EOF"));
    Ok(tags)
}
