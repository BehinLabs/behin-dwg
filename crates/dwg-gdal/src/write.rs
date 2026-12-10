//! Writing: features handed over by the OGR driver (well-known binary plus
//! the attributes `lib.rs` reads out) become a DXF document, which is saved
//! as DXF or converted to DWG with the library's own converter.
//!
//! Mapping: points are POINT, line strings LWPOLYLINE (3D POLYLINE when a
//! point has a height), polygons HATCH (solid; holes are islands) and text
//! features TEXT at their point. Everything else in a collection is split
//! into those.

use behin_dwg::Version;
use behin_dwg::dxf::read::ReadOptions;
use behin_dwg::dxf::tags::{Tag, TextEncoding, Value, write_ascii};
use std::collections::BTreeSet;

type Pt = [f64; 3];

/// The geometry of a feature, reduced to what the DXF writer draws.
#[derive(Debug, Clone, PartialEq)]
pub enum Geom {
    Point(Pt),
    Line(Vec<Pt>),
    /// Outer ring first, then holes; each ring closed or not.
    Polygon(Vec<Vec<Pt>>),
}

/// One feature to write.
#[derive(Debug, Clone, Default)]
pub struct WFeature {
    pub layer: String,
    /// 0xRRGGBB; `None` follows the layer.
    pub color: Option<u32>,
    pub text: Option<String>,
    pub height: f64,
    /// Degrees.
    pub rotation: f64,
    pub geoms: Vec<Geom>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Dxf,
    Dwg,
}

/// Reads well-known binary (either byte order; ISO or EWKB-style Z) into
/// geometries. Err on truncated or unknown input.
pub fn parse_wkb(b: &[u8]) -> Result<Vec<Geom>, String> {
    let mut out = Vec::new();
    let mut at = 0;
    wkb_geom(b, &mut at, &mut out, 0)?;
    Ok(out)
}

struct Cur<'a> {
    b: &'a [u8],
    at: &'a mut usize,
    le: bool,
}

impl Cur<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let s = self
            .b
            .get(*self.at..*self.at + N)
            .ok_or("truncated geometry")?;
        *self.at += N;
        Ok(s.try_into().expect("slice of N"))
    }
    fn u32(&mut self) -> Result<u32, String> {
        let a = self.take::<4>()?;
        Ok(if self.le {
            u32::from_le_bytes(a)
        } else {
            u32::from_be_bytes(a)
        })
    }
    fn f64(&mut self) -> Result<f64, String> {
        let a = self.take::<8>()?;
        Ok(if self.le {
            f64::from_le_bytes(a)
        } else {
            f64::from_be_bytes(a)
        })
    }
}

