//! Drawing → DXF.

use std::collections::{HashMap, HashSet};

use super::bodies::{BodyCtx, DxfBody};
use super::header::{self, HeaderExtras};
use super::io::{DxfIo, DxfWriter, NameTable, Names};
use super::tags::{Tag, TextEncoding, Value};
use crate::bits::{Handle, HandleRef};
use crate::drawing::Drawing;
use crate::error::Result;
use crate::objects::{Common, EntityCommon, Object, ObjectData};
use crate::sections::Value as HeaderValue;
use crate::version::Version;

/// Options for [`write()`].
#[derive(Debug, Clone, Default)]
pub struct WriteOptions {
    /// Binary DXF instead of ASCII.
    pub binary: bool,
    /// The DXF version to write; by default the drawing's.
    pub version: Option<Version>,
}

/// What [`write()`] could not convert.
#[derive(Debug, Clone, Default)]
pub struct WriteReport {
    /// Objects skipped because their type has no DXF mapping, by type name.
    pub skipped: Vec<(String, usize)>,
}

/// Dispatch to the type's [`DxfBody`]; `None` if the type has no mapping yet.
pub fn body_dxf<S: DxfIo>(data: &mut ObjectData, s: &mut S, cx: &BodyCtx) -> Option<Result<()>> {
    use ObjectData as D;
    Some(match data {
        D::Text(b) => b.dxf(s, cx),
        D::Attrib(b) => b.dxf(s, cx),
        D::Attdef(b) => b.dxf(s, cx),
        D::Block(b) => b.dxf(s, cx),
        D::Endblk(b) | D::Seqend(b) => b.dxf(s, cx),
        D::Insert(b) | D::Minsert(b) => b.dxf(s, cx),
        D::Vertex2d(b) => b.dxf(s, cx),
        D::Vertex3d(b) => b.dxf(s, cx),
        D::VertexPfaceFace(b) => b.dxf(s, cx),
        D::Polyline2d(b) => b.dxf(s, cx),
        D::Polyline3d(b) => b.dxf(s, cx),
        D::PolylinePface(b) => b.dxf(s, cx),
        D::PolylineMesh(b) => b.dxf(s, cx),
        D::Arc(b) => b.dxf(s, cx),
        D::Circle(b) => b.dxf(s, cx),
        D::Line(b) => b.dxf(s, cx),
        D::Point(b) => b.dxf(s, cx),
        D::Face3d(b) => b.dxf(s, cx),
        D::Solid(b) => b.dxf(s, cx),
        D::Shape(b) => b.dxf(s, cx),
        D::Ellipse(b) => b.dxf(s, cx),
        D::Spline(b) => b.dxf(s, cx),
        D::Ray(b) => b.dxf(s, cx),
        D::Mtext(b) => b.dxf(s, cx),
        D::LwPolyline(b) => b.dxf(s, cx),
        D::Dictionary(b) | D::DictionaryWithDefault(b) => b.dxf(s, cx),
        D::BlockControl(b) | D::LtypeControl(b) | D::Control(b) | D::DimStyleControl(b) => {
            b.dxf(s, cx)
        }
        D::BlockHeader(b) => b.dxf(s, cx),
        D::Layer(b) => b.dxf(s, cx),
        D::Style(b) => b.dxf(s, cx),
        D::Ltype(b) => b.dxf(s, cx),
        D::View(b) => b.dxf(s, cx),
        D::Ucs(b) => b.dxf(s, cx),
        D::Vport(b) => b.dxf(s, cx),
        D::Appid(b) => b.dxf(s, cx),
        D::DimStyle(b) => b.dxf(s, cx),
        D::VxTableRecord(b) => b.dxf(s, cx),
        D::Group(b) => b.dxf(s, cx),
        D::MlineStyle(b) => b.dxf(s, cx),
        D::DictionaryVar(b) => b.dxf(s, cx),
        D::Layout(b) => b.dxf(s, cx),
        D::Scale(b) => b.dxf(s, cx),
        D::Placeholder(b) => b.dxf(s, cx),
        D::Dimension(b) => b.dxf(s, cx),
        D::Viewport(b) => b.dxf(s, cx),
        D::Leader(b) => b.dxf(s, cx),
        D::Tolerance(b) => b.dxf(s, cx),
        D::Mline(b) => b.dxf(s, cx),
        D::Hatch(b) => b.dxf(s, cx),
        D::FieldList(b) => b.dxf(s, cx),
        D::IdBuffer(b) => b.dxf(s, cx),
        D::Image(b) => b.dxf(s, cx),
        D::ImageDef(b) => b.dxf(s, cx),
        D::ImageDefReactor(b) => b.dxf(s, cx),
        D::LayerIndex(b) => b.dxf(s, cx),
        D::Ole2Frame(b) => b.dxf(s, cx),
        D::RasterVariables(b) => b.dxf(s, cx),
        D::SortEntsTable(b) => b.dxf(s, cx),
        D::SpatialFilter(b) => b.dxf(s, cx),
        D::Xrecord(b) => b.dxf(s, cx),
        D::MLeaderStyle(b) => b.dxf(s, cx),
        D::MLeader(b) => b.dxf(s, cx),
        D::MLeaderObjectContext(b) => b.dxf(s, cx),
        D::Region(b) | D::Acis(b) => b.dxf(s, cx),
        D::Surface(b) => b.dxf(s, cx),
        D::Table(b) => b.dxf(s, cx),
        D::TableStyle(b) => b.dxf(s, cx),
        D::Field(b) => b.dxf(s, cx),
        D::CellStyleMap(b) => b.dxf(s, cx),
        D::GeoData(b) => b.dxf(s, cx),
        D::Proxy(_)
        | D::SpatialIndex(_)
        | D::TableContent(_)
        | D::TableGeometry(_)
        | D::Unknown => return None,
    })
}

/// The DXF type name (group 0) of a DWG type name.
pub fn dxf_type(name: &str) -> &str {
    match name {
        "VERTEX_2D" | "VERTEX_3D" | "VERTEX_MESH" | "VERTEX_PFACE" | "VERTEX_PFACE_FACE" => {
            "VERTEX"
        }
        "POLYLINE_2D" | "POLYLINE_3D" | "POLYLINE_PFACE" | "POLYLINE_MESH" => "POLYLINE",
        n if n.starts_with("DIMENSION_") => "DIMENSION",
        "BLOCK_HEADER" => "BLOCK_RECORD",
        "DICTIONARYWDFLT" => "ACDBDICTIONARYWDFLT",
        "PLACEHOLDER" => "ACDBPLACEHOLDER",
        "IMAGEDEFREACTOR" => "IMAGEDEF_REACTOR",
        // Without their own data (see `dxf_type_of`): written as plain surfaces.
        "EXTRUDEDSURFACE" | "LOFTEDSURFACE" | "REVOLVEDSURFACE" | "SWEPTSURFACE"
        | "PLANESURFACE" | "NURBSURFACE" => "SURFACE",
        n => n,
    }
}

