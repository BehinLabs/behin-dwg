//! DXF → Drawing.
//!
//! Objects are built from their tags with the same `DxfBody` descriptions
//! the writer uses. The structure DXF leaves implicit is then derived: table
//! control objects and their entry lists, block headers' entity lists, the
//! owners of attributes and vertices, R13–R2000 entity links, entity modes,
//! and the header's object handles. The result is written with new containers
//! (see [`crate::container::new`]).

use std::collections::{BTreeMap, HashMap, HashSet};

use super::bodies::{BodyCtx, dimension_type_name};
use super::header::{HeaderTags, lineweight_to_index};
use super::io::{DxfIo, DxfReader, NameTable, Names, ref_code};
use super::tags::{Tag, Value};
use super::write::{DrawingNames, body_dxf};
use crate::bits::{CmColor, Handle, HandleRef, Point3};
use crate::container::new::{self, NewFile};
use crate::drawing::Drawing;
use crate::error::{Error, Result};
use crate::objects::entities::Mesh;
use crate::objects::nonentities::Control;
use crate::objects::{
    Common, Eed, EntityColor, EntityCommon, Object, ObjectCommon, ObjectData, types,
};
use crate::sections::header::Header;
use crate::sections::header_vars::{Ty, VARS};
use crate::sections::{Class, Classes, Value as HValue};
use crate::text::Codepage;
use crate::version::Version;

/// Options for [`read`].
#[derive(Debug, Clone, Default)]
pub struct ReadOptions {
    /// The DWG version to produce; by default the DXF's `$ACADVER`.
    pub version: Option<Version>,
    /// The drawing will be written as DWG: what that version's DWG cannot
    /// hold yet is left out. Otherwise (viewing, DXF output) R2013+ ACIS
    /// bodies are kept with their SAB data in the object.
    pub dwg_out: bool,
}

/// What [`read`] could not convert.
#[derive(Debug, Clone, Default)]
pub struct ReadReport {
    /// Objects dropped because their type has no DWG mapping, by DXF type.
    pub skipped: Vec<(String, usize)>,
    /// Free-text notes about things that were read approximately (unresolved names, repaired numbers, and similar).
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sec {
    Tables,
    Blocks,
    Entities,
    Objects,
}

/// One object's tags as found in the file.
#[derive(Debug, Clone)]
struct Raw {
    dxf: String,
    tags: Vec<Tag>,
    sec: Sec,
    handle: u64,
    /// TABLE heads: the table name.
    table: Option<String>,
}

impl Raw {
    fn first(&self, code: i16) -> Option<&Value> {
        self.tags.iter().find(|t| t.code == code).map(|t| &t.value)
    }
    fn str(&self, code: i16) -> &str {
        self.first(code).and_then(Value::as_str).unwrap_or("")
    }
    fn has_subclass(&self, name: &str) -> bool {
        self.tags.iter().any(|t| t.is(100, name))
    }
    /// The owner (the first top-level 330, outside 102 groups).
    fn owner(&self) -> u64 {
        let mut depth = 0;
        for t in &self.tags {
            if t.code == 102 {
                let v = t.value.as_str().unwrap_or("");
                depth = if v.starts_with('{') {
                    depth + 1
                } else {
                    (depth - 1).max(0)
                };
            } else if t.code == 330 && depth == 0 {
                return t.value.as_handle().unwrap_or(0);
            } else if t.code == 100 {
                break;
            }
        }
        0
    }
    /// Reactors and extension dictionary from the 102 groups.
    fn app_data(&self) -> (Vec<u64>, Option<u64>) {
        let (mut reactors, mut xdic, mut group) = (Vec::new(), None, String::new());
        for t in &self.tags {
            if t.code == 100 {
                break;
            }
            match t.code {
                102 => {
                    let v = t.value.as_str().unwrap_or("");
                    group = if v.starts_with('{') {
                        v.to_string()
                    } else {
                        String::new()
                    };
                }
                330 if group == "{ACAD_REACTORS" => reactors.push(t.value.as_handle().unwrap_or(0)),
                360 if group == "{ACAD_XDICTIONARY" => xdic = t.value.as_handle(),
                _ => {}
            }
        }
        (reactors, xdic)
    }
}

/// Split a section into objects at each `0` tag, moving the tags.
fn groups(tags: Vec<Tag>) -> Vec<(String, Vec<Tag>)> {
    let mut out: Vec<(String, Vec<Tag>)> = Vec::new();
    for t in tags {
        if t.code == 0 {
            out.push((t.value.as_str().unwrap_or("").to_string(), Vec::new()));
        } else if let Some(g) = out.last_mut() {
            g.1.push(t);
        }
    }
    out
}

/// The sections of a file's tags by name (the tags between `0 SECTION`,
/// `2 <name>` and `0 ENDSEC`), moving the tags. A later section of the same
/// name replaces an earlier one; one without `ENDSEC` runs to the end.
fn split_sections(tags: Vec<Tag>) -> HashMap<String, Vec<Tag>> {
    let mut sections = HashMap::new();
    let mut it = tags.into_iter();
    while let Some(t) = it.next() {
        if !t.is(0, "SECTION") {
            continue;
        }
        let name = it
            .next()
            .and_then(|n| n.value.as_str().map(str::to_string))
            .unwrap_or_default();
        let body: Vec<Tag> = it.by_ref().take_while(|t| !t.is(0, "ENDSEC")).collect();
        sections.insert(name, body);
    }
    sections
}

/// Some writers emit the common entity groups (layer 8, linetype 6, colour 62,
/// …) after the entity's own subclass marker (`100 AcDbEntity`, `100 AcDbLine`,
/// `8 …`). They belong to `AcDbEntity`; the reader looks for them there, so
/// move them back. Returns whether anything moved.
fn hoist_entity_groups(tags: &mut Vec<Tag>) -> bool {
    const COMMON: [i16; 8] = [6, 8, 48, 60, 62, 67, 370, 420];
    let Some(ent) = tags.iter().position(|t| t.is(100, "AcDbEntity")) else {
        return false;
    };
    let end = tags[ent + 1..]
        .iter()
        .position(|t| t.code == 100)
        .map_or(tags.len(), |p| ent + 1 + p);
    // Only a file whose AcDbEntity lacks the layer but has one later.
    if tags[ent + 1..end].iter().any(|t| t.code == 8) || !tags[end..].iter().any(|t| t.code == 8) {
        return false;
    }
    let mut moved: Vec<Tag> = Vec::new();
    let mut i = end;
    while i < tags.len() {
        let code = tags[i].code;
        // Extended data and what follows it are not subclass data.
        if code >= 1000 {
            break;
        }
        let present = moved.iter().any(|m| m.code == code)
            || tags[ent + 1..end].iter().any(|t| t.code == code);
        if COMMON.contains(&code) && !present {
            moved.push(tags.remove(i));
        } else {
            i += 1;
        }
    }
    let any = !moved.is_empty();
    tags.splice(end..end, moved);
    any
}

/// The object's own handle: the first 5/105 before any subclass marker.
fn own_handle(tags: &[Tag]) -> Option<u64> {
    tags.iter()
        .take_while(|t| t.code != 100)
        .find(|t| t.code == 5 || t.code == 105)
        .and_then(|t| t.value.as_handle())
}

fn table_type(table: &str) -> Option<(&'static str, NameTable)> {
    Some(match table {
        "VPORT" => ("VPORT_CONTROL", NameTable::Vport),
        "LTYPE" => ("LTYPE_CONTROL", NameTable::Ltype),
        "LAYER" => ("LAYER_CONTROL", NameTable::Layer),
        "STYLE" => ("STYLE_CONTROL", NameTable::Style),
        "VIEW" => ("VIEW_CONTROL", NameTable::View),
        "UCS" => ("UCS_CONTROL", NameTable::Ucs),
        "APPID" => ("APPID_CONTROL", NameTable::AppId),
        "DIMSTYLE" => ("DIMSTYLE_CONTROL", NameTable::DimStyle),
        "BLOCK_RECORD" => ("BLOCK_CONTROL", NameTable::Block),
        _ => return None,
    })
}

/// The header variable naming each table's control object.
fn control_var(table: &str) -> &'static str {
    match table {
        "VPORT" => "VPORT_CONTROL_OBJECT",
        "LTYPE" => "LTYPE_CONTROL_OBJECT",
        "LAYER" => "LAYER_CONTROL_OBJECT",
        "STYLE" => "STYLE_CONTROL_OBJECT",
        "VIEW" => "VIEW_CONTROL_OBJECT",
        "UCS" => "UCS_CONTROL_OBJECT",
        "APPID" => "APPID_CONTROL_OBJECT",
        "DIMSTYLE" => "DIMSTYLE_CONTROL_OBJECT",
        _ => "BLOCK_CONTROL_OBJECT",
    }
}

