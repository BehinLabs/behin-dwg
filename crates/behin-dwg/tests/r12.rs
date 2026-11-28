//! R11/R12 (`AC1009`) DWG files. The fixture was written by ODA's R12 writer
//! from a DXF with one entity per optional field, so each value below is the
//! one the DXF held.

use std::collections::BTreeMap;

use behin_dwg::dxf::tags::{Tag, Value};

fn tags() -> Vec<Tag> {
    let data = include_bytes!("data/r12_entities.dwg");
    assert!(behin_dwg::r12::is_r12(data));
    behin_dwg::r12::to_tags(data).unwrap()
}

/// The groups of every entity of `kind`, as `code -> values`.
fn entities(kind: &str) -> Vec<BTreeMap<i16, Vec<Value>>> {
    let tags = tags();
    let start = tags.iter().position(|t| t.is(2, "ENTITIES")).unwrap();
    let mut out: Vec<BTreeMap<i16, Vec<Value>>> = Vec::new();
    let mut current: Option<BTreeMap<i16, Vec<Value>>> = None;
    for t in &tags[start..] {
        if t.code == 0 {
            out.extend(current.take());
            if t.value.as_str() == Some(kind) {
                current = Some(BTreeMap::new());
            }
        } else if let Some(c) = &mut current {
            c.entry(t.code).or_default().push(t.value.clone());
        }
    }
    out.extend(current);
    out
}

fn real(e: &BTreeMap<i16, Vec<Value>>, code: i16) -> f64 {
    e[&code][0].as_f64().unwrap()
}

#[test]
fn the_file_opens_as_a_drawing() {
    let d = behin_dwg::Drawing::from_bytes(include_bytes!("data/r12_entities.dwg")).unwrap();
    assert!(d.entities().count() > 40);
}

#[test]
fn lines_circles_and_arcs() {
    let lines = entities("LINE");
    assert_eq!(lines.len(), 3);
    // Both ends at Z 5, stored as 3D points.
    assert_eq!(real(&lines[0], 30), 5.0);
    assert_eq!(real(&lines[0], 31), 5.0);
    // Zero Z is stored flat.
    assert_eq!(real(&lines[2], 30), 0.0);
    // An extruded circle: the elevation is the centre's Z.
    let circles = entities("CIRCLE");
    assert_eq!(real(&circles[1], 30), 4.0);
    assert_eq!(real(&circles[1], 40), 3.0);
    let arc = &entities("ARC")[0];
    assert!((real(arc, 51) - 90.0).abs() < 1e-9);
}

#[test]
fn text_with_its_options() {
    let text = entities("TEXT");
    let by_value = |v: &str| {
        text.iter()
            .find(|e| e[&1][0].as_str() == Some(v))
            .unwrap_or_else(|| panic!("no TEXT {v}"))
    };
    assert!((real(by_value("rot"), 50) - 30.0).abs() < 1e-9);
    assert_eq!(real(by_value("wf"), 41), 0.5);
    assert!((real(by_value("obl"), 51) - 12.0).abs() < 1e-9);
    assert_eq!(by_value("sty")[&7][0].as_str(), Some("ITAL"));
    assert_eq!(real(by_value("ha"), 11), 3.0);
}

#[test]
fn inserts_resolve_their_blocks_and_scales() {
    let ins = entities("INSERT");
    assert_eq!(ins[0][&2][0].as_str(), Some("B1"));
    assert_eq!(real(&ins[2], 41), 2.0);
    assert_eq!(real(&ins[2], 42), 3.0);
    assert!((real(&ins[3], 50) - 45.0).abs() < 1e-9);
    // The second block, placed at Z 7 through the elevation.
    let b2 = ins
        .iter()
        .find(|e| e[&2][0].as_str() == Some("B2"))
        .unwrap();
    assert_eq!(real(b2, 30), 7.0);
}

#[test]
fn polylines_keep_vertices_widths_and_bulges() {
    let v = entities("VERTEX");
    assert_eq!(v.len(), 8);
    let bulged = v.iter().find(|e| e.contains_key(&42)).unwrap();
    assert_eq!(real(bulged, 42), 0.5);
    let polys = entities("POLYLINE");
    assert_eq!(polys.len(), 3);
    assert_eq!(polys[0][&70][0].as_i64(), Some(1));
}

#[test]
fn blocks_have_their_names_and_base_points() {
    let tags = tags();
    let b1 = tags.iter().position(|t| t.is(2, "B1")).unwrap();
    let after = &tags[b1..b1 + 12];
    let x = after.iter().find(|t| t.code == 10).unwrap();
    assert_eq!(x.value.as_f64(), Some(1.0));
    let z = after.iter().find(|t| t.code == 30).unwrap();
    assert_eq!(z.value.as_f64(), Some(3.0));
}
