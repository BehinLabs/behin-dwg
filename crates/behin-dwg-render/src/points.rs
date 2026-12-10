//! Survey points read from a layout: POINT entities and the block references
//! survey software draws for a point (an INSERT whose ATTRIBs carry the point
//! number, elevation, code and description). Used by the Android survey tools
//! for point attributes, search and the CSV export.
//!
//! Civil 3D COGO points are proxy entities (ACAD_PROXY_ENTITY) whose data is
//! not decoded; what a drawing exports as a block with attributes is read.

use behin_dwg::objects::{Common, ObjectData};
use rayon::prelude::*;

use crate::scene::Document;

/// What a point was read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointKind {
    /// A POINT entity.
    Point,
    /// An INSERT (the point is its insertion point).
    Block,
}

/// A survey point, in drawing units.
#[derive(Debug, Clone, PartialEq)]
pub struct SurveyPoint {
    /// Handle of the POINT or INSERT entity.
    pub handle: u64,
    /// Whether this is a POINT or an INSERT.
    pub kind: PointKind,
    /// X (easting) in drawing units.
    pub x: f64,
    /// Y (northing) in drawing units.
    pub y: f64,
    /// `None` when the drawing gives no height (a flat point, Z = 0).
    pub z: Option<f64>,
    /// Point number (empty when there is none).
    pub number: String,
    /// Point code (empty when there is none).
    pub code: String,
    /// Description (empty when there is none).
    pub description: String,
    /// The block's name for a [`PointKind::Block`], else empty.
    pub block: String,
    /// Name of the layer.
    pub layer: String,
    /// Index into the document's layers (`None`: unresolved).
    pub layer_index: Option<usize>,
    /// Every attribute as `(tag, value)`, in file order.
    pub attributes: Vec<(String, String)>,
}

const NUMBER_TAGS: &[&str] = &[
    "POINT",
    "POINTNO",
    "POINTNUM",
    "POINTNUMBER",
    "POINT_NO",
    "POINT_NUM",
    "POINT_NUMBER",
    "PT",
    "PTNO",
    "PTNUM",
    "PT_NO",
    "PT_NUM",
    "PNT",
    "PNTNO",
    "PNO",
    "NO",
    "NUM",
    "NUMBER",
    "ID",
    "NAME",
    "PTID",
];
const ELEVATION_TAGS: &[&str] = &[
    "ELEV",
    "ELEVATION",
    "Z",
    "HEIGHT",
    "H",
    "LEVEL",
    "RL",
    "ALT",
    "ALTITUDE",
    "ZVALUE",
];
const CODE_TAGS: &[&str] = &[
    "CODE",
    "FEATURE",
    "FEATURECODE",
    "FC",
    "TYPE",
    "RAWDESC",
    "CD",
];
const DESC_TAGS: &[&str] = &[
    "DESC",
    "DESCRIPTION",
    "FULLDESC",
    "NOTE",
    "NOTES",
    "REMARK",
    "REMARKS",
    "COMMENT",
    "TEXT",
    "LABEL",
];

/// A tag compared loosely: upper case, without spaces, dots, dashes and
/// underscores (`Point No.` and `POINT_NO` both read as number tags).
fn key(tag: &str) -> String {
    tag.chars()
        .filter(|c| !matches!(c, ' ' | '.' | '-' | '_'))
        .flat_map(char::to_uppercase)
        .collect()
}

/// The trimmed value of the first of `tags` among `attrs` with a value;
/// `keys` are the attributes' tags as [`key`] gives them.
fn find(attrs: &[(String, String)], keys: &[String], tags: &[&str]) -> Option<String> {
    for t in tags {
        let mut with_value = attrs
            .iter()
            .zip(keys)
            .filter(|(_, k)| k.chars().eq(t.chars().filter(|&c| c != '_')));
        if let Some(((_, v), _)) = with_value.find(|((_, v), _)| !v.trim().is_empty()) {
            return Some(v.trim().to_string());
        }
    }
    None
}

/// A decimal in an attribute (`123.4`, `123,4` and `+12.5 m` read; `n/a` does not).
fn number(s: &str) -> Option<f64> {
    let s = s.trim().replace(',', ".");
    let end = s
        .char_indices()
        .take_while(|&(i, c)| c.is_ascii_digit() || c == '.' || (i == 0 && matches!(c, '+' | '-')))
        .last()
        .map(|(i, c)| i + c.len_utf8())?;
    s[..end].parse::<f64>().ok().filter(|v| v.is_finite())
}

