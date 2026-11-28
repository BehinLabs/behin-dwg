//! The HEADER section: DWG header variables ⇄ `$NAME` groups.
//!
//! Most variables map one to one by name (see [`HEADER_CODES`]). The rest are
//! stored differently in the two formats:
//!
//! | DXF | DWG |
//! |-----|-----|
//! | `$ACADVER`, `$ACADMAINTVER`, `$DWGCODEPAGE` | file header |
//! | `$LASTSAVEDBY` | AcDb:SummaryInfo |
//! | `$MEASUREMENT` | AcDb:Template |
//! | `$TDCREATE` … `$TDUSRTIMER` (Julian date as a real) | `…_DAY`/`…_MS` pairs |
//! | `$CELWEIGHT`, `$ENDCAPS`, `$JOINSTYLE`, `$LWDISPLAY`, `$XEDIT`, `$EXTNAMES`, `$PSTYLEMODE`, `$OLESTARTUP` | bits of `FLAGS` |
//! | `$MENU`, `$OBSCOLOR`, `$OBSLTYPE` | `MENUNAME`, `OBSCUREDCOLOR`, `OBSCUREDLTYPE` |
//! | `$REALWORLDSCALE`, `$SHADOWPLANELOCATION` | `UNKNOWN_24`, `UNKNOWN_25` |
//!
//! Handle variables whose DXF code is a string code (1–9) are written as the
//! referenced record's name.

use std::collections::BTreeMap;

use super::header_codes::HEADER_CODES;
use super::io::{NameTable, Names, num_value};
use super::tags::{Tag, Value as DxfValue};
use crate::bits::{CmColor, HandleRef, Point2, Point3};
use crate::sections::header::Value;
use crate::sections::header_vars::{Cond, Ty, VARS};
use crate::version::Version;

/// Values the HEADER section holds that are not DWG header variables.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HeaderExtras {
    /// Maintenance version (`$ACADMAINTVER`); 0 when absent.
    pub maint_version: i32,
    /// DWG codepage number (from `$DWGCODEPAGE`); the default codepage when absent.
    pub codepage: u16,
    /// `$LASTSAVEDBY` (R2004+), when present.
    pub last_saved_by: Option<String>,
    /// `$MEASUREMENT` (0 imperial, 1 metric), when present.
    pub measurement: Option<u16>,
}

/// The lineweight values (1/100 mm) of the DWG lineweight indices 0–23; 29, 30
/// and 31 are BYLAYER (-1), BYBLOCK (-2) and DEFAULT (-3).
pub const LINEWEIGHTS: [i16; 24] = [
    0, 5, 9, 13, 15, 18, 20, 25, 30, 35, 40, 50, 53, 60, 70, 80, 90, 100, 106, 120, 140, 158, 200,
    211,
];

/// The lineweight in 1/100 mm for a DWG lineweight index; 29, 30 and 31 give -1 (BYLAYER), -2 (BYBLOCK) and -3 (DEFAULT), and an unknown index gives -3.
pub fn lineweight_from_index(i: u8) -> i16 {
    match i {
        29 => -1,
        30 => -2,
        31 => -3,
        i => LINEWEIGHTS.get(i as usize).copied().unwrap_or(-3),
    }
}

/// The DWG lineweight index for a lineweight in 1/100 mm (the first index at least that wide, else the widest); -1, -2 and -3 give 29, 30 and 31.
pub fn lineweight_to_index(w: i16) -> u8 {
    match w {
        -1 => 29,
        -2 => 30,
        -3 => 31,
        w => LINEWEIGHTS
            .iter()
            .position(|&x| x >= w)
            .unwrap_or(LINEWEIGHTS.len() - 1) as u8,
    }
}

/// The ACI index of a CMC colour. From R2004 the index is in the RGB word:
/// method byte 0xC0 BYLAYER, 0xC1 BYBLOCK, 0xC2 true colour, 0xC3 ACI.
pub fn cmc_index(c: &CmColor) -> i16 {
    match c.rgb >> 24 {
        0xC0 => 256,
        0xC1 => 0,
        0xC3 => (c.rgb & 0xFF) as i16,
        // "None" (cell backgrounds): ACI 257.
        0xC8 => 257,
        // A true colour: the nearest ACI colour (unless one was stored).
        0xC2 if c.index == 0 => super::aci::nearest(c.rgb & 0xFF_FFFF),
        _ => c.index,
    }
}