fn wkb_geom(b: &[u8], at: &mut usize, out: &mut Vec<Geom>, depth: u8) -> Result<(), String> {
    if depth > 8 {
        return Err("geometry nested too deeply".into());
    }
    let order = *b.get(*at).ok_or("truncated geometry")?;
    *at += 1;
    let mut c = Cur {
        b,
        at,
        le: order == 1,
    };
    let raw = c.u32()?;
    // ISO: 1000/2000/3000 offsets; EWKB: flag bits (Z 0x80000000, SRID 0x20000000).
    let (kind, has_z, has_m) = {
        let flags_z = raw & 0x8000_0000 != 0;
        let flags_m = raw & 0x4000_0000 != 0;
        let base = raw & 0x0FFF_FFFF;
        (
            base % 1000,
            flags_z || (base / 1000) & 1 == 1,
            flags_m || base / 1000 >= 2,
        )
    };
    if raw & 0x2000_0000 != 0 {
        c.u32()?; // SRID
    }
    let pt = |c: &mut Cur| -> Result<Pt, String> {
        let (x, y) = (c.f64()?, c.f64()?);
        let z = if has_z { c.f64()? } else { 0.0 };
        if has_m {
            c.f64()?;
        }
        if !(x.is_finite() && y.is_finite() && z.is_finite()) {
            return Err("a coordinate is not finite".into());
        }
        Ok([x, y, z])
    };
    // A count comes from the file: never allocate more than the bytes left.
    let count = |c: &mut Cur, each: usize| -> Result<usize, String> {
        let n = c.u32()? as usize;
        if n.saturating_mul(each) > c.b.len().saturating_sub(*c.at) {
            return Err("truncated geometry".into());
        }
        Ok(n)
    };
    let per = 16 + 8 * (has_z as usize + has_m as usize);
    match kind {
        1 => out.push(Geom::Point(pt(&mut c)?)),
        2 => {
            let n = count(&mut c, per)?;
            let pts = (0..n).map(|_| pt(&mut c)).collect::<Result<Vec<_>, _>>()?;
            out.push(Geom::Line(pts));
        }
        3 => {
            let rings = count(&mut c, 4)?;
            let mut v = Vec::with_capacity(rings);
            for _ in 0..rings {
                let n = count(&mut c, per)?;
                v.push((0..n).map(|_| pt(&mut c)).collect::<Result<Vec<_>, _>>()?);
            }
            out.push(Geom::Polygon(v));
        }
        4..=7 => {
            let n = count(&mut c, 5)?;
            for _ in 0..n {
                wkb_geom(b, c.at, out, depth + 1)?;
            }
        }
        k => return Err(format!("unsupported geometry type {k}")),
    }
    Ok(())
}

/// A tag; an integer takes the type its group code carries.
fn t(code: i16, v: Value) -> Tag {
    use behin_dwg::dxf::tags::{Kind, kind};
    let v = match (v, kind(code)) {
        (Value::LongLong(n), Kind::Short) => {
            Value::Short(n.clamp(i16::MIN as i64, i16::MAX as i64) as i16)
        }
        (Value::LongLong(n), Kind::Long) => {
            Value::Long(n.clamp(i32::MIN as i64, i32::MAX as i64) as i32)
        }
        (v, _) => v,
    };
    Tag::new(code, v)
}

fn int(v: i64) -> Value {
    Value::LongLong(v)
}

fn real(code: i16, x: f64) -> Tag {
    t(code, Value::Real(x))
}

/// The ACI index whose colour is closest to `rgb` (squared distance).
pub fn nearest_aci(rgb: u32) -> u8 {
    let d = |a: u32, b: u32| {
        (0..3)
            .map(|i| {
                let s = 16 - 8 * i;
                ((a >> s & 0xFF) as i32 - (b >> s & 0xFF) as i32).pow(2)
            })
            .sum::<i32>()
    };
    (1..=255u8)
        .min_by_key(|&i| d(rgb, behin_dwg::dxf::aci::rgb(i)))
        .unwrap_or(7)
}

/// The entity's colour: a true colour (R2004+), or the nearest ACI index.
fn colour(tags: &mut Vec<Tag>, c: Option<u32>, version: Version) {
    let Some(c) = c else { return };
    if version >= Version::R2004 {
        tags.push(t(420, int((c & 0xFF_FFFF) as i64)));
    } else {
        tags.push(t(62, int(nearest_aci(c) as i64)));
    }
}

fn entity(tags: &mut Vec<Tag>, kind: &str, f: &WFeature, v: Version) {
    tags.push(Tag::str(0, kind));
    tags.push(Tag::str(8, layer_name(&f.layer)));
    colour(tags, f.color, v);
}

