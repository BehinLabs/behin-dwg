//! Table records a DXF file relies on without writing them.
//!
//! DXF names an entity's layer (group 8) and a layer's linetype (group 6)
//! instead of linking them, and many writers (browser and script libraries,
//! R12 exporters) leave layers out of the LAYER table, or write no LAYER or
//! LTYPE table at all. AutoCAD creates what is missing when it reads such a
//! file: the layers (white, Continuous) and the linetypes every drawing has
//! (ByBlock, ByLayer, Continuous). The functions here do the same before the
//! reader links names to records, so an entity keeps its layer instead of
//! falling back to layer 0 (or to no layer at all), and no layer is left
//! without a linetype, which makes a DWG that other programs refuse to read.

use std::collections::{HashMap, HashSet};

use super::tags::{Tag, Value};

/// The linetypes of every drawing, in AutoCAD's order.
const STANDARD_LINETYPES: [(&str, &str); 3] = [
    ("ByBlock", ""),
    ("ByLayer", ""),
    ("Continuous", "Solid line"),
];

/// Adds a LAYER record (white, Continuous, no flags) for every layer named
/// by an entity of the BLOCKS or ENTITIES section that the LAYER table does
/// not list, and for layer 0, which every drawing has. Names are compared
/// ignoring case, as the reader looks them up. Creates the LAYER table (and
/// the TABLES section) when there is none. Returns the names added, in the
/// order of their first use.
pub fn add_missing_layers(sections: &mut HashMap<String, Vec<Tag>>) -> Vec<String> {
    let used: Vec<String> = std::iter::once("0".to_string())
        .chain(
            ["BLOCKS", "ENTITIES"]
                .iter()
                .filter_map(|s| sections.get(*s))
                .flat_map(|tags| entity_layers(tags)),
        )
        .collect();
    add_records(sections, "LAYER", used, |name| {
        vec![
            Tag::str(0, "LAYER"),
            Tag::str(100, "AcDbSymbolTableRecord"),
            Tag::str(100, "AcDbLayerTableRecord"),
            Tag::str(2, name),
            Tag::new(70, Value::Short(0)),
            Tag::new(62, Value::Short(7)),
            Tag::str(6, "Continuous"),
        ]
    })
}

/// Adds the linetypes ByBlock, ByLayer and Continuous to the LTYPE table
/// (creating it when there is none) when it lacks them. Returns the names
/// added.
pub fn add_standard_linetypes(sections: &mut HashMap<String, Vec<Tag>>) -> Vec<String> {
    let names = STANDARD_LINETYPES
        .iter()
        .map(|(n, _)| n.to_string())
        .collect();
    add_records(sections, "LTYPE", names, |name| {
        let description = STANDARD_LINETYPES
            .iter()
            .find(|(n, _)| *n == name)
            .map_or("", |(_, d)| d);
        vec![
            Tag::str(0, "LTYPE"),
            Tag::str(100, "AcDbSymbolTableRecord"),
            Tag::str(100, "AcDbLinetypeTableRecord"),
            Tag::str(2, name),
            Tag::new(70, Value::Short(0)),
            Tag::str(3, description),
            Tag::new(72, Value::Short(65)),
            Tag::new(73, Value::Short(0)),
            Tag::new(40, Value::Real(0.0)),
        ]
    })
}