/// A CMC colour from an ACI index and optional RGB (true colour).
pub fn cmc_from_index(index: i16, rgb: Option<u32>, v: Version) -> CmColor {
    if v < Version::R2004 {
        return CmColor {
            index,
            ..Default::default()
        };
    }
    let word = match (rgb, index) {
        (Some(rgb), _) => 0xC200_0000 | (rgb & 0xFF_FFFF),
        (None, 256) => 0xC000_0000,
        (None, 0) => 0xC100_0000,
        (None, 257) => 0xC800_0000,
        (None, i) => 0xC300_0000 | (i as u32 & 0xFF),
    };
    CmColor {
        index: 0,
        rgb: word,
        ..Default::default()
    }
}

/// The DXF version string (`$ACADVER`).
pub fn acadver(v: Version) -> &'static str {
    std::str::from_utf8(v.magic()).unwrap_or("AC1015")
}

/// The version for an `$ACADVER` string such as `AC1015`; `None` if unknown.
pub fn version_from_acadver(s: &str) -> Option<Version> {
    Version::from_magic(s.trim().as_bytes()).ok()
}

/// The table a name-valued handle variable refers to.
fn name_table(var: &str) -> Option<NameTable> {
    Some(match var {
        "TEXTSTYLE" | "DIMTXSTY" => NameTable::Style,
        "CLAYER" => NameTable::Layer,
        "CELTYPE" | "DIMLTYPE" | "DIMLTEX1" | "DIMLTEX2" => NameTable::Ltype,
        "DIMSTYLE" => NameTable::DimStyle,
        "DIMBLK" | "DIMBLK1" | "DIMBLK2" | "DIMLDRBLK" => NameTable::Block,
        "CMLSTYLE" => NameTable::MlineStyle,
        n if n.contains("UCS") => NameTable::Ucs,
        _ => return None,
    })
}

/// `FLAGS` bits: (DXF name, mask, inverted).
const FLAG_BITS: [(&str, u32, bool); 6] = [
    ("LWDISPLAY", 0x200, true),
    ("XEDIT", 0x400, true),
    ("EXTNAMES", 0x800, false),
    ("PSTYLEMODE", 0x2000, false),
    ("OLESTARTUP", 0x4000, false),
    ("", 0, false),
];

const DATES: [(&str, &str, &str); 6] = [
    ("TDCREATE", "TDCREATE_DAY", "TDCREATE_MS"),
    ("TDUCREATE", "TDCREATE_DAY", "TDCREATE_MS"),
    ("TDUPDATE", "TDUPDATE_DAY", "TDUPDATE_MS"),
    ("TDUUPDATE", "TDUPDATE_DAY", "TDUPDATE_MS"),
    ("TDINDWG", "TDINDWG_DAYS", "TDINDWG_MS"),
    ("TDUSRTIMER", "TDUSRTIMER_DAYS", "TDUSRTIMER_MS"),
];

fn renamed(dxf: &str) -> &str {
    match dxf {
        "MENU" => "MENUNAME",
        "OBSCOLOR" => "OBSCUREDCOLOR",
        "OBSLTYPE" => "OBSCUREDLTYPE",
        "REALWORLDSCALE" => "UNKNOWN_24",
        "SHADOWPLANELOCATION" => "UNKNOWN_25",
        n => n,
    }
}

fn int(vars: &BTreeMap<&'static str, Value>, name: &str) -> i64 {
    vars.get(name).and_then(Value::as_i64).unwrap_or(0)
}

