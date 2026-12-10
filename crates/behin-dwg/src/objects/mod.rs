//! Objects in `AcDb:AcDbObjects` (§20).
//!
//! Every object is framed the same way (§20.1–20.2):
//!
//! ```text
//! MS   size in bytes (excludes the MS itself and the CRC)
//! MC   R2010+: size of the handle stream in bits
//! OT   type
//! RL   R2000–R2007: bits before the handle stream ("endbit"), counted from after MS
//! H    the object's own handle
//! EED  extended data, repeated until a zero size
//! B    entities: graphics present; then RL (BLL for R2010+) size and the bytes
//! RL   R13–R14: endbit (as above)
//! ...  common data, then type-specific data
//! ...  R2007+: string stream and its presence bit
//! ...  handle stream: common handles, then type-specific handles, then padding
//! RS   CRC-8 (seed 0xC0C1) over everything from the MS
//! ```

pub mod common;
pub mod entities;
pub mod fields;
pub mod nonentities;
pub mod types;

use crate::bits::{
    BitIo, BitReader, BitWriter, Ctx, Decoder, Encoder, HandleRef, Rest, StrStyle, Traced,
    append_string_stream, find_string_stream,
};
use crate::checksum::crc8;
use crate::error::{Error, Result};
use crate::sections::Classes;
use crate::version::Version;
pub use common::{EntityColor, EntityCommon, ObjectCommon};

const CRC_SEED: u16 = 0xC0C1;

/// One application's extended entity data (§28), kept as raw bytes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Eed {
    /// Handle of the registered application (APPID) the data belongs to.
    pub app: HandleRef,
    /// The data bytes as stored, without the leading size and application handle.
    pub data: Vec<u8>,
}

/// The common part of an object.
#[derive(Debug, Clone, PartialEq)]
pub enum Common {
    /// Entity common data (§20.4.1, §20.4.2).
    Entity(Box<EntityCommon>),
    /// Non-entity object common data (§20.1).
    Object(ObjectCommon),
    /// The type could not be resolved (no class definition), so nothing after the
    /// frame prefix was interpreted.
    Unresolved,
}

impl Common {
    /// Whether this is entity common data.
    pub fn is_entity(&self) -> bool {
        matches!(self, Common::Entity(_))
    }

    /// The owner handle, if one is stored (entities with a model- or paper-space mode have none).
    pub fn owner(&self) -> Option<HandleRef> {
        match self {
            Common::Entity(e) => e.owner,
            Common::Object(o) => Some(o.owner),
            Common::Unresolved => None,
        }
    }

    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        match self {
            Common::Entity(e) => e.io(s),
            Common::Object(o) => o.io(s),
            Common::Unresolved => Ok(()),
        }
    }
}

/// Type-specific data. Implemented once per object type, for both directions.
pub trait Body: Default {
    /// Read or write the type-specific data after the common part, in both directions.
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()>;

    /// Called before `io` (in both directions) with the object's extended data,
    /// for the few layouts that depend on it.
    fn prepare(&mut self, _eed: &[Eed]) {}
}

macro_rules! bodies {
    ($( $variant:ident($ty:ty) = $($name:literal)|+ $(=> $ctor:expr)? ;)*) => {
        /// Decoded type-specific data. Types without a decoder are [`ObjectData::Unknown`]
        /// and are carried through unchanged in [`Object::rest`].
        #[derive(Debug, Clone, PartialEq)]
        pub enum ObjectData {
            $(
                /// The decoded body of one object type.
                $variant(Box<$ty>),
            )*
            /// A type without a decoder; its bytes are kept in [`Object::rest`].
            Unknown,
        }

        impl ObjectData {
            /// An empty body for a type name (fixed type name or class DXF name).
            /// Constructors given with `=>` are called with the name.
            pub fn for_name(name: &str) -> ObjectData {
                match name {
                    $($($name)|+ => ObjectData::$variant(Box::new(bodies!(@new name, $ty $(, $ctor)?))),)*
                    _ => ObjectData::Unknown,
                }
            }

            fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
                match self {
                    $(ObjectData::$variant(b) => b.io(s),)*
                    ObjectData::Unknown => Ok(()),
                }
            }

            fn prepare(&mut self, eed: &[Eed]) {
                match self {
                    $(ObjectData::$variant(b) => b.prepare(eed),)*
                    ObjectData::Unknown => {}
                }
            }
        }
    };
    (@new $n:ident, $ty:ty) => { <$ty>::default() };
    (@new $n:ident, $ty:ty, $ctor:expr) => { ($ctor)($n) };
}