/// The DXF type of an object: [`dxf_type`], except that an EXTRUDEDSURFACE
/// or REVOLVEDSURFACE whose own data is decoded keeps its type when the DXF
/// has the drawing's version (`same_version`).
pub fn dxf_type_of(o: &Object, same_version: bool) -> &str {
    match &o.data {
        ObjectData::Surface(s) if super::procedural::writes_procedural(s, same_version) => {
            &o.type_name
        }
        _ => dxf_type(&o.type_name),
    }
}

/// Names of table records, blocks and multiline styles, by handle and by name.
pub struct DrawingNames {
    by_handle: HashMap<u64, String>,
    by_name: HashMap<(NameTable, String), u64>,
    /// Table entries in table order.
    pub order: HashMap<NameTable, Vec<u64>>,
}

impl DrawingNames {
    /// An empty set of names.
    pub fn new() -> Self {
        DrawingNames {
            by_handle: HashMap::new(),
            by_name: HashMap::new(),
            order: HashMap::new(),
        }
    }

    /// Records `name` for `handle` in `table` (looked up case-insensitively by name; the first handle added for a name wins).
    pub fn add(&mut self, table: NameTable, name: &str, handle: u64) {
        self.by_handle.insert(handle, name.to_string());
        self.by_name
            .entry((table, name.to_uppercase()))
            .or_insert(handle);
    }

    /// The table and name of an object, if it is a named record.
    pub fn of_object(o: &Object) -> Option<(NameTable, &str)> {
        use ObjectData as D;
        Some(match &o.data {
            D::Layer(b) => (NameTable::Layer, &b.entry.name),
            D::Ltype(b) => (NameTable::Ltype, &b.entry.name),
            D::Style(b) => (NameTable::Style, &b.entry.name),
            D::DimStyle(b) => (NameTable::DimStyle, &b.entry.name),
            D::Ucs(b) => (NameTable::Ucs, &b.entry.name),
            D::View(b) => (NameTable::View, &b.entry.name),
            D::Vport(b) => (NameTable::Vport, &b.entry.name),
            D::Appid(b) => (NameTable::AppId, &b.entry.name),
            D::BlockHeader(b) => (NameTable::Block, &b.entry.name),
            D::MlineStyle(b) => (NameTable::MlineStyle, &b.name),
            _ => return None,
        })
    }

    /// The names of every table record, block and multiline style in `d`.
    pub fn from_drawing(d: &Drawing) -> Self {
        let mut n = DrawingNames::new();
        // Multiline styles are known by their ACAD_MLINESTYLE dictionary key.
        if let Some(HeaderValue::Handle(h)) = d.header.get("DICTIONARY_ACAD_MLINESTYLE")
            && let Some(dict) = d.object(Handle(h.value))
            && let ObjectData::Dictionary(dc) = &dict.data
        {
            for (key, eh) in &dc.entries {
                let target = eh
                    .resolve(Handle(dict.handle.value))
                    .map_or(eh.value, |x| x.0);
                n.add(NameTable::MlineStyle, key, target);
            }
        }
        if let Some(HeaderValue::Handle(h)) = d.header.get("LTYPE_CONTROL_OBJECT")
            && let Some(ctl) = d.object(Handle(h.value))
            && let Some(c) = control(ctl)
        {
            let list = c
                .entries
                .iter()
                .map(|r| r.resolve(Handle(ctl.handle.value)).map_or(r.value, |x| x.0))
                .collect();
            n.order.insert(NameTable::Ltype, list);
        }
        // Block records in table order, so that generated names are stable.
        let mut blocks: Vec<u64> = Vec::new();
        if let Some(HeaderValue::Handle(h)) = d.header.get("BLOCK_CONTROL_OBJECT")
            && let Some(ctl) = d.object(Handle(h.value))
            && let Some(c) = control(ctl)
        {
            for r in c.special.iter().chain(&c.entries) {
                blocks.push(r.resolve(Handle(ctl.handle.value)).map_or(r.value, |x| x.0));
            }
        }
        let active_ps = match d.header.get("BLOCK_RECORD_PAPER_SPACE") {
            Some(HeaderValue::Handle(h)) => h.value,
            _ => 0,
        };
        let (mut ps_counter, mut seen) = (0, HashSet::new());
        for (i, &h) in blocks.iter().enumerate() {
            let Some(o) = d.object(Handle(h)) else {
                continue;
            };
            let ObjectData::BlockHeader(b) = &o.data else {
                continue;
            };
            n.add(
                NameTable::Block,
                &unique_block_name(&b.entry.name, h == active_ps, i, &mut ps_counter, &mut seen),
                h,
            );
        }
        for o in &d.objects {
            if let Some((t, name)) = Self::of_object(o)
                && !n.by_handle.contains_key(&o.handle.value)
            {
                n.add(t, name, o.handle.value);
            }
        }
        n
    }
}

/// R2004+ files store anonymous block names without their number (`*D`, `*U`,
/// and `*Paper_Space` for every layout); DXF needs unique names, which AutoCAD
/// makes by appending a number.
fn unique_block_name(
    name: &str,
    active_ps: bool,
    index: usize,
    ps_counter: &mut usize,
    seen: &mut HashSet<String>,
) -> String {
    let upper = name.to_uppercase();
    let out = if upper == "*PAPER_SPACE" && !active_ps {
        let n = format!("{name}{ps_counter}");
        *ps_counter += 1;
        n
    } else if name.starts_with('*')
        && name.len() > 1
        && name[1..].chars().all(|c| c.is_ascii_alphabetic())
        && upper != "*MODEL_SPACE"
        && upper != "*PAPER_SPACE"
    {
        format!("{name}{}", index.saturating_sub(1))
    } else {
        name.to_string()
    };
    // Still a duplicate (e.g. two identical stored names): number it.
    let mut unique = out.clone();
    let mut k = 1;
    while !seen.insert(unique.to_uppercase()) {
        unique = format!("{out}_{k}");
        k += 1;
    }
    unique
}

