//! DXF files of R11 and R12 (`AC1006`, `AC1009`) have no handles, no block
//! record table and no `*Model_Space` block: model space is the ENTITIES
//! section. [`upgrade`] adds what the reader expects of R13 and later, so the
//! rest of the conversion treats the file like any other.

use std::collections::HashMap;

use super::tags::{Tag, Value};

/// Whether `$ACADVER` names a version before R13.
pub fn is_legacy(acadver: &str) -> bool {
    matches!(acadver.trim(), "AC1006" | "AC1009" | "AC1004" | "AC1003" | "AC1002")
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
    let tables = sections.entry("TABLES".into()).or_default();
    if !tables.iter().any(|t| t.is(2, "BLOCK_RECORD")) {
        tables.extend([
            Tag::str(0, "TABLE"),
            Tag::str(2, "BLOCK_RECORD"),
            Tag::new(70, Value::Short(names.len() as i16)),
        ]);
        for n in names {
            tables.extend([
                Tag::str(0, "BLOCK_RECORD"),
                Tag::str(2, n),
                Tag::new(70, Value::Short(0)),
            ]);
        }
        tables.push(Tag::str(0, "ENDTAB"));
    }
}
