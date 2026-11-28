//! Containers for drawings that were not read from a DWG file (for example
//! ones converted from DXF): the layout AutoCAD uses for each version, with the
//! auxiliary sections generated from the header variables.
//!
//! Constants follow the spec where it gives them and AutoCAD's files where it
//! does not (see ERRATA.md).

use std::collections::BTreeMap;

use super::second_header::SecondHeader;
use super::{FileInfo, Layout, Sections, r13, r2004, r2007};
use crate::sections::Value;
use crate::sections::info::{
    AppInfo, AuxHeader, JulianDate, ObjFreeSpace, RevHistory, SummaryInfo, Template,
};
use crate::sections::preview;
use crate::text::Codepage;
use crate::version::Version;

/// What the generated sections are made from.
#[derive(Debug, Clone, Default)]
pub struct NewFile<'a> {
    /// Header variables by name (without `$`); missing ones read as zero or empty.
    pub vars: Option<&'a BTreeMap<&'static str, Value>>,
    /// Number of objects in the drawing, for the object free-space section.
    pub num_objects: usize,
    /// `MEASUREMENT` value (0 imperial, 1 metric).
    pub measurement: u16,
    /// Name written as the last user to save the file.
    pub last_saved_by: String,
}

/// The file info AutoCAD writes for a version (application = AutoCAD 2018).
pub fn file_info(version: Version, codepage: u16) -> FileInfo {
    let (maint, zoot) = match version {
        Version::R13 => (0, 1),
        Version::R14 => (0, 1),
        Version::R2000 => (0, 1),
        _ => (0, 3),
    };
    FileInfo {
        maint_version: maint,
        zero_one_or_three: zoot,
        app_version: 33,
        app_maint_version: 29,
        codepage,
    }
}

