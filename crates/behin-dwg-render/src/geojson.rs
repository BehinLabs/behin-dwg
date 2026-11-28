//! The drawing as GeoJSON: lines, polygons, points and text as features, in
//! the drawing's coordinate system or reprojected to WGS 84 longitude and
//! latitude.

use crate::scene::{P, Prim, Shape};
use proj4rs::proj::Proj;
use std::fmt::Write;

/// What to write: the coordinate systems, the unit scale and the layer filter.
pub struct GeoOptions {
    /// The coordinate system of the drawing (anything `Proj::from_user_string`
    /// takes: `EPSG:32639`, a PROJ string).
    pub source: String,
    /// The coordinate system to write: reprojected to it (WGS 84 longitude /
    /// latitude is standard GeoJSON; others get a `crs` member naming them).
    /// `None`: the coordinates stay as they are, and the `crs` member names
    /// the drawing's system.
    pub target: Option<String>,
    /// Drawing units to the system's units (1 when the drawing is in metres
    /// and the system is metric).
    pub scale: f64,
    /// Closed polylines as polygons rather than closed lines.
    pub polygons: bool,
    /// Layer names by layer index (a missing index writes an empty name).
    pub layer_names: Vec<String>,
    /// Layer visibility by layer index (missing: shown).
    pub layer_visible: Vec<bool>,
    /// The entity type name of a handle.
    pub type_of: Box<dyn Fn(u64) -> String + Send + Sync>,
}

/// Parses a coordinate system, with a message that says what is wrong.
pub fn parse_crs(text: &str) -> Result<Proj, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err("enter an EPSG code, for example EPSG:32639".into());
    }
    // A bare number is an EPSG code.
    let t = if t.chars().all(|c| c.is_ascii_digit()) {
        format!("EPSG:{t}")
    } else {
        t.to_string()
    };
    Proj::from_user_string(&t).map_err(|e| format!("not a known coordinate system ({e})"))
}

fn norm(s: &str) -> String {
    let t = s.trim().to_ascii_uppercase();
    if t.chars().all(|c| c.is_ascii_digit()) && !t.is_empty() {
        format!("EPSG:{t}")
    } else {
        t
    }
}

/// Whether two ways of naming a system are the same one.
pub fn same_system(a: &str, b: &str) -> bool {
    norm(a) == norm(b)
}

/// WGS 84 longitude / latitude (what plain GeoJSON is in).
pub fn is_wgs84(s: &str) -> bool {
    matches!(
        norm(s).as_str(),
        "EPSG:4326" | "WGS84" | "+PROJ=LONGLAT +DATUM=WGS84 +NO_DEFS"
    )
}

/// What the system is, for the dialog: geographic or projected, and its unit.
pub fn describe_crs(p: &Proj) -> String {
    if p.is_latlong() {
        "geographic (degrees)".to_string()
    } else {
        "projected (map units)".to_string()
    }
}

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => {}
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(o, "\\u{:04x}", c as u32);
            }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

pub(crate) struct Out {
    src: Proj,
    dst: Option<Proj>,
    scale: f64,
    pub(crate) decimals: usize,
    /// The system the coordinates are written in (for a `crs` member).
    pub(crate) written: String,
}

impl Out {
    pub(crate) fn new(o: &GeoOptions) -> Result<Out, String> {
        let src = parse_crs(&o.source)?;
        let dst = match &o.target {
            Some(t) if !same_system(t, &o.source) => {
                Some(parse_crs(t).map_err(|e| format!("output system: {e}"))?)
            }
            _ => None,
        };
        let geographic = dst.as_ref().map_or(src.is_latlong(), |d| d.is_latlong());
        let written = o.target.clone().unwrap_or_else(|| o.source.clone());
        Ok(Out {
            src,
            dst,
            scale: o.scale,
            decimals: if geographic { 8 } else { 3 },
            written,
        })
    }

    /// A position in the output system; `None` if it cannot be projected.
    pub(crate) fn xy(&self, p: P) -> Option<[f64; 2]> {
        if !(p[0].is_finite() && p[1].is_finite()) {
            return None;
        }
        let mut q = (p[0] * self.scale, p[1] * self.scale);
        if let Some(dst) = &self.dst {
            if self.src.is_latlong() {
                // Degrees in; the transform works in radians.
                q = (q.0.to_radians(), q.1.to_radians());
            }
            proj4rs::transform::transform(&self.src, dst, &mut q).ok()?;
            if dst.is_latlong() {
                q = (q.0.to_degrees(), q.1.to_degrees());
            }
        }
        (q.0.is_finite() && q.1.is_finite()).then_some([q.0, q.1])
    }

