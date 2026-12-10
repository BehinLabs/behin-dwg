//! DXF tests over the sample files in `corpus/libredwg/*.dxf`.

use std::path::PathBuf;

use behin_dwg::dxf::tags;

/// The samples come from `tests/fetch-corpus.sh`; without them (a packaged
/// crate, a fresh clone) the tests that need them are skipped.
fn skip_without_corpus() -> bool {
    let missing = samples().is_empty();
    if missing {
        eprintln!("skipped: corpus/libredwg not fetched");
    }
    missing
}

fn samples() -> Vec<(String, Vec<u8>)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../corpus/libredwg");
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut v: Vec<_> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "dxf"))
        .map(|p| {
            (
                p.file_name().unwrap().to_string_lossy().into_owned(),
                std::fs::read(&p).unwrap(),
            )
        })
        .collect();
    v.sort();
    v
}

/// Every sample parses, and re-encoding as ASCII or binary DXF reads back the
/// same tags.
#[test]
fn tags_roundtrip() {
    let mut n = 0;
    for (name, data) in samples() {
        let (t, enc) = tags::read(&data).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(t.last().is_some_and(|t| t.is(0, "EOF")), "{name}: no EOF");
        let (a, _) = tags::read(&tags::write_ascii(&t, enc)).unwrap();
        assert_eq!(a, t, "{name}: ASCII");
        let (b, _) = tags::read(&tags::write_binary(&t, enc)).unwrap();
        assert_eq!(b, t, "{name}: binary");
        n += t.len();
    }
    eprintln!("{n} tags");
}