use entities::*;
use nonentities::*;

bodies! {
    Text(Text) = "TEXT";
    Attrib(Attrib) = "ATTRIB";
    Attdef(Attdef) = "ATTDEF";
    Block(Block) = "BLOCK";
    Endblk(Marker) = "ENDBLK";
    Seqend(Marker) = "SEQEND";
    Insert(Insert) = "INSERT";
    Minsert(Insert) = "MINSERT" => |_| Insert::minsert();
    Vertex2d(Vertex2d) = "VERTEX_2D";
    Vertex3d(Vertex3d) = "VERTEX_3D" | "VERTEX_MESH" | "VERTEX_PFACE";
    VertexPfaceFace(VertexPfaceFace) = "VERTEX_PFACE_FACE";
    Polyline2d(Polyline2d) = "POLYLINE_2D";
    Polyline3d(Polyline3d) = "POLYLINE_3D";
    PolylinePface(PolylinePface) = "POLYLINE_PFACE";
    PolylineMesh(PolylineMesh) = "POLYLINE_MESH";
    Arc(Arc) = "ARC";
    Circle(Circle) = "CIRCLE";
    Line(Line) = "LINE";
    Dimension(Dimension) = "DIMENSION_ORDINATE" | "DIMENSION_LINEAR" | "DIMENSION_ALIGNED"
        | "DIMENSION_ANG3PT" | "DIMENSION_ANG2LN" | "DIMENSION_RADIUS" | "DIMENSION_DIAMETER"
        | "ARC_DIMENSION" | "LARGE_RADIAL_DIMENSION" => Dimension::for_name;
    Point(Point) = "POINT";
    Face3d(Face3d) = "3DFACE";
    Solid(Solid) = "SOLID" | "TRACE";
    Shape(Shape) = "SHAPE";
    Viewport(Viewport) = "VIEWPORT";
    Ellipse(Ellipse) = "ELLIPSE";
    Spline(Spline) = "SPLINE";
    Ray(Ray) = "RAY" | "XLINE";
    Mtext(Mtext) = "MTEXT";
    Leader(Leader) = "LEADER";
    Tolerance(Tolerance) = "TOLERANCE";
    Mline(Mline) = "MLINE";
    Dictionary(Dictionary) = "DICTIONARY";
    DictionaryWithDefault(Dictionary) = "ACDBDICTIONARYWDFLT" | "DICTIONARYWDFLT" => |_| Dictionary::with_default();
    BlockControl(Control) = "BLOCK_CONTROL" => |_| Control::with_special(2);
    LtypeControl(Control) = "LTYPE_CONTROL" => |_| Control::with_special(2);
    Control(Control) = "LAYER_CONTROL" | "STYLE_CONTROL" | "VIEW_CONTROL" | "UCS_CONTROL"
        | "VPORT_CONTROL" | "APPID_CONTROL" | "VX_CONTROL";
    DimStyleControl(Control) = "DIMSTYLE_CONTROL" => |_| Control::dimstyle();
    BlockHeader(BlockHeader) = "BLOCK_HEADER";
    Layer(Layer) = "LAYER";
    Style(Style) = "STYLE";
    Ltype(Ltype) = "LTYPE";
    View(View) = "VIEW";
    Ucs(Ucs) = "UCS";
    Vport(Vport) = "VPORT";
    Appid(Appid) = "APPID";
    DimStyle(DimStyle) = "DIMSTYLE";
    VxTableRecord(VxTableRecord) = "VX_TABLE_RECORD";
    Group(Group) = "GROUP";
    MlineStyle(MlineStyle) = "MLINESTYLE";
    DictionaryVar(DictionaryVar) = "DICTIONARYVAR";
    Hatch(Hatch) = "HATCH";
    LwPolyline(LwPolyline) = "LWPOLYLINE";
    Layout(Layout) = "LAYOUT";
    Xrecord(Xrecord) = "XRECORD";
    Scale(Scale) = "SCALE";
    Field(Field) = "FIELD";
    FieldList(FieldList) = "FIELDLIST";
    GeoData(GeoData) = "GEODATA";
    IdBuffer(IdBuffer) = "IDBUFFER";
    Image(Image) = "IMAGE" | "WIPEOUT";
    ImageDef(ImageDef) = "IMAGEDEF";
    ImageDefReactor(ImageDefReactor) = "IMAGEDEF_REACTOR" | "IMAGEDEFREACTOR";
    LayerIndex(LayerIndex) = "LAYER_INDEX";
    Ole2Frame(Ole2Frame) = "OLE2FRAME";
    Proxy(Proxy) = "ACAD_PROXY_ENTITY" | "ACAD_PROXY_OBJECT";
    RasterVariables(RasterVariables) = "RASTERVARIABLES";
    SortEntsTable(SortEntsTable) = "SORTENTSTABLE";
    SpatialFilter(SpatialFilter) = "SPATIAL_FILTER";
    SpatialIndex(SpatialIndex) = "SPATIAL_INDEX";
    Placeholder(Placeholder) = "ACDBPLACEHOLDER";
    MLeader(MLeader) = "MULTILEADER";
    MLeaderStyle(MLeaderStyle) = "MLEADERSTYLE";
    Region(Acis) = "REGION" => |_| Acis::region();
    Acis(Acis) = "3DSOLID" | "BODY" => Acis::for_type;
    Surface(Surface) = "SURFACE" | "EXTRUDEDSURFACE" | "LOFTEDSURFACE" | "REVOLVEDSURFACE"
        | "SWEPTSURFACE" | "PLANESURFACE" | "NURBSURFACE" => Surface::for_type;
    Table(Table) = "ACAD_TABLE";
    TableContent(TableContent) = "TABLECONTENT";
    TableStyle(TableStyle) = "TABLESTYLE";
    CellStyleMap(CellStyleMap) = "CELLSTYLEMAP";
    TableGeometry(TableGeometry) = "TABLEGEOMETRY";
    MLeaderObjectContext(MLeaderObjectContext) = "ACDB_MLEADEROBJECTCONTEXTDATA_CLASS";
}