impl Default for DrawingNames {
    fn default() -> Self {
        Self::new()
    }
}

impl Names for DrawingNames {
    fn name_of(&self, handle: u64) -> Option<String> {
        self.by_handle.get(&handle).cloned()
    }
    fn handle_of(&self, table: NameTable, name: &str) -> Option<u64> {
        self.by_name.get(&(table, name.to_uppercase())).copied()
    }
    fn nth(&self, table: NameTable, i: usize) -> Option<u64> {
        self.order.get(&table)?.get(i).copied()
    }
    fn index_of(&self, table: NameTable, handle: u64) -> Option<usize> {
        self.order.get(&table)?.iter().position(|&h| h == handle)
    }
}

struct Ctx<'a> {
    d: &'a Drawing,
    names: &'a DrawingNames,
    v: Version,
    written: HashSet<u64>,
    skipped: HashMap<String, usize>,
    model_space: u64,
    paper_space: u64,
    /// R2013+ source: the DataStorage section (ACIS data by handle).
    ds: Option<crate::sections::datastorage::DataStorage>,
    /// ACIS records for the ACDSDATA section: (handle, SAB).
    acds: Vec<(u64, Vec<u8>)>,
    /// The next free handle, for objects the drawing lacks (an ENDBLK).
    next_handle: u64,
}

impl<'a> Ctx<'a> {
    fn obj(&self, h: u64) -> Option<&'a Object> {
        self.d.object(Handle(h))
    }

    fn hvar(&self, name: &str) -> u64 {
        match self.d.header.get(name) {
            Some(HeaderValue::Handle(h)) => h.value,
            _ => 0,
        }
    }

    fn abs(&self, o: &Object, h: &HandleRef) -> u64 {
        h.resolve(Handle(o.handle.value)).map_or(h.value, |x| x.0)
    }
}

/// Convert a drawing to DXF file bytes.
pub fn write(d: &Drawing, opts: &WriteOptions) -> Result<(Vec<u8>, WriteReport)> {
    let v = opts.version.unwrap_or(d.version);
    let (tags, report) = write_tags_as(d, v)?;
    let enc = if v >= Version::R2007 {
        TextEncoding::Utf8
    } else {
        TextEncoding::Codepage(crate::text::Codepage(d.info.codepage))
    };
    let bytes = if opts.binary {
        super::tags::write_binary(&tags, enc)
    } else {
        super::tags::write_ascii(&tags, enc)
    };
    Ok((bytes, report))
}

/// Convert a drawing to DXF tags.
pub fn write_tags(d: &Drawing) -> Result<(Vec<Tag>, WriteReport)> {
    write_tags_as(d, d.version)
}

/// Convert a drawing to DXF tags of another version (fields the version does
/// not have are left out).
pub fn write_tags_as(d: &Drawing, version: Version) -> Result<(Vec<Tag>, WriteReport)> {
    let names = DrawingNames::from_drawing(d);
    let mut cx = Ctx {
        d,
        names: &names,
        v: version,
        written: HashSet::new(),
        skipped: HashMap::new(),
        model_space: 0,
        paper_space: 0,
        ds: d.data_storage().and_then(|r| r.ok()),
        acds: Vec::new(),
        next_handle: 0,
    };
    cx.next_handle = d
        .objects
        .iter()
        .map(|o| o.handle.value + 1)
        .max()
        .unwrap_or(1)
        .max(cx.hvar("HANDSEED"));
    let first_free = cx.next_handle;
    cx.model_space = cx.hvar("BLOCK_RECORD_MODEL_SPACE");
    cx.paper_space = cx.hvar("BLOCK_RECORD_PAPER_SPACE");
    let mut out = Vec::new();

    // HEADER.
    let extras = HeaderExtras {
        maint_version: d.info.maint_version as i32,
        codepage: d.info.codepage,
        last_saved_by: d
            .section("AcDb:SummaryInfo")
            .and_then(|s| {
                crate::sections::info::SummaryInfo::read(
                    s,
                    d.version,
                    crate::text::Codepage(d.info.codepage),
                )
                .ok()
            })
            .map(|s| s.last_saved_by),
        measurement: d
            .section("AcDb:Template")
            .and_then(|s| crate::sections::info::Template::read(s, d.version).ok())
            .map(|t| t.measurement),
    };
    section(
        &mut out,
        "HEADER",
        header::write(&d.header.vars, version, &extras, &names),
    );

    // CLASSES.
    let mut classes = Vec::new();
    for c in &d.classes.classes {
        classes.push(Tag::str(0, "CLASS"));
        classes.push(Tag::str(1, c.dxf_name.clone()));
        classes.push(Tag::str(2, c.cpp_class_name.clone()));
        classes.push(Tag::str(3, c.app_name.clone()));
        classes.push(Tag::new(90, Value::Long(c.proxy_flags as i32)));
        if version >= Version::R2004 {
            classes.push(Tag::new(91, Value::Long(c.instance_count)));
        }
        classes.push(Tag::new(280, Value::Short(c.was_zombie as i16)));
        classes.push(Tag::new(281, Value::Short(c.is_entity() as i16)));
    }
    section(&mut out, "CLASSES", classes);

    // TABLES.
    let mut tables = Vec::new();
    for (table, var) in [
        ("VPORT", "VPORT_CONTROL_OBJECT"),
        ("LTYPE", "LTYPE_CONTROL_OBJECT"),
        ("LAYER", "LAYER_CONTROL_OBJECT"),
        ("STYLE", "STYLE_CONTROL_OBJECT"),
        ("VIEW", "VIEW_CONTROL_OBJECT"),
        ("UCS", "UCS_CONTROL_OBJECT"),
        ("APPID", "APPID_CONTROL_OBJECT"),
        ("DIMSTYLE", "DIMSTYLE_CONTROL_OBJECT"),
        ("BLOCK_RECORD", "BLOCK_CONTROL_OBJECT"),
    ] {
        let h = cx.hvar(var);
        write_table(&mut cx, &mut tables, table, h)?;
    }
    section(&mut out, "TABLES", tables);

    // BLOCKS: every block record, entities in it except for the two layout
    // blocks whose entities are in ENTITIES.
    let mut blocks = Vec::new();
    for h in block_records(&cx) {
        write_block(&mut cx, &mut blocks, h)?;
    }
    section(&mut out, "BLOCKS", blocks);

    // ENTITIES.
    let mut ents = Vec::new();
    for space in [cx.model_space, cx.paper_space] {
        if let Some(bh) = cx.obj(space) {
            for e in block_entities(&cx, bh) {
                write_entity_tree(&mut cx, &mut ents, e)?;
            }
        }
    }
    // Entities not reachable from any block (rare); they still belong in the file.
    section(&mut out, "ENTITIES", ents);

    // OBJECTS: the named object dictionary first, then everything else.
    let mut objs = Vec::new();
    let nod = cx.hvar("DICTIONARY_NAMED_OBJECTS");
    if nod != 0 {
        write_object(&mut cx, &mut objs, nod)?;
    }
    for o in &d.objects {
        if !o.common.is_entity()
            && !cx.written.contains(&o.handle.value)
            && !is_table_object(&o.data)
        {
            write_object(&mut cx, &mut objs, o.handle.value)?;
        }
    }
    section(&mut out, "OBJECTS", objs);
    if !cx.acds.is_empty() {
        section(&mut out, "ACDSDATA", acdsdata(&cx.acds));
    }
    out.push(Tag::str(0, "EOF"));
    if cx.next_handle != first_free {
        // Handles were given out: the seed must stay above them.
        if let Some(i) = out.iter().position(|t| t.is(9, "$HANDSEED")) {
            out[i + 1].value = Value::Handle(cx.next_handle);
        }
    }

    let mut skipped: Vec<_> = cx.skipped.into_iter().collect();
    skipped.sort();
    Ok((out, WriteReport { skipped }))
}