fn var_i64(vars: Option<&BTreeMap<&'static str, Value>>, name: &str) -> i64 {
    vars.and_then(|v| v.get(name))
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

fn var_handle(vars: Option<&BTreeMap<&'static str, Value>>, name: &str) -> u64 {
    match vars.and_then(|v| v.get(name)) {
        Some(Value::Handle(h)) => h.value,
        _ => 0,
    }
}

/// The AuxHeader DWG version code (§27).
fn aux_version(v: Version) -> i16 {
    match v {
        Version::R13 => 19,
        Version::R14 => 21,
        Version::R2000 => 23,
        Version::R2004 => 25,
        Version::R2007 => 27,
        Version::R2010 => 29,
        Version::R2013 => 31,
        Version::R2018 => 33,
    }
}

/// The generated auxiliary sections, by DWG section name.
pub fn generated_sections(
    version: Version,
    info: &FileInfo,
    f: &NewFile,
) -> Vec<(&'static str, Vec<u8>)> {
    let vars = f.vars;
    let date = |day: &str, ms: &str| JulianDate {
        day: var_i64(vars, day) as i32,
        ms: var_i64(vars, ms) as i32,
    };
    let created = date("TDCREATE_DAY", "TDCREATE_MS");
    let updated = date("TDUPDATE_DAY", "TDUPDATE_MS");
    let handseed = var_handle(vars, "HANDSEED");
    let code = aux_version(version);
    let aux = AuxHeader {
        magic: [0xFF, 0x88, 0x01], // AutoCAD's value (the spec says 0x77)
        dwg_version: code,
        maint_version: info.maint_version as i16,
        num_saves: 1,
        minus_one: -1,
        num_saves_part1: 1,
        num_saves_part2: 0,
        zero0: 0,
        dwg_versions: [
            code,
            info.maint_version as i16,
            code,
            info.maint_version as i16,
        ],
        constants: [5, 0x893, 5, 0x893, 0, 1],
        zeros: [0; 5],
        created,
        updated,
        handseed: if handseed < 0x7FFF_FFFF {
            handseed as i32
        } else {
            -1
        },
        plot_stamp: 0,
        zero1: 0,
        saves_difference: 1,
        zeros2: [0; 3],
        num_saves2: 1,
        zeros3: [0; 4],
        r2018: (version >= Version::R2018).then_some([0; 3]),
        tail: Vec::new(),
    };
    let template = Template {
        description: if version.has_string_stream() {
            vec![0, 0]
        } else {
            Vec::new()
        },
        measurement: f.measurement,
        tail: Vec::new(),
    };
    let mut out = vec![
        ("AcDb:AuxHeader", aux.write()),
        ("AcDb:Template", template.write(version)),
        ("AcDb:Preview", empty_preview()),
    ];
    if version >= Version::R2004 {
        let cp = Codepage(info.codepage);
        let ofs = ObjFreeSpace {
            zero: 0,
            approx_objects: f.num_objects as u64,
            updated,
            objects_offset: (version < Version::R2007).then_some(0),
            values: vec![(50, 0), (100, 0), (512, 0), (0xFFFF_FFFF, 0)],
            tail: Vec::new(),
        };
        let summary = SummaryInfo {
            last_saved_by: f.last_saved_by.clone(),
            created,
            modified: updated,
            ..Default::default()
        };
        let app = AppInfo {
            unknown0: Some(2),
            name: "AppInfoDataList".into(),
            unknown1: 3,
            version: env!("CARGO_PKG_VERSION").into(),
            comment: "Written by the dwg Rust crate".into(),
            product: format!(
                "<ProductInformation name =\"dwg (Rust)\" build_version=\"{}\" registry_version=\"\" install_id_string=\"\" registry_localeID=\"1033\"/>",
                env!("CARGO_PKG_VERSION")
            ),
            app_version: Some(env!("CARGO_PKG_VERSION").into()),
            ..Default::default()
        };
        out.push(("AcDb:ObjFreeSpace", ofs.write(version)));
        out.push((
            "AcDb:RevHistory",
            RevHistory {
                values: vec![0, 0, 1, 0],
                tail: Vec::new(),
            }
            .write(),
        ));
        out.push(("AcDb:SummaryInfo", summary.write(version, cp)));
        out.push(("AcDb:AppInfo", app.write(version, cp)));
    }
    out
}

/// A preview section with no images.
pub fn empty_preview() -> Vec<u8> {
    let mut v = preview::START_SENTINEL.to_vec();
    v.extend_from_slice(&1u32.to_le_bytes());
    v.push(0);
    v.extend_from_slice(&preview::END_SENTINEL);
    v
}

/// Sections for a new file of `version`. The header, classes, object map and
/// objects are filled in when the drawing is written.
pub fn sections(version: Version, info: FileInfo, f: &NewFile) -> Sections {
    let generated = generated_sections(version, &info, f);
    let get = |name: &str| {
        generated
            .iter()
            .find(|g| g.0 == name)
            .map(|g| g.1.clone())
            .unwrap_or_default()
    };
    let layout = match version.container() {
        crate::version::Container::R13 => {
            Layout::R13(Box::new(r13_layout(version, &info, f, &get)))
        }
        crate::version::Container::R2004 => {
            Layout::R2004(Box::new(r2004_container(version, &info, &generated)))
        }
        crate::version::Container::R2007 => {
            Layout::R2007(Box::new(r2007_container(version, &info, &generated)))
        }
    };
    Sections {
        version,
        info,
        header: Vec::new(),
        classes: Vec::new(),
        handles: Vec::new(),
        objects: Vec::new(),
        layout,
    }
}

fn r13_layout(
    version: Version,
    info: &FileInfo,
    f: &NewFile,
    get: &dyn Fn(&str) -> Vec<u8>,
) -> r13::Layout {
    use r13::Region;
    let r2000 = version >= Version::R2000;
    let n_locators = if r2000 { 6 } else { 5 };
    let locators = (0..n_locators)
        .map(|n| r13::Locator {
            number: n,
            seeker: 0,
            size: 0,
        })
        .collect();
    let mut regions = vec![Region::FileHeader];
    if r2000 {
        regions.push(Region::Locator(5));
    }
    regions.extend([
        Region::Image,
        Region::Locator(0),
        Region::Locator(1),
        Region::Gap(0x0DCAu32.to_le_bytes().to_vec()),
        Region::Objects,
        Region::Locator(2),
        Region::SecondHeader,
        Region::Locator(4),
    ]);
    let mut raw_locators = vec![(4, get("AcDb:Template"))];
    if r2000 {
        raw_locators.push((5, get("AcDb:AuxHeader")));
    }
    // §26: handle records 0 HANDSEED, 1–9 table controls, 10 VX control,
    // 11 named objects dictionary, 12 default MLINESTYLE, 13 group dictionary.
    let hv = |name: &str| var_handle(f.vars, name);
    let mlinestyle = hv("CMLSTYLE");
    let values = [
        hv("HANDSEED"),
        hv("BLOCK_CONTROL_OBJECT"),
        hv("LAYER_CONTROL_OBJECT"),
        hv("STYLE_CONTROL_OBJECT"),
        hv("LTYPE_CONTROL_OBJECT"),
        hv("VIEW_CONTROL_OBJECT"),
        hv("UCS_CONTROL_OBJECT"),
        hv("VPORT_CONTROL_OBJECT"),
        hv("APPID_CONTROL_OBJECT"),
        hv("DIMSTYLE_CONTROL_OBJECT"),
        hv("VX_CONTROL_OBJECT"),
        hv("DICTIONARY_NAMED_OBJECTS"),
        mlinestyle,
        hv("DICTIONARY_ACAD_GROUP"),
    ];
    let handles = values
        .iter()
        .enumerate()
        .map(|(i, &h)| {
            let bytes: Vec<u8> = h
                .to_be_bytes()
                .iter()
                .copied()
                .skip_while(|&b| b == 0)
                .collect();
            (i as u8, if bytes.is_empty() { vec![0] } else { bytes })
        })
        .collect();
    let mut magic = [0u8; 6];
    magic.copy_from_slice(version.magic());
    let version_code = match version {
        Version::R13 => 4,
        Version::R14 => 5,
        _ => 6,
    };
    let second = SecondHeader {
        address: 0,
        version: magic,
        zeros: [0; 5],
        maint_version: info.maint_version,
        bits4: 0,
        unknown: vec![0x10, 0x84, 0x74, 0x78, 0x01, version_code],
        records: (0..n_locators).map(|n| (n, 0, 0)).collect(),
        handles,
        pad: (0, 0),
        junk: [0; 8],
    };
    r13::Layout {
        file_header: r13::FileHeader {
            info: info.clone(),
            reserved: [0; 5],
            image_seeker: 0,
            locators,
        },
        regions,
        raw_locators,
        image: get("AcDb:Preview"),
        second_header: Some(second),
    }
}

/// (name, id, max page size, compressed) of AutoCAD's R2004-family sections.
const R2004_SECTIONS: &[(&str, u32, u32, u32)] = &[
    ("AcDb:AppInfo", 11, 0x300, 1),
    ("AcDb:Preview", 10, 0x400, 1),
    ("AcDb:SummaryInfo", 9, 0x80, 1),
    ("AcDb:RevHistory", 8, 0x7400, 2),
    ("AcDb:AcDbObjects", 7, 0x7400, 2),
    ("AcDb:ObjFreeSpace", 6, 0x7400, 2),
    ("AcDb:Template", 5, 0x7400, 2),
    ("AcDb:Handles", 4, 0x7400, 2),
    ("AcDb:Classes", 3, 0x7400, 2),
    ("AcDb:AuxHeader", 2, 0x7400, 2),
    ("AcDb:Header", 1, 0x7400, 2),
];

fn r2004_container(
    version: Version,
    info: &FileInfo,
    generated: &[(&'static str, Vec<u8>)],
) -> r2004::Container {
    let mut plain = [0u8; 0x80];
    plain[..6].copy_from_slice(version.magic());
    plain[0x0B] = info.maint_version;
    plain[0x0C] = info.zero_one_or_three;
    plain[0x11] = info.app_version;
    plain[0x12] = info.app_maint_version;
    plain[0x13..0x15].copy_from_slice(&info.codepage.to_le_bytes());
    plain[0x28..0x2C].copy_from_slice(&0x80u32.to_le_bytes());
    // The encrypted header data (§4.1): constants; the writer fills the rest.
    let mut raw = [0u8; 0x6C];
    raw[..12].copy_from_slice(r2004::FILE_ID);
    let put =
        |raw: &mut [u8; 0x6C], at: usize, v: u32| raw[at..at + 4].copy_from_slice(&v.to_le_bytes());
    put(&mut raw, 0x10, 0x6C);
    put(&mut raw, 0x14, 4);
    put(&mut raw, 0x24, 1);
    put(&mut raw, 0x44, 0x20);
    put(&mut raw, 0x48, 0x80);
    put(&mut raw, 0x4C, 0x40);
    let mut descs = vec![r2004::SectionDesc {
        size: 0,
        page_count: 0,
        max_page_size: 0x7400,
        unknown: 1,
        compressed: 2,
        id: 0,
        encrypted: 0,
        name: String::new(),
        pages: Vec::new(),
    }];
    let mut data = Vec::new();
    for &(name, id, max, compressed) in R2004_SECTIONS {
        let content = generated
            .iter()
            .find(|g| g.0 == name)
            .map(|g| g.1.clone())
            .unwrap_or_default();
        // Uncompressed sections use pages just large enough (multiples of 0x80 or 0x400).
        let max = if compressed == 1 {
            (content.len() as u32).next_multiple_of(max).max(max)
        } else {
            max
        };
        descs.push(r2004::SectionDesc {
            size: 0,
            page_count: 0,
            max_page_size: max,
            unknown: 1,
            compressed,
            id,
            encrypted: 0,
            name: name.to_string(),
            pages: Vec::new(),
        });
        data.push((name.to_string(), content));
    }
    let n = descs.len() as u32;
    r2004::Container {
        header: r2004::FileHeader {
            info: info.clone(),
            plain,
            data: r2004::HeaderData { raw },
        },
        pages: Vec::new(),
        map: r2004::SectionMap {
            prefix: [n, 2, 0x7400, 0, n],
            sections: descs,
        },
        sections: data,
    }
}

/// (name, max size, hashcode, encoding) of AutoCAD's R2007 sections.
const R2007_SECTIONS: &[(&str, u64, u64, u64)] = &[
    ("AcDb:AppInfo", 0x300, 0x3fa0_043e, 1),
    ("AcDb:Preview", 0x400, 0x40aa_0473, 1),
    ("AcDb:SummaryInfo", 0x80, 0x717a_060f, 1),
    ("AcDb:RevHistory", 0x1000, 0x60a2_05b3, 4),
    ("AcDb:AcDbObjects", 0xF800, 0x674c_05a9, 4),
    ("AcDb:ObjFreeSpace", 0xF800, 0x77e2_061f, 4),
    ("AcDb:Template", 0x400, 0x4a14_04ce, 4),
    ("AcDb:Handles", 0xF800, 0x3f6e_0450, 4),
    ("AcDb:Classes", 0xF800, 0x3f54_045f, 4),
    ("AcDb:AuxHeader", 0x800, 0x54f0_050a, 4),
    ("AcDb:Header", 0x800, 0x32b8_03d9, 4),
];

fn r2007_container(
    version: Version,
    info: &FileInfo,
    generated: &[(&'static str, Vec<u8>)],
) -> r2007::Container {
    let mut meta = vec![0u8; 0x80];
    meta[..6].copy_from_slice(version.magic());
    meta[0x0B] = info.maint_version;
    meta[0x0C] = info.zero_one_or_three;
    meta[0x11] = info.app_version;
    meta[0x12] = info.app_maint_version;
    meta[0x13..0x15].copy_from_slice(&info.codepage.to_le_bytes());
    meta[0x28..0x2C].copy_from_slice(&0x80u32.to_le_bytes());
    // File header data (§5.2): constants; the writer fills the rest.
    let mut raw = vec![0u8; 0x110];
    let set =
        |raw: &mut Vec<u8>, at: usize, v: u64| raw[at..at + 8].copy_from_slice(&v.to_le_bytes());
    set(&mut raw, 0x70, 0x20);
    set(&mut raw, 0x78, 0x40);
    set(&mut raw, 0x88, 0xF800);
    set(&mut raw, 0x90, 4);
    set(&mut raw, 0x98, 1);
    set(&mut raw, 0xE8, 0x0006_0100);
    set(&mut raw, 0x100, 0x4D4C_5752_6420_7273); // the seed for padding and checks
    let mut sections = Vec::new();
    let mut data = Vec::new();
    for &(name, max, hash, encoding) in R2007_SECTIONS {
        let content = generated
            .iter()
            .find(|g| g.0 == name)
            .map(|g| g.1.clone())
            .unwrap_or_default();
        let max = if encoding == 1 {
            (content.len() as u64).next_multiple_of(max).max(max)
        } else {
            max
        };
        sections.push(r2007::SectionDesc {
            data_size: 0,
            max_size: max,
            encryption: 0,
            hashcode: hash,
            unknown: 0,
            encoding,
            name: name.to_string(),
            pages: Vec::new(),
        });
        data.push((name.to_string(), content));
    }
    sections.push(r2007::SectionDesc {
        data_size: 0,
        max_size: 0xF800,
        encryption: 0,
        hashcode: 0,
        unknown: 0,
        encoding: 4,
        name: String::new(),
        pages: Vec::new(),
    });
    r2007::Container {
        header: r2007::FileHeader {
            info: info.clone(),
            meta,
            raw,
        },
        pages: Vec::new(),
        sections,
        data,
    }
}
