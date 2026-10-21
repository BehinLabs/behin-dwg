//! The drawing as KML (Google Earth, QGIS, phones) or KMZ (the same, zipped):
//! one folder per layer, lines, polygons, points and text as placemarks, all in
//! WGS 84 longitude and latitude.

use crate::geojson::{GeoOptions, Out};
use crate::scene::{Prim, Shape};
use std::collections::BTreeSet;
use std::fmt::Write;

fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// KML writes a colour as `aabbggrr`.
fn kml_color(rgb: u32, alpha: u8) -> String {
    format!(
        "{alpha:02x}{:02x}{:02x}{:02x}",
        rgb & 0xFF,
        (rgb >> 8) & 0xFF,
        (rgb >> 16) & 0xFF
    )
}

fn coords(v: &[[f64; 2]]) -> String {
    v.iter()
        .map(|q| format!("{:.8},{:.8},0", q[0], q[1]))
        .collect::<Vec<_>>()
        .join(" ")
}

fn polygon(outer: &[[f64; 2]], holes: &[Vec<[f64; 2]>]) -> String {
    let mut s = String::from(
        "<Polygon><tessellate>1</tessellate><outerBoundaryIs><LinearRing><coordinates>",
    );
    s.push_str(&coords(outer));
    s.push_str("</coordinates></LinearRing></outerBoundaryIs>");
    for h in holes {
        let _ = write!(
            s,
            "<innerBoundaryIs><LinearRing><coordinates>{}</coordinates></LinearRing></innerBoundaryIs>",
            coords(h)
        );
    }
    s.push_str("</Polygon>");
    s
}

/// The KML text and the number of placemarks. The coordinates go to WGS 84
/// whatever `o.target` says.
pub fn write(prims: &[&Prim], o: &GeoOptions, name: &str) -> Result<(String, usize), String> {
    let ctx = Out::new(&GeoOptions {
        source: o.source.clone(),
        target: Some("EPSG:4326".into()),
        scale: o.scale,
        polygons: o.polygons,
        layer_names: Vec::new(),
        layer_visible: Vec::new(),
        type_of: Box::new(|_| String::new()),
    })?;
    let mut styles: BTreeSet<u32> = BTreeSet::new();
    // Placemarks per layer, in layer order.
    let mut folders: Vec<Vec<String>> = vec![Vec::new(); o.layer_names.len() + 1];
    let mut count = 0usize;
    for p in prims {
        if !o
            .layer_visible
            .get(p.layer as usize)
            .copied()
            .unwrap_or(true)
        {
            continue;
        }
        let handle = if p.source != 0 { p.source } else { p.entity };
        let ty = (o.type_of)(handle);
        let mut title = format!("{ty} {handle:X}");
        let geometry: Option<String> = match &p.shape {
            Shape::Poly { pts, closed } => {
                if *closed && o.polygons && pts.len() >= 3 {
                    ctx.ring_xy(pts, true).map(|r| polygon(&r, &[]))
                } else {
                    let mut v = pts.clone();
                    if *closed
                        && v.first() != v.last()
                        && let Some(f) = v.first().copied()
                    {
                        v.push(f);
                    }
                    ctx.line_xy(&v).map(|l| format!("<LineString><tessellate>1</tessellate><coordinates>{}</coordinates></LineString>", coords(&l)))
                }
            }
            Shape::Fill(pts) => ctx.ring_xy(pts, true).map(|r| polygon(&r, &[])),
            Shape::Point(q) => ctx.xy(*q).map(|c| {
                format!(
                    "<Point><coordinates>{:.8},{:.8},0</coordinates></Point>",
                    c[0], c[1]
                )
            }),
            Shape::Text(t) => {
                title = t.text.replace('\n', " ");
                ctx.xy(t.pos).map(|c| {
                    format!(
                        "<Point><coordinates>{:.8},{:.8},0</coordinates></Point>",
                        c[0], c[1]
                    )
                })
            }
            Shape::Hatch(h) => {
                let polys: Vec<String> = h
                    .polys
                    .iter()
                    .filter_map(|poly| {
                        if poly.outer.iter().any(|q| q[0].is_nan()) {
                            return None;
                        }
                        let outer = ctx.ring_xy(&poly.outer, true)?;
                        let holes: Vec<Vec<[f64; 2]>> = poly
                            .holes
                            .iter()
                            .filter_map(|r| ctx.ring_xy(r, false))
                            .collect();
                        Some(polygon(&outer, &holes))
                    })
                    .collect();
                match polys.len() {
                    0 => None,
                    1 => Some(polys[0].clone()),
                    _ => Some(format!("<MultiGeometry>{}</MultiGeometry>", polys.concat())),
                }
            }
            Shape::Ray { .. } => None,
        };
        let Some(g) = geometry else {
            continue;
        };
        let rgb = p.color & 0xFF_FFFF;
        styles.insert(rgb);
        let layer = o
            .layer_names
            .get(p.layer as usize)
            .map_or("", |s| s.as_str());
        let pm = format!(
            "<Placemark><name>{}</name><styleUrl>#c{rgb:06x}</styleUrl><ExtendedData><Data name=\"layer\"><value>{}</value></Data><Data name=\"handle\"><value>{handle:X}</value></Data><Data name=\"type\"><value>{}</value></Data></ExtendedData>{g}</Placemark>",
            xml(&title),
            xml(layer),
            xml(&ty)
        );
        let slot = (p.layer as usize).min(o.layer_names.len());
        folders[slot].push(pm);
        count += 1;
    }
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<kml xmlns=\"http://www.opengis.net/kml/2.2\">\n<Document>\n");
    let _ = writeln!(out, "<name>{}</name>", xml(name));
    for c in &styles {
        let _ = writeln!(
            out,
            "<Style id=\"c{c:06x}\"><LineStyle><color>{}</color><width>1.5</width></LineStyle><PolyStyle><color>{}</color></PolyStyle><IconStyle><color>{}</color><scale>0.6</scale></IconStyle><LabelStyle><color>{}</color><scale>0.8</scale></LabelStyle></Style>",
            kml_color(*c, 0xFF),
            kml_color(*c, 0x66),
            kml_color(*c, 0xFF),
            kml_color(*c, 0xFF)
        );
    }
    for (i, pms) in folders.iter().enumerate() {
        if pms.is_empty() {
            continue;
        }
        let layer = o.layer_names.get(i).map_or("(no layer)", |s| s.as_str());
        let _ = writeln!(out, "<Folder><name>{}</name>", xml(layer));
        for pm in pms {
            out.push_str(pm);
            out.push('\n');
        }
        out.push_str("</Folder>\n");
    }
    out.push_str("</Document>\n</kml>\n");
    Ok((out, count))
}

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, t) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
        *t = c;
    }
    !data.iter().fold(!0u32, |c, &b| {
        table[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8)
    })
}

