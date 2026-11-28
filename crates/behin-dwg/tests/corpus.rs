//! Tests against the sample drawings fetched by `tests/fetch-corpus.sh`.
//! Missing files are skipped, so these pass in a fresh checkout.

use std::collections::BTreeMap;
use std::path::PathBuf;

use behin_dwg::bits::{BitReader, Ctx};
use behin_dwg::container::Sections;
use behin_dwg::objects::{Object, ObjectData};
use behin_dwg::sections::{Classes, Header, ObjectMap};
use behin_dwg::text::Codepage;

const SAMPLES: [&str; 10] = [
    "example_r13.dwg",
    "example_r14.dwg",
    "example_2000.dwg",
    "sample_2000.dwg",
    "example_2004.dwg",
    "example_2007.dwg",
    "example_2010.dwg",
    "example_2013.dwg",
    "example_2018.dwg",
    "sample_2018.dwg",
];

/// Samples whose container is implemented.
fn samples() -> impl Iterator<Item = (&'static str, Sections)> {
    SAMPLES.into_iter().filter_map(|name| {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/libredwg")
            .join(name);
        let file = std::fs::read(path).ok()?;
        match behin_dwg::container::read(&file) {
            Ok(s) => Some((name, s)),
            Err(behin_dwg::Error::Invalid {
                what: "container", ..
            }) => None, // not implemented yet
            Err(e) => panic!("{name}: {e}"),
        }
    })
}

fn assert_same(name: &str, what: &str, ours: &[u8], file: &[u8]) {
    if ours != file {
        let first = ours.iter().zip(file).position(|(a, b)| a != b);
        panic!(
            "{name}: {what} differs (ours {} bytes, file {} bytes, first difference at {first:?})",
            ours.len(),
            file.len()
        );
    }
}

#[test]
fn header_roundtrip() {
    for (name, s) in samples() {
        let h =
            Header::read(&s.header, s.version, &s.info).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(h.handle("BLOCK_RECORD_MODEL_SPACE").is_some(), "{name}");
        assert_same(
            name,
            "header",
            &h.write(s.version, &s.info).unwrap(),
            &s.header,
        );
    }
}

#[test]
fn classes_roundtrip() {
    for (name, s) in samples() {
        let c =
            Classes::read(&s.classes, s.version, &s.info).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(!c.classes.is_empty(), "{name}");
        assert_same(
            name,
            "classes",
            &c.write(s.version, &s.info).unwrap(),
            &s.classes,
        );
    }
}

#[test]
fn object_map_roundtrip_and_handles() {
    for (name, s) in samples() {
        let map = ObjectMap::read(&s.handles).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_same(name, "object map", &map.write(), &s.handles);
        // Each location must hold an object whose own handle is the key.
        let v = s.version;
        for &(h, loc) in &map.entries {
            let mut r = BitReader::new(&s.objects);
            r.set_position(loc * 8).unwrap();
            r.ms().unwrap();
            if v >= behin_dwg::Version::R2010 {
                r.umc().unwrap();
            }
            r.ot(v).unwrap();
            if (behin_dwg::Version::R2000..=behin_dwg::Version::R2007).contains(&v) {
                r.rl().unwrap();
            }
            assert_eq!(r.handle().unwrap().value, h.0, "{name}: object at {loc}");
        }
    }
}