/// DXF names cannot hold these characters.
pub fn layer_name(s: &str) -> String {
    let n: String = s
        .chars()
        .map(|c| {
            if matches!(
                c,
                '<' | '>' | '/' | '\\' | '"' | ':' | ';' | '?' | '*' | '|' | '=' | '`'
            ) || c.is_control()
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    let n = n.trim().to_string();
    if n.is_empty() { "0".into() } else { n }
}

fn xy(tags: &mut Vec<Tag>, base: i16, p: Pt) {
    tags.push(real(base, p[0]));
    tags.push(real(base + 10, p[1]));
}

fn xyz(tags: &mut Vec<Tag>, base: i16, p: Pt) {
    xy(tags, base, p);
    tags.push(real(base + 20, p[2]));
}

/// The ring without its closing repeat.
fn open_ring(r: &[Pt]) -> &[Pt] {
    match r {
        [first, .., last] if first == last => &r[..r.len() - 1],
        _ => r,
    }
}

fn emit(tags: &mut Vec<Tag>, f: &WFeature, v: Version) {
    for g in &f.geoms {
        match g {
            Geom::Point(p) => match &f.text {
                Some(s) if !s.is_empty() => {
                    entity(tags, "TEXT", f, v);
                    xyz(tags, 10, *p);
                    tags.push(real(40, if f.height > 0.0 { f.height } else { 1.0 }));
                    tags.push(Tag::str(1, s.clone()));
                    if f.rotation != 0.0 {
                        tags.push(real(50, f.rotation));
                    }
                }
                _ => {
                    entity(tags, "POINT", f, v);
                    xyz(tags, 10, *p);
                }
            },
            Geom::Line(pts) if pts.len() >= 2 => {
                let closed = pts.first() == pts.last() && pts.len() > 2;
                let pts = if closed { open_ring(pts) } else { pts };
                if pts.iter().any(|p| p[2] != 0.0) {
                    entity(tags, "POLYLINE", f, v);
                    tags.push(t(66, int(1)));
                    tags.push(t(70, int(8 | closed as i64)));
                    for p in pts {
                        entity(tags, "VERTEX", f, v);
                        xyz(tags, 10, *p);
                        tags.push(t(70, int(32)));
                    }
                    tags.push(Tag::str(0, "SEQEND"));
                    tags.push(Tag::str(8, layer_name(&f.layer)));
                } else {
                    entity(tags, "LWPOLYLINE", f, v);
                    tags.push(t(90, int(pts.len() as i64)));
                    tags.push(t(70, int(closed as i64)));
                    for p in pts {
                        xy(tags, 10, *p);
                    }
                }
            }
            Geom::Polygon(rings) => {
                let rings: Vec<&[Pt]> = rings
                    .iter()
                    .map(|r| open_ring(r))
                    .filter(|r| r.len() >= 3)
                    .collect();
                if rings.is_empty() {
                    continue;
                }
                entity(tags, "HATCH", f, v);
                xyz(tags, 10, [0.0, 0.0, 0.0]);
                xyz(tags, 210, [0.0, 0.0, 1.0]);
                tags.push(Tag::str(2, "SOLID"));
                tags.push(t(70, int(1)));
                tags.push(t(71, int(0)));
                tags.push(t(91, int(rings.len() as i64)));
                for (i, r) in rings.iter().enumerate() {
                    // Polyline path; the first ring is the outer boundary.
                    tags.push(t(92, int(if i == 0 { 3 } else { 1 } | 2)));
                    tags.push(t(72, int(0)));
                    tags.push(t(73, int(1)));
                    tags.push(t(93, int(r.len() as i64)));
                    for p in *r {
                        xy(tags, 10, *p);
                    }
                    tags.push(t(97, int(0)));
                }
                tags.push(t(75, int(0)));
                tags.push(t(76, int(1)));
                tags.push(t(98, int(0)));
            }
            Geom::Line(_) => {}
        }
    }
}

/// The coordinate system of the drawing, as GEODATA stores it (R2010+).
#[derive(Debug, Clone, PartialEq)]
pub struct Crs {
    pub epsg: u32,
    pub name: String,
    pub geographic: bool,
    /// AutoCAD's unit code of the drawing units: 6 metres, 2 feet, 0 none.
    pub units: i32,
}

fn xml_escape(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            '"' => "&quot;".to_string(),
            c => c.to_string(),
        })
        .collect()
}