/// Appends a record made by `record` to table `table` (a record type such as
/// LAYER) for every name of `wanted` it does not list, ignoring case and
/// duplicates; creates the table (and the TABLES section) when needed.
/// Returns the names added.
fn add_records(
    sections: &mut HashMap<String, Vec<Tag>>,
    table: &str,
    wanted: Vec<String>,
    record: impl Fn(&str) -> Vec<Tag>,
) -> Vec<String> {
    let tables = sections.get("TABLES").map(Vec::as_slice).unwrap_or(&[]);
    let span = table_span(tables, table);
    let mut known: HashSet<String> = span
        .map(|(start, end)| record_names(&tables[start..end], table))
        .unwrap_or_default()
        .into_iter()
        .map(|n| n.to_uppercase())
        .collect();
    let missing: Vec<String> = wanted
        .into_iter()
        .filter(|n| known.insert(n.to_uppercase()))
        .collect();
    if missing.is_empty() {
        return missing;
    }
    let records: Vec<Tag> = missing.iter().flat_map(|n| record(n)).collect();
    let tables = sections.entry("TABLES".into()).or_default();
    match span {
        Some((_, end)) => {
            tables.splice(end..end, records);
        }
        None => {
            let count = missing.len().min(i16::MAX as usize) as i16;
            tables.extend([
                Tag::str(0, "TABLE"),
                Tag::str(2, table),
                Tag::new(70, Value::Short(count)),
            ]);
            tables.extend(records);
            tables.push(Tag::str(0, "ENDTAB"));
        }
    }
    missing
}

/// A table of the TABLES section: from its TABLE tag to its ENDTAB (or the
/// end of the section).
fn table_span(tables: &[Tag], name: &str) -> Option<(usize, usize)> {
    let start = (0..tables.len()).find(|&i| {
        tables[i].is(0, "TABLE")
            && tables[i + 1..]
                .iter()
                .take_while(|t| t.code != 0)
                .find(|t| t.code == 2)
                .is_some_and(|t| t.value.as_str() == Some(name))
    })?;
    let end = (start + 1..tables.len())
        .find(|&i| tables[i].is(0, "ENDTAB"))
        .unwrap_or(tables.len());
    Some((start, end))
}

/// The names (group 2) of the records of type `kind` in a table.
fn record_names(table: &[Tag], kind: &str) -> Vec<String> {
    groups(table)
        .filter(|g| g[0].is(0, kind))
        .filter_map(|g| g.iter().find(|t| t.code == 2)?.value.as_str())
        .map(str::to_string)
        .collect()
}

/// The layer (the first group 8) of each entity, BLOCK and ENDBLK of a
/// section, as written; an empty name is left out (the reader puts it on 0).
fn entity_layers(tags: &[Tag]) -> impl Iterator<Item = String> + '_ {
    groups(tags).filter_map(|g| {
        let name = g.iter().find(|t| t.code == 8)?.value.as_str()?;
        (!name.is_empty()).then(|| name.to_string())
    })
}