impl ObjectData {
    /// The modeller body of a REGION, 3DSOLID, BODY or surface.
    pub fn acis(&self) -> Option<&Acis> {
        match self {
            ObjectData::Region(a) | ObjectData::Acis(a) => Some(a),
            ObjectData::Surface(s) => Some(&s.body),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
/// One object of the objects section: frame prefix, extended data, common data and body.
pub struct Object {
    /// Object type code (fixed for codes < 500, else a class number).
    pub type_code: u16,
    /// The type's name: the fixed name for codes < 500, else the class DXF name.
    pub type_name: String,
    /// The object's own handle (normally code 0).
    pub handle: HandleRef,
    /// Extended entity data blocks (§28), in file order.
    pub eed: Vec<Eed>,
    /// Entities: proxy graphics, if present (§29).
    pub graphics: Option<Vec<u8>>,
    /// The common entity or object data.
    pub common: Common,
    /// The type-specific body.
    pub data: ObjectData,
    /// Unparsed bits left in each stream (handle-stream padding, unknown types, …).
    pub rest: Rest,
    /// Whether this object's strings were NUL-terminated, if it had any. Objects
    /// written by different applications can differ within one file; the
    /// encoder follows this rather than the drawing-wide default.
    pub t_nul: Option<bool>,
    /// Per-string stored forms, kept only when they are mixed within the object.
    pub t_styles: Vec<StrStyle>,
}

/// Resolve a type code to (name, is_entity).
fn resolve_type(code: u16, classes: &Classes) -> Option<(String, bool)> {
    if let (Some(name), Some(ent)) = (types::fixed_name(code), types::fixed_is_entity(code)) {
        return Some((name.to_string(), ent));
    }
    let class = classes.by_type(code)?;
    Some((class.dxf_name.clone(), class.is_entity()))
}

impl Object {
    /// Decode the object whose MS size starts at `bytes[0]`.
    pub fn decode(bytes: &[u8], ctx: Ctx, classes: &Classes) -> Result<Object> {
        Self::decode_impl(bytes, ctx, classes, None)
    }

    /// Like [`Object::decode`], but also returns a log of every field read after
    /// the frame prefix (data and handle positions, kind, value). The log is
    /// returned even when decoding fails.
    pub fn decode_traced(
        bytes: &[u8],
        ctx: Ctx,
        classes: &Classes,
    ) -> (Result<Object>, Vec<String>) {
        let mut log = Vec::new();
        let r = Self::decode_impl(bytes, ctx, classes, Some(&mut log));
        (r, log)
    }

    fn decode_impl(
        bytes: &[u8],
        ctx: Ctx,
        classes: &Classes,
        trace: Option<&mut Vec<String>>,
    ) -> Result<Object> {
        let v = ctx.version;
        let mut r = BitReader::new(bytes);
        let size = r.ms()? as u64;
        // R2010+: the handle-stream size sits between the MS and the data, and the
        // MS does not count it.
        let handle_bits = if v >= Version::R2010 {
            Some(r.umc()?)
        } else {
            None
        };
        let base = r.position();
        let end = base + size * 8;
        let crc_at = (end / 8) as usize;
        if crc_at + 2 > bytes.len() {
            return Err(Error::invalid(
                "object",
                format!("size {size} past end of data"),
            ));
        }
        let stored = u16::from_le_bytes([bytes[crc_at], bytes[crc_at + 1]]);
        let computed = crc8(CRC_SEED, &bytes[..crc_at]);
        if stored != computed {
            return Err(Error::Checksum {
                what: "object",
                expected: stored as u64,
                computed: computed as u64,
            });
        }
        r.set_end(end);
        let type_code = r.ot(v)?;
        let mut endbit = if (Version::R2000..=Version::R2007).contains(&v) {
            Some(base + r.rl()? as u32 as u64)
        } else {
            None
        };
        let handle = r.handle()?;
        let mut eed = Vec::new();
        loop {
            let n = r.bs()? as u16 as usize;
            if n == 0 {
                break;
            }
            let app = r.handle()?;
            eed.push(Eed {
                app,
                data: r.bytes(n)?,
            });
        }
        let resolved = resolve_type(type_code, classes);
        let is_entity = resolved.as_ref().is_some_and(|(_, e)| *e);
        let graphics = if is_entity && r.b()? {
            let n = if v >= Version::R2010 {
                r.bll()?
            } else {
                r.rl()? as u32 as u64
            };
            r.check_bytes(n)?;
            Some(r.bytes(n as usize)?)
        } else {
            None
        };
        if v <= Version::R14 {
            endbit = Some(base + r.rl()? as u32 as u64);
        }
        let endbit = match (handle_bits, endbit) {
            (Some(hb), _) => end.checked_sub(hb),
            (None, Some(e)) => Some(e),
            (None, None) => None,
        }
        .filter(|&e| e >= r.position() && e <= end)
        .ok_or_else(|| Error::invalid("object", "handle stream position out of range"))?;

        let mut data = BitReader::with_end(bytes, endbit);
        data.set_position(r.position())?;
        let strings = if v.has_string_stream() {
            match find_string_stream(bytes, endbit)? {
                Some((s, e)) => {
                    let mut sr = BitReader::with_end(bytes, e);
                    sr.set_position(s)?;
                    data.set_end(s);
                    Some(sr)
                }
                None => {
                    data.set_end(endbit - 1);
                    None
                }
            }
        } else {
            None
        };
        let mut handles = BitReader::with_end(bytes, end);
        handles.set_position(endbit)?;
        let dec = Decoder::split(data, strings, Some(handles), ctx);

        let (type_name, mut common, mut body) = match resolved {
            Some((name, true)) => {
                let body = ObjectData::for_name(&name);
                (name, Common::Entity(Box::default()), body)
            }
            Some((name, false)) => {
                let body = ObjectData::for_name(&name);
                (name, Common::Object(ObjectCommon::default()), body)
            }
            None => (
                format!("CLASS_{type_code}"),
                Common::Unresolved,
                ObjectData::Unknown,
            ),
        };
        body.prepare(&eed);
        let mut rest = Rest::default();
        let t_nul = if let Some(log) = trace {
            let mut t = Traced::new(dec);
            let r = common.io(&mut t).and_then(|_| body.io(&mut t));
            *log = std::mem::take(&mut t.log);
            r?;
            t.rest(&mut rest)?;
            (t.inner.t_nul_seen, std::mem::take(&mut t.inner.t_styles))
        } else {
            let mut dec = dec;
            common.io(&mut dec)?;
            body.io(&mut dec)?;
            dec.rest(&mut rest)?;
            (dec.t_nul_seen, std::mem::take(&mut dec.t_styles))
        };
        let (t_nul, styles) = t_nul;
        // Keep the per-string log only when one flag cannot describe it.
        let uniform = |nul: bool| {
            styles.iter().all(|&st| match st {
                StrStyle::Empty => true,
                StrStyle::Bare => !nul,
                StrStyle::Nul => nul,
            })
        };
        let t_styles = if uniform(t_nul.unwrap_or(ctx.t_nul)) {
            Vec::new()
        } else {
            styles
        };
        Ok(Object {
            t_nul,
            t_styles,
            type_code,
            type_name,
            handle,
            eed,
            graphics,
            common,
            data: body,
            rest,
        })
    }

    /// Encode the object, from its MS size through its CRC.
    pub fn encode(&self, ctx: Ctx) -> Result<Vec<u8>> {
        let ctx = self.t_nul.map_or(ctx, |n| ctx.with_t_nul(n));
        let v = ctx.version;
        let mut enc = Encoder::split(ctx);
        enc.t_plan = self.t_styles.clone();
        enc.data.ot(self.type_code, v);
        let mut endbit_at = Vec::new();
        if (Version::R2000..=Version::R2007).contains(&v) {
            endbit_at.push(enc.data.bit_len());
            enc.data.rl(0);
        }
        enc.data.handle(self.handle);
        for e in &self.eed {
            let n = u16::try_from(e.data.len())
                .map_err(|_| Error::invalid("EED", "more than 65535 bytes for one application"))?;
            enc.data.bs(n as i16);
            enc.data.handle(e.app);
            enc.data.bytes(&e.data);
        }
        enc.data.bs(0);
        if self.common.is_entity() {
            enc.data.b(self.graphics.is_some());
            if let Some(g) = &self.graphics {
                if v >= Version::R2010 {
                    enc.data.bll(g.len() as u64)?;
                } else {
                    enc.data.rl(g.len() as i32);
                }
                enc.data.bytes(g);
            }
        }
        if v <= Version::R14 {
            endbit_at.push(enc.data.bit_len());
            enc.data.rl(0);
        }
        // The fields go through the same `io` as reading, which takes them
        // mutably: copy only those, not the graphics and EED written above.
        let (mut common, mut fields, mut rest) =
            (self.common.clone(), self.data.clone(), self.rest.clone());
        fields.prepare(&self.eed);
        common.io(&mut enc)?;
        fields.io(&mut enc)?;
        enc.rest(&mut rest)?;

        let mut data = enc.data;
        if v.has_string_stream() {
            append_string_stream(&mut data, enc.strings.as_ref());
        }
        let handles = enc.handles.expect("split encoder has a handle stream");
        let pad = (8 - (data.bit_len() + handles.bit_len()) % 8) % 8;

        let mut body = data;
        for at in endbit_at {
            let endbit = body.bit_len() as i32;
            body.patch_rl(at, endbit);
        }
        body.append(&handles);
        body.align_to_byte();

        let mut out = BitWriter::new();
        out.ms(body.as_bytes().len() as u32);
        if v >= Version::R2010 {
            out.umc(handles.bit_len() + pad);
        }
        out.bytes(body.as_bytes());
        let crc = crc8(CRC_SEED, out.as_bytes());
        out.rs(crc as i16);
        Ok(out.into_bytes())
    }
}