/// The coordinate system definition XML for GEODATA: the shape AutoCAD
/// writes, reduced to the name, the axes and the EPSG alias.
pub fn crs_xml(c: &Crs) -> String {
    let name = xml_escape(&c.name);
    let uom = if c.units == 2 { "Foot" } else { "Meter" };
    let body = if c.geographic {
        format!(
            "<GeographicCoordinateSystem id=\"{name}\"><Name>{name}</Name></GeographicCoordinateSystem>"
        )
    } else {
        format!(
            "<ProjectedCoordinateSystem id=\"{name}\"><Name>{name}</Name>\
<Axis uom=\"{uom}\">\
<CoordinateSystemAxis><AxisOrder>1</AxisOrder><AxisName>Easting</AxisName>\
<AxisAbbreviation>E</AxisAbbreviation><AxisDirection>East</AxisDirection></CoordinateSystemAxis>\
<CoordinateSystemAxis><AxisOrder>2</AxisOrder><AxisName>Northing</AxisName>\
<AxisAbbreviation>N</AxisAbbreviation><AxisDirection>North</AxisDirection></CoordinateSystemAxis>\
</Axis></ProjectedCoordinateSystem>"
        )
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-16\" standalone=\"no\" ?>\n\
<Dictionary version=\"1.0\" xmlns=\"http://www.osgeo.org/mapguide/coordinatesystem\">\n\
{body}\n\
<Alias id=\"{}\" type=\"CoordinateSystem\"><ObjectId>{name}</ObjectId>\
<Namespace>EPSG Code</Namespace></Alias>\n</Dictionary>",
        c.epsg
    )
}

/// The EPSG code of a coordinate system definition: the `Alias` of type
/// `CoordinateSystem` in the EPSG namespace. 0 when there is none.
pub fn epsg_of(xml: &str) -> u32 {
    let mut rest = xml;
    while let Some(i) = rest.find("<Alias ") {
        rest = &rest[i + 7..];
        let end = rest.find("</Alias>").unwrap_or(rest.len());
        let alias = &rest[..end];
        let attr = |name: &str| {
            let k = alias.find(&format!("{name}=\""))? + name.len() + 2;
            alias[k..].split('"').next()
        };
        if attr("type") == Some("CoordinateSystem")
            && alias.contains("EPSG")
            && let Some(n) = attr("id").and_then(|v| v.trim().parse::<u32>().ok())
        {
            return n;
        }
    }
    0
}

/// The DXF tags of a drawing made of `features`, in `version`.
pub fn tags_of(features: &[WFeature], version: Version, crs: Option<&Crs>) -> Vec<Tag> {
    let mut tags = Vec::new();
    let sec = |tags: &mut Vec<Tag>, name: &str| {
        tags.push(Tag::str(0, "SECTION"));
        tags.push(Tag::str(2, name));
    };
    let end = |tags: &mut Vec<Tag>| tags.push(Tag::str(0, "ENDSEC"));

    sec(&mut tags, "HEADER");
    tags.push(Tag::str(9, "$ACADVER"));
    tags.push(Tag::str(
        1,
        std::str::from_utf8(version.magic()).unwrap_or("AC1015"),
    ));
    end(&mut tags);

    let layers: BTreeSet<String> = std::iter::once("0".to_string())
        .chain(features.iter().map(|f| layer_name(&f.layer)))
        .collect();
    sec(&mut tags, "TABLES");
    tags.push(Tag::str(0, "TABLE"));
    tags.push(Tag::str(2, "LAYER"));
    tags.push(t(70, int(layers.len() as i64)));
    for l in &layers {
        tags.push(Tag::str(0, "LAYER"));
        tags.push(Tag::str(2, l.clone()));
        tags.push(t(70, int(0)));
        tags.push(t(62, int(7)));
        tags.push(Tag::str(6, "Continuous"));
    }
    tags.push(Tag::str(0, "ENDTAB"));
    if crs.is_some() {
        // GEODATA hangs off the model space block record's extension
        // dictionary, so the record has to exist.
        tags.push(Tag::str(0, "TABLE"));
        tags.push(Tag::str(2, "BLOCK_RECORD"));
        tags.push(t(70, int(2)));
        for (name, handle, xdict) in [
            ("*Model_Space", H_MODEL, Some(H_XDICT)),
            ("*Paper_Space", H_PAPER, None),
        ] {
            tags.push(Tag::str(0, "BLOCK_RECORD"));
            tags.push(Tag::new(5, Value::Handle(handle)));
            if let Some(x) = xdict {
                tags.push(Tag::str(102, "{ACAD_XDICTIONARY"));
                tags.push(Tag::new(360, Value::Handle(x)));
                tags.push(Tag::str(102, "}"));
            }
            tags.push(Tag::str(100, "AcDbSymbolTableRecord"));
            tags.push(Tag::str(100, "AcDbBlockTableRecord"));
            tags.push(Tag::str(2, name));
        }
        tags.push(Tag::str(0, "ENDTAB"));
    }
    end(&mut tags);

    sec(&mut tags, "ENTITIES");
    for f in features {
        emit(&mut tags, f, version);
    }
    end(&mut tags);
    if let Some(c) = crs {
        sec(&mut tags, "OBJECTS");
        geodata(&mut tags, c);
        end(&mut tags);
    }
    tags.push(Tag::str(0, "EOF"));
    tags
}