    pub(crate) fn line_xy(&self, pts: &[P]) -> Option<Vec<[f64; 2]>> {
        let v: Vec<[f64; 2]> = pts.iter().filter_map(|p| self.xy(*p)).collect();
        (v.len() >= 2).then_some(v)
    }

    /// A closed ring (the first position repeated), wound counter-clockwise
    /// for an outer boundary and clockwise for a hole.
    pub(crate) fn ring_xy(&self, pts: &[P], outer: bool) -> Option<Vec<[f64; 2]>> {
        let mut v: Vec<P> = pts
            .iter()
            .copied()
            .filter(|p| p[0].is_finite() && p[1].is_finite())
            .collect();
        if v.len() >= 2 && v.first() == v.last() {
            v.pop();
        }
        if v.len() < 3 {
            return None;
        }
        let area: f64 = (0..v.len())
            .map(|i| {
                let (a, b) = (v[i], v[(i + 1) % v.len()]);
                a[0] * b[1] - b[0] * a[1]
            })
            .sum();
        if (area > 0.0) != outer {
            v.reverse();
        }
        v.push(v[0]);
        self.line_xy(&v)
    }

    fn pos(&self, p: P) -> Option<String> {
        self.xy(p)
            .map(|q| format!("[{:.d$},{:.d$}]", q[0], q[1], d = self.decimals))
    }

    fn fmt_line(&self, v: &[[f64; 2]]) -> String {
        format!(
            "[{}]",
            v.iter()
                .map(|q| format!("[{:.d$},{:.d$}]", q[0], q[1], d = self.decimals))
                .collect::<Vec<_>>()
                .join(",")
        )
    }

    fn line(&self, pts: &[P]) -> Option<String> {
        self.line_xy(pts).map(|v| self.fmt_line(&v))
    }

    fn ring(&self, pts: &[P], outer: bool) -> Option<String> {
        self.ring_xy(pts, outer).map(|v| self.fmt_line(&v))
    }
}