/// The HEADER section's tags (without `SECTION`/`ENDSEC`).
pub fn write(
    vars: &BTreeMap<&'static str, Value>,
    version: Version,
    extras: &HeaderExtras,
    names: &dyn Names,
) -> Vec<Tag> {
    let mut out = Vec::new();
    let flags = int(vars, "FLAGS") as u32;
    for &(name, lo, hi, codes) in HEADER_CODES {
        if version < lo || version > hi {
            continue;
        }
        let code = codes[0];
        let one = |v: DxfValue| vec![Tag::new(code, v)];
        let tags: Vec<Tag> = match name {
            "ACADVER" => one(DxfValue::Str(acadver(version).into())),
            "ACADMAINTVER" => one(num_value(code, extras.maint_version)),
            "DWGCODEPAGE" => one(DxfValue::Str(
                crate::text::Codepage(extras.codepage)
                    .name()
                    .unwrap_or("ANSI_1252")
                    .into(),
            )),
            "LASTSAVEDBY" => match &extras.last_saved_by {
                Some(s) => one(DxfValue::Str(s.clone())),
                None => continue,
            },
            "MEASUREMENT" => one(num_value(code, extras.measurement.unwrap_or(0))),
            "HANDLING" => one(num_value(code, 1)),
            "SAVEIMAGES" => one(num_value(code, 0)),
            "CELWEIGHT" => one(num_value(code, lineweight_from_index((flags & 0x1F) as u8))),
            "ENDCAPS" => one(num_value(code, (flags & 0x60) >> 5)),
            "JOINSTYLE" => one(num_value(code, (flags & 0x180) >> 7)),
            n if FLAG_BITS.iter().any(|f| f.0 == n) => {
                let (_, mask, inv) = FLAG_BITS.iter().find(|f| f.0 == n).copied().unwrap();
                one(num_value(code, (flags & mask != 0) != inv))
            }
            n if DATES.iter().any(|d| d.0 == n) => {
                let (_, day, ms) = DATES.iter().find(|d| d.0 == n).copied().unwrap();
                if !vars.contains_key(day) {
                    continue;
                }
                let v = int(vars, day) as f64 + int(vars, ms) as f64 / 86_400_000.0;
                one(DxfValue::Real(v))
            }
            n => {
                let Some(v) = vars.get(renamed(n)) else {
                    continue;
                };
                match value_tags(n, v, codes, names) {
                    Some(t) => t,
                    None => continue,
                }
            }
        };
        out.push(Tag::str(9, format!("${name}")));
        out.extend(tags);
    }
    out
}

fn value_tags(_name: &str, v: &Value, codes: &[i16], names: &dyn Names) -> Option<Vec<Tag>> {
    let code = codes[0];
    let pts = |c: &[f64]| {
        codes
            .iter()
            .zip(c)
            .map(|(&k, &x)| Tag::new(k, DxfValue::Real(x)))
            .collect()
    };
    Some(match v {
        Value::Point3(p) => pts(&[p.x, p.y, p.z]),
        Value::Point2(p) => pts(&[p.x, p.y, 0.0]),
        Value::Text(s) => vec![Tag::str(code, s.clone())],
        Value::Handle(h) => {
            if super::tags::kind(code) == super::tags::Kind::Str {
                let n = if h.value == 0 {
                    String::new()
                } else {
                    names.name_of(h.value).unwrap_or_default()
                };
                vec![Tag::str(code, n)]
            } else {
                vec![Tag::new(code, DxfValue::Handle(h.value))]
            }
        }
        Value::Color(c) => vec![Tag::new(code, num_value(code, cmc_index(c)))],
        Value::Double(x) => vec![Tag::new(code, num_value(code, *x))],
        other => vec![Tag::new(code, num_value(code, other.as_i64()?))],
    })
}

/// The `$NAME` groups of a HEADER section.
#[derive(Debug, Clone, Default)]
pub struct HeaderTags {
    /// The tags after each group code 9 marker, keyed by variable name without `$`.
    pub groups: BTreeMap<String, Vec<Tag>>,
}

impl HeaderTags {
    /// Splits the tags of a HEADER section into groups at each group code 9 (`$NAME`) tag.
    pub fn parse(section: &[Tag]) -> HeaderTags {
        let mut groups: BTreeMap<String, Vec<Tag>> = BTreeMap::new();
        let mut cur: Option<String> = None;
        for t in section {
            if t.code == 9 {
                let n = t
                    .value
                    .as_str()
                    .unwrap_or_default()
                    .trim_start_matches('$')
                    .to_string();
                groups.entry(n.clone()).or_default();
                cur = Some(n);
            } else if let Some(n) = &cur {
                groups.get_mut(n).unwrap().push(t.clone());
            }
        }
        HeaderTags { groups }
    }

    fn first(&self, name: &str) -> Option<&DxfValue> {
        self.groups.get(name)?.first().map(|t| &t.value)
    }

    /// The version given by `$ACADVER`, if present and known.
    pub fn version(&self) -> Option<Version> {
        version_from_acadver(self.first("ACADVER")?.as_str()?)
    }

