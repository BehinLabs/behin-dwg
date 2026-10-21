//! DXF files of R11 and R12 (`AC1006`, `AC1009`) have no handles, no block
//! record table and no `*Model_Space` block: model space is the ENTITIES
//! section. [`upgrade`] adds what the reader expects of R13 and later, so the
//! rest of the conversion treats the file like any other.

use std::collections::HashMap;

use super::tags::{Tag, Value};

/// Whether `$ACADVER` names a version before R13.
pub fn is_legacy(acadver: &str) -> bool {
    matches!(
        acadver.trim(),
        "AC1006" | "AC1009" | "AC1004" | "AC1003" | "AC1002"
    )
}

/// Make the sections of a legacy DXF look like R2000's: version string, a
/// BLOCK_RECORD table, and the two space blocks.
pub fn upgrade(sections: &mut HashMap<String, Vec<Tag>>) {
    if let Some(h) = sections.get_mut("HEADER") {
        for i in 1..h.len() {
            if h[i - 1].is(9, "$ACADVER") {
                h[i].value = Value::Str("AC1015".into());
            }
        }
    }
    let blocks = sections.entry("BLOCKS".into()).or_default();
    let mut names: Vec<String> = Vec::new();
    for (i, t) in blocks.iter().enumerate() {
        if t.is(0, "BLOCK")
            && let Some(n) = blocks[i + 1..]
                .iter()
                .take_while(|x| x.code != 0)
                .find(|x| x.code == 2)
                .and_then(|x| x.value.as_str())
        {
            names.push(n.to_string());
        }
    }
    let mut head = Vec::new();
    for space in ["*Model_Space", "*Paper_Space"] {
        if !names.iter().any(|n| n.eq_ignore_ascii_case(space)) {
            names.insert(0, space.into());
            head.extend([
                Tag::str(0, "BLOCK"),
                Tag::str(8, "0"),
                Tag::str(2, space),
                Tag::new(70, Value::Short(0)),
                Tag::new(10, Value::Real(0.0)),
                Tag::new(20, Value::Real(0.0)),
                Tag::new(30, Value::Real(0.0)),
                Tag::str(3, space),
                Tag::str(0, "ENDBLK"),
                Tag::str(8, "0"),
            ]);
        }
    }
    blocks.splice(0..0, head);
    // Handles for what has to be linked: the layouts and the dictionaries.
    let max = sections
        .values()
        .flatten()
        .filter(|t| t.code == 5 || t.code == 105)
        .filter_map(|t| t.value.as_handle())
        .max()
        .unwrap_or(0);
    let mut next = max.max(0xff) + 1;
    let mut new_handle = || {
        let h = next;
        next += 1;
        h
    };
    let h_root = new_handle();
    let h_group = new_handle();
    let h_layouts = new_handle();
    let h_mline = new_handle();
    let h_plot = new_handle();
    let h_styles = new_handle();
    let h_normal = new_handle();
    let h_mline_std = new_handle();
    let h_model_layout = new_handle();
    let h_paper_layout = new_handle();
    let h_model_rec = new_handle();
    let h_paper_rec = new_handle();

    // The tables every drawing of R13 and later has, when the file has none:
    // the active viewport, the registered application and the dimension style.
    let extents = {
        let h = sections.get("HEADER").map(Vec::as_slice).unwrap_or(&[]);
        let point = |name: &str| {
            let i = h.iter().position(|t| t.is(9, name))?;
            let x = h.get(i + 1)?.value.as_f64()?;
            let y = h.get(i + 2)?.value.as_f64()?;
            Some((x, y))
        };
        point("$EXTMIN").zip(point("$EXTMAX"))
    };
    let tables = sections.entry("TABLES".into()).or_default();
    let has = |tables: &[Tag], name: &str| tables.iter().any(|t| t.is(2, name));
    let real = |c: i16, v: f64| Tag::new(c, Value::Real(v));
    let int = |c: i16, v: i16| Tag::new(c, Value::Short(v));
    let table = |tables: &mut Vec<Tag>, name: &str, records: Vec<Tag>, count: i16| {
        if has(tables, name) {
            return;
        }
        tables.extend([Tag::str(0, "TABLE"), Tag::str(2, name), int(70, count)]);
        tables.extend(records);
        tables.push(Tag::str(0, "ENDTAB"));
    };
    let (cx, cy, size) = extents.map_or((0.0, 0.0, 100.0), |((x0, y0), (x1, y1))| {
        let size = (y1 - y0).max((x1 - x0) * 0.75);
        (
            (x0 + x1) / 2.0,
            (y0 + y1) / 2.0,
            if size > 0.0 { size * 1.1 } else { 100.0 },
        )
    });
    table(
        tables,
        "VPORT",
        vec![
            Tag::str(0, "VPORT"),
            Tag::str(2, "*ACTIVE"),
            int(70, 0),
            real(10, 0.0),
            real(20, 0.0),
            real(11, 1.0),
            real(21, 1.0),
            real(12, cx),
            real(22, cy),
            real(13, 0.0),
            real(23, 0.0),
            real(14, 0.5),
            real(24, 0.5),
            real(15, 0.0),
            real(25, 0.0),
            real(16, 0.0),
            real(26, 0.0),
            real(36, 1.0),
            real(17, 0.0),
            real(27, 0.0),
            real(37, 0.0),
            real(40, size),
            real(41, 1.0),
            real(42, 50.0),
            real(43, 0.0),
            real(44, 0.0),
            real(50, 0.0),
            real(51, 0.0),
            int(71, 0),
            int(72, 100),
            int(73, 1),
            int(74, 3),
            int(75, 0),
            int(76, 0),
            int(77, 0),
            int(78, 0),
        ],
        1,
    );
    table(tables, "VIEW", vec![], 0);
    table(tables, "UCS", vec![], 0);
    table(
        tables,
        "APPID",
        vec![Tag::str(0, "APPID"), Tag::str(2, "ACAD"), int(70, 0)],
        1,
    );
    table(
        tables,
        "DIMSTYLE",
        vec![Tag::str(0, "DIMSTYLE"), Tag::str(2, "STANDARD"), int(70, 0)],
        1,
    );
    if !tables.iter().any(|t| t.is(2, "BLOCK_RECORD")) {
        tables.extend([
            Tag::str(0, "TABLE"),
            Tag::str(2, "BLOCK_RECORD"),
            Tag::new(70, Value::Short(names.len() as i16)),
        ]);
        for n in names {
            tables.extend([Tag::str(0, "BLOCK_RECORD")]);
            // The space records are linked to their layouts.
            let (rec, layout) = match n.to_ascii_lowercase().as_str() {
                "*model_space" => (Some(h_model_rec), h_model_layout),
                "*paper_space" => (Some(h_paper_rec), h_paper_layout),
                _ => (None, 0),
            };
            if let Some(h) = rec {
                tables.push(Tag::new(5, Value::Handle(h)));
            }
            tables.extend([Tag::str(2, n), Tag::new(70, Value::Short(0))]);
            if layout != 0 {
                tables.push(Tag::new(340, Value::Handle(layout)));
            }
        }
        tables.push(Tag::str(0, "ENDTAB"));
    }

    // The objects section: the named objects dictionary and what every
    // drawing of R13 and later has in it.
    let objects = sections.entry("OBJECTS".into()).or_default();
    if objects.iter().any(|t| t.is(0, "DICTIONARY")) {
        return;
    }
    let handle = |c: i16, h: u64| Tag::new(c, Value::Handle(h));
    let dict = |h: u64, owner: u64, entries: &[(&str, u64)]| {
        let mut v = vec![
            Tag::str(0, "DICTIONARY"),
            handle(5, h),
            handle(330, owner),
            Tag::str(100, "AcDbDictionary"),
            Tag::new(281, Value::Short(1)),
        ];
        for (k, e) in entries {
            v.push(Tag::str(3, *k));
            v.push(handle(350, *e));
        }
        v
    };
    let layout = |h: u64, name: &str, flags: i16, order: i16, record: u64| {
        let mut v = vec![
            Tag::str(0, "LAYOUT"),
            handle(5, h),
            handle(330, h_layouts),
            Tag::str(100, "AcDbPlotSettings"),
            Tag::str(1, ""),
            Tag::str(2, "none_device"),
            Tag::str(4, ""),
            Tag::str(6, ""),
        ];
        for c in 40..=49 {
            v.push(real(c, 0.0));
        }
        v.extend([
            real(140, 0.0),
            real(141, 0.0),
            real(142, 1.0),
            real(143, 1.0),
            int(70, 0),
            int(72, 0),
            int(73, 0),
            int(74, 0),
            Tag::str(7, ""),
            int(75, 0),
            real(147, 1.0),
            real(148, 0.0),
            real(149, 0.0),
            Tag::str(100, "AcDbLayout"),
            Tag::str(1, name),
            int(70, flags),
            int(71, order),
            real(10, 0.0),
            real(20, 0.0),
            real(11, 12.0),
            real(21, 9.0),
            real(12, 0.0),
            real(22, 0.0),
            real(32, 0.0),
            real(14, 1e20),
            real(24, 1e20),
            real(34, 1e20),
            real(15, -1e20),
            real(25, -1e20),
            real(35, -1e20),
            real(146, 0.0),
            real(13, 0.0),
            real(23, 0.0),
            real(33, 0.0),
            real(16, 1.0),
            real(26, 0.0),
            real(36, 0.0),
            real(17, 0.0),
            real(27, 1.0),
            real(37, 0.0),
            int(76, 0),
            handle(330, record),
        ]);
        v
    };
    objects.extend(dict(
        h_root,
        0,
        &[
            ("ACAD_GROUP", h_group),
            ("ACAD_LAYOUT", h_layouts),
            ("ACAD_MLINESTYLE", h_mline),
            ("ACAD_PLOTSETTINGS", h_plot),
            ("ACAD_PLOTSTYLENAME", h_styles),
        ],
    ));
    objects.extend(dict(h_group, h_root, &[]));
    objects.extend(dict(
        h_layouts,
        h_root,
        &[("Layout1", h_paper_layout), ("Model", h_model_layout)],
    ));
    objects.extend(dict(h_mline, h_root, &[("Standard", h_mline_std)]));
    objects.extend(dict(h_plot, h_root, &[]));
    objects.extend([
        Tag::str(0, "ACDBDICTIONARYWDFLT"),
        handle(5, h_styles),
        handle(330, h_root),
        Tag::str(100, "AcDbDictionary"),
        Tag::new(281, Value::Short(1)),
        Tag::str(3, "Normal"),
        handle(350, h_normal),
        Tag::str(100, "AcDbDictionaryWithDefault"),
        handle(340, h_normal),
        Tag::str(0, "ACDBPLACEHOLDER"),
        handle(5, h_normal),
        handle(330, h_styles),
    ]);
    objects.extend([
        Tag::str(0, "MLINESTYLE"),
        handle(5, h_mline_std),
        handle(330, h_mline),
        Tag::str(100, "AcDbMlineStyle"),
        Tag::str(2, "Standard"),
        int(70, 0),
        Tag::str(3, ""),
        int(62, 256),
        real(51, 90.0),
        real(52, 90.0),
        int(71, 2),
        real(49, 0.5),
        int(62, 256),
        Tag::str(6, "BYLAYER"),
        real(49, -0.5),
        int(62, 256),
        Tag::str(6, "BYLAYER"),
    ]);
    objects.extend(layout(h_paper_layout, "Layout1", 1, 1, h_paper_rec));
    objects.extend(layout(h_model_layout, "Model", 1, 0, h_model_rec));
}