/// The R2013+ ACDSDATA section for ACIS data: the schemas AutoCAD and the ODA
/// write, then one record per solid.
fn acdsdata(records: &[(u64, Vec<u8>)]) -> Vec<Tag> {
    let mut t = vec![Tag::new(70, Value::Short(2)), Tag::new(71, Value::Short(2))];
    let s = |t: &mut Vec<Tag>, c: i16, v: &str| t.push(Tag::str(c, v));
    let n = |t: &mut Vec<Tag>, c: i16, v: Value| t.push(Tag::new(c, v));
    for (i, (name, data)) in [
        ("AcDb_Thumbnail_Schema", "Thumbnail_Data"),
        ("AcDb3DSolid_ASM_Data", "ASM_Data"),
    ]
    .iter()
    .enumerate()
    {
        s(&mut t, 0, "ACDSSCHEMA");
        n(&mut t, 90, Value::Long(i as i32));
        s(&mut t, 1, name);
        s(&mut t, 2, "AcDbDs::ID");
        n(&mut t, 280, Value::Short(10));
        n(&mut t, 91, Value::Long(8));
        s(&mut t, 2, data);
        n(&mut t, 280, Value::Short(15));
        n(&mut t, 91, Value::Long(0));
        for (j, prop) in ["AcDbDs::TreatedAsObjectData", "AcDbDs::Legacy"]
            .iter()
            .enumerate()
        {
            s(&mut t, 101, "ACDSRECORD");
            n(&mut t, 95, Value::Long(i as i32));
            n(&mut t, 90, Value::Long(2 + j as i32));
            s(&mut t, 2, prop);
            n(&mut t, 280, Value::Short(1));
            n(&mut t, 291, Value::Bool(true));
        }
        s(&mut t, 101, "ACDSRECORD");
        s(&mut t, 1, "AcDbDs::ID");
        n(&mut t, 90, Value::Long(4));
        s(&mut t, 2, "AcDs:Indexable");
        n(&mut t, 280, Value::Short(1));
        n(&mut t, 291, Value::Bool(true));
        s(&mut t, 101, "ACDSRECORD");
        s(&mut t, 1, "AcDbDs::ID");
        n(&mut t, 90, Value::Long(5));
        s(&mut t, 2, "AcDbDs::HandleAttribute");
        n(&mut t, 280, Value::Short(7));
        n(&mut t, 282, Value::Short(1));
    }
    for (i, (name, prop, kind, count)) in [
        (
            "AcDbDs::TreatedAsObjectDataSchema",
            "AcDbDs::TreatedAsObjectData",
            1,
            0,
        ),
        ("AcDbDs::LegacySchema", "AcDbDs::Legacy", 1, 0),
        ("AcDbDs::IndexedPropertySchema", "AcDs:Indexable", 1, 0),
        (
            "AcDbDs::HandleAttributeSchema",
            "AcDbDs::HandleAttribute",
            7,
            1,
        ),
    ]
    .iter()
    .enumerate()
    {
        s(&mut t, 0, "ACDSSCHEMA");
        n(&mut t, 90, Value::Long(2 + i as i32));
        s(&mut t, 1, name);
        s(&mut t, 2, prop);
        n(&mut t, 280, Value::Short(*kind));
        n(&mut t, 91, Value::Long(*count));
        if *count == 1 {
            n(&mut t, 284, Value::Short(1));
        }
    }
    for (h, data) in records {
        s(&mut t, 0, "ACDSRECORD");
        n(&mut t, 90, Value::Long(1));
        s(&mut t, 2, "AcDbDs::ID");
        n(&mut t, 280, Value::Short(10));
        n(&mut t, 320, Value::Handle(*h));
        s(&mut t, 2, "ASM_Data");
        n(&mut t, 280, Value::Short(15));
        n(&mut t, 94, Value::Long(data.len() as i32));
        for c in data.chunks(127) {
            n(&mut t, 310, Value::Binary(c.to_vec()));
        }
    }
    t
}

fn section(out: &mut Vec<Tag>, name: &str, body: Vec<Tag>) {
    out.push(Tag::str(0, "SECTION"));
    out.push(Tag::str(2, name));
    out.extend(body);
    out.push(Tag::str(0, "ENDSEC"));
}

fn is_table_object(d: &ObjectData) -> bool {
    use ObjectData as D;
    matches!(
        d,
        D::BlockControl(_)
            | D::LtypeControl(_)
            | D::Control(_)
            | D::DimStyleControl(_)
            | D::BlockHeader(_)
            | D::Layer(_)
            | D::Style(_)
            | D::Ltype(_)
            | D::View(_)
            | D::Ucs(_)
            | D::Vport(_)
            | D::Appid(_)
            | D::DimStyle(_)
            | D::VxTableRecord(_)
    )
}

fn control(o: &Object) -> Option<&crate::objects::nonentities::Control> {
    use ObjectData as D;
    match &o.data {
        D::BlockControl(c) | D::LtypeControl(c) | D::Control(c) | D::DimStyleControl(c) => Some(c),
        _ => None,
    }
}