// Handles of the objects GEODATA needs; high, so those the reader gives to
// objects without a handle do not meet them.
const H_MODEL: u64 = 0x7FFF_0001;
const H_PAPER: u64 = 0x7FFF_0002;
const H_XDICT: u64 = 0x7FFF_0003;
const H_GEODATA: u64 = 0x7FFF_0004;

/// The model space's extension dictionary and the GEODATA it holds. The
/// drawing units are the coordinate system's, so design and reference points
/// are both the origin.
fn geodata(tags: &mut Vec<Tag>, c: &Crs) {
    let handle = |code: i16, h: u64| Tag::new(code, Value::Handle(h));
    tags.push(Tag::str(0, "DICTIONARY"));
    tags.push(handle(5, H_XDICT));
    tags.push(Tag::str(102, "{ACAD_REACTORS"));
    tags.push(handle(330, H_MODEL));
    tags.push(Tag::str(102, "}"));
    tags.push(handle(330, H_MODEL));
    tags.push(Tag::str(100, "AcDbDictionary"));
    tags.push(t(281, int(1)));
    tags.push(Tag::str(3, "ACAD_GEOGRAPHICDATA"));
    tags.push(handle(350, H_GEODATA));

    tags.push(Tag::str(0, "GEODATA"));
    tags.push(handle(5, H_GEODATA));
    tags.push(handle(330, H_XDICT));
    tags.push(Tag::str(100, "AcDbGeoData"));
    tags.push(t(90, int(2)));
    tags.push(handle(330, H_MODEL));
    tags.push(t(70, int(if c.geographic { 3 } else { 2 })));
    xyz(tags, 10, [0.0, 0.0, 0.0]);
    xyz(tags, 11, [0.0, 0.0, 0.0]);
    tags.push(real(40, 1.0));
    tags.push(t(91, int(c.units as i64)));
    tags.push(real(41, 1.0));
    tags.push(t(92, int(c.units as i64)));
    xyz(tags, 210, [0.0, 0.0, 1.0]);
    xy(tags, 12, [0.0, 1.0, 0.0]);
    tags.push(t(95, int(1)));
    tags.push(real(141, 1.0));
    tags.push(t(294, int(0)));
    tags.push(real(142, 0.0));
    tags.push(real(143, 0.0));
    // The definition in pieces of 255 characters: 303 for all but the last,
    // which is 301.
    let xml: Vec<char> = crs_xml(c).replace('\n', "^J").chars().collect();
    let mut pieces: Vec<String> = xml.chunks(255).map(|p| p.iter().collect()).collect();
    let last = pieces.pop().unwrap_or_default();
    tags.extend(pieces.into_iter().map(|p| Tag::str(303, p)));
    tags.push(Tag::str(301, last));
    tags.push(t(93, int(0)));
    tags.push(t(96, int(0)));
}