/// The C++ class and whether it is an entity, for class-based types a DXF
/// file may use without listing them in CLASSES.
fn standard_class(dxf: &str) -> Option<(&'static str, bool)> {
    Some(match dxf {
        "ACDBDICTIONARYWDFLT" => ("AcDbDictionaryWithDefault", false),
        "ACDBPLACEHOLDER" => ("AcDbPlaceHolder", false),
        "LAYOUT" => ("AcDbLayout", false),
        "DICTIONARYVAR" => ("AcDbDictionaryVar", false),
        "XRECORD" => ("AcDbXrecord", false),
        "LWPOLYLINE" => ("AcDbPolyline", true),
        "HATCH" => ("AcDbHatch", true),
        "IMAGE" => ("AcDbRasterImage", true),
        "WIPEOUT" => ("AcDbWipeout", true),
        "IMAGEDEF" => ("AcDbRasterImageDef", false),
        "IMAGEDEF_REACTOR" => ("AcDbRasterImageDefReactor", false),
        "RASTERVARIABLES" => ("AcDbRasterVariables", false),
        "SORTENTSTABLE" => ("AcDbSortentsTable", false),
        "SPATIAL_FILTER" => ("AcDbSpatialFilter", false),
        "GEODATA" => ("AcDbGeoData", false),
        "LAYER_INDEX" => ("AcDbLayerIndex", false),
        "SPATIAL_INDEX" => ("AcDbSpatialIndex", false),
        "IDBUFFER" => ("AcDbIdBuffer", false),
        "SCALE" => ("AcDbScale", false),
        "FIELD" => ("AcDbField", false),
        "FIELDLIST" => ("AcDbFieldList", false),
        "OLE2FRAME" => ("AcDbOle2Frame", true),
        "MULTILEADER" => ("AcDbMLeader", true),
        "MLEADERSTYLE" => ("AcDbMLeaderStyle", false),
        "ARC_DIMENSION" => ("AcDbArcDimension", true),
        "ACAD_TABLE" => ("AcDbTable", true),
        "TABLESTYLE" => ("AcDbTableStyle", false),
        "CELLSTYLEMAP" => ("AcDbCellStyleMap", false),
        "SURFACE" => ("AcDbSurface", true),
        "EXTRUDEDSURFACE" => ("AcDbExtrudedSurface", true),
        "REVOLVEDSURFACE" => ("AcDbRevolvedSurface", true),
        _ => return None,
    })
}

/// The DWG type name of an object.
fn dwg_type(r: &Raw, parent: Option<&str>) -> String {
    if let Some(t) = &r.table {
        return table_type(t).map_or("UNKNOWN_CONTROL", |x| x.0).to_string();
    }
    match r.dxf.as_str() {
        "BLOCK_RECORD" => "BLOCK_HEADER".into(),
        "POLYLINE" => if r.has_subclass("AcDb3dPolyline") {
            "POLYLINE_3D"
        } else if r.has_subclass("AcDbPolyFaceMesh") {
            "POLYLINE_PFACE"
        } else if r.has_subclass("AcDbPolygonMesh") {
            "POLYLINE_MESH"
        } else {
            let f = r.first(70).and_then(Value::as_i64).unwrap_or(0);
            if f & 8 != 0 {
                "POLYLINE_3D"
            } else if f & 64 != 0 {
                "POLYLINE_PFACE"
            } else if f & 16 != 0 {
                "POLYLINE_MESH"
            } else {
                "POLYLINE_2D"
            }
        }
        .into(),
        "VERTEX" => if r.has_subclass("AcDbFaceRecord") {
            "VERTEX_PFACE_FACE"
        } else if r.has_subclass("AcDbPolyFaceMeshVertex") {
            "VERTEX_PFACE"
        } else if r.has_subclass("AcDbPolygonMeshVertex") {
            "VERTEX_MESH"
        } else if r.has_subclass("AcDb3dPolylineVertex") {
            "VERTEX_3D"
        } else if r.has_subclass("AcDb2dVertex") {
            "VERTEX_2D"
        } else {
            let f = r.first(70).and_then(Value::as_i64).unwrap_or(0);
            match parent {
                Some("POLYLINE_3D") => "VERTEX_3D",
                Some("POLYLINE_MESH") => "VERTEX_MESH",
                Some("POLYLINE_PFACE") if f & 64 == 0 => "VERTEX_PFACE_FACE",
                Some("POLYLINE_PFACE") => "VERTEX_PFACE",
                _ => "VERTEX_2D",
            }
        }
        .into(),
        "DIMENSION" => dimension_type_name(
            "DIMENSION",
            r.first(70).and_then(Value::as_i64).unwrap_or(0) as i16,
        )
        .into(),
        "DICTIONARYWDFLT" => "ACDBDICTIONARYWDFLT".into(),
        // Extruded and revolved surfaces with their own data keep their type
        // (and become plain surfaces if it does not read, see `read_tags`).
        // The other procedural types' data has no DWG form we can write:
        // their body and isolines make a plain surface.
        "EXTRUDEDSURFACE" if r.has_subclass("AcDbExtrudedSurface") => "EXTRUDEDSURFACE".into(),
        "REVOLVEDSURFACE" if r.has_subclass("AcDbRevolvedSurface") => "REVOLVEDSURFACE".into(),
        "EXTRUDEDSURFACE" | "LOFTEDSURFACE" | "REVOLVEDSURFACE" | "SWEPTSURFACE"
        | "PLANESURFACE" | "NURBSURFACE" => "SURFACE".into(),
        "PLACEHOLDER" => "ACDBPLACEHOLDER".into(),
        "IMAGEDEFREACTOR" => "IMAGEDEF_REACTOR".into(),
        other => other.into(),
    }
}

/// Convert DXF file bytes to a drawing.
pub fn read(data: &[u8], opts: &ReadOptions) -> Result<(Drawing, ReadReport)> {
    read_with_progress(data, opts, &mut |_| {})
}

/// [`read`], reporting its progress as a fraction (0 to 1): the first half is
/// reading the text, the second building the objects.
pub fn read_with_progress(
    data: &[u8],
    opts: &ReadOptions,
    progress: &mut dyn FnMut(f64),
) -> Result<(Drawing, ReadReport)> {
    // The fraction never goes back: the text may be read twice (when its
    // encoding is not the first guess), and the bar must not start over.
    let mut high = 0.0_f64;
    let mut report = |f: f64| {
        high = high.max(f);
        progress(high);
    };
    let (tags, _) = super::tags::read_with_progress(data, &mut |f| report(f * 0.5))?;
    let (repaired, details) = super::tags::repairs();
    let (drawing, mut read_report) = read_tags_with(tags, opts, &mut |f| report(0.5 + 0.5 * f))?;
    if repaired > 0 {
        let shown = details.len().min(10);
        read_report.warnings.push(format!(
            "{repaired} numeric value{} empty or malformed and read as defaults{}",
            if repaired == 1 { " was" } else { "s were" },
            if repaired > shown {
                format!(" (the first {shown}):")
            } else {
                ":".into()
            }
        ));
        read_report
            .warnings
            .extend(details.iter().take(shown).map(|r| format!("  {r}")));
    }
    Ok((drawing, read_report))
}

/// Converts the tags of a DXF file (already split into tags) into a drawing.
pub fn read_tags(tags: &[Tag], opts: &ReadOptions) -> Result<(Drawing, ReadReport)> {
    read_tags_with(tags.to_vec(), opts, &mut |_| {})
}

/// [`read_tags`] for tags the caller no longer needs: they are moved into the
/// drawing's objects instead of copied, so the file's tags are held once.
pub fn read_tags_owned(tags: Vec<Tag>, opts: &ReadOptions) -> Result<(Drawing, ReadReport)> {
    read_tags_with(tags, opts, &mut |_| {})
}