fn dwg_samples() -> Vec<(String, behin_dwg::Drawing)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../corpus/libredwg");
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut v: Vec<_> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "dwg"))
        .map(|p| {
            (
                p.file_name().unwrap().to_string_lossy().into_owned(),
                behin_dwg::Drawing::open(&p).unwrap(),
            )
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

/// DWG → DXF: the output parses, has every section, unique handles and a
/// handle seed above every handle.
#[test]
fn dwg_to_dxf_structure() {
    for (name, d) in dwg_samples() {
        let (bytes, report) = behin_dwg::dxf::write::write(&d, &Default::default()).unwrap();
        let (t, _) = tags::read(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        let sections: Vec<&str> = t
            .windows(2)
            .filter(|w| w[0].is(0, "SECTION"))
            .filter_map(|w| w[1].value.as_str())
            .collect();
        assert_eq!(
            &sections[..6],
            [
                "HEADER", "CLASSES", "TABLES", "BLOCKS", "ENTITIES", "OBJECTS"
            ],
            "{name}"
        );
        assert!(
            sections[6..].iter().all(|s| *s == "ACDSDATA"),
            "{name}: {sections:?}"
        );
        let seed = t
            .windows(2)
            .find(|w| w[0].is(9, "$HANDSEED"))
            .and_then(|w| w[1].value.as_handle())
            .unwrap_or_else(|| panic!("{name}: no $HANDSEED"));
        let mut seen = std::collections::HashSet::new();
        let mut in_header = true;
        for (i, tag) in t.iter().enumerate() {
            if tag.is(0, "ENDSEC") {
                in_header = false;
            }
            if !in_header && (tag.code == 5 || tag.code == 105) && i > 0 && t[i - 1].code == 0 {
                let h = tag.value.as_handle().unwrap();
                assert!(seen.insert(h), "{name}: handle {h:X} twice");
                assert!(h < seed, "{name}: handle {h:X} not below the seed {seed:X}");
            }
        }
        eprintln!(
            "{name}: {} objects, skipped {:?}",
            seen.len(),
            report.skipped.iter().map(|s| s.1).sum::<usize>()
        );
    }
}

/// Tags without the R2010+ tables (ACAD_TABLE, TABLESTYLE): their DWG form
/// (TABLECONTENT / cell styles) is not built from DXF yet, so they do not
/// survive DXF → DWG.
fn without_r24_tables(t: &[tags::Tag], v: behin_dwg::Version) -> Vec<tags::Tag> {
    if v < behin_dwg::Version::R2010 {
        return t.to_vec();
    }
    let drop_names = ["ACAD_TABLE", "TABLESTYLE"];
    let mut out = Vec::new();
    let mut skip = false;
    for tag in t {
        if tag.code == 0 {
            skip = drop_names.contains(&tag.value.as_str().unwrap_or(""));
        }
        if !skip {
            out.push(tag.clone());
        }
    }
    out
}

/// DWG → DXF → drawing → DXF gives exactly the same DXF.
#[test]
fn dwg_dxf_model_roundtrip() {
    for (name, d) in dwg_samples() {
        let (t1, _) = behin_dwg::dxf::write::write_tags(&d).unwrap();
        let (d2, report) = behin_dwg::dxf::read::read_tags(&t1, &Default::default())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(report.warnings.is_empty(), "{name}: {:?}", report.warnings);
        let (mut t2, _) = behin_dwg::dxf::write::write_tags(&d2).unwrap();
        let t1 = without_r24_tables(&t1, d.version);
        t2 = without_r24_tables(&t2, d.version);
        // R13–R2000 need a VX control object, which DXF does not hold; the
        // reader adds one, so the handle seed grows by one.
        if d.version <= behin_dwg::Version::R2000 {
            let seed =
                |t: &[tags::Tag]| t.windows(2).position(|w| w[0].is(9, "$HANDSEED")).unwrap() + 1;
            let (i, j) = (seed(&t1), seed(&t2));
            t2[j] = t1[i].clone();
        }
        if t1 != t2 {
            let at = t1
                .iter()
                .zip(&t2)
                .position(|(a, b)| a != b)
                .unwrap_or(t1.len().min(t2.len()));
            panic!(
                "{name}: DXF differs at tag {at}: {:?} vs {:?}",
                &t1[at.saturating_sub(3)..(at + 3).min(t1.len())],
                &t2[at.saturating_sub(3)..(at + 3).min(t2.len())]
            );
        }
    }
}

/// AutoCAD's DXF files convert to DWG files that read back with every object,
/// and the DWG encodes the same model (DXF of the re-read DWG is unchanged).
#[test]
fn dxf_to_dwg() {
    for (name, data) in samples() {
        let opts = behin_dwg::dxf::read::ReadOptions {
            dwg_out: true,
            ..Default::default()
        };
        let (d, _) =
            behin_dwg::dxf::read::read(&data, &opts).unwrap_or_else(|e| panic!("{name}: {e}"));
        let bytes = d
            .to_bytes()
            .unwrap_or_else(|e| panic!("{name}: write: {e}"));
        let d2 = behin_dwg::Drawing::from_bytes(&bytes)
            .unwrap_or_else(|e| panic!("{name}: re-read: {e}"));
        assert!(d2.errors.is_empty(), "{name}: {:?}", d2.errors.first());
        assert_eq!(d2.objects.len(), d.objects.len(), "{name}");
        let (a, _) = behin_dwg::dxf::write::write_tags(&d).unwrap();
        let (b, _) = behin_dwg::dxf::write::write_tags(&d2).unwrap();
        if a != b {
            let at = a
                .iter()
                .zip(&b)
                .position(|(x, y)| x != y)
                .unwrap_or(a.len().min(b.len()));
            panic!(
                "{name}: the DWG does not hold the same drawing, tag {at}: {:?} vs {:?}",
                &a[at.saturating_sub(4)..(at + 3).min(a.len())],
                &b[at.saturating_sub(4)..(at + 3).min(b.len())]
            );
        }
    }
}

/// The SAB data of every ACIS object in a drawing, by handle.
fn modeller_data(d: &behin_dwg::Drawing) -> Vec<(u64, Vec<u8>)> {
    let ds = d.data_storage().map(|r| r.expect("data storage"));
    let mut v: Vec<_> = d
        .objects
        .iter()
        .filter(|o| o.data.acis().is_some())
        .filter_map(|o| Some((o.handle.value, d.modeller_data(o, ds.as_ref())?)))
        .collect();
    v.sort();
    v
}

/// R2013+ solids and regions from DXF are written to the DWG's DataStorage
/// section: the DWG holds the same SAB data as the DXF's ACDSDATA, and the
/// DWG that ACAD wrote holds the same.
#[test]
fn r2013_solids_survive_dxf_to_dwg() {
    if skip_without_corpus() {
        return;
    }
    let mut checked = 0;
    for (name, data) in samples() {
        let opts = behin_dwg::dxf::read::ReadOptions {
            dwg_out: true,
            ..Default::default()
        };
        let (d, _) = behin_dwg::dxf::read::read(&data, &opts).unwrap();
        if d.version < behin_dwg::Version::R2013 {
            continue;
        }
        let want = modeller_data(&d);
        if want.is_empty() {
            continue;
        }
        let d2 = behin_dwg::Drawing::from_bytes(&d.to_bytes().unwrap()).unwrap();
        assert!(d2.errors.is_empty(), "{name}: {:?}", d2.errors.first());
        assert!(d2.section("AcDb:AcDsPrototype_1b").is_some(), "{name}");
        assert_eq!(modeller_data(&d2), want, "{name}");
        // AutoCAD's own DWG of the same drawing: the same records (the SAB
        // headers' save times differ, so compare sizes).
        let dwg_name = name.replace(".dxf", ".dwg");
        if let Some((_, orig)) = dwg_samples().into_iter().find(|(n, _)| *n == dwg_name) {
            let sizes =
                |v: &[(u64, Vec<u8>)]| v.iter().map(|r| (r.0, r.1.len())).collect::<Vec<_>>();
            assert_eq!(
                sizes(&modeller_data(&orig)),
                sizes(&want),
                "{name} vs {dwg_name}"
            );
        }
        checked += want.len();
    }
    assert!(checked > 0, "no R2013+ solids in the samples");
}

/// A drawing read with a DataStorage section, one of whose bodies has lost
/// its in-stream data (as one replaced from DXF): the section is rebuilt
/// with the body's SAB, and keeps the other solids and the layout thumbnail.
#[test]
fn rebuilt_data_storage_keeps_the_other_records() {
    if skip_without_corpus() {
        return;
    }
    let (_, mut d) = dwg_samples()
        .into_iter()
        .find(|(n, _)| n == "example_2013.dwg")
        .expect("example_2013.dwg");
    let before = d.data_storage().unwrap().unwrap().records;
    assert!(before.iter().any(|r| r.0 == 0x22), "a thumbnail record");
    let sab = d
        .data_storage()
        .unwrap()
        .unwrap()
        .record(0x176)
        .unwrap()
        .to_vec();
    let o = d
        .objects
        .iter_mut()
        .find(|o| o.handle.value == 0x176)
        .unwrap();
    let behin_dwg::objects::ObjectData::Region(a) = &mut o.data else {
        panic!("0x176 is a REGION");
    };
    a.r2013_data = Default::default();
    a.data = Some(behin_dwg::objects::entities::AcisData {
        unknown: false,
        version: 2,
        blocks: vec![sab],
    });
    let d2 = behin_dwg::Drawing::from_bytes(&d.to_bytes().unwrap()).unwrap();
    assert!(d2.errors.is_empty(), "{:?}", d2.errors.first());
    let mut after = d2.data_storage().unwrap().unwrap().records;
    let mut before = before;
    before.sort();
    after.sort();
    assert_eq!(after, before);
    let o = d2.objects.iter().find(|o| o.handle.value == 0x176).unwrap();
    let a = o.data.acis().unwrap();
    assert!(a.data.is_none() && a.wireframe.is_some());
}

/// Every sample converts to every version (through the DXF model) and the
/// result reads back without errors.
#[test]
fn version_conversion() {
    for (name, d) in dwg_samples()
        .into_iter()
        .filter(|(n, _)| n.starts_with("example_20") || n.starts_with("sample"))
    {
        for v in behin_dwg::Version::ALL {
            let (tags, _) = behin_dwg::dxf::write::write_tags_as(&d, v).unwrap();
            let opts = behin_dwg::dxf::read::ReadOptions {
                version: Some(v),
                dwg_out: true,
            };
            let (d2, _) = behin_dwg::dxf::read::read_tags(&tags, &opts)
                .unwrap_or_else(|e| panic!("{name} → {v:?}: {e}"));
            let bytes = d2
                .to_bytes()
                .unwrap_or_else(|e| panic!("{name} → {v:?}: {e}"));
            let d3 = behin_dwg::Drawing::from_bytes(&bytes)
                .unwrap_or_else(|e| panic!("{name} → {v:?}: re-read: {e}"));
            assert_eq!(d3.version, v);
            assert!(
                d3.errors.is_empty(),
                "{name} → {v:?}: {:?}",
                d3.errors.first()
            );
            assert_eq!(d3.objects.len(), d2.objects.len(), "{name} → {v:?}");
        }
    }
}

/// Solids stored as SAB in R2004–R2010 DWG files are written to DXF of the
/// same version as SAT text (no solid is left out).
#[test]
fn binary_solids_become_sat() {
    if skip_without_corpus() {
        return;
    }
    let mut checked = 0;
    for (name, d) in dwg_samples() {
        if d.version < behin_dwg::Version::R2004 || d.version >= behin_dwg::Version::R2013 {
            continue;
        }
        let solids = |d: &behin_dwg::Drawing| {
            d.objects
                .iter()
                .filter(|o| {
                    matches!(
                        o.data,
                        behin_dwg::objects::ObjectData::Region(_)
                            | behin_dwg::objects::ObjectData::Acis(_)
                    )
                })
                .count()
        };
        let (t, report) = behin_dwg::dxf::write::write_tags(&d).unwrap();
        let written = t
            .iter()
            .filter(|t| {
                t.code == 0
                    && t.value
                        .as_str()
                        .is_some_and(|n| matches!(n, "REGION" | "3DSOLID" | "BODY"))
            })
            .count();
        assert_eq!(written, solids(&d), "{name}: {:?}", report.skipped);
        checked += written;
    }
    assert!(checked > 0);
}

/// The binary solids of the samples survive SAB → SAT → SAB byte for byte.
#[test]
fn sab_sat_roundtrip() {
    if skip_without_corpus() {
        return;
    }
    let mut checked = 0;
    for (name, d) in dwg_samples() {
        for o in &d.objects {
            let (behin_dwg::objects::ObjectData::Region(a)
            | behin_dwg::objects::ObjectData::Acis(a)) = &o.data
            else {
                continue;
            };
            let Some(data) = a.data.as_ref().filter(|d| d.version == 2) else {
                continue;
            };
            let sab = &data.blocks[0];
            if !behin_dwg::dxf::sab::is_sab(sab) {
                continue;
            }
            let lines = behin_dwg::dxf::sab::to_sat(sab)
                .unwrap_or_else(|| panic!("{name}: {:X} has no SAT form", o.handle.value));
            let back = behin_dwg::dxf::sab::from_sat(&lines)
                .unwrap_or_else(|| panic!("{name}: {:X} has no SAB form", o.handle.value));
            assert!(back == *sab, "{name}: {:X} differs", o.handle.value);
            checked += 1;
        }
    }
    assert!(checked > 0);
}

/// Some writers give the handle of the BLOCK entity as the owner of
/// ENTITIES-section entities (instead of the block record's). The reader
/// repairs that, so they land in model space.
#[test]
fn entity_owner_naming_the_block_entity_is_repaired() {
    if skip_without_corpus() {
        return;
    }
    use behin_dwg::dxf::tags::{Tag, Value};
    let mut tested = 0;
    for (name, data) in samples() {
        let (mut t, _) = tags::read(&data).unwrap();
        // The BLOCK entity named *Model_Space: its own handle and the
        // block record that owns it.
        let group = t
            .iter()
            .enumerate()
            .filter(|(_, x)| x.is(0, "BLOCK"))
            .map(|(i, _)| {
                t[i + 1..]
                    .iter()
                    .take_while(|x| x.code != 0)
                    .collect::<Vec<&Tag>>()
            })
            .find(|g| g.iter().any(|x| x.is(2, "*Model_Space")));
        let Some(group) = group else { continue };
        let find = |code| {
            group
                .iter()
                .find(|x| x.code == code)
                .and_then(|x| x.value.as_handle())
        };
        let (Some(block_handle), Some(record)) = (find(5), find(330)) else {
            continue;
        };
        let (reference, _) = behin_dwg::dxf::read::read_tags(&t, &Default::default()).unwrap();
        let in_model = |d: &behin_dwg::Drawing| {
            d.entities()
                .filter(|o| matches!(&o.common, behin_dwg::objects::Common::Entity(e) if e.entmode == 2))
                .count()
        };
        // Point every ENTITIES-section owner at the BLOCK entity.
        let start = t.iter().position(|x| x.is(2, "ENTITIES")).unwrap();
        let mut changed = 0;
        let mut seen_handle = false;
        for tag in &mut t[start..] {
            if tag.is(0, "ENDSEC") {
                break;
            }
            if tag.code == 0 {
                seen_handle = false;
            } else if tag.code == 5 {
                seen_handle = true;
            } else if tag.code == 330 && seen_handle && tag.value.as_handle() == Some(record) {
                *tag = Tag::new(330, Value::Handle(block_handle));
                changed += 1;
                seen_handle = false;
            }
        }
        if changed == 0 {
            continue;
        }
        let (fixed, report) = behin_dwg::dxf::read::read_tags(&t, &Default::default()).unwrap();
        assert_eq!(in_model(&fixed), in_model(&reference), "{name}");
        assert!(
            report.warnings.iter().any(|w| w.contains("BLOCK entity")),
            "{name}: {:?}",
            report.warnings
        );
        tested += 1;
    }
    assert!(tested > 0, "no sample has a BLOCK *Model_Space with owner");
}

/// A writer that puts the layer (8) after `100 AcDbLine` still has its layers
/// read; they used to fall back to layer "0".
#[test]
fn entity_groups_after_the_subclass_marker_are_read() {
    if skip_without_corpus() {
        return;
    }
    use behin_dwg::dxf::tags::Tag;
    let mut tested = 0;
    for (name, data) in samples() {
        let (mut t, _) = tags::read(&data).unwrap();
        let (reference, _) = behin_dwg::dxf::read::read_tags(&t, &Default::default()).unwrap();
        // Move group 8 behind the second subclass marker of every ENTITIES entity.
        let start = t.iter().position(|x| x.is(2, "ENTITIES")).unwrap();
        let mut i = start;
        let mut moved = 0;
        while i < t.len() && !t[i].is(0, "ENDSEC") {
            if t[i].is(100, "AcDbEntity") {
                let end = (i + 1..t.len()).find(|&j| t[j].code == 100 || t[j].code == 0);
                if let Some(end) = end.filter(|&e| t[e].code == 100)
                    && let Some(p) = (i + 1..end).find(|&j| t[j].code == 8)
                {
                    let layer: Tag = t.remove(p);
                    // `end` shifted down by one; put it right after the marker.
                    t.insert(end, layer);
                    moved += 1;
                }
            }
            i += 1;
        }
        if moved == 0 {
            continue;
        }
        let (fixed, report) = behin_dwg::dxf::read::read_tags(&t, &Default::default()).unwrap();
        let layers = |d: &behin_dwg::Drawing| -> Vec<u64> {
            d.entities()
                .filter_map(|o| match &o.common {
                    behin_dwg::objects::Common::Entity(e) => Some(e.layer.value),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(layers(&fixed), layers(&reference), "{name}");
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.contains("subclass marker")),
            "{name}: {:?}",
            report.warnings
        );
        tested += 1;
    }
    assert!(tested > 0, "no sample has entities with a layer group");
}

#[test]
fn keeping_one_entity_makes_a_drawing_with_that_entity() {
    use behin_dwg::dxf::{read, subset, write};
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/subset_entities.dwg");
    let d = behin_dwg::Drawing::open(&path).unwrap();
    let (tags, _) = write::write_tags(&d).unwrap();
    // The handle of the first entity of ENTITIES.
    let mut it = tags.iter().skip_while(|t| !t.is(2, "ENTITIES"));
    let h = it
        .find(|t| t.code == 5)
        .and_then(|t| match &t.value {
            behin_dwg::dxf::tags::Value::Handle(h) => Some(*h),
            _ => None,
        })
        .unwrap();
    let kept = subset::keep_entities(&tags, &std::iter::once(h).collect());
    let (back, _) = read::read_tags(&kept, &read::ReadOptions::default()).unwrap();
    let n = back.entities().count();
    let before = d.entities().count();
    assert!(n >= 1 && n < before, "{n} of {before} entities");
    let in_model = kept
        .iter()
        .skip_while(|t| !t.is(2, "ENTITIES"))
        .take_while(|t| !t.is(0, "ENDSEC"))
        .filter(|t| t.code == 0)
        .count();
    assert_eq!(in_model, 1);
    assert!(back.to_bytes().is_ok());
}

/// A block whose end handle names one of its entities instead of an ENDBLK
/// (seen in files AutoCAD opens) is still closed by an ENDBLK, with a handle
/// below the new seed, and keeps that entity.
#[test]
fn block_without_endblk_is_closed() {
    use behin_dwg::objects::ObjectData;
    let mut tested = 0;
    for (name, mut d) in dwg_samples() {
        let Some((i, last)) = d
            .objects
            .iter()
            .enumerate()
            .find_map(|(i, o)| match &o.data {
                ObjectData::BlockHeader(b) if !b.entry.name.starts_with('*') => b
                    .entities
                    .last()
                    .and_then(|h| h.resolve(behin_dwg::bits::Handle(o.handle.value)))
                    .map(|h| (i, h.0)),
                _ => None,
            })
        else {
            continue;
        };
        let ObjectData::BlockHeader(b) = &mut d.objects[i].data else {
            unreachable!()
        };
        b.entities.pop();
        b.endblk_entity = behin_dwg::bits::HandleRef::new(3, last);
        let (t, _) = behin_dwg::dxf::write::write_tags(&d).unwrap();
        let count = |s: &str| t.iter().filter(|x| x.is(0, s)).count();
        assert_eq!(count("BLOCK"), count("ENDBLK"), "{name}");
        let handles: Vec<u64> = t
            .windows(2)
            .filter(|w| w[0].code == 0 && w[1].code == 5)
            .filter_map(|w| w[1].value.as_handle())
            .collect();
        assert_eq!(handles.iter().filter(|&&h| h == last).count(), 1, "{name}");
        let seed = t.windows(2).position(|w| w[0].is(9, "$HANDSEED")).unwrap() + 1;
        let seed = t[seed].value.as_handle().unwrap();
        assert!(handles.iter().all(|&h| h < seed), "{name}: seed {seed:X}");
        let (_, report) = behin_dwg::dxf::read::read_tags(&t, &Default::default()).unwrap();
        assert!(report.warnings.is_empty(), "{name}: {:?}", report.warnings);
        tested += 1;
    }
    eprintln!("{tested} drawings");
}

/// The layer names of the LINEs of a drawing, in order.
fn entity_layer_names(d: &behin_dwg::Drawing) -> Vec<String> {
    use behin_dwg::objects::{Common, ObjectData};
    d.entities()
        .filter(|o| matches!(o.data, ObjectData::Line(_)))
        .filter_map(|o| match &o.common {
            Common::Entity(e) => Some(e.layer.value),
            _ => None,
        })
        .map(
            |h| match d.object(behin_dwg::bits::Handle(h)).map(|o| &o.data) {
                Some(ObjectData::Layer(l)) => l.entry.name.clone(),
                _ => format!("<no layer {h:X}>"),
            },
        )
        .collect()
}

/// Entities on layers the LAYER table lacks (or a file without one, as
/// browser libraries write) keep their layer through DXF -> DWG -> DWG: the
/// reader creates the layers, as AutoCAD does, instead of putting the
/// entities on layer 0.
#[test]
fn layers_missing_from_the_layer_table_are_created() {
    let line = |layer: &str, y: i32| {
        format!("0\nLINE\n8\n{layer}\n10\n0\n20\n{y}\n30\n0\n11\n10\n21\n{y}\n31\n0\n")
    };
    let body = format!(
        "0\nSECTION\n2\nENTITIES\n{}{}{}0\nENDSEC\n0\nEOF\n",
        line("roads", 0),
        line("pipes", 5),
        line("ROADS", 10)
    );
    // R12 without TABLES; R2000 whose LAYER table only has layer 0.
    let r12 = format!("0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1009\n0\nENDSEC\n{body}");
    let r2000 = format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n0\nENDSEC\n\
         0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLAYER\n70\n1\n\
         0\nLAYER\n100\nAcDbSymbolTableRecord\n100\nAcDbLayerTableRecord\n2\n0\n70\n0\n62\n7\n6\nContinuous\n\
         0\nENDTAB\n0\nENDSEC\n{body}"
    );
    for (name, text) in [("R12", r12), ("R2000", r2000)] {
        let (d, report) = behin_dwg::dxf::read::read(text.as_bytes(), &Default::default()).unwrap();
        // "ROADS" is layer "roads": names are compared ignoring case.
        assert_eq!(
            entity_layer_names(&d),
            ["roads", "pipes", "roads"],
            "{name}"
        );
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.contains("missing from the LAYER table") && w.contains("roads, pipes")),
            "{name}: {:?}",
            report.warnings
        );
        assert!(
            !report.warnings.iter().any(|w| w.contains("unknown Ltype")),
            "{name}: {:?}",
            report.warnings
        );
        let back = behin_dwg::Drawing::from_bytes(&d.to_bytes().unwrap()).unwrap();
        assert_eq!(
            entity_layer_names(&back),
            ["roads", "pipes", "roads"],
            "{name} as DWG"
        );
    }
}

/// An LWPOLYLINE's per-vertex groups are optional and belong to the point
/// before them: a bulge given only for the second vertex stays on it (and the
/// points keep their order), in
/// whichever order the groups come, and a long polyline whose vertices have
/// none is read in one pass (a search for each absent group made it quadratic).
#[test]
fn lwpolyline_vertex_groups_stay_on_their_vertex() {
    use behin_dwg::objects::ObjectData;
    let read = |vertices: &str, n: usize| {
        let text = format!(
            "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n0\nENDSEC\n\
             0\nSECTION\n2\nENTITIES\n0\nLWPOLYLINE\n8\n0\n100\nAcDbEntity\n\
             100\nAcDbPolyline\n90\n{n}\n70\n0\n{vertices}0\nENDSEC\n0\nEOF\n"
        );
        let (d, _) = behin_dwg::dxf::read::read(text.as_bytes(), &Default::default()).unwrap();
        d.entities()
            .find_map(|o| match &o.data {
                ObjectData::LwPolyline(l) => Some(l.clone()),
                _ => None,
            })
            .expect("an LWPOLYLINE")
    };
    // Bulge and widths on the second vertex only; the id comes first there.
    let l = read(
        "10\n0\n20\n0\n10\n1\n20\n0\n91\n7\n42\n0.5\n40\n2\n41\n3\n10\n2\n20\n0\n",
        3,
    );
    // A bulge taken from a later vertex moved the reader past points, which
    // then came out of order.
    assert_eq!(
        l.points.iter().map(|p| p.x).collect::<Vec<_>>(),
        [0.0, 1.0, 2.0]
    );
    assert_eq!(l.bulges, [0.0, 0.5, 0.0]);
    assert_eq!(
        l.widths.iter().map(|w| (w.x, w.y)).collect::<Vec<_>>(),
        [(0.0, 0.0), (2.0, 3.0), (0.0, 0.0)]
    );
    assert_eq!(l.vertex_ids, [0, 7, 0]);

    let n = 200_000;
    let vertices: String = (0..n).map(|i| format!("10\n{i}\n20\n0\n")).collect();
    let start = std::time::Instant::now();
    let l = read(&vertices, n);
    assert_eq!(l.points.len(), n);
    assert_eq!(l.points[n - 1].x, (n - 1) as f64);
    assert!(l.bulges.is_empty() && l.widths.is_empty());
    // Quadratic, this took minutes; linear, well under a second.
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

/// Reading tags the caller hands over (moved, not copied) gives the same
/// drawing as reading borrowed ones.
#[test]
fn owned_tags_read_as_borrowed_ones() {
    for (name, d) in dwg_samples() {
        let (tags, _) = behin_dwg::dxf::write::write_tags(&d).unwrap();
        let (a, _) = behin_dwg::dxf::read::read_tags(&tags, &Default::default()).unwrap();
        let (b, _) = behin_dwg::dxf::read::read_tags_owned(tags, &Default::default()).unwrap();
        assert!(
            a.to_bytes().unwrap() == b.to_bytes().unwrap(),
            "{name}: the drawings differ"
        );
    }
}

/// The DXF text of a drawing with `tables` in its TABLES section and
/// `entities` in its ENTITIES section (R2010).
fn dxf_with(tables: &str, entities: &str) -> String {
    format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1024\n0\nENDSEC\n\
         0\nSECTION\n2\nTABLES\n{tables}0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n{entities}0\nENDSEC\n0\nEOF\n"
    )
}

/// A simple LTYPE dash (74 = 0) has none of the shape or text groups: they
/// are not taken from the complex dash after it.
#[test]
fn ltype_dash_groups_stay_on_their_dash() {
    use behin_dwg::objects::ObjectData;
    let tables = "0\nTABLE\n2\nLTYPE\n70\n1\n\
        0\nLTYPE\n5\n80\n100\nAcDbSymbolTableRecord\n100\nAcDbLinetypeTableRecord\n\
        2\nGASLINE\n70\n0\n3\nGas\n72\n65\n73\n3\n40\n1.2\n\
        49\n0.5\n74\n0\n\
        49\n-0.2\n74\n2\n75\n0\n46\n0.1\n50\n0\n44\n-0.1\n45\n-0.05\n9\nGAS\n\
        49\n-0.5\n74\n0\n\
        0\nENDTAB\n";
    let text = dxf_with(tables, "");
    let (d, _) = behin_dwg::dxf::read::read(text.as_bytes(), &Default::default()).unwrap();
    let l = d
        .objects
        .iter()
        .find_map(|o| match &o.data {
            ObjectData::Ltype(l) if l.entry.name == "GASLINE" => Some(l.clone()),
            _ => None,
        })
        .expect("the GASLINE linetype");
    let flags: Vec<i16> = l.dashes.iter().map(|d| d.shape_flag).collect();
    assert_eq!(flags, [0, 2, 0]);
    let lengths: Vec<f64> = l.dashes.iter().map(|d| d.length).collect();
    assert_eq!(lengths, [0.5, -0.2, -0.5]);
    assert_eq!((l.dashes[0].offset.x, l.dashes[0].offset.y), (0.0, 0.0));
    assert_eq!(l.dashes[1].scale, 0.1);
    assert_eq!((l.dashes[1].offset.x, l.dashes[1].offset.y), (-0.1, -0.05));
    assert_eq!(l.dashes[2].scale, 1.0);
}

/// HATCH: a spline edge without fit data has no tangents (they are not taken
/// from the next edge), and polyline bulges, which may be left out, stay on
/// their vertex.
#[test]
fn hatch_edge_groups_stay_on_their_edge() {
    use behin_dwg::objects::ObjectData;
    use behin_dwg::objects::entities::Segment;
    let spline = |x: f64, fit: &str| {
        format!(
            "72\n4\n94\n3\n73\n0\n74\n0\n95\n8\n96\n4\n\
             40\n0\n40\n0\n40\n0\n40\n0\n40\n1\n40\n1\n40\n1\n40\n1\n\
             10\n{x}\n20\n0\n10\n{x}\n20\n1\n10\n{}\n20\n1\n10\n{}\n20\n0\n{fit}",
            x + 1.0,
            x + 1.0
        )
    };
    let fitted = "97\n2\n11\n5\n21\n0\n11\n6\n21\n0\n12\n1\n22\n0\n13\n0\n23\n-1\n";
    let entities = format!(
        "0\nHATCH\n5\n90\n8\n0\n100\nAcDbEntity\n100\nAcDbHatch\n\
         10\n0\n20\n0\n30\n0\n210\n0\n220\n0\n230\n1\n2\nSOLID\n70\n1\n71\n0\n91\n2\n\
         92\n1\n93\n2\n{}{}97\n0\n\
         92\n2\n72\n1\n73\n1\n93\n3\n10\n0\n20\n0\n10\n1\n20\n0\n42\n0.5\n10\n1\n20\n1\n97\n0\n\
         75\n0\n76\n1\n98\n0\n",
        spline(0.0, "97\n0\n"),
        spline(5.0, fitted)
    );
    let text = dxf_with("", &entities);
    let (d, _) = behin_dwg::dxf::read::read(text.as_bytes(), &Default::default()).unwrap();
    let h = d
        .entities()
        .find_map(|o| match &o.data {
            ObjectData::Hatch(h) => Some(h.clone()),
            _ => None,
        })
        .expect("a HATCH");
    assert_eq!(h.paths.len(), 2);
    let tangents: Vec<_> = h.paths[0]
        .segments
        .iter()
        .map(|s| match s {
            Segment::Spline {
                start_tangent,
                end_tangent,
                fit_points,
                ..
            } => (
                fit_points.len(),
                (start_tangent.x, start_tangent.y),
                (end_tangent.x, end_tangent.y),
            ),
            other => panic!("not a spline edge: {other:?}"),
        })
        .collect();
    assert_eq!(
        tangents,
        [(0, (0.0, 0.0), (0.0, 0.0)), (2, (1.0, 0.0), (0.0, -1.0))]
    );
    let poly: Vec<_> = h.paths[1]
        .polyline
        .iter()
        .map(|(p, b)| (p.x, p.y, *b))
        .collect();
    assert_eq!(poly, [(0.0, 0.0, 0.0), (1.0, 0.0, 0.5), (1.0, 1.0, 0.0)]);
}