/// A zip file of one deflated entry (a KMZ is a zip whose `doc.kml` is the file).
pub fn kmz(kml: &[u8]) -> Vec<u8> {
    let name = b"doc.kml";
    let comp = miniz_oxide::deflate::compress_to_vec(kml, 6);
    let crc = crc32(kml);
    let mut z: Vec<u8> = Vec::new();
    let le16 = |z: &mut Vec<u8>, v: u16| z.extend_from_slice(&v.to_le_bytes());
    let le32 = |z: &mut Vec<u8>, v: u32| z.extend_from_slice(&v.to_le_bytes());
    // Local file header.
    le32(&mut z, 0x0403_4b50);
    le16(&mut z, 20); // version needed
    le16(&mut z, 0x0800); // UTF-8 names
    le16(&mut z, 8); // deflate
    le16(&mut z, 0); // time
    le16(&mut z, 0x21); // date (1980-01-01)
    le32(&mut z, crc);
    le32(&mut z, comp.len() as u32);
    le32(&mut z, kml.len() as u32);
    le16(&mut z, name.len() as u16);
    le16(&mut z, 0);
    z.extend_from_slice(name);
    z.extend_from_slice(&comp);
    // Central directory.
    let cd = z.len() as u32;
    le32(&mut z, 0x0201_4b50);
    le16(&mut z, 20);
    le16(&mut z, 20);
    le16(&mut z, 0x0800);
    le16(&mut z, 8);
    le16(&mut z, 0);
    le16(&mut z, 0x21);
    le32(&mut z, crc);
    le32(&mut z, comp.len() as u32);
    le32(&mut z, kml.len() as u32);
    le16(&mut z, name.len() as u16);
    le16(&mut z, 0); // extra
    le16(&mut z, 0); // comment
    le16(&mut z, 0); // disk
    le16(&mut z, 0); // internal attributes
    le32(&mut z, 0); // external attributes
    le32(&mut z, 0); // local header offset
    z.extend_from_slice(name);
    let cd_len = z.len() as u32 - cd;
    // End of central directory.
    le32(&mut z, 0x0605_4b50);
    le16(&mut z, 0);
    le16(&mut z, 0);
    le16(&mut z, 1);
    le16(&mut z, 1);
    le32(&mut z, cd_len);
    le32(&mut z, cd);
    le16(&mut z, 0);
    z
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_of_a_known_string() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn a_kmz_is_a_zip_with_doc_kml() {
        let z = kmz(b"<kml/>");
        assert_eq!(&z[..4], b"PK\x03\x04");
        assert!(z.windows(7).any(|w| w == b"doc.kml"));
        assert_eq!(&z[z.len() - 22..z.len() - 18], b"PK\x05\x06");
    }

    #[test]
    fn colours_are_blue_green_red() {
        // Red (0xFF0000) is ff0000ff... as aabbggrr: opaque, b=00 g=00 r=ff.
        assert_eq!(kml_color(0xFF0000, 0xFF), "ff0000ff");
        assert_eq!(kml_color(0x0000FF, 0x66), "66ff0000");
    }
}