/// Decode every object, check what was parsed, and re-encode it byte for byte.
#[test]
fn objects_roundtrip() {
    let mut failures = Vec::new();
    let mut unknown: BTreeMap<String, usize> = BTreeMap::new();
    let mut typed_total = 0;
    for (name, s) in samples() {
        let header = Header::read(&s.header, s.version, &s.info).unwrap();
        let classes = Classes::read(&s.classes, s.version, &s.info).unwrap();
        let map = ObjectMap::read(&s.handles).unwrap();
        let ctx = Ctx::new(s.version)
            .with_codepage(Codepage(s.info.codepage))
            .with_t_nul(header.t_nul);
        // type name -> (count, typed but with leftover bits, round-trip failures)
        let mut stats: BTreeMap<String, (usize, usize, usize)> = BTreeMap::new();
        let mut errors = 0;
        for &(h, loc) in &map.entries {
            let bytes = &s.objects[loc as usize..];
            let obj = match Object::decode(bytes, ctx, &classes) {
                Ok(o) => o,
                Err(e) => {
                    errors += 1;
                    if errors <= 3 {
                        eprintln!("{name}: {h:?}: {e}");
                    }
                    continue;
                }
            };
            let st = stats.entry(obj.type_name.clone()).or_default();
            st.0 += 1;
            let typed = !matches!(obj.data, ObjectData::Unknown);
            if typed {
                typed_total += 1;
            } else {
                *unknown.entry(obj.type_name.clone()).or_default() += 1;
            }
            let r = &obj.rest;
            if typed
                && (r.data.bit_len() > 0 || r.strings.bit_len() > 0 || r.handles.bit_len() >= 8)
            {
                st.1 += 1;
            }
            let out = obj.encode(ctx).unwrap();
            if !bytes.starts_with(&out) || out.len() != object_len(bytes, s.version) {
                st.2 += 1;
            }
        }
        eprintln!(
            "{name}: {} objects, {errors} decode errors",
            map.entries.len()
        );
        if errors > 0 {
            failures.push(format!("{name}: {errors} decode errors"));
        }
        for (t, (n, leftover, rt)) in &stats {
            if *leftover > 0 || *rt > 0 {
                eprintln!("    {t:28} {n:5}  leftover {leftover:4}  round-trip failures {rt:4}");
                failures.push(format!("{name}: {t}"));
            }
        }
    }
    let undecoded: usize = unknown.values().sum();
    eprintln!("decoded {typed_total} objects; {undecoded} not decoded yet, by type:");
    let mut by_count: Vec<_> = unknown.into_iter().collect();
    by_count.sort_by_key(|a| std::cmp::Reverse(a.1));
    eprintln!(
        "    {}",
        by_count
            .iter()
            .map(|(t, n)| format!("{t}:{n}"))
            .collect::<Vec<_>>()
            .join(" ")
    );
    assert!(failures.is_empty(), "{failures:#?}");
}

/// Total length of the object starting at `bytes`: MS, (R2010+) MC, body and CRC.
fn object_len(bytes: &[u8], version: behin_dwg::Version) -> usize {
    let mut r = BitReader::new(bytes);
    let size = r.ms().unwrap() as usize;
    if version >= behin_dwg::Version::R2010 {
        r.umc().unwrap();
    }
    r.position() as usize / 8 + size + 2
}

/// Unedited drawings must write back byte for byte.
#[test]
fn whole_file_roundtrip() {
    for name in SAMPLES {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/libredwg")
            .join(name);
        let Ok(file) = std::fs::read(path) else {
            continue;
        };
        let d = behin_dwg::Drawing::from_bytes(&file).unwrap();
        let out = match d.to_bytes() {
            Ok(out) => out,
            Err(behin_dwg::Error::Invalid { what: "writer", .. }) => continue, // not implemented yet
            Err(e) => panic!("{name}: {e}"),
        };
        if d.version.container() == behin_dwg::version::Container::R13 {
            assert_same(name, "file", &out, &file);
        } else {
            // Paged containers are recompressed, so compare the decoded sections.
            let s1 = behin_dwg::container::read(&file).unwrap();
            let s2 = behin_dwg::container::read(&out).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_same(name, "header section", &s2.header, &s1.header);
            assert_same(name, "classes section", &s2.classes, &s1.classes);
            assert_same(name, "object map", &s2.handles, &s1.handles);
            assert_same(name, "objects section", &s2.objects, &s1.objects);
        }
    }
}

/// Editing objects (including size changes that move everything after them)
/// must produce a file that reads back with the edits.
#[test]
fn edit_roundtrip() {
    use behin_dwg::objects::ObjectData;
    for name in SAMPLES {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/libredwg")
            .join(name);
        let Ok(file) = std::fs::read(path) else {
            continue;
        };
        let mut d = behin_dwg::Drawing::from_bytes(&file).unwrap();
        let mut edited = None;
        for o in &mut d.objects {
            if let ObjectData::Line(l) = &mut o.data {
                l.start.x = 12345.5;
                edited = Some(o.handle);
                break;
            }
        }
        for o in &mut d.objects {
            if let ObjectData::Layer(l) = &mut o.data
                && l.entry.name != "0"
            {
                l.entry.name.push_str("_renamed");
                break;
            }
        }
        let out = match d.to_bytes() {
            Ok(out) => out,
            Err(behin_dwg::Error::Invalid { what: "writer", .. }) => continue,
            Err(e) => panic!("{name}: {e}"),
        };
        let d2 = behin_dwg::Drawing::from_bytes(&out).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(d2.errors.is_empty(), "{name}: {:?}", d2.errors);
        assert_eq!(d2.objects.len(), d.objects.len(), "{name}");
        if let Some(h) = edited {
            let o = d2.object(
                behin_dwg::bits::HandleRef::new(0, h.value)
                    .resolve(behin_dwg::bits::Handle(0))
                    .unwrap(),
            );
            match o.map(|o| &o.data) {
                Some(ObjectData::Line(l)) => assert_eq!(l.start.x, 12345.5, "{name}"),
                other => panic!("{name}: edited line missing: {other:?}"),
            }
        }
        assert!(
            d2.objects.iter().any(
                |o| matches!(&o.data, ObjectData::Layer(l) if l.entry.name.ends_with("_renamed"))
            ),
            "{name}: renamed layer missing"
        );
    }
}