/// [`read_tags_owned`], reporting the fraction of the object sections read.
fn read_tags_with(
    tags: Vec<Tag>,
    opts: &ReadOptions,
    progress: &mut dyn FnMut(f64),
) -> Result<(Drawing, ReadReport)> {
    let mut report = ReadReport::default();
    let mut sections = split_sections(tags);
    let empty = Vec::new();
    let legacy_ver = HeaderTags::parse(sections.get("HEADER").unwrap_or(&empty))
        .groups
        .get("ACADVER")
        .and_then(|t| t.first())
        .and_then(|t| t.value.as_str().map(super::legacy::is_legacy))
        .unwrap_or(false);
    if legacy_ver {
        super::legacy::upgrade(&mut sections);
    }
    // Records the file relies on without writing them (see table_records).
    super::table_records::add_standard_linetypes(&mut sections);
    let added = super::table_records::add_missing_layers(&mut sections);
    // Layer 0 alone is no news: R12 files without a LAYER table are common.
    if added.iter().any(|n| n != "0") {
        let shown = added.len().min(10);
        report.warnings.push(format!(
            "{} layer{} named by entities but missing from the LAYER table {} added: {}{}",
            added.len(),
            if added.len() == 1 { "" } else { "s" },
            if added.len() == 1 { "was" } else { "were" },
            added[..shown].join(", "),
            if added.len() > shown { ", ..." } else { "" },
        ));
    }
    let hdr = HeaderTags::parse(sections.get("HEADER").unwrap_or(&empty));
    let acadver = hdr
        .groups
        .get("ACADVER")
        .and_then(|t| t.first())
        .and_then(|t| t.value.as_str())
        .unwrap_or("");
    let dxf_version = hdr.version().ok_or_else(|| {
        Error::invalid(
            "DXF",
            if acadver.is_empty() {
                "no $ACADVER: DXF before R13 (or without a header) is not supported".to_string()
            } else {
                format!("$ACADVER {acadver}: only R13 (AC1012) and later are supported")
            },
        )
    })?;
    let version = opts.version.unwrap_or(dxf_version);
    let extras = hdr.extras();
    let codepage = Codepage(extras.codepage);

    // Classes.
    let mut classes: Vec<Class> = Vec::new();
    for (kind, t) in groups(sections.remove("CLASSES").unwrap_or_default()) {
        if kind != "CLASS" {
            continue;
        }
        let get = |c: i16| t.iter().find(|x| x.code == c).map(|x| &x.value);
        let s = |c: i16| get(c).and_then(Value::as_str).unwrap_or("").to_string();
        let n = |c: i16| get(c).and_then(Value::as_i64).unwrap_or(0);
        classes.push(Class {
            number: 500 + classes.len() as i16,
            proxy_flags: n(90) as i16,
            app_name: s(3),
            cpp_class_name: s(2),
            dxf_name: s(1),
            was_zombie: n(280) != 0,
            item_class_id: if n(281) != 0 { Class::ENTITY } else { 0x1F3 },
            instance_count: n(91) as i32,
            dwg_version: 0,
            maint_version: 0,
            unknown: [0, 0],
        });
    }

    // ACIS data from the R2013+ ACDSDATA section: handle → SAB.
    let mut acds: HashMap<u64, Vec<u8>> = HashMap::new();
    for (kind, t) in groups(sections.remove("ACDSDATA").unwrap_or_default()) {
        if kind != "ACDSRECORD" || !t.iter().any(|x| x.is(2, "ASM_Data")) {
            continue;
        }
        let Some(h) = t
            .iter()
            .find(|x| x.code == 320)
            .and_then(|x| x.value.as_handle())
        else {
            continue;
        };
        let mut data = Vec::new();
        for x in t.iter().filter(|x| x.code == 310) {
            if let Value::Binary(b) = &x.value {
                data.extend_from_slice(b);
            }
        }
        acds.insert(h, data);
    }

    // Objects.
    let mut raws: Vec<Raw> = Vec::new();
    let mut hoisted = 0usize;
    // Progress: the tags of the object sections, as they are read.
    let object_total = ["TABLES", "BLOCKS", "ENTITIES", "OBJECTS"]
        .iter()
        .map(|n| sections.get(*n).map_or(0, |s| s.len()))
        .sum::<usize>()
        .max(1);
    let mut object_done = 0usize;
    for (name, sec) in [
        ("TABLES", Sec::Tables),
        ("BLOCKS", Sec::Blocks),
        ("ENTITIES", Sec::Entities),
        ("OBJECTS", Sec::Objects),
    ] {
        let mut table: Option<String> = None;
        for (kind, t) in groups(sections.remove(name).unwrap_or_default()) {
            object_done += t.len();
            progress(object_done as f64 / object_total as f64);
            match kind.as_str() {
                "ENDTAB" => {
                    table = None;
                    continue;
                }
                "TABLE" => {
                    let tn = t
                        .iter()
                        .find(|x| x.code == 2)
                        .and_then(|x| x.value.as_str())
                        .unwrap_or("")
                        .to_string();
                    table = Some(tn.clone());
                    let handle = own_handle(&t).unwrap_or(0);
                    raws.push(Raw {
                        dxf: "TABLE".into(),
                        tags: t,
                        sec,
                        handle,
                        table: Some(tn),
                    });
                    continue;
                }
                _ => {}
            }
            let _ = &table;
            let mut t = t;
            if matches!(sec, Sec::Entities | Sec::Blocks) && hoist_entity_groups(&mut t) {
                hoisted += 1;
            }
            let handle = own_handle(&t).unwrap_or(0);
            raws.push(Raw {
                dxf: kind,
                tags: t,
                sec,
                handle,
                table: None,
            });
        }
    }
    if hoisted > 0 {
        report.warnings.push(format!(
            "{hoisted} entities have their layer, colour or linetype after the entity's own \
             subclass marker; they were read as part of AcDbEntity"
        ));
    }
    // Handles for objects without one.
    let mut next = raws.iter().map(|r| r.handle).max().unwrap_or(0) + 1;
    let mut seen = HashSet::new();
    for r in &mut raws {
        if r.handle == 0 || !seen.insert(r.handle) {
            if r.handle != 0 {
                report
                    .warnings
                    .push(format!("duplicate handle {:X}; given a new one", r.handle));
            }
            r.handle = next;
            seen.insert(next);
            next += 1;
        }
    }

    // Names.
    let mut names = DrawingNames::new();
    let mut table_records: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    {
        let mut current: Option<String> = None;
        for r in &raws {
            if let Some(t) = &r.table {
                current = Some(t.clone());
                continue;
            }
            if r.sec != Sec::Tables {
                continue;
            }
            if let Some(t) = &current
                && let Some((_, nt)) = table_type(t)
            {
                names.add(nt, r.str(2), r.handle);
                table_records.entry(t.clone()).or_default().push(r.handle);
            }
        }
    }
    for r in raws.iter().filter(|r| r.dxf == "MLINESTYLE") {
        names.add(NameTable::MlineStyle, r.str(2), r.handle);
    }
    // The named objects dictionary is the first DICTIONARY owned by nothing.
    let by_handle: HashMap<u64, usize> = raws
        .iter()
        .enumerate()
        .map(|(i, r)| (r.handle, i))
        .collect();
    let dict_entries = |r: &Raw| -> Vec<(String, u64)> {
        let mut out = Vec::new();
        let mut key: Option<String> = None;
        for t in &r.tags {
            match t.code {
                3 => key = t.value.as_str().map(str::to_string),
                350 | 360 => {
                    if let Some(k) = key.take() {
                        out.push((k, t.value.as_handle().unwrap_or(0)));
                    }
                }
                _ => {}
            }
        }
        out
    };
    let nod = raws
        .iter()
        .find(|r| r.sec == Sec::Objects && r.dxf == "DICTIONARY" && r.owner() == 0)
        .map(|r| r.handle);
    let nod_entries: Vec<(String, u64)> = nod
        .and_then(|h| by_handle.get(&h))
        .map(|&i| dict_entries(&raws[i]))
        .unwrap_or_default();
    let nod_entry = |key: &str| {
        nod_entries
            .iter()
            .find(|e| e.0.eq_ignore_ascii_case(key))
            .map_or(0, |e| e.1)
    };
    if let Some(&i) = by_handle.get(&nod_entry("ACAD_MLINESTYLE")) {
        for (k, h) in dict_entries(&raws[i]) {
            names.add(NameTable::MlineStyle, &k, h);
        }
    }
    let ltype_order: Vec<u64> = table_records
        .get("LTYPE")
        .map(|v| {
            v.iter()
                .copied()
                .filter(|h| {
                    names.name_of(*h).is_none_or(|n| {
                        !n.eq_ignore_ascii_case("ByLayer") && !n.eq_ignore_ascii_case("ByBlock")
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    names.order.insert(NameTable::Ltype, ltype_order);
    let ms = names
        .handle_of(NameTable::Block, "*Model_Space")
        .unwrap_or(0);
    let ps = names
        .handle_of(NameTable::Block, "*Paper_Space")
        .unwrap_or(0);

    // Ownership: block contents, sub-entities, top-level entity order.
    let mut block_list: HashMap<u64, Vec<u64>> = HashMap::new(); // block record → top-level entities
    let mut block_begin: HashMap<u64, u64> = HashMap::new();
    let mut owner_repairs = 0usize;
    let mut block_end: HashMap<u64, u64> = HashMap::new();
    let mut children: HashMap<u64, (Vec<u64>, Option<u64>)> = HashMap::new();
    let mut parent_of: HashMap<u64, u64> = HashMap::new();
    let mut parent_type: HashMap<u64, String> = HashMap::new();
    {
        let mut current_block: Option<u64> = None;
        let mut open_parent: Option<u64> = None;
        for r in raws
            .iter()
            .filter(|r| matches!(r.sec, Sec::Blocks | Sec::Entities))
        {
            match r.dxf.as_str() {
                "BLOCK" => {
                    let rec = r.owner();
                    let rec = if rec != 0 {
                        rec
                    } else {
                        names.handle_of(NameTable::Block, r.str(2)).unwrap_or(0)
                    };
                    current_block = Some(rec);
                    block_begin.insert(rec, r.handle);
                    open_parent = None;
                    continue;
                }
                "ENDBLK" => {
                    if let Some(b) = current_block.take() {
                        block_end.insert(b, r.handle);
                    }
                    open_parent = None;
                    continue;
                }
                "VERTEX" | "ATTRIB" if open_parent.is_some() => {
                    let p = open_parent.unwrap();
                    children.entry(p).or_default().0.push(r.handle);
                    parent_of.insert(r.handle, p);
                    continue;
                }
                "SEQEND" if open_parent.is_some() => {
                    let p = open_parent.take().unwrap();
                    children.entry(p).or_default().1 = Some(r.handle);
                    parent_of.insert(r.handle, p);
                    continue;
                }
                _ => {}
            }
            open_parent = None;
            let block = if r.sec == Sec::Blocks {
                current_block.unwrap_or(0)
            } else {
                let o = r.owner();
                // Some writers give the BLOCK entity's handle as the owner
                // instead of the block record's.
                let by_block = (o != 0)
                    .then(|| {
                        block_begin
                            .iter()
                            .find(|(_, b)| **b == o)
                            .map(|(rec, _)| *rec)
                    })
                    .flatten();
                if let Some(rec) = by_block {
                    owner_repairs += 1;
                    rec
                } else if o != 0 {
                    o
                } else if r.first(67).and_then(Value::as_i64) == Some(1) {
                    ps
                } else {
                    ms
                }
            };
            block_list.entry(block).or_default().push(r.handle);
            let follows = r.dxf == "POLYLINE"
                || (r.dxf == "INSERT" && r.first(66).and_then(Value::as_i64) == Some(1));
            if follows {
                open_parent = Some(r.handle);
                parent_type.insert(r.handle, dwg_type(r, None));
            }
        }
    }

    if owner_repairs > 0 {
        report.warnings.push(format!(
            "{owner_repairs} entities name a BLOCK entity as their owner instead of its block record; \
             they were assigned to the record of that block"
        ));
    }

    // Build objects.
    let mut objects: Vec<Object> = Vec::new();
    let mut skipped: BTreeMap<String, usize> = BTreeMap::new();
    let mut controls: Vec<(String, u64, Vec<u64>)> = Vec::new(); // (table, control, 340 handles)
    for r in &raws {
        let parent = parent_of
            .get(&r.handle)
            .and_then(|p| parent_type.get(p))
            .map(String::as_str);
        // Proxies written for objects without a DXF form carry the original
        // class and its DWG data: rebuild the original object.
        let proxied = (r.dxf == "ACAD_PROXY_OBJECT" || r.dxf == "ACAD_PROXY_ENTITY")
            .then(|| read_proxy(r, &classes))
            .flatten()
            // Only for classes this crate has no decoder for (proxies of other
            // classes hold that class's data in an older layout).
            // Surfaces were written as proxies before they were decoded.
            .filter(|p| {
                matches!(
                    ObjectData::for_name(&p.type_name),
                    ObjectData::Unknown | ObjectData::Surface(_)
                )
            })
            // The raw data is in the layout of the version that wrote it; into
            // another version it would be garbage (found with the ODA).
            .filter(|p| p.origin.unwrap_or(dxf_version) == version);
        let mut type_name = match &proxied {
            Some(p) => p.type_name.clone(),
            None => dwg_type(r, parent),
        };
        let code = match types::fixed_code(&type_name) {
            Some(c) => Some(c),
            None => class_for(&mut classes, &type_name, &mut report),
        };
        let Some(mut type_code) = code else {
            *skipped.entry(r.dxf.clone()).or_default() += 1;
            continue;
        };
        let is_entity = match types::fixed_is_entity(type_code) {
            Some(e) => e,
            None => classes
                .iter()
                .find(|c| c.number as u16 == type_code)
                .is_some_and(Class::is_entity),
        };
        if let Some(t) = &r.table {
            let more = r
                .tags
                .iter()
                .filter(|x| x.code == 340)
                .filter_map(|x| x.value.as_handle())
                .collect();
            controls.push((t.clone(), r.handle, more));
        }
        // EED: everything from the first 1001.
        let eed_at = r
            .tags
            .iter()
            .position(|t| t.code == 1001)
            .unwrap_or(r.tags.len());
        let (body_tags, eed_tags) = r.tags.split_at(eed_at);
        let eed = read_eed(eed_tags, version, codepage, &names);

        let mut data = if proxied.is_some() {
            ObjectData::Unknown
        } else {
            ObjectData::for_name(&type_name)
        };
        // (A MESH or MATERIAL is kept below, from its tags.)
        let mesh_entity = r.dxf == "MESH" && version >= Version::R2010;
        let material = r.dxf == "MATERIAL" && version >= Version::R2007;
        if matches!(data, ObjectData::Unknown) && proxied.is_none() && !mesh_entity && !material {
            *skipped.entry(r.dxf.clone()).or_default() += 1;
            continue;
        }
        let mut rd = DxfReader::new(body_tags, version, &names);
        let common = if is_entity {
            Common::Entity(Box::new(entity_common(
                &mut rd, r, version, &names, ms, ps,
            )?))
        } else {
            let (reactors, xdic) = r.app_data();
            Common::Object(ObjectCommon {
                num_reactors: reactors.len() as i32,
                xdic_missing: xdic.is_none(),
                has_ds_data: false,
                owner: HandleRef::new(HandleRef::SOFT_POINTER, r.owner()),
                reactors: reactors
                    .into_iter()
                    .map(|h| HandleRef::new(HandleRef::SOFT_POINTER, h))
                    .collect(),
                xdictionary: xdic.map(|h| HandleRef::new(HandleRef::HARD_OWNER, h)),
            })
        };
        let graphics = match &proxied {
            Some(p) => p.graphics.clone().or_else(|| read_graphics(body_tags)),
            None if is_entity => read_graphics(body_tags),
            None => None,
        };
        // A MATERIAL is kept as its DWG body, encoded from the DXF tags.
        if proxied.is_none()
            && material
            && let Some(m) = material_from_tags(body_tags)
        {
            objects.push(Object {
                type_code,
                type_name: "MATERIAL".into(),
                handle: HandleRef::new(0, r.handle),
                eed,
                graphics,
                common,
                data: ObjectData::Unknown,
                rest: m.to_rest(
                    crate::bits::Ctx::new(version)
                        .with_codepage(codepage)
                        .with_t_nul(false),
                ),
                t_nul: None,
                t_styles: Vec::new(),
            });
            continue;
        }
        // A MESH is kept as its DWG body, encoded from the DXF tags.
        if proxied.is_none()
            && mesh_entity
            && let Some(m) = mesh_from_tags(body_tags)
        {
            objects.push(Object {
                type_code,
                type_name: "MESH".into(),
                handle: HandleRef::new(0, r.handle),
                eed,
                graphics,
                common,
                data: ObjectData::Unknown,
                rest: m.to_rest(),
                t_nul: None,
                t_styles: Vec::new(),
            });
            continue;
        }
        if let Some(p) = proxied {
            objects.push(Object {
                type_code,
                type_name,
                handle: HandleRef::new(0, r.handle),
                eed,
                graphics,
                common,
                data: ObjectData::Unknown,
                rest: p.rest,
                t_nul: None,
                t_styles: Vec::new(),
            });
            continue;
        }
        data_prepare(&mut data, &eed);
        // R2013+ ACIS bodies keep their SAB data in the object; a DWG writes
        // it to a DataStorage section (unless that is turned off, see
        // `datastorage::write_enabled`).
        // Tables and table styles for R2010+ (TABLECONTENT / cell styles are
        // not built from DXF yet).
        let r24_table = matches!(data, ObjectData::Table(_) | ObjectData::TableStyle(_))
            && version >= Version::R2010;
        if r24_table
            || data.acis().is_some()
                && version >= Version::R2013
                && opts.dwg_out
                && !crate::sections::datastorage::write_enabled()
        {
            *skipped.entry(r.dxf.clone()).or_default() += 1;
            continue;
        }
        let bcx = BodyCtx {
            type_name: &type_name,
            codepage,
            data_version: version,
            acis_sab: acds.get(&r.handle).map(Vec::as_slice),
            handle: Some(r.handle),
        };
        match body_dxf(&mut data, &mut rd, &bcx) {
            Some(Ok(())) => {}
            Some(Err(e)) => {
                report
                    .warnings
                    .push(format!("{} {:X}: {e}", r.dxf, r.handle));
                continue;
            }
            None => {
                *skipped.entry(r.dxf.clone()).or_default() += 1;
                continue;
            }
        }
        // A procedural surface whose own data did not read, or whose
        // profile is in the layout of another version than the DWG's, is
        // kept as a plain surface.
        if let ObjectData::Surface(s) = &mut data
            && type_name != "SURFACE"
            && (s.procedural.is_none() || version != dxf_version)
        {
            s.procedural = None;
            let Some(c) = class_for(&mut classes, "SURFACE", &mut report) else {
                *skipped.entry(r.dxf.clone()).or_default() += 1;
                continue;
            };
            type_name = "SURFACE".into();
            type_code = c;
        }
        // Solids: binary ACIS (R2004+) needs a SAB form of the SAT text; a
        // solid that has none cannot be written.
        if let Some(a) = data.acis()
            && version >= Version::R2004
            && a.data.is_none()
        {
            *skipped.entry(r.dxf.clone()).or_default() += 1;
            continue;
        }
        for (t, n) in rd.unresolved.drain(..) {
            report
                .warnings
                .push(format!("{} {:X}: unknown {t:?} {n:?}", r.dxf, r.handle));
        }
        objects.push(Object {
            type_code,
            type_name,
            handle: HandleRef::new(0, r.handle),
            eed,
            graphics,
            common,
            data,
            rest: Default::default(),
            t_nul: None,
            t_styles: Vec::new(),
        });
    }
    report.skipped = skipped.into_iter().collect();

    let mut index: HashMap<u64, usize> = objects
        .iter()
        .enumerate()
        .map(|(i, o)| (o.handle.value, i))
        .collect();
    let mut next_handle = objects.iter().map(|o| o.handle.value).max().unwrap_or(0) + 1;
    let hard = |h: u64| HandleRef::new(HandleRef::HARD_POINTER, h);

    // Table controls.
    let mut control_handles: HashMap<String, u64> = HashMap::new();
    for (table, ctl, more) in &controls {
        control_handles.insert(table.clone(), *ctl);
        let records = table_records.get(table).cloned().unwrap_or_default();
        let Some(&ci) = index.get(ctl) else { continue };
        let (special, entries): (Vec<u64>, Vec<u64>) = match table.as_str() {
            "BLOCK_RECORD" => {
                let special = vec![ms, ps];
                (
                    special.clone(),
                    records
                        .iter()
                        .copied()
                        .filter(|h| !special.contains(h))
                        .collect(),
                )
            }
            "LTYPE" => {
                let bl = names.handle_of(NameTable::Ltype, "ByLayer").unwrap_or(0);
                let bb = names.handle_of(NameTable::Ltype, "ByBlock").unwrap_or(0);
                (
                    vec![bb, bl],
                    records
                        .iter()
                        .copied()
                        .filter(|h| *h != bl && *h != bb)
                        .collect(),
                )
            }
            _ => (Vec::new(), records.clone()),
        };
        if let Some(c) = control_mut(&mut objects[ci].data) {
            c.entries = entries
                .into_iter()
                .map(|h| HandleRef::new(HandleRef::SOFT_OWNER, h))
                .collect();
            if !special.is_empty() {
                c.special = special
                    .into_iter()
                    .map(|h| HandleRef::new(HandleRef::HARD_OWNER, h))
                    .collect();
            }
            if table == "DIMSTYLE" && version >= Version::R2000 {
                c.more = more
                    .iter()
                    .map(|&h| HandleRef::new(HandleRef::HARD_OWNER, h))
                    .collect();
            }
        }
        // Records are owned by their control.
        for h in records {
            if let Some(&i) = index.get(&h)
                && let Common::Object(c) = &mut objects[i].common
            {
                c.owner = HandleRef::new(HandleRef::SOFT_POINTER, *ctl);
            }
        }
    }
    // R13–R2000 have a VX control (DXF has no VX table). AutoCAD's and the
    // ODA's files hold two records in it, "" and "1", and the header names the
    // second; without them the ODA asks for a recovery.
    let mut vx_record = 0u64;
    if version <= Version::R2000 && !control_handles.contains_key("VX") {
        let h = next_handle;
        next_handle += 1;
        let mut entries = Vec::new();
        let mut records = Vec::new();
        for name in ["", "1"] {
            let rh = next_handle;
            next_handle += 1;
            entries.push(HandleRef::new(HandleRef::SOFT_OWNER, rh));
            vx_record = rh;
            let mut rec = ObjectData::for_name("VX_TABLE_RECORD");
            if let ObjectData::VxTableRecord(r) = &mut rec {
                r.entry.name = name.into();
                r.entry.flag64 = true;
            }
            records.push(Object {
                type_code: types::fixed_code("VX_TABLE_RECORD").unwrap_or(0x47),
                type_name: "VX_TABLE_RECORD".into(),
                handle: HandleRef::new(0, rh),
                eed: Vec::new(),
                graphics: None,
                common: Common::Object(ObjectCommon {
                    owner: HandleRef::new(HandleRef::SOFT_POINTER, h),
                    ..Default::default()
                }),
                data: rec,
                rest: Default::default(),
                t_nul: None,
                t_styles: Vec::new(),
            });
        }
        let mut control = ObjectData::for_name("VX_CONTROL");
        if let Some(c) = control_mut(&mut control) {
            c.entries = entries;
        }
        objects.push(Object {
            type_code: types::fixed_code("VX_CONTROL").unwrap_or(0x46),
            type_name: "VX_CONTROL".into(),
            handle: HandleRef::new(0, h),
            eed: Vec::new(),
            graphics: None,
            common: Common::Object(ObjectCommon {
                owner: HandleRef::new(HandleRef::SOFT_POINTER, 0),
                ..Default::default()
            }),
            data: control,
            rest: Default::default(),
            t_nul: None,
            t_styles: Vec::new(),
        });
        index.insert(h, objects.len() - 1);
        for r in records {
            index.insert(r.handle.value, objects.len());
            objects.push(r);
        }
        control_handles.insert("VX".into(), h);
    }

    // Before R2010 an MLEADERSTYLE is in its new format only when it carries
    // the ACAD_MLEADERVER extended data (and the APPID it names); the DXF of
    // a newer version has neither.
    if version < Version::R2010
        && objects
            .iter()
            .any(|o| matches!(o.data, ObjectData::MLeaderStyle(_)))
    {
        let mut app = names.handle_of(NameTable::AppId, "ACAD_MLEADERVER");
        if app.is_none()
            && let Some(&ctl) = control_handles.get("APPID")
        {
            let h = next_handle;
            next_handle += 1;
            let mut rec = ObjectData::for_name("APPID");
            if let ObjectData::Appid(a) = &mut rec {
                a.entry.name = "ACAD_MLEADERVER".into();
            }
            objects.push(Object {
                type_code: types::fixed_code("APPID").unwrap_or(0x43),
                type_name: "APPID".into(),
                handle: HandleRef::new(0, h),
                eed: Vec::new(),
                graphics: None,
                common: Common::Object(ObjectCommon {
                    owner: HandleRef::new(HandleRef::SOFT_POINTER, ctl),
                    ..Default::default()
                }),
                data: rec,
                rest: Default::default(),
                t_nul: None,
                t_styles: Vec::new(),
            });
            index.insert(h, objects.len() - 1);
            if let Some(&ci) = index.get(&ctl)
                && let Some(c) = control_mut(&mut objects[ci].data)
            {
                c.entries.push(HandleRef::new(HandleRef::SOFT_OWNER, h));
            }
            app = Some(h);
        }
        if let Some(app) = app {
            for o in &mut objects {
                if matches!(o.data, ObjectData::MLeaderStyle(_))
                    && !o
                        .eed
                        .iter()
                        .any(|e| e.data.first() == Some(&70) && e.data.len() == 3)
                {
                    o.eed.push(crate::objects::Eed {
                        app: HandleRef::new(HandleRef::HARD_POINTER, app),
                        data: vec![70, 2, 0],
                    });
                }
            }
        }
    }

    // Inserts of each block (for BLOCK_HEADER).
    let mut inserts: HashMap<u64, Vec<u64>> = HashMap::new();
    for o in &objects {
        if let ObjectData::Insert(i) | ObjectData::Minsert(i) = &o.data {
            inserts
                .entry(i.block_header.value)
                .or_default()
                .push(o.handle.value);
        }
    }
    let links = version <= Version::R2000;

    // Block headers.
    let block_info: HashMap<u64, &Raw> = raws
        .iter()
        .filter(|r| r.dxf == "BLOCK")
        .filter_map(|r| {
            block_begin
                .iter()
                .find(|(_, b)| **b == r.handle)
                .map(|(rec, _)| (*rec, r))
        })
        .collect();
    for (&rec, &bi) in &index {
        let ObjectData::BlockHeader(b) = &mut objects[bi].data else {
            continue;
        };
        b.block_entity = hard(block_begin.get(&rec).copied().unwrap_or(0));
        b.endblk_entity = hard(block_end.get(&rec).copied().unwrap_or(0));
        let list = block_list.get(&rec).cloned().unwrap_or_default();
        if links {
            if !b.is_xref && !b.is_overlaid {
                b.first_entity = Some(hard(list.first().copied().unwrap_or(0)));
                b.last_entity = Some(hard(list.last().copied().unwrap_or(0)));
            }
        } else {
            b.entities = list.iter().map(|&h| hard(h)).collect();
        }
        // The DXF's BLKREFS list if it has one, else the INSERTs found.
        if version >= Version::R2000 && b.inserts.is_empty() {
            b.inserts = inserts
                .get(&rec)
                .map(|v| {
                    v.iter()
                        .map(|&h| HandleRef::new(HandleRef::SOFT_POINTER, h))
                        .collect()
                })
                .unwrap_or_default();
        }
        if let Some(r) = block_info.get(&rec) {
            let flags = r.first(70).and_then(Value::as_i64).unwrap_or(0);
            b.anonymous = flags & 1 != 0;
            b.has_attdefs = flags & 2 != 0;
            b.is_xref = flags & 4 != 0;
            b.is_overlaid = flags & 8 != 0;
            b.loaded = true;
            let mut rd = DxfReader::new(&r.tags, version, &names);
            rd.subclass("AcDbBlockBegin")?;
            rd.point(10, &mut b.base_point)?;
            rd.str(1, &mut b.xref_path)?;
            rd.str(4, &mut b.description)?;
        }
    }
    // BLOCK entities carry the block name.
    for o in objects.iter_mut() {
        if let ObjectData::Block(b) = &mut o.data
            && let Some((rec, _)) = block_begin.iter().find(|(_, h)| **h == o.handle.value)
        {
            b.name = names.name_of(*rec).unwrap_or_default();
        }
    }
    // Inserts and polylines own their attributes / vertices.
    for (&p, (kids, seqend)) in &children {
        let Some(&pi) = index.get(&p) else { continue };
        let first = kids.first().map(|&h| hard(h));
        let last = kids.last().map(|&h| hard(h));
        let seq = seqend.map(hard);
        match &mut objects[pi].data {
            ObjectData::Insert(i) | ObjectData::Minsert(i) => {
                i.has_attribs = true;
                if links {
                    i.first_attrib = first;
                    i.last_attrib = last;
                } else {
                    i.attribs = kids.iter().map(|&h| hard(h)).collect();
                }
                i.seqend = seq;
            }
            ObjectData::Polyline2d(pl) => owned(&mut pl.vertices, kids, seqend, links),
            ObjectData::Polyline3d(pl) => owned(&mut pl.vertices, kids, seqend, links),
            ObjectData::PolylinePface(pl) => owned(&mut pl.vertices, kids, seqend, links),
            ObjectData::PolylineMesh(pl) => owned(&mut pl.vertices, kids, seqend, links),
            _ => {}
        }
    }
    // Entity modes, owners and (R13–R2000) links.
    let mut chains: Vec<Vec<u64>> = block_list.values().cloned().collect();
    chains.extend(children.values().map(|(k, _)| k.clone()));
    for (&rec, list) in &block_list {
        let mode = if rec == ms {
            2
        } else if rec == ps {
            1
        } else {
            0
        };
        let mut all = list.clone();
        all.extend(block_begin.get(&rec));
        all.extend(block_end.get(&rec));
        for h in all {
            if let Some(&i) = index.get(&h)
                && let Common::Entity(e) = &mut objects[i].common
            {
                e.entmode = mode;
                e.owner = (mode == 0).then_some(HandleRef::new(HandleRef::SOFT_POINTER, rec));
            }
        }
    }
    for (&rec, h) in block_begin.iter().chain(block_end.iter()) {
        if block_list.contains_key(&rec) {
            continue;
        }
        let mode = if rec == ms {
            2
        } else if rec == ps {
            1
        } else {
            0
        };
        if let Some(&i) = index.get(h)
            && let Common::Entity(e) = &mut objects[i].common
        {
            e.entmode = mode;
            e.owner = (mode == 0).then_some(HandleRef::new(HandleRef::SOFT_POINTER, rec));
        }
    }
    for (&p, (kids, seqend)) in &children {
        for &h in kids.iter().chain(seqend.iter()) {
            if let Some(&i) = index.get(&h)
                && let Common::Entity(e) = &mut objects[i].common
            {
                e.entmode = 0;
                e.owner = Some(HandleRef::new(HandleRef::SOFT_POINTER, p));
            }
        }
    }
    for chain in &chains {
        for (k, &h) in chain.iter().enumerate() {
            let Some(&i) = index.get(&h) else { continue };
            let Common::Entity(e) = &mut objects[i].common else {
                continue;
            };
            if links {
                e.no_links = false;
                let prev = if k > 0 { chain[k - 1] } else { 0 };
                let next = chain.get(k + 1).copied().unwrap_or(0);
                e.prev_entity = Some(HandleRef::new(HandleRef::SOFT_POINTER, prev));
                e.next_entity = Some(HandleRef::new(HandleRef::SOFT_POINTER, next));
            } else {
                e.no_links = true;
            }
        }
    }
    for o in objects.iter_mut() {
        if let Common::Entity(e) = &mut o.common
            && links
            && e.prev_entity.is_none()
        {
            e.no_links = false;
            e.prev_entity = Some(HandleRef::new(HandleRef::SOFT_POINTER, 0));
            e.next_entity = Some(HandleRef::new(HandleRef::SOFT_POINTER, 0));
        }
    }

    // Header variables.
    let mut vars = hdr.to_vars(version, &names);
    let set = |vars: &mut BTreeMap<&'static str, HValue>, name: &'static str, h: u64, code: u8| {
        if VARS
            .iter()
            .any(|v| v.name == name && v.present_in(version) && matches!(v.ty, Ty::H | Ty::HData))
        {
            vars.insert(name, HValue::Handle(HandleRef::new(code, h)));
        }
    };
    for (table, h) in &control_handles {
        let var = if table == "VX" {
            "VX_CONTROL_OBJECT"
        } else {
            control_var(table)
        };
        set(&mut vars, var, *h, HandleRef::HARD_OWNER);
    }
    set(
        &mut vars,
        "DICTIONARY_NAMED_OBJECTS",
        nod.unwrap_or(0),
        HandleRef::HARD_OWNER,
    );
    for (var, key) in [
        ("DICTIONARY_ACAD_GROUP", "ACAD_GROUP"),
        ("DICTIONARY_ACAD_MLINESTYLE", "ACAD_MLINESTYLE"),
        ("DICTIONARY_LAYOUTS", "ACAD_LAYOUT"),
        ("DICTIONARY_PLOTSETTINGS", "ACAD_PLOTSETTINGS"),
        ("DICTIONARY_PLOTSTYLES", "ACAD_PLOTSTYLENAME"),
        ("DICTIONARY_MATERIALS", "ACAD_MATERIAL"),
        ("DICTIONARY_COLORS", "ACAD_COLOR"),
        ("DICTIONARY_VISUALSTYLE", "ACAD_VISUALSTYLE"),
    ] {
        let h = nod_entry(key);
        if h != 0 {
            set(&mut vars, var, h, HandleRef::HARD_POINTER);
        }
    }
    set(
        &mut vars,
        "BLOCK_RECORD_PAPER_SPACE",
        ps,
        HandleRef::HARD_POINTER,
    );
    set(
        &mut vars,
        "BLOCK_RECORD_MODEL_SPACE",
        ms,
        HandleRef::HARD_POINTER,
    );
    if vx_record != 0 {
        set(
            &mut vars,
            "VX_TABLE_RECORD",
            vx_record,
            HandleRef::HARD_POINTER,
        );
    }
    for (var, name) in [
        ("LTYPE_BYLAYER", "ByLayer"),
        ("LTYPE_BYBLOCK", "ByBlock"),
        ("LTYPE_CONTINUOUS", "Continuous"),
    ] {
        set(
            &mut vars,
            var,
            names.handle_of(NameTable::Ltype, name).unwrap_or(0),
            HandleRef::HARD_POINTER,
        );
    }
    let max = objects.iter().map(|o| o.handle.value).max().unwrap_or(0);
    let seed = match vars.get("HANDSEED") {
        Some(HValue::Handle(h)) if h.value > max => h.value,
        _ => max + 1,
    };
    let _ = next_handle;
    vars.insert("HANDSEED", HValue::Handle(HandleRef::new(0, seed)));

    // Classes: instance counts (R2004+), unless the DXF gave them.
    if version >= Version::R2004 {
        for c in classes.iter_mut().filter(|c| c.instance_count == 0) {
            c.instance_count = objects
                .iter()
                .filter(|o| o.type_code == c.number as u16)
                .count() as i32;
        }
    }
    let class_section = Classes {
        max_class_number: classes.iter().map(|c| c.number).max().unwrap_or(499),
        classes,
        ..Default::default()
    };

    let mut info = new::file_info(version, extras.codepage);
    if version == dxf_version && (0..=255).contains(&extras.maint_version) {
        info.maint_version = extras.maint_version as u8;
    }
    let header = Header {
        vars,
        frame: Default::default(),
        rest: Default::default(),
        t_nul: false,
    };
    let sections = new::sections(
        version,
        info.clone(),
        &NewFile {
            vars: Some(&header.vars),
            num_objects: objects.len(),
            measurement: extras.measurement.unwrap_or(0),
            last_saved_by: extras.last_saved_by.clone().unwrap_or_default(),
        },
    );
    let d = Drawing::from_parts(version, info, header, class_section, objects, sections);
    Ok((d, report))
}

/// The class number of a class-based type, adding a class for standard
/// types the CLASSES section does not list.
fn class_for(classes: &mut Vec<Class>, dxf: &str, report: &mut ReadReport) -> Option<u16> {
    if let Some(c) = classes
        .iter()
        .find(|c| c.dxf_name.eq_ignore_ascii_case(dxf))
    {
        return Some(c.number as u16);
    }
    let (cpp, entity) = standard_class(dxf)?;
    let number = 500 + classes.len() as i16;
    report.warnings.push(format!("added class {dxf} ({cpp})"));
    classes.push(Class {
        number,
        proxy_flags: 0,
        app_name: "ObjectDBX Classes".into(),
        cpp_class_name: cpp.into(),
        dxf_name: dxf.into(),
        was_zombie: false,
        item_class_id: if entity { Class::ENTITY } else { 0x1F3 },
        instance_count: 0,
        dwg_version: 0,
        maint_version: 0,
        unknown: [0, 0],
    });
    Some(number as u16)
}

fn owned(o: &mut crate::objects::entities::Owned, kids: &[u64], seqend: &Option<u64>, links: bool) {
    let hard = |h: u64| HandleRef::new(HandleRef::HARD_OWNER, h);
    if links {
        o.first = Some(hard(kids.first().copied().unwrap_or(0)));
        o.last = Some(hard(kids.last().copied().unwrap_or(0)));
    } else {
        o.items = kids.iter().map(|&h| hard(h)).collect();
    }
    o.seqend = hard(seqend.unwrap_or(0));
}

fn control_mut(d: &mut ObjectData) -> Option<&mut Control> {
    use ObjectData as D;
    match d {
        D::BlockControl(c) | D::LtypeControl(c) | D::Control(c) | D::DimStyleControl(c) => Some(c),
        _ => None,
    }
}

fn data_prepare(d: &mut ObjectData, eed: &[Eed]) {
    // Bodies whose layout depends on their EED (MLEADERSTYLE) look at it here.
    if let ObjectData::MLeaderStyle(b) = d {
        use crate::objects::Body;
        b.prepare(eed);
    }
}

/// A proxy's original class, DWG data and handles.
struct Proxied {
    /// The DWG version whose layout the data is in.
    origin: Option<Version>,
    type_name: String,
    rest: crate::bits::Rest,
    graphics: Option<Vec<u8>>,
}

fn read_proxy(r: &Raw, classes: &[Class]) -> Option<Proxied> {
    let start = r.tags.iter().position(|t| {
        t.is(100, "AcDbProxyObject")
            || t.is(100, "AcDbProxyEntity")
            || t.is(100, "AcDbZombieObject")
    })?;
    let tags = &r.tags[start + 1..];
    let class = tags.iter().find(|t| t.code == 91)?.value.as_i64()? as i16;
    // 95: DWG version in the low 16 bits (R2000–R2013); 71 for R2018.
    let code = tags
        .iter()
        .find(|t| t.code == 95)
        .and_then(|t| t.value.as_i64())
        .map(|v| v & 0xFFFF)
        .or_else(|| {
            tags.iter()
                .find(|t| t.code == 71)
                .and_then(|t| t.value.as_i64())
        });
    let origin = match code {
        Some(19) => Some(Version::R13),
        Some(21) => Some(Version::R14),
        Some(23) => Some(Version::R2000),
        Some(25) => Some(Version::R2004),
        Some(27) => Some(Version::R2007),
        Some(29) => Some(Version::R2010),
        Some(31) => Some(Version::R2013),
        Some(33) => Some(Version::R2018),
        _ => None,
    };
    let type_name = classes.iter().find(|c| c.number == class)?.dxf_name.clone();
    let (mut graphics, mut data, mut bits) = (None::<Vec<u8>>, Vec::new(), 0u64);
    let mut handles = crate::bits::BitWriter::new();
    let mut target = 0; // 1: graphics, 2: data
    for t in tags {
        match t.code {
            92 | 160 => {
                target = 1;
                graphics = Some(Vec::new());
            }
            93 | 161 => {
                target = 2;
                bits = t.value.as_i64().unwrap_or(0).max(0) as u64;
            }
            310 => {
                if let Value::Binary(b) = &t.value {
                    match target {
                        1 => graphics.get_or_insert_with(Vec::new).extend_from_slice(b),
                        2 => data.extend_from_slice(b),
                        _ => {}
                    }
                }
            }
            330..=369 => {
                target = 0;
                handles.handle(HandleRef::new(
                    ref_code(t.code),
                    t.value.as_handle().unwrap_or(0),
                ));
            }
            94 => break,
            _ => {}
        }
    }
    let mut w = crate::bits::BitWriter::new();
    let bits = bits.min(data.len() as u64 * 8);
    for &b in &data[..(bits / 8) as usize] {
        w.rc(b);
    }
    let rem = (bits % 8) as u32;
    if rem > 0 {
        w.bits((data[(bits / 8) as usize] >> (8 - rem)) as u64, rem);
    }
    Some(Proxied {
        origin,
        type_name,
        rest: crate::bits::Rest {
            data: w,
            strings: crate::bits::BitWriter::new(),
            handles,
        },
        graphics,
    })
}

fn read_graphics(tags: &[Tag]) -> Option<Vec<u8>> {
    // Only the AcDbEntity subclass holds proxy graphics.
    let start = tags.iter().position(|t| t.is(100, "AcDbEntity"))?;
    let end = tags[start + 1..]
        .iter()
        .position(|t| t.code == 100)
        .map_or(tags.len(), |e| start + 1 + e);
    let sub = &tags[start..end];
    if !sub.iter().any(|t| t.code == 92 || t.code == 160) {
        return None;
    }
    let mut out = Vec::new();
    for t in sub.iter().filter(|t| t.code == 310) {
        if let Value::Binary(b) = &t.value {
            out.extend_from_slice(b);
        }
    }
    Some(out)
}

fn read_eed(tags: &[Tag], version: Version, cp: Codepage, names: &DrawingNames) -> Vec<Eed> {
    use crate::eed::EedItem;
    let mut out = Vec::new();
    let mut i = 0;
    while i < tags.len() {
        if tags[i].code != 1001 {
            i += 1;
            continue;
        }
        let app = names
            .handle_of(NameTable::AppId, tags[i].value.as_str().unwrap_or(""))
            .unwrap_or(0);
        i += 1;
        let mut items = Vec::new();
        while i < tags.len() && tags[i].code != 1001 {
            let t = &tags[i];
            let real = |k: usize| {
                tags.get(i + k)
                    .and_then(|x| x.value.as_f64())
                    .unwrap_or(0.0)
            };
            match t.code {
                1000 => items.push(EedItem::String {
                    codepage: cp.0 as i16,
                    value: t.value.as_str().unwrap_or("").to_string(),
                }),
                1002 => items.push(EedItem::Brace(t.value.as_str() == Some("}"))),
                1003 => items.push(EedItem::Layer(
                    names
                        .handle_of(NameTable::Layer, t.value.as_str().unwrap_or(""))
                        .unwrap_or(0),
                )),
                1004 => {
                    if let Value::Binary(b) = &t.value {
                        items.push(EedItem::Binary(b.clone()));
                    }
                }
                1005 => items.push(EedItem::Handle(t.value.as_handle().unwrap_or(0))),
                1010..=1013 => {
                    let p = Point3::new(
                        real(0),
                        if tags.get(i + 1).is_some_and(|x| x.code == t.code + 10) {
                            real(1)
                        } else {
                            0.0
                        },
                        if tags.get(i + 2).is_some_and(|x| x.code == t.code + 20) {
                            real(2)
                        } else {
                            0.0
                        },
                    );
                    items.push(EedItem::Point((t.code - 1000) as u8, p));
                    while tags
                        .get(i + 1)
                        .is_some_and(|x| x.code == t.code + 10 || x.code == t.code + 20)
                    {
                        i += 1;
                    }
                }
                1040..=1042 => items.push(EedItem::Real(
                    (t.code - 1000) as u8,
                    t.value.as_f64().unwrap_or(0.0),
                )),
                1070 => items.push(EedItem::Short(t.value.as_i64().unwrap_or(0) as i16)),
                1071 => items.push(EedItem::Long(t.value.as_i64().unwrap_or(0) as i32)),
                _ => {}
            }
            i += 1;
        }
        if let Ok(data) = crate::eed::encode(&items, version, cp)
            && app != 0
        {
            out.push(Eed {
                app: HandleRef::new(HandleRef::HARD_POINTER, app),
                data,
            });
        }
    }
    out
}

/// The common entity data (AcDbEntity subclass and application data).
fn entity_common(
    rd: &mut DxfReader,
    r: &Raw,
    v: Version,
    names: &DrawingNames,
    ms: u64,
    ps: u64,
) -> Result<EntityCommon> {
    let (reactors, xdic) = r.app_data();
    let mut e = EntityCommon {
        num_reactors: reactors.len() as i32,
        xdic_missing: xdic.is_none(),
        reactors: reactors
            .into_iter()
            .map(|h| HandleRef::new(HandleRef::SOFT_POINTER, h))
            .collect(),
        xdictionary: xdic.map(|h| HandleRef::new(HandleRef::HARD_OWNER, h)),
        ltype_scale: 1.0,
        no_links: v >= Version::R2004,
        ..Default::default()
    };
    let owner = r.owner();
    e.entmode = if owner == ms && ms != 0 {
        2
    } else if owner == ps && ps != 0 {
        1
    } else {
        0
    };
    e.owner = (e.entmode == 0).then_some(HandleRef::new(HandleRef::SOFT_POINTER, owner));
    rd.subclass("AcDbEntity")?;
    let mut paper = 0i16;
    rd.num(67, &mut paper)?;
    if paper == 1 && e.entmode == 2 {
        e.entmode = 1;
    }
    let mut layer = String::from("0");
    rd.str(8, &mut layer)?;
    e.layer = HandleRef::new(
        HandleRef::HARD_POINTER,
        names
            .handle_of(NameTable::Layer, &layer)
            .or_else(|| names.handle_of(NameTable::Layer, "0"))
            .unwrap_or(0),
    );
    let mut ltype = String::new();
    rd.str(6, &mut ltype)?;
    let lt_handle = names.handle_of(NameTable::Ltype, &ltype);
    let (flags, h) = match ltype.to_uppercase().as_str() {
        "" | "BYLAYER" => (0, None),
        "BYBLOCK" => (1, lt_handle),
        "CONTINUOUS" if v >= Version::R2000 => (2, None),
        _ => (3, lt_handle),
    };
    if v >= Version::R2000 {
        e.ltype_flags = flags;
        e.ltype = (flags == 3).then(|| HandleRef::new(HandleRef::HARD_POINTER, h.unwrap_or(0)));
    } else {
        e.is_bylayer_ltype = flags == 0;
        e.ltype =
            (flags != 0).then(|| HandleRef::new(HandleRef::HARD_POINTER, lt_handle.unwrap_or(0)));
    }
    let mut material = HandleRef::default();
    if rd.exists(347, false) {
        rd.handle(347, &mut material)?;
        e.material_flags = 3;
        e.material = Some(material);
    }
    let mut index = 256i16;
    rd.num(62, &mut index)?;
    let mut raw = (index as u16 & 0x1FF) as i16;
    if v >= Version::R2004 {
        if rd.exists(420, false) {
            let mut rgb = 0i32;
            rd.num(420, &mut rgb)?;
            e.color.rgb = 0xC200_0000 | (rgb as u32 & 0xFF_FFFF);
            raw |= EntityColor::HAS_RGB as i16;
        }
        if rd.exists(440, false) {
            let mut t = 0i32;
            rd.num(440, &mut t)?;
            e.color.transparency = t as u32;
            raw |= EntityColor::HAS_TRANSPARENCY as i16;
        }
    }
    e.color.raw = raw;
    let mut lw = -1i16;
    rd.num(370, &mut lw)?;
    e.lineweight = lineweight_to_index(lw);
    rd.num(48, &mut e.ltype_scale)?;
    rd.num(60, &mut e.invisible)?;
    if rd.exists(390, false) {
        let mut ps = HandleRef::default();
        rd.handle(390, &mut ps)?;
        e.plotstyle_flags = 3;
        e.plotstyle = Some(ps);
    }
    rd.num(284, &mut e.shadow_flags)?;
    let _ = ref_code;
    let _: CmColor = CmColor::default();
    Ok(e)
}

impl Drawing {
    /// Read a DXF file (R13 or later) as a drawing of its own version.
    pub fn from_dxf(data: &[u8]) -> Result<Drawing> {
        Ok(read(data, &ReadOptions::default())?.0)
    }

    /// Write the drawing as ASCII DXF.
    pub fn to_dxf(&self) -> Result<Vec<u8>> {
        Ok(super::write::write(self, &Default::default())?.0)
    }

    /// The handle of the object with this handle value, if any (for tests and
    /// tools that hold raw handle values).
    pub fn has(&self, h: u64) -> bool {
        self.object(Handle(h)).is_some()
    }
}

/// A cursor over a MESH entity's tags: each read checks the group code.
struct MeshTags<'a> {
    t: &'a [Tag],
    i: usize,
}

impl MeshTags<'_> {
    fn next(&mut self, code: i16) -> Option<&Value> {
        let x = self.t.get(self.i)?;
        if x.code != code {
            return None;
        }
        self.i += 1;
        Some(&x.value)
    }

    fn int(&mut self, code: i16) -> Option<i64> {
        self.next(code)?.as_i64()
    }

    fn real(&mut self, code: i16) -> Option<f64> {
        self.next(code)?.as_f64()
    }

    fn handle(&mut self, code: i16) -> Option<u64> {
        self.next(code)?.as_handle()
    }
}

/// The AcDbSubDMesh tags of a MESH entity, read back into a [`Mesh`] (the
/// inverse of the DXF writer). `None` if they are missing or out of order.
fn mesh_from_tags(tags: &[Tag]) -> Option<Mesh> {
    use crate::objects::entities::{FaceOverride, OverrideProp};
    let start = tags.iter().position(|t| t.is(100, "AcDbSubDMesh"))? + 1;
    let mut t = MeshTags {
        t: &tags[start..],
        i: 0,
    };
    let version = t.int(71)?;
    let blend = t.int(72)?;
    let level = t.int(91)?;
    let nv = t.int(92)?;
    let mut vertices = Vec::new();
    for _ in 0..nv {
        vertices.push(Point3 {
            x: t.real(10)?,
            y: t.real(20)?,
            z: t.real(30)?,
        });
    }
    let list_len = t.int(93)?;
    let mut faces = Vec::new();
    let mut used = 0i64;
    while used < list_len {
        let n = t.int(90)?;
        let mut f = Vec::new();
        for _ in 0..n {
            f.push(u32::try_from(t.int(90)?).ok()?);
        }
        used += 1 + n;
        faces.push(f);
    }
    let ne = t.int(94)?;
    let mut edges = Vec::new();
    for _ in 0..ne {
        let a = u32::try_from(t.int(90)?).ok()?;
        let b = u32::try_from(t.int(90)?).ok()?;
        edges.push([a, b]);
    }
    let nc = t.int(95)?;
    let mut creases = Vec::new();
    for _ in 0..nc {
        creases.push(t.real(140)?);
    }
    let no = t.int(90)?;
    let mut overrides = Vec::new();
    for _ in 0..no {
        let marker = t.int(91)?;
        let count = t.int(92)?;
        let mut props = Vec::new();
        for _ in 0..count {
            let kind = t.int(90)?;
            let h = HandleRef::new(HandleRef::HARD_POINTER, t.handle(330)?);
            props.push(match kind {
                1 => OverrideProp::Material(h),
                3 => OverrideProp::MaterialMapper(h),
                _ => return None,
            });
        }
        overrides.push(FaceOverride {
            face: ((marker - 1) / 8) as u32,
            marker: marker as u32,
            props,
        });
    }
    Some(Mesh {
        version: version as i16,
        blend_crease: blend != 0,
        subdivision_level: level as i32,
        vertices,
        faces,
        edges,
        creases,
        overrides,
        complete: true,
        unread_bits: 0,
    })
}

/// The name and colours of a MATERIAL entity's tags (the inverse of the DXF
/// writer): group 1 is the name; group 90 with group 71 = 1 is the ambient
/// colour override, and group 91 the diffuse one. `None` without a name.
fn material_from_tags(tags: &[Tag]) -> Option<crate::objects::entities::Material> {
    use crate::objects::entities::Material;
    let name = tags
        .iter()
        .find(|t| t.code == 1)?
        .value
        .as_str()?
        .to_string();
    let find = |code: i16| {
        tags.iter()
            .find(|t| t.code == code)
            .and_then(|t| t.value.as_i64())
    };
    let ambient = match (find(71), find(90)) {
        (Some(1), Some(v)) => Some((v as u32) & 0xFF_FFFF),
        _ => None,
    };
    let diffuse = find(91).map(|v| (v as u32) & 0xFF_FFFF);
    let blend = tags
        .iter()
        .find(|t| t.code == 42)
        .and_then(|t| t.value.as_f64())
        .unwrap_or(0.0);
    let map = (find(72) == Some(1))
        .then(|| {
            tags.iter()
                .find(|t| t.code == 3)
                .and_then(|t| t.value.as_str())
                .map(str::to_string)
        })
        .flatten();
    Some(Material {
        name,
        ambient,
        diffuse,
        factors: [1.0, 1.0],
        diffuse_blend: blend,
        diffuse_map: map,
        flag_175: find(175).is_none(),
        opacity: tags
            .iter()
            .find(|t| t.code == 140)
            .and_then(|t| t.value.as_f64())
            .unwrap_or(1.0),
        gloss: None,
    })
}

/// Whether `data` is a DXF file (ASCII or binary) rather than something else.
/// An ASCII DXF starts with a group code (0, 9 or 999) on a line of its own.
pub fn is_dxf(data: &[u8]) -> bool {
    if data.starts_with(b"AutoCAD Binary DXF") {
        return true;
    }
    let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    let mut lines = data
        .split(|&b| b == b'\n')
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l));
    let first = lines
        .next()
        .and_then(|l| std::str::from_utf8(l).ok())
        .map(str::trim);
    let code_ok = first
        .and_then(|t| t.parse::<i16>().ok())
        .is_some_and(|c| matches!(c, 0 | 9 | 999));
    code_ok && lines.next().is_some()
}

/// The message for a file that is neither a DWG nor a DXF: what it starts with,
/// so the user can see what they opened.
pub fn not_a_drawing(data: &[u8]) -> String {
    let head: String = data
        .iter()
        .take(24)
        .map(|&b| {
            if b.is_ascii_graphic() || b == b' ' {
                b as char
            } else {
                '.'
            }
        })
        .collect();
    format!("not a DWG or DXF file (it starts with \"{head}\")")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(tags: &[Tag]) -> Vec<String> {
        tags.iter()
            .map(|t| format!("{}:{}", t.code, t.value.as_str().unwrap_or("?")))
            .collect()
    }

    /// Sections are cut at `0 SECTION` / `0 ENDSEC`: tags between sections
    /// are dropped, a repeated name keeps the later section, and a section
    /// without `ENDSEC` runs to the end of the file.
    #[test]
    fn sections_are_split_by_their_markers() {
        let s = |c: i16, v: &str| Tag::str(c, v);
        let tags = vec![
            s(999, "comment"),
            s(0, "SECTION"),
            s(2, "HEADER"),
            s(9, "$ACADVER"),
            s(1, "AC1015"),
            s(0, "ENDSEC"),
            s(999, "between"),
            s(0, "SECTION"),
            s(2, "ENTITIES"),
            s(0, "LINE"),
            s(0, "ENDSEC"),
            s(0, "SECTION"),
            s(2, "ENTITIES"),
            s(0, "CIRCLE"),
            s(0, "ENDSEC"),
            s(0, "SECTION"),
            s(2, "OBJECTS"),
            s(0, "DICTIONARY"),
            s(0, "EOF"),
        ];
        let sections = split_sections(tags);
        assert_eq!(sections.len(), 3);
        assert_eq!(names(&sections["HEADER"]), ["9:$ACADVER", "1:AC1015"]);
        assert_eq!(names(&sections["ENTITIES"]), ["0:CIRCLE"]);
        assert_eq!(names(&sections["OBJECTS"]), ["0:DICTIONARY", "0:EOF"]);
        // A file that ends right after `0 SECTION`.
        let cut = split_sections(vec![s(0, "SECTION")]);
        assert_eq!(cut.len(), 1);
        assert!(cut[""].is_empty());
    }

    /// Objects are cut at each `0` tag; tags before the first are dropped.
    #[test]
    fn groups_take_the_tags_after_each_zero() {
        let s = |c: i16, v: &str| Tag::str(c, v);
        let g = groups(vec![
            s(5, "stray"),
            s(0, "LINE"),
            s(8, "a"),
            s(0, "ARC"),
            s(0, "TEXT"),
            s(1, "hi"),
        ]);
        let got: Vec<(String, Vec<String>)> = g.into_iter().map(|(k, t)| (k, names(&t))).collect();
        assert_eq!(
            got,
            [
                ("LINE".to_string(), vec!["8:a".to_string()]),
                ("ARC".to_string(), vec![]),
                ("TEXT".to_string(), vec!["1:hi".to_string()]),
            ]
        );
    }
}