fn write_table(cx: &mut Ctx, out: &mut Vec<Tag>, table: &str, handle: u64) -> Result<()> {
    let Some(ctl) = cx.obj(handle) else {
        return Ok(());
    };
    let Some(c) = control(ctl) else { return Ok(()) };
    let mut records: Vec<u64> = Vec::new();
    // LTYPE: BYBLOCK, BYLAYER; BLOCK_RECORD: *Model_Space, *Paper_Space.
    let special: Vec<u64> = c.special.iter().map(|h| cx.abs(ctl, h)).collect();
    records.extend(&special);
    records.extend(c.entries.iter().map(|h| cx.abs(ctl, h)));
    let records: Vec<u64> = records
        .into_iter()
        .filter(|&h| h != 0 && cx.obj(h).is_some())
        .collect();

    let mut w = DxfWriter::new(cx.v, cx.names);
    w.set_own(Handle(handle));
    w.push_str(0, "TABLE");
    w.push_str(2, table);
    w.push(5, Value::Handle(handle));
    app_data(cx, &mut w, ctl);
    w.push(330, Value::Handle(0));
    w.push_str(100, "AcDbSymbolTable");
    w.push(70, Value::Short(records.len() as i16));
    if table == "DIMSTYLE" && cx.v >= Version::R2000 {
        w.push_str(100, "AcDbDimStyleTable");
        w.push(71, Value::Short(c.more.len() as i16));
        for h in &c.more {
            let h = w.resolve(h);
            w.push(340, Value::Handle(h));
        }
    }
    out.extend(w.tags);
    cx.written.insert(handle);
    for h in records {
        write_object(cx, out, h)?;
    }
    out.push(Tag::str(0, "ENDTAB"));
    Ok(())
}

/// Reactors and the extension dictionary (`102` groups).
fn app_data(cx: &Ctx, w: &mut DxfWriter, o: &Object) {
    let (reactors, xdic) = match &o.common {
        Common::Entity(e) => (&e.reactors, e.xdictionary),
        Common::Object(c) => (&c.reactors, c.xdictionary),
        Common::Unresolved => return,
    };
    if let Some(x) = xdic
        && !x.is_null()
    {
        w.push_str(102, "{ACAD_XDICTIONARY");
        w.push(360, Value::Handle(cx.abs(o, &x)));
        w.push_str(102, "}");
    }
    if !reactors.is_empty() {
        w.push_str(102, "{ACAD_REACTORS");
        for r in reactors {
            w.push(330, Value::Handle(cx.abs(o, r)));
        }
        w.push_str(102, "}");
    }
}

fn owner_of(cx: &Ctx, o: &Object) -> u64 {
    match &o.common {
        Common::Entity(e) => match (e.entmode, e.owner) {
            (1, _) => cx.paper_space,
            (2, _) => cx.model_space,
            (_, Some(h)) => cx.abs(o, &h),
            _ => 0,
        },
        Common::Object(c) => cx.abs(o, &c.owner),
        Common::Unresolved => 0,
    }
}

/// The start of an object: type, handle, application data, owner.
fn object_start(cx: &Ctx, w: &mut DxfWriter, o: &Object) {
    w.set_own(Handle(o.handle.value));
    w.push_str(0, dxf_type_of(o, cx.v == cx.d.version));
    let code = if o.type_name == "DIMSTYLE" { 105 } else { 5 };
    w.push(code, Value::Handle(o.handle.value));
    app_data(cx, w, o);
    w.push(330, Value::Handle(owner_of(cx, o)));
}

fn entity_common(cx: &Ctx, w: &mut DxfWriter, o: &Object, e: &EntityCommon) {
    use super::header::lineweight_from_index;
    let v = cx.v;
    w.push_str(100, "AcDbEntity");
    // Entities of layout blocks are marked as paper space, like AutoCAD does.
    let layout_block = owner_of(cx, o) != cx.model_space
        && cx
            .names
            .name_of(owner_of(cx, o))
            .is_some_and(|n| n.to_uppercase().starts_with("*PAPER_SPACE"));
    if e.entmode == 1 || layout_block {
        w.push(67, Value::Short(1));
    }
    let layer = cx.abs(o, &e.layer);
    w.push_str(8, &cx.names.name_of(layer).unwrap_or_else(|| "0".into()));
    let ltype = if v >= Version::R2000 {
        match e.ltype_flags {
            1 => Some("ByBlock".to_string()),
            2 => Some("Continuous".to_string()),
            3 => e
                .ltype
                .map(|h| cx.names.name_of(cx.abs(o, &h)).unwrap_or_default()),
            _ => None,
        }
    } else if e.is_bylayer_ltype {
        None
    } else {
        e.ltype
            .map(|h| cx.names.name_of(cx.abs(o, &h)).unwrap_or_default())
    };
    if let Some(lt) = ltype
        && !lt.eq_ignore_ascii_case("ByLayer")
    {
        w.push_str(6, &lt);
    }
    // The material reference: explicit (3) or ByBlock (1), as ODA writes it.
    if v >= Version::R2007
        && matches!(e.material_flags, 1 | 3)
        && let Some(m) = e.material
    {
        w.push(347, Value::Handle(cx.abs(o, &m)));
    }
    let mut index = e.color.index();
    let true_color =
        v >= Version::R2004 && e.color.raw as u16 & crate::objects::EntityColor::HAS_RGB != 0;
    if true_color && (index == 0 || index == 256) {
        index = super::aci::nearest(e.color.rgb & 0xFF_FFFF);
    }
    if index != 256 {
        w.push(62, Value::Short(index));
    }
    if v >= Version::R2004 {
        let flags = e.color.raw as u16;
        if flags & crate::objects::EntityColor::HAS_RGB != 0 {
            w.push(420, Value::Long((e.color.rgb & 0xFF_FFFF) as i32));
        }
        if flags & crate::objects::EntityColor::HAS_TRANSPARENCY != 0 {
            w.push(440, Value::Long(e.color.transparency as i32));
        }
    }
    if v >= Version::R2000 {
        let lw = lineweight_from_index(e.lineweight);
        if lw != -1 {
            w.push(370, Value::Short(lw));
        }
    }
    if e.ltype_scale != 1.0 {
        w.push(48, Value::Real(e.ltype_scale));
    }
    if e.invisible != 0 {
        w.push(60, Value::Short(e.invisible));
    }
    if let Some(g) = &o.graphics {
        w.push(
            if v >= Version::R2010 { 160 } else { 92 },
            if v >= Version::R2010 {
                Value::LongLong(g.len() as i64)
            } else {
                Value::Long(g.len() as i32)
            },
        );
        let mut g = g.clone();
        w.binary(310, &mut g).ok();
    }
    if v >= Version::R2000
        && e.plotstyle_flags == 3
        && let Some(p) = e.plotstyle
        && !p.is_null()
    {
        w.push(390, Value::Handle(cx.abs(o, &p)));
    }
    if v >= Version::R2007 && e.shadow_flags != 0 {
        w.push(284, Value::Short(e.shadow_flags as i16));
    }
}