/// The tags split at every group 0.
fn groups(tags: &[Tag]) -> impl Iterator<Item = &[Tag]> {
    let starts: Vec<usize> = (0..tags.len()).filter(|&i| tags[i].code == 0).collect();
    let ends: Vec<usize> = starts.iter().skip(1).copied().chain([tags.len()]).collect();
    starts.into_iter().zip(ends).map(|(s, e)| &tags[s..e])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section(tags: &[(i16, &str)]) -> Vec<Tag> {
        tags.iter().map(|&(c, s)| Tag::str(c, s)).collect()
    }

    fn line(layer: &str) -> Vec<(i16, &str)> {
        vec![
            (0, "LINE"),
            (100, "AcDbEntity"),
            (8, layer),
            (100, "AcDbLine"),
        ]
    }

    fn table_of(kind: &str, names: &[&str]) -> Vec<Tag> {
        let mut t = section(&[(0, "TABLE"), (2, kind)]);
        for n in names {
            t.extend(section(&[(0, kind), (2, n)]));
        }
        t.push(Tag::str(0, "ENDTAB"));
        t
    }

    fn names_in(sections: &HashMap<String, Vec<Tag>>, kind: &str) -> Vec<String> {
        let tables = &sections["TABLES"];
        let (s, e) = table_span(tables, kind).expect("the table");
        record_names(&tables[s..e], kind)
    }

    #[test]
    fn creates_the_layer_table_with_layer_0_and_the_used_layers() {
        let mut sections = HashMap::new();
        let mut entities = line("roads");
        entities.extend(line("pipes"));
        entities.extend(line("roads"));
        sections.insert("ENTITIES".to_string(), section(&entities));
        assert_eq!(add_missing_layers(&mut sections), ["0", "roads", "pipes"]);
        assert_eq!(names_in(&sections, "LAYER"), ["0", "roads", "pipes"]);
        assert!(sections["TABLES"].last().unwrap().is(0, "ENDTAB"));
    }

    #[test]
    fn adds_to_an_existing_table_before_endtab_ignoring_case() {
        let mut sections = HashMap::new();
        let mut tables = table_of("LAYER", &["0", "Roads"]);
        tables.extend(section(&[(0, "TABLE"), (2, "STYLE"), (0, "ENDTAB")]));
        sections.insert("TABLES".to_string(), tables);
        let mut blocks = section(&[(0, "BLOCK"), (8, "0"), (2, "MARK")]);
        blocks.extend(section(&line("symbols")));
        blocks.extend(section(&[(0, "ENDBLK"), (8, "0")]));
        sections.insert("BLOCKS".to_string(), blocks);
        let mut entities = line("ROADS");
        entities.extend(line("labels"));
        sections.insert("ENTITIES".to_string(), section(&entities));
        assert_eq!(add_missing_layers(&mut sections), ["symbols", "labels"]);
        assert_eq!(
            names_in(&sections, "LAYER"),
            ["0", "Roads", "symbols", "labels"]
        );
        // The STYLE table after it is untouched.
        let tables = &sections["TABLES"];
        let style = tables.iter().position(|t| t.is(2, "STYLE")).unwrap();
        assert!(tables[style + 1].is(0, "ENDTAB"));
    }

    #[test]
    fn a_complete_layer_table_is_left_alone() {
        let mut sections = HashMap::new();
        sections.insert("TABLES".to_string(), table_of("LAYER", &["0", "roads"]));
        sections.insert("ENTITIES".to_string(), section(&line("roads")));
        let before = sections["TABLES"].clone();
        assert!(add_missing_layers(&mut sections).is_empty());
        assert_eq!(sections["TABLES"], before);
    }

    #[test]
    fn an_empty_layer_name_is_not_a_layer() {
        let mut sections = HashMap::new();
        sections.insert("ENTITIES".to_string(), section(&line("")));
        assert_eq!(add_missing_layers(&mut sections), ["0"]);
    }

    #[test]
    fn only_the_entity_layer_counts() {
        // A second group 8 in the same entity (not the layer) is not a layer.
        let mut sections = HashMap::new();
        let mut e = line("roads");
        e.push((8, "not-a-layer"));
        sections.insert("ENTITIES".to_string(), section(&e));
        assert_eq!(add_missing_layers(&mut sections), ["0", "roads"]);
    }

    #[test]
    fn creates_the_standard_linetypes() {
        let mut sections = HashMap::new();
        assert_eq!(
            add_standard_linetypes(&mut sections),
            ["ByBlock", "ByLayer", "Continuous"]
        );
        assert_eq!(
            names_in(&sections, "LTYPE"),
            ["ByBlock", "ByLayer", "Continuous"]
        );
        let tables = &sections["TABLES"];
        let at = tables.iter().position(|t| t.is(2, "Continuous")).unwrap();
        assert!(tables[at + 2].is(3, "Solid line"));
    }

    #[test]
    fn adds_only_the_standard_linetypes_a_table_lacks() {
        let mut sections = HashMap::new();
        sections.insert(
            "TABLES".to_string(),
            table_of("LTYPE", &["BYLAYER", "CONTINUOUS", "DASHED"]),
        );
        assert_eq!(add_standard_linetypes(&mut sections), ["ByBlock"]);
        assert_eq!(
            names_in(&sections, "LTYPE"),
            ["BYLAYER", "CONTINUOUS", "DASHED", "ByBlock"]
        );
        assert!(add_standard_linetypes(&mut sections).is_empty());
    }
}