/// Writes the primitives as a FeatureCollection.
pub fn write(prims: &[&Prim], o: &GeoOptions) -> Result<(String, usize), String> {
    let ctx = Out::new(o)?;
    let written = ctx.written.clone();
    let mut features: Vec<String> = Vec::new();
    for p in prims {
        if !o
            .layer_visible
            .get(p.layer as usize)
            .copied()
            .unwrap_or(true)
        {
            continue;
        }
        let mut props = String::new();
        let layer = o
            .layer_names
            .get(p.layer as usize)
            .map_or("", |s| s.as_str());
        let _ = write!(
            props,
            r##""layer":{},"handle":"{:X}","type":{},"color":"#{:06x}""##,
            esc(layer),
            if p.source != 0 { p.source } else { p.entity },
            esc(&(o.type_of)(if p.source != 0 {
                p.source
            } else {
                p.entity
            })),
            p.color & 0xFF_FFFF
        );
        let geometry: Option<String> = match &p.shape {
            Shape::Poly { pts, closed } => {
                if *closed && o.polygons && pts.len() >= 3 {
                    ctx.ring(pts, true)
                        .map(|r| format!(r#"{{"type":"Polygon","coordinates":[{r}]}}"#))
                } else {
                    let mut v = pts.clone();
                    if *closed
                        && v.first() != v.last()
                        && let Some(f) = v.first().copied()
                    {
                        v.push(f);
                    }
                    ctx.line(&v)
                        .map(|l| format!(r#"{{"type":"LineString","coordinates":{l}}}"#))
                }
            }
            Shape::Fill(pts) => ctx
                .ring(pts, true)
                .map(|r| format!(r#"{{"type":"Polygon","coordinates":[{r}]}}"#)),
            Shape::Point(q) => ctx
                .pos(*q)
                .map(|c| format!(r#"{{"type":"Point","coordinates":{c}}}"#)),
            Shape::Text(t) => {
                let _ = write!(
                    props,
                    r#","text":{},"height":{:.4},"rotation":{:.3}"#,
                    esc(&t.text),
                    t.height,
                    t.rotation.to_degrees()
                );
                ctx.pos(t.pos)
                    .map(|c| format!(r#"{{"type":"Point","coordinates":{c}}}"#))
            }
            Shape::Hatch(h) => {
                let polys: Vec<String> = h
                    .polys
                    .iter()
                    .filter_map(|poly| {
                        // A boundary that is a soup of pieces has no ring.
                        if poly.outer.iter().any(|q| q[0].is_nan()) {
                            return None;
                        }
                        let outer = ctx.ring(&poly.outer, true)?;
                        let mut rings = vec![outer];
                        rings.extend(poly.holes.iter().filter_map(|r| ctx.ring(r, false)));
                        Some(format!("[{}]", rings.join(",")))
                    })
                    .collect();
                match polys.len() {
                    0 => None,
                    1 => Some(format!(
                        r#"{{"type":"Polygon","coordinates":{}}}"#,
                        polys[0]
                    )),
                    _ => Some(format!(
                        r#"{{"type":"MultiPolygon","coordinates":[{}]}}"#,
                        polys.join(",")
                    )),
                }
            }
            Shape::Ray { .. } => None,
        };
        if let Some(g) = geometry {
            features.push(format!(
                r#"{{"type":"Feature","properties":{{{props}}},"geometry":{g}}}"#
            ));
        }
    }
    let mut out = String::new();
    out.push_str(r#"{"type":"FeatureCollection""#);
    if !is_wgs84(&written) {
        // Not WGS 84 longitude / latitude: the (legacy) crs member says which system.
        let name = written.trim();
        let name = if name.chars().all(|c| c.is_ascii_digit()) {
            format!("urn:ogc:def:crs:EPSG::{name}")
        } else if let Some(code) = name
            .strip_prefix("EPSG:")
            .or_else(|| name.strip_prefix("epsg:"))
        {
            format!("urn:ogc:def:crs:EPSG::{code}")
        } else {
            name.to_string()
        };
        let _ = write!(
            out,
            r#","crs":{{"type":"name","properties":{{"name":{}}}}}"#,
            esc(&name)
        );
    }
    out.push_str(",\"features\":[\n");
    out.push_str(&features.join(",\n"));
    out.push_str("\n]}\n");
    Ok((out, features.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Prim;

    fn prim(shape: Shape) -> Prim {
        Prim {
            shape,
            layer: 0,
            color: 0xFF0000,
            entity: 0x1A,
            source: 0,
            bbox: [0.0; 4],
            dashing: None,
            alpha: 255,
        }
    }

    fn opts(source: &str, wgs: bool) -> GeoOptions {
        GeoOptions {
            source: source.into(),
            target: wgs.then(|| "EPSG:4326".to_string()),
            scale: 1.0,
            polygons: true,
            layer_names: vec!["Roads".into()],
            layer_visible: vec![true],
            type_of: Box::new(|_| "LWPOLYLINE".into()),
        }
    }

    #[test]
    fn utm_to_longitude_latitude() {
        // The centre of UTM zone 39N (lon 51 E) at the equator.
        let p = prim(Shape::Point([500_000.0, 0.0]));
        let (s, n) = write(&[&p], &opts("EPSG:32639", true)).unwrap();
        assert_eq!(n, 1);
        assert!(
            s.contains(r#""coordinates":[51.00000000,0.00000000]"#),
            "{s}"
        );
        assert!(!s.contains("crs"));
    }

    #[test]
    fn kept_in_the_drawing_system_names_it() {
        let p = prim(Shape::Poly {
            pts: vec![[0.0, 0.0], [10.0, 0.0], [10.0, 5.0]],
            closed: false,
        });
        let (s, _) = write(&[&p], &opts("32639", false)).unwrap();
        assert!(s.contains("urn:ogc:def:crs:EPSG::32639"), "{s}");
        assert!(s.contains(r#""type":"LineString""#));
        assert!(s.contains(r#""layer":"Roads""#));
    }

    #[test]
    fn closed_polylines_are_counter_clockwise_polygons() {
        // Clockwise as drawn.
        let p = prim(Shape::Poly {
            pts: vec![[0.0, 0.0], [0.0, 4.0], [4.0, 4.0], [4.0, 0.0]],
            closed: true,
        });
        let (s, _) = write(&[&p], &opts("EPSG:32639", false)).unwrap();
        assert!(s.contains(r#""type":"Polygon""#));
        // Starts at the point the reversal begins with, and closes.
        assert!(
            s.contains("[4.000,0.000],[4.000,4.000],[0.000,4.000],[0.000,0.000],[4.000,0.000]"),
            "{s}"
        );
    }

    #[test]
    fn another_output_system() {
        // The point on the central meridian of zone 39 (51 E), written in
        // zone 40 (central meridian 57 E): about 6 degrees west of it.
        let p = prim(Shape::Point([500_000.0, 0.0]));
        let mut o = opts("EPSG:32639", false);
        o.target = Some("EPSG:32640".into());
        let (s, _) = write(&[&p], &o).unwrap();
        assert!(s.contains("urn:ogc:def:crs:EPSG::32640"), "{s}");
        let c = s.split("\"coordinates\":[").nth(1).unwrap();
        let x: f64 = c.split(',').next().unwrap().parse().unwrap();
        assert!((x - (500_000.0 - 6.0 * 111_320.0)).abs() < 3_000.0, "{x}");
    }

    #[test]
    fn a_bad_system_says_so() {
        assert!(parse_crs("").is_err());
        assert!(parse_crs("EPSG:99999999").is_err());
        assert!(parse_crs("32639").is_ok());
    }
}