/// Extended data as `1001`… groups.
fn eed(cx: &Ctx, w: &mut DxfWriter, o: &Object) {
    use crate::eed::EedItem;
    let cp = crate::text::Codepage(cx.d.info.codepage);
    for e in &o.eed {
        let app = cx.abs(o, &e.app);
        let Some(name) = cx.names.name_of(app) else {
            continue;
        };
        let Ok(items) = crate::eed::decode(&e.data, cx.v, cp) else {
            continue;
        };
        w.push_str(1001, &name);
        for it in items {
            match it {
                EedItem::String { value, .. } => w.push_str(1000, &value),
                EedItem::Brace(close) => w.push_str(1002, if close { "}" } else { "{" }),
                EedItem::Layer(h) => {
                    w.push_str(1003, &cx.names.name_of(h).unwrap_or_else(|| "0".into()))
                }
                EedItem::Binary(b) => w.push(1004, Value::Binary(b)),
                EedItem::Handle(h) => w.push(1005, Value::Handle(h)),
                EedItem::Point(c, p) => {
                    let c = 1000 + c as i16;
                    w.push(c, Value::Real(p.x));
                    w.push(c + 10, Value::Real(p.y));
                    w.push(c + 20, Value::Real(p.z));
                }
                EedItem::Real(c, x) => w.push(1000 + c as i16, Value::Real(x)),
                EedItem::Short(x) => w.push(1070, Value::Short(x)),
                EedItem::Long(x) => w.push(1071, Value::Long(x)),
            }
        }
    }
}

/// The DXF group code for a handle reference of this DWG code.
fn handle_group(code: u8) -> i16 {
    match code {
        2 => 350,
        3 => 360,
        5 => 340,
        _ => 330,
    }
}

/// The handles in an object's unparsed handle stream (until only padding is
/// left).
pub fn rest_handles(o: &Object) -> Vec<HandleRef> {
    let h = &o.rest.handles;
    let mut r = crate::bits::BitReader::new(h.as_bytes());
    r.set_end(h.bit_len());
    let mut out = Vec::new();
    while r.remaining_bits() >= 8 {
        match r.handle() {
            Ok(x) => out.push(x),
            Err(_) => break,
        }
    }
    out
}

/// ACAD_PROXY_OBJECT / ACAD_PROXY_ENTITY tags for an object without a decoder.
fn proxy(cx: &Ctx, w: &mut DxfWriter, o: &Object) {
    let v = cx.v;
    let entity = o.common.is_entity();
    let info = &cx.d.info;
    // The version whose layout the data is in (the source drawing's), not the
    // DXF's.
    let code = match cx.d.version {
        Version::R13 => 19,
        Version::R14 => 21,
        Version::R2000 => 23,
        Version::R2004 => 25,
        Version::R2007 => 27,
        Version::R2010 => 29,
        Version::R2013 => 31,
        Version::R2018 => 33,
    };
    w.push_str(
        100,
        if entity {
            "AcDbProxyEntity"
        } else {
            "AcDbProxyObject"
        },
    );
    w.push(90, Value::Long(if entity { 498 } else { 499 }));
    w.push(91, Value::Long(o.type_code as i32));
    if v >= Version::R2018 {
        w.push(71, Value::Short(code));
        w.push(97, Value::Long(info.maint_version as i32));
    } else if v >= Version::R2000 {
        w.push(
            95,
            Value::Long(code as i32 | (info.maint_version as i32) << 16),
        );
    }
    if v >= Version::R2000 {
        w.push(70, Value::Short(0));
    }
    let bits = o.rest.data.bit_len();
    if v >= Version::R2010 {
        w.push(161, Value::LongLong(bits as i64));
    } else {
        w.push(93, Value::Long(bits as i32));
    }
    let mut data = o.rest.data.as_bytes().to_vec();
    w.binary(310, &mut data).ok();
    for h in rest_handles(o) {
        let value = w.resolve(&h);
        w.push(handle_group(h.code), Value::Handle(value));
    }
    w.push(94, Value::Long(0));
}

/// The AcDbMaterial part of a MATERIAL: its name, the ambient and diffuse
/// colours where they are overridden, the diffuse blend and map (an override is written as ODA writes it:
/// the colour as `0xC2RRGGBB`, the ambient method as 1).
fn material_object(w: &mut DxfWriter, m: &crate::objects::entities::Material) {
    w.push_str(100, "AcDbMaterial");
    w.push_str(1, &m.name);
    if let Some(rgb) = m.ambient {
        w.push(90, Value::Long((0xC200_0000u32 | rgb) as i32));
        w.push(71, Value::Short(1));
    }
    if let Some(rgb) = m.diffuse {
        w.push(91, Value::Long((0xC200_0000u32 | rgb) as i32));
    }
    w.push(42, Value::Real(m.diffuse_blend));
    if let Some(path) = &m.diffuse_map {
        w.push(72, Value::Short(1));
        w.push_str(3, path);
    }
    if !m.flag_175 {
        w.push(175, Value::Short(0));
    }
    if m.opacity != 1.0 {
        w.push(140, Value::Real(m.opacity));
    }
}