/// The survey points of `layout`, in file order. Blocks without attributes
/// are not points; a POINT has no number unless the file gives one in an
/// extended attribute that is not read here.
pub fn survey_points(doc: &Document, layout: usize) -> Vec<SurveyPoint> {
    let Some(l) = doc.layouts.get(layout) else {
        return Vec::new();
    };
    // Points are read independently of each other: in parallel, in order.
    let handles: Vec<u64> = doc.children_of(l.block).map(|o| o.handle.value).collect();
    handles
        .par_iter()
        .filter_map(|&h| point_of(doc, h))
        .collect()
}

/// The point `handle` is, when it is one.
pub fn point_of(doc: &Document, handle: u64) -> Option<SurveyPoint> {
    let o = doc.object(handle)?;
    let Common::Entity(e) = &o.common else {
        return None;
    };
    let layer_index = doc.layer_index(e, handle);
    let layer = layer_index
        .and_then(|i| doc.layers.get(i))
        .map(|l| l.name.clone())
        .unwrap_or_default();
    let flat = |z: f64| (z != 0.0).then_some(z);
    match &o.data {
        ObjectData::Point(p) => Some(SurveyPoint {
            handle,
            kind: PointKind::Point,
            x: p.position.x,
            y: p.position.y,
            z: flat(p.position.z),
            number: String::new(),
            code: String::new(),
            description: String::new(),
            block: String::new(),
            layer,
            layer_index,
            attributes: Vec::new(),
        }),
        ObjectData::Insert(i) => {
            let attributes: Vec<(String, String)> = doc
                .children_of(handle)
                .filter_map(|a| match &a.data {
                    ObjectData::Attrib(at) => Some((at.tag.clone(), at.text.value.clone())),
                    _ => None,
                })
                .collect();
            if attributes.is_empty() {
                return None;
            }
            let keys: Vec<String> = attributes.iter().map(|(k, _)| key(k)).collect();
            let find = |tags| find(&attributes, &keys, tags);
            let z = find(ELEVATION_TAGS)
                .and_then(|s| number(&s))
                .or_else(|| flat(i.insertion.z));
            Some(SurveyPoint {
                handle,
                kind: PointKind::Block,
                x: i.insertion.x,
                y: i.insertion.y,
                z,
                number: find(NUMBER_TAGS).unwrap_or_default(),
                code: find(CODE_TAGS).unwrap_or_default(),
                description: find(DESC_TAGS).unwrap_or_default(),
                block: doc.table_name(i.block_header, handle).unwrap_or_default(),
                layer,
                layer_index,
                attributes,
            })
        }
        _ => None,
    }
}

/// Whether `p` matches `query` (case-insensitive substring of its number,
/// code, description, block name, layer or any attribute value). An empty query
/// matches nothing.
pub fn matches(p: &SurveyPoint, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return false;
    }
    let has = |s: &str| s.to_lowercase().contains(&q);
    has(&p.number)
        || has(&p.code)
        || has(&p.description)
        || has(&p.block)
        || has(&p.layer)
        || p.attributes.iter().any(|(_, v)| has(v))
}

/// The columns a point file is written in (the letters of the usual names:
/// Point number, Northing, Easting, Z elevation, Description).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnOrder {
    /// P, N, E, Z, D.
    Pnezd,
    /// P, E, N, Z, D.
    Penzd,
    /// P, N, E, Z, code, D, block, layer.
    Full,
}

/// How [`points_csv`] writes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CsvOptions {
    /// Which columns are written, and in what order.
    pub order: ColumnOrder,
    /// Separator between columns.
    pub delimiter: char,
    /// Decimals of a coordinate.
    pub decimals: usize,
    /// Display units per drawing unit (1 for none).
    pub scale: f64,
    /// Write a first row naming the columns.
    pub header: bool,
}

impl Default for CsvOptions {
    fn default() -> Self {
        CsvOptions {
            order: ColumnOrder::Pnezd,
            delimiter: ',',
            decimals: 3,
            scale: 1.0,
            header: false,
        }
    }
}