/// The bytes of the file for `features`.
pub fn build(
    features: &[WFeature],
    format: Format,
    version: Version,
    crs: Option<&Crs>,
) -> Result<Vec<u8>, String> {
    let crs = crs.filter(|_| version >= Version::R2010);
    let tags = tags_of(features, version, crs);
    match format {
        Format::Dxf => Ok(write_ascii(&tags, TextEncoding::Utf8)),
        Format::Dwg => {
            let (drawing, _) = behin_dwg::dxf::read::read_tags_owned(
                tags,
                &ReadOptions {
                    version: Some(version),
                    dwg_out: true,
                },
            )
            .map_err(|e| e.to_string())?;
            drawing.to_bytes().map_err(|e| e.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn le_line(pts: &[[f64; 3]]) -> Vec<u8> {
        let mut w = vec![1];
        w.extend_from_slice(&1002u32.to_le_bytes());
        w.extend_from_slice(&(pts.len() as u32).to_le_bytes());
        for p in pts {
            for v in p {
                w.extend_from_slice(&v.to_le_bytes());
            }
        }
        w
    }

    #[test]
    fn wkb_line_string_with_z() {
        let g = parse_wkb(&le_line(&[[0.0, 0.0, 1.0], [2.0, 3.0, 4.0]])).unwrap();
        assert_eq!(g, vec![Geom::Line(vec![[0.0, 0.0, 1.0], [2.0, 3.0, 4.0]])]);
    }

    #[test]
    fn truncated_wkb_is_an_error_not_a_panic() {
        let mut w = le_line(&[[0.0, 0.0, 1.0], [2.0, 3.0, 4.0]]);
        w.truncate(w.len() - 3);
        assert!(parse_wkb(&w).is_err());
        // A huge count with no data behind it must not allocate.
        let mut h = vec![1];
        h.extend_from_slice(&1002u32.to_le_bytes());
        h.extend_from_slice(&u32::MAX.to_le_bytes());
        assert!(parse_wkb(&h).is_err());
    }

    #[test]
    fn epsg_is_read_from_the_alias_of_the_coordinate_system() {
        // AutoCAD's shape (also ezdxf's sample): the datum has an alias too,
        // which must not be taken.
        let xml = r#"<Dictionary><Alias id="3395" type="CoordinateSystem"><ObjectId>WORLD-MERCATOR</ObjectId>
<Namespace>EPSG Code</Namespace></Alias><Alias id="6326" type="Datum"><ObjectId>WGS84</ObjectId>
<Namespace>EPSG Code</Namespace></Alias></Dictionary>"#;
        assert_eq!(epsg_of(xml), 3395);
        let datum_only =
            r#"<Alias id="6326" type="Datum"><Namespace>EPSG Code</Namespace></Alias>"#;
        assert_eq!(epsg_of(datum_only), 0);
        // Not in the EPSG namespace: not ours to name.
        assert_eq!(
            epsg_of(
                r#"<Alias id="5" type="CoordinateSystem"><Namespace>Other</Namespace></Alias>"#
            ),
            0
        );
        assert_eq!(epsg_of(""), 0);
    }

    #[test]
    fn the_xml_we_write_names_its_epsg_code_and_escapes_the_name() {
        let c = Crs {
            epsg: 32639,
            name: "A & <B>".into(),
            geographic: false,
            units: 6,
        };
        let xml = crs_xml(&c);
        assert_eq!(epsg_of(&xml), 32639);
        assert!(xml.contains("A &amp; &lt;B&gt;"));
    }

    #[test]
    fn layer_names_lose_forbidden_characters() {
        assert_eq!(layer_name("a/b:c"), "a_b_c");
        assert_eq!(layer_name("  "), "0");
    }
}