/// Every EED block decodes into items that encode back to the same bytes.
#[test]
fn eed_roundtrip() {
    let mut total = 0;
    let mut failures = Vec::new();
    for name in SAMPLES {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/libredwg")
            .join(name);
        let Ok(file) = std::fs::read(path) else {
            continue;
        };
        let d = behin_dwg::Drawing::from_bytes(&file).unwrap();
        let cp = Codepage(d.info.codepage);
        for o in &d.objects {
            for e in &o.eed {
                total += 1;
                match behin_dwg::eed::decode(&e.data, d.version, cp) {
                    Ok(items) => {
                        if behin_dwg::eed::encode(&items, d.version, cp).unwrap() != e.data {
                            failures.push(format!(
                                "{name} {:X}: re-encode differs {items:?}",
                                o.handle.value
                            ));
                        }
                    }
                    Err(err) => failures.push(format!("{name} {:X}: {err}", o.handle.value)),
                }
            }
        }
    }
    eprintln!("{total} EED blocks");
    assert!(
        failures.is_empty(),
        "{:#?}",
        &failures[..failures.len().min(10)]
    );
}

/// The informational sections parse and write back unchanged.
#[test]
fn info_sections_roundtrip() {
    use behin_dwg::sections::info::*;
    let mut seen = BTreeMap::<&str, usize>::new();
    for name in SAMPLES {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/libredwg")
            .join(name);
        let Ok(file) = std::fs::read(path) else {
            continue;
        };
        let d = behin_dwg::Drawing::from_bytes(&file).unwrap();
        let (v, cp) = (d.version, Codepage(d.info.codepage));
        let check = |sec: &str, out: Vec<u8>, orig: &[u8]| assert_same(name, sec, &out, orig);
        for sec in [
            "AcDb:SummaryInfo",
            "AcDb:AppInfo",
            "AcDb:FileDepList",
            "AcDb:RevHistory",
            "AcDb:Security",
            "AcDb:ObjFreeSpace",
            "AcDb:Template",
            "AcDb:AuxHeader",
        ] {
            let Some(data) = d.section(sec) else { continue };
            *seen.entry(sec).or_default() += 1;
            fn ok<T>(r: behin_dwg::Result<T>, what: &str) -> T {
                r.unwrap_or_else(|err| panic!("{what}: {err}"))
            }
            let w = format!("{name} {sec}");
            match sec {
                "AcDb:SummaryInfo" => check(
                    sec,
                    ok(SummaryInfo::read(data, v, cp), &w).write(v, cp),
                    data,
                ),
                "AcDb:AppInfo" => check(sec, ok(AppInfo::read(data, v, cp), &w).write(v, cp), data),
                "AcDb:FileDepList" => {
                    check(sec, ok(FileDepList::read(data, cp), &w).write(cp), data)
                }
                "AcDb:RevHistory" => check(sec, ok(RevHistory::read(data), &w).write(), data),
                "AcDb:Security" => check(sec, ok(Security::read(data, cp), &w).write(cp), data),
                "AcDb:ObjFreeSpace" => {
                    check(sec, ok(ObjFreeSpace::read(data, v), &w).write(v), data)
                }
                "AcDb:Template" => check(sec, ok(Template::read(data, v), &w).write(v), data),
                "AcDb:AuxHeader" => {
                    let a = ok(AuxHeader::read(data, v), &w);
                    assert!(
                        a.tail.is_empty(),
                        "{name}: AuxHeader has {} unparsed bytes",
                        a.tail.len()
                    );
                    check(sec, a.write(), data)
                }
                _ => unreachable!(),
            }
        }
    }
    eprintln!("checked {seen:?}");
}

/// DataStorage records resolve to objects; ACIS ones hold complete SAB streams.
#[test]
fn data_storage_records() {
    let mut acis = 0;
    for name in SAMPLES {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/libredwg")
            .join(name);
        let Ok(file) = std::fs::read(path) else {
            continue;
        };
        let d = behin_dwg::Drawing::from_bytes(&file).unwrap();
        let Some(ds) = d.data_storage() else { continue };
        let ds = ds.unwrap_or_else(|e| panic!("{name}: {e}"));
        for (h, bytes) in &ds.records {
            let o = d.objects.iter().find(|o| o.handle.value == *h);
            let ty = o
                .map(|o| o.type_name.as_str())
                .unwrap_or_else(|| panic!("{name}: record for missing handle {h:X}"));
            if matches!(ty, "REGION" | "3DSOLID" | "BODY") {
                // SAB streams; the "End-of-ASM-data" trailer is token-encoded.
                assert!(
                    (bytes.starts_with(b"ACIS BinaryFile") || bytes.starts_with(b"ASM BinaryFile"))
                        && bytes.ends_with(b"data"),
                    "{name} {h:X}"
                );
                acis += 1;
            }
        }
    }
    eprintln!("{acis} ACIS records");
}