    /// The values read from `$ACADMAINTVER`, `$DWGCODEPAGE`, `$LASTSAVEDBY` and `$MEASUREMENT`, with defaults for missing ones.
    pub fn extras(&self) -> HeaderExtras {
        HeaderExtras {
            maint_version: self
                .first("ACADMAINTVER")
                .and_then(DxfValue::as_i64)
                .unwrap_or(0) as i32,
            codepage: self
                .first("DWGCODEPAGE")
                .and_then(DxfValue::as_str)
                .and_then(crate::text::Codepage::from_name)
                .unwrap_or_default()
                .0,
            last_saved_by: self
                .first("LASTSAVEDBY")
                .and_then(DxfValue::as_str)
                .map(str::to_string),
            measurement: self
                .first("MEASUREMENT")
                .and_then(DxfValue::as_i64)
                .map(|v| v as u16),
        }
    }

    /// The DWG header variables for `version`. Variables the DXF lacks get
    /// AutoCAD's defaults (or zero).
    pub fn to_vars(&self, version: Version, names: &dyn Names) -> BTreeMap<&'static str, Value> {
        let mut vars: BTreeMap<&'static str, Value> = BTreeMap::new();
        // DWG names that DXF stores under another name.
        let dxf_name = |dwg: &str| -> String {
            match dwg {
                "MENUNAME" => "MENU",
                "OBSCUREDCOLOR" => "OBSCOLOR",
                "OBSCUREDLTYPE" => "OBSLTYPE",
                "UNKNOWN_24" => "REALWORLDSCALE",
                "UNKNOWN_25" => "SHADOWPLANELOCATION",
                n => n,
            }
            .to_string()
        };
        let num = |n: &str| -> Option<f64> {
            self.first(n)?
                .as_f64()
                .or_else(|| self.first(n)?.as_i64().map(|v| v as f64))
        };
        for var in VARS.iter().filter(|v| v.present_in(version)) {
            if let Cond::IfEq(other, want) = var.cond
                && vars.get(other).and_then(Value::as_i64) != Some(want as i64)
            {
                continue;
            }
            let tags = self.groups.get(&dxf_name(var.name));
            let value = match tags {
                Some(tags) if !tags.is_empty() => from_tags(var.name, var.ty, tags, names, version),
                _ => None,
            };
            let value = value.unwrap_or_else(|| default_value(var.name, var.ty, version));
            vars.insert(var.name, value);
        }
        // Dates.
        for (dxf, day, ms) in DATES {
            // The UTC variants are not stored in DWG.
            if dxf == "TDUCREATE" || dxf == "TDUUPDATE" {
                continue;
            }
            if let Some(x) = num(dxf)
                && vars.contains_key(day)
            {
                let d = x.floor();
                vars.insert(day, Value::Long(d as i32));
                vars.insert(ms, Value::Long(((x - d) * 86_400_000.0).round() as i32));
            }
        }
        // FLAGS.
        if vars.contains_key("FLAGS") {
            let mut flags = int(&vars, "FLAGS") as u32;
            if let Some(w) = num("CELWEIGHT") {
                flags = (flags & !0x1F) | lineweight_to_index(w as i16) as u32;
            }
            if let Some(v) = num("ENDCAPS") {
                flags = (flags & !0x60) | ((v as u32 & 3) << 5);
            }
            if let Some(v) = num("JOINSTYLE") {
                flags = (flags & !0x180) | ((v as u32 & 3) << 7);
            }
            for (n, mask, inv) in FLAG_BITS {
                if let Some(v) = (!n.is_empty()).then(|| num(n)).flatten() {
                    if (v != 0.0) != inv {
                        flags |= mask;
                    } else {
                        flags &= !mask;
                    }
                }
            }
            vars.insert("FLAGS", Value::Long(flags as i32));
        }
        vars
    }
}