/// A field, quoted when it holds the delimiter, a quote or a line break.
fn field(s: &str, delimiter: char) -> String {
    if s.contains([delimiter, '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// A coordinate with `decimals` places; `-0.000` is written `0.000`.
fn coordinate(v: f64, o: &CsvOptions) -> String {
    let v = v * o.scale;
    let text = format!("{v:.*}", o.decimals);
    match text.strip_prefix('-') {
        Some(rest) if rest.chars().all(|c| c == '0' || c == '.') => rest.to_string(),
        _ => text,
    }
}

/// `points` as delimited text, one line per point, in the order given. A
/// point without a number is numbered by its position (1-based) so a file
/// always imports; one without a height has an empty Z. The description is
/// the point's description, else its code, else (for a bare POINT) its layer.
/// Northing and Easting are the drawing's Y and X (see [`points_csv_on`]).
pub fn points_csv(points: &[SurveyPoint], o: &CsvOptions) -> String {
    points_csv_on(points, o, None)
}

/// [`points_csv`] with Northing, Easting and Elevation on `georef`'s grid
/// when it moves, turns or scales the drawing onto one (as the ID Point
/// shows them); `o.scale` is then display units per grid unit.
pub fn points_csv_on(
    points: &[SurveyPoint],
    o: &CsvOptions,
    georef: Option<&crate::survey::Georef>,
) -> String {
    let georef = georef.filter(|g| !g.is_identity());
    let d = o.delimiter;
    let mut out = String::new();
    let mut line = |cols: Vec<String>| {
        out.push_str(&cols.join(&d.to_string()));
        out.push('\n');
    };
    if o.header {
        let names: &[&str] = match o.order {
            ColumnOrder::Pnezd => &["Point", "Northing", "Easting", "Elevation", "Description"],
            ColumnOrder::Penzd => &["Point", "Easting", "Northing", "Elevation", "Description"],
            ColumnOrder::Full => &[
                "Point",
                "Northing",
                "Easting",
                "Elevation",
                "Code",
                "Description",
                "Block",
                "Layer",
            ],
        };
        line(names.iter().map(|s| s.to_string()).collect());
    }
    for (i, p) in points.iter().enumerate() {
        let number = if p.number.is_empty() {
            (i + 1).to_string()
        } else {
            field(&p.number, d)
        };
        let ([x, y], z) = match georef {
            Some(g) => (g.grid([p.x, p.y]), p.z.map(|z| z * g.grid_scale())),
            None => ([p.x, p.y], p.z),
        };
        let (n, e) = (coordinate(y, o), coordinate(x, o));
        let z = z.map(|z| coordinate(z, o)).unwrap_or_default();
        // A bare POINT has only its layer to say what it is (surveyors layer by feature).
        let desc = [&p.description, &p.code]
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or(if p.kind == PointKind::Point {
                &p.layer
            } else {
                &p.description
            });
        line(match o.order {
            ColumnOrder::Pnezd => vec![number, n, e, z, field(desc, d)],
            ColumnOrder::Penzd => vec![number, e, n, z, field(desc, d)],
            ColumnOrder::Full => vec![
                number,
                n,
                e,
                z,
                field(&p.code, d),
                field(&p.description, d),
                field(&p.block, d),
                field(&p.layer, d),
            ],
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(entities: &str) -> Document {
        let text = format!(
            "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n0\nENDSEC\n\
             0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nBLOCK_RECORD\n5\n1\n100\nAcDbSymbolTable\n70\n1\n\
             0\nBLOCK_RECORD\n5\n81\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n2\n*Model_Space\n\
             0\nBLOCK_RECORD\n5\n80\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n2\nSVPT\n\
             0\nENDTAB\n0\nENDSEC\n\
             0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n5\n90\n330\n80\n8\n0\n2\nSVPT\n70\n2\n10\n0\n20\n0\n30\n0\n\
             0\nENDBLK\n5\n91\n8\n0\n0\nENDSEC\n\
             0\nSECTION\n2\nENTITIES\n{entities}0\nENDSEC\n0\nEOF\n"
        );
        let path = std::env::temp_dir().join(format!(
            "behin-dwg-render-points-{}-{:x}.dxf",
            std::process::id(),
            text.len() ^ (entities.as_ptr() as usize)
        ));
        std::fs::write(&path, text).unwrap();
        let d = Document::open(&path, &[], None).unwrap();
        let _ = std::fs::remove_file(&path);
        d
    }

    fn point(h: u32, x: f64, y: f64, z: f64) -> String {
        format!("0\nPOINT\n5\n{h:X}\n8\n0\n10\n{x}\n20\n{y}\n30\n{z}\n")
    }

    fn survey_block(h: u32, x: f64, y: f64, attrs: &[(&str, &str)]) -> String {
        let mut s = format!("0\nINSERT\n5\n{h:X}\n8\n0\n2\nSVPT\n10\n{x}\n20\n{y}\n30\n0\n66\n1\n");
        for (i, (tag, val)) in attrs.iter().enumerate() {
            s += &format!(
                "0\nATTRIB\n5\n{:X}\n8\n0\n10\n{x}\n20\n{y}\n30\n0\n40\n1\n1\n{val}\n2\n{tag}\n70\n0\n",
                h + 1 + i as u32
            );
        }
        s + "0\nSEQEND\n"
    }

    #[test]
    fn a_point_entity_is_a_point_without_attributes() {
        let d = doc(&point(0x100, 10.0, 20.0, 5.5));
        let pts = survey_points(&d, 0);
        assert_eq!(pts.len(), 1);
        let p = &pts[0];
        assert_eq!((p.x, p.y, p.z), (10.0, 20.0, Some(5.5)));
        assert_eq!(p.kind, PointKind::Point);
        assert!(p.number.is_empty() && p.attributes.is_empty());
    }

    #[test]
    fn a_flat_point_has_no_height() {
        let d = doc(&point(0x100, 1.0, 2.0, 0.0));
        assert_eq!(survey_points(&d, 0)[0].z, None);
    }

    #[test]
    fn a_block_with_attributes_reads_number_elevation_code_and_description() {
        let d = doc(&survey_block(
            0x200,
            100.0,
            200.0,
            &[
                ("POINT_NO", "A-17"),
                ("ELEV", "123,45"),
                ("CODE", "TREE"),
                ("DESC", "Oak, 40 cm"),
            ],
        ));
        let pts = survey_points(&d, 0);
        assert_eq!(pts.len(), 1);
        let p = &pts[0];
        assert_eq!(p.kind, PointKind::Block);
        assert_eq!(p.block, "SVPT");
        assert_eq!(
            (p.number.as_str(), p.code.as_str(), p.description.as_str()),
            ("A-17", "TREE", "Oak, 40 cm")
        );
        assert_eq!(p.z, Some(123.45));
        assert_eq!(p.attributes.len(), 4);
    }

    #[test]
    fn tags_match_loosely_and_elevation_falls_back_to_the_insertion() {
        let d = doc(&survey_block(
            0x300,
            1.0,
            2.0,
            &[("Point No.", "7"), ("Ele", "x")],
        ));
        let p = &survey_points(&d, 0)[0];
        assert_eq!(p.number, "7");
        assert_eq!(p.z, None);
    }

    /// Tags are found as they were when each was normalised per tag
    /// compared: the first attribute with a value under the first tag of
    /// the list that has one.
    #[test]
    fn tags_are_found_as_compared_one_by_one() {
        fn before(attrs: &[(String, String)], tags: &[&str]) -> Option<String> {
            let key = |tag: &str| -> String {
                tag.chars()
                    .filter(|c| !matches!(c, ' ' | '.' | '-'))
                    .flat_map(char::to_uppercase)
                    .collect()
            };
            tags.iter().find_map(|t| {
                attrs
                    .iter()
                    .find(|(k, v)| {
                        key(k).replace('_', "") == t.replace('_', "") && !v.trim().is_empty()
                    })
                    .map(|(_, v)| v.trim().to_string())
            })
        }
        let sets: [&[(&str, &str)]; 5] = [
            &[("Point No.", "7"), ("Ele", "x"), ("elev", " 12.5 ")],
            &[("PT_NO", "  "), ("pt-no", "8"), ("Point_Number", "9")],
            &[("desc", ""), ("Remarks", "kerb"), ("D.E.S.C", "tree")],
            &[("straße", "a"), ("Z_Value", "3"), ("_C_O_D_E_", "TR")],
            &[("NAME", "n"), ("ID", "i"), ("feature code", "fc")],
        ];
        for set in sets {
            let attrs: Vec<(String, String)> = set
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            let keys: Vec<String> = attrs.iter().map(|(k, _)| key(k)).collect();
            for tags in [
                NUMBER_TAGS,
                ELEVATION_TAGS,
                CODE_TAGS,
                DESC_TAGS,
                &["STRASSE"],
            ] {
                assert_eq!(
                    find(&attrs, &keys, tags),
                    before(&attrs, tags),
                    "{set:?} {tags:?}"
                );
            }
        }
    }

    #[test]
    fn a_block_without_attributes_is_not_a_point() {
        let d = doc("0\nINSERT\n5\n400\n8\n0\n2\nTREE\n10\n1\n20\n2\n30\n0\n");
        assert!(survey_points(&d, 0).is_empty());
    }

    #[test]
    fn search_covers_number_code_description_and_block() {
        let d = doc(&survey_block(
            0x200,
            0.0,
            0.0,
            &[("NO", "12"), ("CODE", "MH"), ("DESC", "Manhole")],
        ));
        let p = &survey_points(&d, 0)[0];
        for q in ["12", "mh", "MANHOLE", "svpt"] {
            assert!(matches(p, q), "{q}");
        }
        assert!(!matches(p, "tree"));
        let mut q = p.clone();
        q.layer = "TOPO-ARBOL".into();
        assert!(matches(&q, "arbol"));
        assert!(!matches(p, "  "));
    }

    #[test]
    fn numbers_read_with_units_and_decimal_commas() {
        assert_eq!(number("12,5 m"), Some(12.5));
        assert_eq!(number("-3"), Some(-3.0));
        assert_eq!(number("n/a"), None);
    }

    #[test]
    fn csv_golden_pnezd() {
        let d = doc(&format!(
            "{}{}{}",
            survey_block(
                0x200,
                100.5,
                200.25,
                &[("NO", "1"), ("ELEV", "10"), ("DESC", "Oak, big")]
            ),
            point(0x300, -0.0001, 5.0, 0.0),
            survey_block(0x400, 1.0, 2.0, &[("CODE", "MH"), ("ELEV", "3.14159")]),
        ));
        let pts = survey_points(&d, 0);
        let o = CsvOptions {
            decimals: 2,
            ..Default::default()
        };
        // The bare POINT is described by its layer: 0, which the reader
        // creates for a file without a LAYER table (as AutoCAD does).
        assert_eq!(
            points_csv(&pts, &o),
            "1,200.25,100.50,10.00,\"Oak, big\"\n2,5.00,0.00,,0\n3,2.00,1.00,3.14,MH\n"
        );
    }

    #[test]
    fn csv_penzd_with_header_semicolons_and_units() {
        let d = doc(&survey_block(
            0x200,
            10.0,
            20.0,
            &[("NO", "A;1"), ("ELEV", "5")],
        ));
        let pts = survey_points(&d, 0);
        let o = CsvOptions {
            order: ColumnOrder::Penzd,
            delimiter: ';',
            decimals: 1,
            scale: 2.0,
            header: true,
        };
        assert_eq!(
            points_csv(&pts, &o),
            "Point;Easting;Northing;Elevation;Description\n\"A;1\";20.0;40.0;10.0;\n"
        );
    }

    #[test]
    fn csv_on_a_placed_drawing_writes_grid_coordinates() {
        use crate::survey::{Georef, GeorefOptions, GroundScale};
        let d = doc(&survey_block(
            0x200,
            100.0,
            200.0,
            &[("NO", "1"), ("ELEV", "5")],
        ));
        let pts = survey_points(&d, 0);
        let o = CsvOptions {
            decimals: 3,
            ..Default::default()
        };
        // A UTM drawing in millimetres with a ground factor about the origin:
        // the file has grid metres, as the ID Point shows them.
        let g = Georef::new(&GeorefOptions {
            crs: Some("32639".into()),
            unit_metres: Some(0.001),
            ground: Some(GroundScale {
                base: [0.0, 0.0],
                factor: 0.9996,
            }),
            location: None,
        })
        .unwrap();
        let [e, n] = g.grid([100.0, 200.0]);
        assert_eq!(
            points_csv_on(&pts, &o, Some(&g)),
            format!("1,{n:.3},{e:.3},0.005,\n")
        );
        assert_eq!(points_csv_on(&pts, &o, Some(&g)), "1,0.200,0.100,0.005,\n");
        // Nothing moves the drawing: its own coordinates, as before.
        let none = Georef::new(&GeorefOptions::default()).unwrap();
        assert_eq!(points_csv_on(&pts, &o, Some(&none)), points_csv(&pts, &o));
        assert_eq!(points_csv(&pts, &o), "1,200.000,100.000,5.000,\n");
    }

    #[test]
    fn a_bare_point_is_described_by_its_layer_but_a_block_is_not() {
        let mut p = survey_points(&doc(&point(0x100, 1.0, 2.0, 3.0)), 0).remove(0);
        p.layer = "TREES".into();
        let o = CsvOptions {
            decimals: 0,
            ..Default::default()
        };
        assert_eq!(points_csv(&[p.clone()], &o), "1,2,1,3,TREES\n");
        p.kind = PointKind::Block;
        assert_eq!(points_csv(&[p], &o), "1,2,1,3,\n");
    }

    #[test]
    fn csv_full_has_code_block_and_layer() {
        let d = doc(&survey_block(
            0x200,
            1.0,
            2.0,
            &[("NO", "9"), ("CODE", "TR"), ("DESC", "tree")],
        ));
        let o = CsvOptions {
            order: ColumnOrder::Full,
            decimals: 0,
            ..Default::default()
        };
        // The block is on layer 0, which the reader creates for a file
        // without a LAYER table (as AutoCAD does).
        assert_eq!(
            points_csv(&survey_points(&d, 0), &o),
            "9,2,1,,TR,tree,SVPT,0\n"
        );
    }
}