/// Preview images parse, and still do after writing (their absolute addresses
/// follow the image to its new position).
#[test]
fn preview_images() {
    for name in SAMPLES {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/libredwg")
            .join(name);
        let Ok(file) = std::fs::read(path) else {
            continue;
        };
        let d = behin_dwg::Drawing::from_bytes(&file).unwrap();
        let Some(images) = d.preview() else { continue };
        let images = images.unwrap_or_else(|e| panic!("{name}: {e}"));
        // The same images, read without decoding the drawing.
        assert_eq!(
            behin_dwg::drawing::preview_images(&file).unwrap(),
            images,
            "{name}"
        );
        let seeker = u32::from_le_bytes(file[0x0D..0x11].try_into().unwrap());
        assert_eq!(
            behin_dwg::sections::preview::base_of(d.section("AcDb:Preview").unwrap()),
            Some(seeker),
            "{name}"
        );
        let out = d.to_bytes().unwrap();
        let d2 = behin_dwg::Drawing::from_bytes(&out).unwrap();
        let seeker2 = u32::from_le_bytes(out[0x0D..0x11].try_into().unwrap());
        assert_eq!(
            behin_dwg::sections::preview::base_of(d2.section("AcDb:Preview").unwrap()),
            Some(seeker2),
            "{name} written"
        );
        assert_eq!(d2.preview().unwrap().unwrap(), images, "{name} written");
        eprintln!(
            "{name}: {:?}",
            images
                .iter()
                .map(|i| (i.kind, i.data.len()))
                .collect::<Vec<_>>()
        );
    }
}

/// Graphics blobs decode into primitives and encode back unchanged.
#[test]
fn proxy_graphics_roundtrip() {
    use behin_dwg::graphics::Primitive;
    let (mut blobs, mut typed, mut raw) = (0, 0, BTreeMap::<u32, usize>::new());
    for name in SAMPLES {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/libredwg")
            .join(name);
        let Ok(file) = std::fs::read(path) else {
            continue;
        };
        let d = behin_dwg::Drawing::from_bytes(&file).unwrap();
        let cp = Codepage(d.info.codepage);
        for o in &d.objects {
            let Some(g) = &o.graphics else { continue };
            blobs += 1;
            let pg = behin_dwg::graphics::decode(g, cp)
                .unwrap_or_else(|e| panic!("{name} {:X}: {e}", o.handle.value));
            assert_eq!(
                &behin_dwg::graphics::encode(&pg, cp),
                g,
                "{name} {:X}",
                o.handle.value
            );
            for c in &pg.chunks {
                match c.primitive {
                    Primitive::Raw(_) => *raw.entry(c.kind).or_default() += 1,
                    _ => typed += 1,
                }
            }
        }
    }
    eprintln!("{blobs} blobs, {typed} typed chunks, raw by type {raw:?}");
}

/// Releasing the raw objects buffer frees it (all but the bytes before the
/// first object) and changes nothing that is written: every container writes
/// the same bytes before and after.
#[test]
fn released_object_bytes_write_the_same() {
    for name in SAMPLES {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/libredwg")
            .join(name);
        let Ok(file) = std::fs::read(path) else {
            continue;
        };
        let mut d = behin_dwg::Drawing::from_bytes(&file).unwrap_or_else(|e| panic!("{name}: {e}"));
        let before = d.to_bytes().unwrap_or_else(|e| panic!("{name}: {e}"));
        let raw = d.sections.objects.len();
        d.release_object_bytes();
        let first = d.object_map.entries.iter().map(|e| e.1).min().unwrap_or(0) as usize;
        assert_eq!(
            d.sections.objects.len(),
            first.min(raw),
            "{name}: kept only the prefix"
        );
        assert!(d.sections.objects.len() < raw, "{name}: nothing released");
        let after = d.to_bytes().unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_same(name, "written file after release", &after, &before);
        // The objects stay readable through the drawing.
        assert!(
            d.object(behin_dwg::bits::Handle(d.objects[0].handle.value))
                .is_some(),
            "{name}"
        );
    }
}