/// The AcDbSubDMesh part of a MESH: the cage (vertices, faces, edges and
/// creases), then the face overrides (each marker with its properties; a
/// material is a handle to a MATERIAL object).
fn mesh_entity(w: &mut DxfWriter, m: &crate::objects::entities::Mesh) {
    use crate::objects::entities::OverrideProp;
    w.push_str(100, "AcDbSubDMesh");
    w.push(71, Value::Long(2));
    w.push(72, Value::Long(m.blend_crease as i32));
    w.push(91, Value::Long(m.subdivision_level));
    w.push(92, Value::Long(m.vertices.len() as i32));
    for v in &m.vertices {
        w.push(10, Value::Real(v.x));
        w.push(20, Value::Real(v.y));
        w.push(30, Value::Real(v.z));
    }
    // The face list: each face is its count, then its indices.
    let list: usize = m.faces.iter().map(|f| f.len() + 1).sum();
    w.push(93, Value::Long(list as i32));
    for f in &m.faces {
        w.push(90, Value::Long(f.len() as i32));
        for &i in f {
            w.push(90, Value::Long(i as i32));
        }
    }
    w.push(94, Value::Long(m.edges.len() as i32));
    for e in &m.edges {
        w.push(90, Value::Long(e[0] as i32));
        w.push(90, Value::Long(e[1] as i32));
    }
    w.push(95, Value::Long(m.creases.len() as i32));
    for &c in &m.creases {
        w.push(140, Value::Real(c));
    }
    w.push(90, Value::Long(m.overrides.len() as i32));
    for ov in &m.overrides {
        w.push(91, Value::Long(ov.marker as i32));
        w.push(92, Value::Long(ov.props.len() as i32));
        for p in &ov.props {
            let (kind, h) = match *p {
                OverrideProp::Material(h) => (1, h),
                OverrideProp::MaterialMapper(h) => (3, h),
            };
            w.push(90, Value::Long(kind));
            w.push(330, Value::Handle(h.value));
        }
    }
}

/// Write one object or entity (without its children). Returns false if its
/// type has no mapping.
fn write_one(cx: &mut Ctx, out: &mut Vec<Tag>, o: &Object) -> Result<bool> {
    let mut data = o.data.clone();
    if let ObjectData::BlockHeader(b) = &mut data
        && let Some(n) = cx.names.name_of(o.handle.value)
    {
        b.entry.name = n;
    }
    let mut w = DxfWriter::new(cx.v, cx.names);
    object_start(cx, &mut w, o);
    if let Common::Entity(e) = &o.common {
        entity_common(cx, &mut w, o, e);
    }
    // A MATERIAL is written with its name and colours (decoded from its DWG data).
    if o.type_name == "MATERIAL" && cx.v >= Version::R2010 {
        let ctx = crate::bits::Ctx::new(cx.d.version)
            .with_codepage(crate::text::Codepage(cx.d.info.codepage))
            .with_t_nul(cx.d.header.t_nul);
        if let Some(m) = crate::objects::entities::Material::from_rest(&o.rest, ctx) {
            material_object(&mut w, &m);
            eed(cx, &mut w, o);
            out.extend(w.tags);
            cx.written.insert(o.handle.value);
            return Ok(true);
        }
    }
    // A MESH (R2010+) is written as a MESH entity from its decoded body.
    if o.type_name == "MESH" && cx.v >= Version::R2010 {
        let ctx = crate::bits::Ctx::new(cx.d.version)
            .with_codepage(crate::text::Codepage(cx.d.info.codepage))
            .with_t_nul(cx.d.header.t_nul);
        if let Some(m) = crate::objects::entities::Mesh::from_rest(&o.rest, ctx) {
            mesh_entity(&mut w, &m);
            eed(cx, &mut w, o);
            out.extend(w.tags);
            cx.written.insert(o.handle.value);
            return Ok(true);
        }
    }
    // ACIS data: SAT text inline (DXF before R2013) or SAB in ACDSDATA.
    let mut sab: Option<Vec<u8>> = None;
    if let Some(a) = o.data.acis() {
        sab = match &a.data {
            Some(x) if x.version == 2 => x.blocks.first().cloned(),
            _ => cx
                .ds
                .as_ref()
                .and_then(|ds| ds.record(o.handle.value))
                .map(<[u8]>::to_vec),
        };
        let representable = if cx.v >= Version::R2013 {
            sab.is_some()
        } else {
            super::bodies::sat_lines_for(a, sab.as_deref()).is_some()
        };
        if !representable {
            *cx.skipped.entry(o.type_name.clone()).or_default() += 1;
            return Ok(false);
        }
        if cx.v >= Version::R2013
            && let Some(b) = &sab
        {
            cx.acds.push((o.handle.value, b.clone()));
        }
    }
    let bcx = BodyCtx {
        type_name: &o.type_name,
        codepage: crate::text::Codepage(cx.d.info.codepage),
        data_version: cx.d.version,
        acis_sab: sab.as_deref(),
        handle: Some(o.handle.value),
    };
    match body_dxf(&mut data, &mut w, &bcx) {
        Some(r) => r?,
        // A type without a decoder is written as a proxy carrying its DWG data
        // (as AutoCAD and the ODA do for classes they do not know).
        None if matches!(o.data, ObjectData::Unknown) && cx.v >= Version::R14 => {
            proxy(cx, &mut w, o);
            if o.common.is_entity() {
                // A proxy entity's tags replace the AcDbEntity tags written above
                // only in its type name.
                if let Some(t) = w.tags.first_mut() {
                    *t = Tag::str(0, "ACAD_PROXY_ENTITY");
                }
            } else if let Some(t) = w.tags.first_mut() {
                *t = Tag::str(0, "ACAD_PROXY_OBJECT");
            }
        }
        None => {
            *cx.skipped.entry(o.type_name.clone()).or_default() += 1;
            return Ok(false);
        }
    }
    eed(cx, &mut w, o);
    out.extend(w.tags);
    cx.written.insert(o.handle.value);
    Ok(true)
}

fn write_object(cx: &mut Ctx, out: &mut Vec<Tag>, h: u64) -> Result<()> {
    if cx.written.contains(&h) {
        return Ok(());
    }
    let Some(o) = cx.obj(h) else { return Ok(()) };
    write_one(cx, out, o)?;
    Ok(())
}

/// Every block record: the special ones first, then the table entries.
fn block_records(cx: &Ctx) -> Vec<u64> {
    let Some(ctl) = cx.obj(cx.hvar("BLOCK_CONTROL_OBJECT")) else {
        return Vec::new();
    };
    let Some(c) = control(ctl) else {
        return Vec::new();
    };
    c.special
        .iter()
        .chain(&c.entries)
        .map(|h| cx.abs(ctl, h))
        .filter(|&h| cx.obj(h).is_some())
        .collect()
}