fn from_tags(
    name: &str,
    ty: Ty,
    tags: &[Tag],
    names: &dyn Names,
    version: Version,
) -> Option<Value> {
    let v = &tags[0].value;
    let real = |i: usize| tags.get(i).and_then(|t| t.value.as_f64()).unwrap_or(0.0);
    Some(match ty {
        Ty::B => Value::Bool(v.as_i64()? != 0),
        Ty::BS => Value::Short(v.as_i64()? as i16),
        Ty::BL => Value::Long(v.as_i64()? as i32),
        Ty::BLL => Value::LongLong(v.as_i64()? as u64),
        Ty::RC => Value::Byte(v.as_i64()? as u8),
        Ty::BD => Value::Double(v.as_f64()?),
        Ty::Rd2 => Value::Point2(Point2 {
            x: real(0),
            y: real(1),
        }),
        Ty::Bd3 => Value::Point3(Point3::new(real(0), real(1), real(2))),
        Ty::TV => Value::Text(v.as_str()?.to_string()),
        Ty::H | Ty::HData => {
            let h = match v {
                DxfValue::Str(s) => {
                    if s.is_empty() {
                        0
                    } else {
                        name_table(name)
                            .and_then(|t| names.handle_of(t, s))
                            .unwrap_or(0)
                    }
                }
                other => other
                    .as_handle()
                    .or_else(|| other.as_i64().map(|x| x as u64))?,
            };
            let code = if ty == Ty::HData {
                0
            } else {
                HandleRef::HARD_POINTER
            };
            Value::Handle(HandleRef::new(code, h))
        }
        Ty::CMC => Value::Color(cmc_from_index(v.as_i64()? as i16, None, version)),
    })
}

/// AutoCAD's defaults (acad.dwt, imperial) for variables a DXF file may leave out.
fn default_value(name: &str, ty: Ty, version: Version) -> Value {
    let d = match name {
        "LTSCALE"
        | "CELTSCALE"
        | "DIMSCALE"
        | "DIMLFAC"
        | "DIMTFAC"
        | "PSVPSCALE"
        | "CMLSCALE"
        | "FACETRES"
        | "UNKNOWN_UNIT2_RATIO"
        | "UNKNOWN_UNIT3_RATIO"
        | "UNKNOWN_UNIT4_RATIO"
        | "UNKNOWN_23"
        | "DIMALTMZF"
        | "DIMMZF" => 1.0,
        "TEXTSIZE" | "DIMASZ" | "DIMTXT" | "DIMEXE" | "DIMCEN" => 0.18,
        "DIMEXO" => 0.0625,
        "DIMDLI" => 0.38,
        "DIMGAP" => 0.09,
        "DIMALTF" => 25.4,
        "TRACEWID" | "PLINEWID" => 0.05,
        "SKETCHINC" => 0.1,
        "CHAMFERA" | "CHAMFERB" | "CHAMFERC" => 0.5,
        "DIMJOGANG" => std::f64::consts::FRAC_PI_4,
        "LENSLENGTH" => 50.0,
        "STEPSPERSEC" => 2.0,
        "STEPSIZE" => 6.0,
        "PSOLHEIGHT" => 4.0,
        "PSOLWIDTH" => 0.25,
        "LOFTANG1" | "LOFTANG2" => std::f64::consts::FRAC_PI_2,
        "LOFTMAG1" | "LOFTMAG2" => 0.0,
        "LATITUDE" => 37.795,
        "LONGITUDE" => -122.394,
        "3DDWFPREC" => 2.0,
        "LIMMAX_X" => 12.0,
        // Values the ODA writes for variables DXF does not have.
        "UNKNOWN_UNIT1_RATIO" => 412148564080.0,
        "UNKNOWN_54" | "UNKNOWN_55" | "UNKNOWN_56" | "UNKNOWN_57" => -1.0,
        // Integers.
        "ATTMODE" | "AUNITS" | "OSMODE" => 0.0,
        "LUNITS" | "COORDS" | "DIMTOLJ" | "DIMTZIN" | "DIMALTU" => 2.0,
        "LUPREC" | "DIMDEC" | "DIMTDEC" | "AUPREC" => 4.0,
        "DIMALTD" | "DIMALTTD" => 2.0,
        "ISOLINES" | "SURFTAB1" | "SURFTAB2" => 6.0,
        "SURFU" | "SURFV" | "SPLINESEGS" => 8.0,
        "SPLINETYPE" => 6.0,
        "SURFTYPE" => 6.0,
        "PDMODE" | "TILEMODE" => {
            if name == "TILEMODE" {
                1.0
            } else {
                0.0
            }
        }
        "MAXACTVP" => 64.0,
        "SHADEDGE" => 3.0,
        "SHADEDIF" => 70.0,
        "TEXTQLTY" => 50.0,
        "DIMLUNIT" | "INSUNITS" => {
            if name == "DIMLUNIT" {
                2.0
            } else {
                1.0
            }
        }
        "DIMDSEP" => 46.0,
        "DIMATFIT" | "DIMTMOVE" => {
            if name == "DIMATFIT" {
                3.0
            } else {
                0.0
            }
        }
        "DIMAZIN" | "DIMFRAC" => 0.0,
        "DIMLWD" | "DIMLWE" => -2.0,
        "TSTACKALIGN" => 1.0,
        "TSTACKSIZE" => 70.0,
        "FILLMODE" | "QTEXTMODE" | "REGENMODE" | "PSLTSCALE" | "DIMTOFL" | "DIMTIH" | "DIMTOH"
        | "DIMUPT" | "DIMASO" | "DIMSHO" | "VISRETAIN" | "DELOBJ" | "LIMCHECK" | "WORLDVIEW"
        | "UCSFOLLOW" | "PLINEGEN" | "MIRRTEXT" => match name {
            "FILLMODE" | "REGENMODE" | "PSLTSCALE" | "DIMTIH" | "DIMTOH" | "DIMASO" | "DIMSHO"
            | "VISRETAIN" | "DELOBJ" | "WORLDVIEW" => 1.0,
            _ => 0.0,
        },
        "DIMTFILLCLR" | "INTERFERECOLOR" => 0.0,
        "UNKNOWN_24" => 1.0,
        "FLAGS" => (0x1D | 0x200 | 0x800 | 0x2000) as f64,
        "HALOGAP" => 0.0,
        "OBSCUREDCOLOR" => 257.0,
        "INTERSECTIONCOLOR" => 257.0,
        "INDEXCTL" | "SORTENTS" => {
            if name == "SORTENTS" {
                127.0
            } else {
                0.0
            }
        }
        "XCLIPFRAME" | "DIMASSOC" => {
            if name == "DIMASSOC" {
                2.0
            } else {
                0.0
            }
        }
        "CSHADOW" | "SOLIDHIST" | "SHOWHIST" => {
            if name == "SHOWHIST" {
                1.0
            } else {
                0.0
            }
        }
        "LIGHTGLYPHDISPLAY" | "DWFFRAME" | "DGNFRAME" => {
            if name == "LIGHTGLYPHDISPLAY" {
                1.0
            } else {
                2.0
            }
        }
        "TILEMODELIGHTSYNCH" => 1.0,
        "TIMEZONE" => -8000.0,
        "NORTHDIRECTION" => 0.0,
        "LOFTNORMALS" => 1.0,
        "LOFTPARAM" => 7.0,
        _ => 0.0,
    };
    match ty {
        Ty::B => Value::Bool(d != 0.0),
        Ty::BS => Value::Short(d as i16),
        Ty::BL => Value::Long(d as i32),
        Ty::BLL => Value::LongLong(d as u64),
        Ty::RC => Value::Byte(d as u8),
        Ty::BD => Value::Double(d),
        Ty::Rd2 => Value::Point2(match name {
            "LIMMAX" | "PLIMMAX" => Point2 { x: 12.0, y: 9.0 },
            _ => Point2::default(),
        }),
        Ty::Bd3 => Value::Point3(match name {
            "UCSXDIR" | "PUCSXDIR" => Point3::new(1.0, 0.0, 0.0),
            "UCSYDIR" | "PUCSYDIR" => Point3::new(0.0, 1.0, 0.0),
            "EXTMIN" | "PEXTMIN" => Point3::new(1e20, 1e20, 1e20),
            "EXTMAX" | "PEXTMAX" => Point3::new(-1e20, -1e20, -1e20),
            _ => Point3::default(),
        }),
        Ty::TV => Value::Text(match name {
            "MENUNAME" => ".".into(),
            "DIMPOST" | "DIMAPOST" => String::new(),
            "UNKNOWN_UNIT1_NAME" => "m".into(),
            _ => String::new(),
        }),
        Ty::H => Value::Handle(HandleRef::new(HandleRef::HARD_POINTER, 0)),
        Ty::HData => Value::Handle(HandleRef::new(0, 0)),
        Ty::CMC => Value::Color(cmc_from_index(
            if name == "CECOLOR" { 256 } else { 0 },
            None,
            version,
        )),
    }
}