/// Walk an R13–R2000 entity chain from `first` to `last` via next links.
fn chain(cx: &Ctx, first: Option<u64>, last: Option<u64>) -> Vec<u64> {
    let (Some(mut h), Some(last)) = (first, last) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    while h != 0 && seen.insert(h) {
        out.push(h);
        if h == last {
            break;
        }
        let Some(o) = cx.obj(h) else { break };
        let Common::Entity(e) = &o.common else { break };
        h = if e.no_links {
            h + 1
        } else {
            match e.next_entity {
                Some(n) => cx.abs(o, &n),
                None => 0,
            }
        };
        // With implicit links, skip handles that are not entities of this chain.
        while e.no_links && h != 0 && h <= last && cx.obj(h).is_none_or(|x| !x.common.is_entity()) {
            h += 1;
        }
    }
    out
}

fn block_entities(cx: &Ctx, bh: &Object) -> Vec<u64> {
    let ObjectData::BlockHeader(b) = &bh.data else {
        return Vec::new();
    };
    if !b.entities.is_empty() {
        return b.entities.iter().map(|h| cx.abs(bh, h)).collect();
    }
    let f = b.first_entity.map(|h| cx.abs(bh, &h));
    let l = b.last_entity.map(|h| cx.abs(bh, &h));
    let listed = chain(cx, f, l);
    if !listed.is_empty() || cx.v >= Version::R2004 {
        return listed;
    }
    // R13–R2000 model/paper space: entities with that entity mode, in file order.
    let mode = if bh.handle.value == cx.model_space {
        2
    } else if bh.handle.value == cx.paper_space {
        1
    } else {
        return Vec::new();
    };
    cx.d.objects
        .iter()
        .filter(|o| matches!(&o.common, Common::Entity(e) if e.entmode == mode))
        .filter(|o| !matches!(o.data, ObjectData::Block(_) | ObjectData::Endblk(_)))
        .map(|o| o.handle.value)
        .collect()
}

/// The entities an entity owns (ATTRIBs, VERTEXes) and its SEQEND.
fn children(cx: &Ctx, o: &Object) -> (Vec<u64>, Option<u64>) {
    use ObjectData as D;
    let owned = |f: Option<HandleRef>, l: Option<HandleRef>, items: &[HandleRef]| {
        if !items.is_empty() {
            items.iter().map(|h| cx.abs(o, h)).collect()
        } else {
            chain(cx, f.map(|h| cx.abs(o, &h)), l.map(|h| cx.abs(o, &h)))
        }
    };
    match &o.data {
        D::Insert(i) | D::Minsert(i) if i.has_attribs => (
            owned(i.first_attrib, i.last_attrib, &i.attribs),
            i.seqend.map(|h| cx.abs(o, &h)),
        ),
        D::Polyline2d(p) => (
            owned(p.vertices.first, p.vertices.last, &p.vertices.items),
            Some(cx.abs(o, &p.vertices.seqend)),
        ),
        D::Polyline3d(p) => (
            owned(p.vertices.first, p.vertices.last, &p.vertices.items),
            Some(cx.abs(o, &p.vertices.seqend)),
        ),
        D::PolylinePface(p) => (
            owned(p.vertices.first, p.vertices.last, &p.vertices.items),
            Some(cx.abs(o, &p.vertices.seqend)),
        ),
        D::PolylineMesh(p) => (
            owned(p.vertices.first, p.vertices.last, &p.vertices.items),
            Some(cx.abs(o, &p.vertices.seqend)),
        ),
        _ => (Vec::new(), None),
    }
}

fn write_entity_tree(cx: &mut Ctx, out: &mut Vec<Tag>, h: u64) -> Result<()> {
    if cx.written.contains(&h) {
        return Ok(());
    }
    let Some(o) = cx.obj(h) else { return Ok(()) };
    if !o.common.is_entity() {
        return Ok(());
    }
    if !write_one(cx, out, o)? {
        return Ok(());
    }
    let (kids, seqend) = children(cx, o);
    for k in kids {
        write_entity_tree(cx, out, k)?;
    }
    if let Some(s) = seqend
        && s != 0
    {
        write_entity_tree(cx, out, s)?;
    }
    Ok(())
}

fn write_block(cx: &mut Ctx, out: &mut Vec<Tag>, h: u64) -> Result<()> {
    let Some(bh) = cx.obj(h) else { return Ok(()) };
    let ObjectData::BlockHeader(b) = &bh.data else {
        return Ok(());
    };
    let begin = cx.abs(bh, &b.block_entity);
    let end = cx.abs(bh, &b.endblk_entity);
    if let Some(bo) = cx.obj(begin) {
        let mut w = DxfWriter::new(cx.v, cx.names);
        object_start(cx, &mut w, bo);
        if let Common::Entity(e) = &bo.common {
            entity_common(cx, &mut w, bo, e);
        }
        w.push_str(100, "AcDbBlockBegin");
        let name = cx.names.name_of(h).unwrap_or_else(|| b.entry.name.clone());
        w.push_str(2, &name);
        let flags = b.anonymous as i16
            | (b.has_attdefs as i16) << 1
            | (b.is_xref as i16) << 2
            | (b.is_overlaid as i16) << 3
            | if b.entry.xref_dependent { 16 } else { 0 };
        w.push(70, Value::Short(flags));
        let mut p = b.base_point;
        w.point(10, &mut p)?;
        w.push_str(3, &name);
        w.push_str(1, &b.xref_path);
        if cx.v >= Version::R2000 && !b.description.is_empty() {
            w.push_str(4, &b.description);
        }
        eed(cx, &mut w, bo);
        out.extend(w.tags);
        cx.written.insert(begin);
    }
    if h != cx.model_space && h != cx.paper_space {
        for e in block_entities(cx, bh) {
            write_entity_tree(cx, out, e)?;
        }
    }
    match cx.obj(end) {
        Some(eo) if matches!(eo.data, ObjectData::Endblk(_)) => write_object(cx, out, end)?,
        other => {
            // The end handle names an ordinary entity of the block (seen in
            // files AutoCAD opens) or nothing: the entity is written with the
            // block, and an ENDBLK with a new handle closes it.
            if other.is_some() {
                write_entity_tree(cx, out, end)?;
            }
            let handle = cx.next_handle;
            cx.next_handle += 1;
            out.extend([
                Tag::str(0, "ENDBLK"),
                Tag::new(5, Value::Handle(handle)),
                Tag::new(330, Value::Handle(h)),
                Tag::str(100, "AcDbEntity"),
                Tag::str(8, "0"),
                Tag::str(100, "AcDbBlockEnd"),
            ]);
        }
    }
    Ok(())
}
