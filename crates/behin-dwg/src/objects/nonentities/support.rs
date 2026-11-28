//! Support objects: fields, images, indexes and filters (§20.4.76–95).

use crate::bits::{BitIo, BitWriter, HandleRef, Point2, Point3};
use crate::error::Result;
use crate::objects::Body;
use crate::objects::fields;
use crate::version::Version;

/// §20.4.99 Value: a typed value used by FIELD and tables.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Value {
    /// R2007+: bit 0 means "kGeneral" (no typed data stored).
    pub flags: i32,
    /// Value type code: 0/1 long, 2 double, 4 string, 8/512 bytes, 16 2D point, 32 3D point, 64 handle.
    pub data_type: i32,
    /// The decoded value; its variant follows `data_type`.
    pub data: ValueData,
    /// R2007+.
    pub unit_type: i32,
    /// Format string used to display the value.
    pub format_string: String,
    /// The value rendered as text.
    pub value_string: String,
}

/// The payload of a [`Value`].
#[derive(Debug, Clone, Default, PartialEq)]
pub enum ValueData {
    /// No value (not read yet, or a general value with no typed data).
    #[default]
    None,
    /// A 32-bit integer (types 0 and 1).
    Long(i32),
    /// A double (type 2).
    Double(f64),
    /// A string (type 4, before R2007).
    Text(String),
    /// R2007+ strings: stored as a byte count and raw UTF-16LE (see ERRATA.md).
    Text16(Vec<u8>),
    /// Date (Int64), General: a byte array.
    Bytes(Vec<u8>),
    /// A 2D point (type 16).
    Point2(Point2),
    /// A 3D point (type 32).
    Point3(Point3),
    /// A handle to an object (type 64).
    Handle(HandleRef),
    /// Buffer / result buffer: not described; decoding stops here.
    Unsupported,
}

impl ValueData {
    /// The value as text, for string values.
    pub fn as_text(&self) -> Option<String> {
        match self {
            ValueData::Text(t) => Some(t.clone()),
            ValueData::Text16(b) => {
                let units: Vec<u16> = b
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .take_while(|&u| u != 0)
                    .collect();
                Some(String::from_utf16_lossy(&units))
            }
            _ => None,
        }
    }
}

impl Value {
    /// Returns false if the value type is not decodable (the rest of the
    /// object then stays opaque).
    pub fn io<S: BitIo>(&mut self, s: &mut S) -> Result<bool> {
        let v = s.version();
        if v >= Version::R2007 {
            s.bl(&mut self.flags)?;
        }
        s.bl(&mut self.data_type)?;
        let general = v >= Version::R2007 && self.flags & 1 != 0;
        if !general {
            let d = &mut self.data;
            match self.data_type {
                0 | 1 => {
                    let mut x = if let ValueData::Long(x) = d { *x } else { 0 };
                    s.bl(&mut x)?;
                    *d = ValueData::Long(x);
                }
                2 => {
                    let mut x = if let ValueData::Double(x) = d {
                        *x
                    } else {
                        0.0
                    };
                    s.bd(&mut x)?;
                    *d = ValueData::Double(x);
                }
                4 if v >= Version::R2007 => {
                    let mut b = if let ValueData::Text16(b) = d {
                        std::mem::take(b)
                    } else {
                        Vec::new()
                    };
                    let n = fields::count_bl(s, b.len())?;
                    s.bytes(&mut b, n)?;
                    *d = ValueData::Text16(b);
                }
                4 => {
                    let mut t = if let ValueData::Text(t) = d {
                        std::mem::take(t)
                    } else {
                        String::new()
                    };
                    s.tv(&mut t)?;
                    *d = ValueData::Text(t);
                }
                8 | 512 => {
                    let mut b = if let ValueData::Bytes(b) = d {
                        std::mem::take(b)
                    } else {
                        Vec::new()
                    };
                    let n = fields::count_bl(s, b.len())?;
                    s.bytes(&mut b, n)?;
                    *d = ValueData::Bytes(b);
                }
                16 => {
                    let mut p = if let ValueData::Point2(p) = d {
                        *p
                    } else {
                        Point2::default()
                    };
                    let mut size = 16;
                    s.bl(&mut size)?;
                    s.rd2(&mut p)?;
                    *d = ValueData::Point2(p);
                }
                32 => {
                    let mut p = if let ValueData::Point3(p) = d {
                        *p
                    } else {
                        Point3::default()
                    };
                    let mut size = 24;
                    s.bl(&mut size)?;
                    s.rd3(&mut p)?;
                    *d = ValueData::Point3(p);
                }
                64 => {
                    let mut h = if let ValueData::Handle(h) = d {
                        *h
                    } else {
                        HandleRef::default()
                    };
                    s.handle(&mut h)?;
                    *d = ValueData::Handle(h);
                }
                _ => {
                    *d = ValueData::Unsupported;
                    return Ok(false);
                }
            }
        }
        if v >= Version::R2007 {
            s.bl(&mut self.unit_type)?;
            s.tv(&mut self.format_string)?;
            s.tv(&mut self.value_string)?;
        }
        Ok(true)
    }
}

/// §20.4.76 FIELD.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Field {
    /// Field evaluator id (DXF 1).
    pub evaluator_id: String,
    /// Field code string (DXF 2/3), including embedded `%<...>%` expressions.
    pub code: String,
    /// Handles of child fields.
    pub children: Vec<HandleRef>,
    /// Handles of the objects the field refers to.
    pub objects: Vec<HandleRef>,
    /// Up to R2004.
    pub format: String,
    /// Evaluation option (when the field is evaluated).
    pub evaluation_option: i32,
    /// Filing option (whether the result is stored).
    pub filing_option: i32,
    /// Field state flags.
    pub state: i32,
    /// Status of the last evaluation.
    pub evaluation_status: i32,
    /// Error code of the last evaluation.
    pub evaluation_error_code: i32,
    /// Error message of the last evaluation.
    pub evaluation_error: String,
    /// The evaluated field value.
    pub value: Value,
    /// The field value as display text.
    pub value_string: String,
    /// Length of the value string as stored.
    pub value_string_length: i32,
    /// Named values of the child fields.
    pub child_values: Vec<(String, Value)>,
    /// Set when decoding stopped at an undecodable value; the rest stays in the object's `rest`.
    pub truncated: bool,
}

impl Body for Field {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.tv(&mut self.evaluator_id)?;
        s.tv(&mut self.code)?;
        let n = fields::count_bl(s, self.children.len())?;
        fields::handles(s, n, &mut self.children)?;
        let n = fields::count_bl(s, self.objects.len())?;
        fields::handles(s, n, &mut self.objects)?;
        if s.version() <= Version::R2004 {
            s.tv(&mut self.format)?;
        }
        s.bl(&mut self.evaluation_option)?;
        s.bl(&mut self.filing_option)?;
        s.bl(&mut self.state)?;
        s.bl(&mut self.evaluation_status)?;
        s.bl(&mut self.evaluation_error_code)?;
        s.tv(&mut self.evaluation_error)?;
        if !self.value.io(s)? {
            self.truncated = true;
            return Ok(());
        }
        s.tv(&mut self.value_string)?;
        s.bl(&mut self.value_string_length)?;
        let n = fields::count_bl(s, self.child_values.len())?;
        if s.is_reading() {
            self.child_values.clear();
        }
        for i in 0..n {
            if s.is_reading() {
                self.child_values.push(Default::default());
            }
            let (key, value) = &mut self.child_values[i];
            s.tv(key)?;
            if !value.io(s)? {
                self.truncated = true;
                return Ok(());
            }
        }
        Ok(())
    }
}

/// §20.4.77 FIELDLIST.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FieldList {
    /// Undocumented bit, kept for round trip.
    pub unknown: bool,
    /// Handles of the FIELD objects in the list.
    pub fields: Vec<HandleRef>,
}

impl Body for FieldList {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let n = fields::count_bl(s, self.fields.len())?;
        s.b(&mut self.unknown)?;
        fields::handles(s, n, &mut self.fields)
    }
}

/// §20.4.79 IDBUFFER.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct IdBuffer {
    /// Undocumented `RC`, kept for round trip.
    pub unknown: u8,
    /// Handles of the listed objects.
    pub objects: Vec<HandleRef>,
}

impl Body for IdBuffer {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.rc(&mut self.unknown)?;
        let n = fields::count_bl(s, self.objects.len())?;
        fields::handles(s, n, &mut self.objects)
    }
}

/// §20.4.81 IMAGEDEF.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImageDef {
    /// Class version of the object.
    pub class_version: i32,
    /// Image size in pixels.
    pub image_size: Point2,
    /// Path of the image file.
    pub file_path: String,
    /// Whether the image is loaded.
    pub is_loaded: bool,
    /// 0 none, 2 centimetres, 5 inches.
    pub resolution_units: u8,
    /// Default size of one pixel, in drawing units.
    pub pixel_size: Point2,
}

impl Body for ImageDef {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bl(&mut self.class_version)?;
        s.rd2(&mut self.image_size)?;
        s.tv(&mut self.file_path)?;
        s.b(&mut self.is_loaded)?;
        s.rc(&mut self.resolution_units)?;
        s.rd2(&mut self.pixel_size)
    }
}

/// §20.4.82 IMAGEDEFREACTOR.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImageDefReactor {
    /// Class version of the object.
    pub class_version: i32,
}

impl Body for ImageDefReactor {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bl(&mut self.class_version)
    }
}

/// §20.4.83 LAYER_INDEX.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LayerIndex {
    /// Timestamp as two `BL`s (Julian day and milliseconds).
    pub timestamp: (i32, i32),
    /// (index value, layer name, layer handle) entries.
    pub entries: Vec<(i32, String, HandleRef)>,
}

impl Body for LayerIndex {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bl(&mut self.timestamp.0)?;
        s.bl(&mut self.timestamp.1)?;
        let n = fields::count_bl(s, self.entries.len())?;
        fields::vec(s, n, &mut self.entries, |s, (i, name, _)| {
            s.bl(i)?;
            s.tv(name)
        })?;
        for (_, _, h) in &mut self.entries {
            s.handle(h)?;
        }
        Ok(())
    }
}

/// §20.4.91 RASTERVARIABLES.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RasterVariables {
    /// Class version of the object.
    pub class_version: i32,
    /// Whether image frames are displayed (DXF 70).
    pub display_frame: i16,
    /// Image display quality (DXF 71).
    pub display_quality: i16,
    /// Image units (DXF 72).
    pub units: i16,
}

impl Body for RasterVariables {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bl(&mut self.class_version)?;
        s.bs(&mut self.display_frame)?;
        s.bs(&mut self.display_quality)?;
        s.bs(&mut self.units)
    }
}

/// §20.4.93 SORTENTSTABLE.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SortEntsTable {
    /// Handle of the block whose draw order this table holds.
    pub owner_block: HandleRef,
    /// (sort handle, entity handle) pairs.
    pub entries: Vec<(HandleRef, HandleRef)>,
}

impl Body for SortEntsTable {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let n = fields::count_bl(s, self.entries.len())?;
        // Sort handles live in the data stream (§20.4.93).
        fields::vec(s, n, &mut self.entries, |s, (sort, _)| s.data_handle(sort))?;
        s.handle(&mut self.owner_block)?;
        for (_, ent) in &mut self.entries {
            s.handle(ent)?;
        }
        Ok(())
    }
}

/// §20.4.94 SPATIAL_FILTER.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpatialFilter {
    /// Clip boundary points.
    pub points: Vec<Point2>,
    /// Extrusion (normal) of the clip boundary plane.
    pub extrusion: Point3,
    /// Origin of the clip boundary plane.
    pub origin: Point3,
    /// Non-zero when the clip boundary is displayed.
    pub display_boundary: i16,
    /// 1 when the front clip plane is on.
    pub front_clip_on: i16,
    /// Front clip plane distance; stored only when the front clip is on.
    pub front_distance: f64,
    /// 1 when the back clip plane is on.
    pub back_clip_on: i16,
    /// Back clip plane distance; stored only when the back clip is on.
    pub back_distance: f64,
    /// Column-major 4×3 matrices.
    pub inverse_block_transform: [f64; 12],
    /// Column-major 4×3 matrix transforming the clip boundary.
    pub clip_bound_transform: [f64; 12],
}

impl Body for SpatialFilter {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let n = fields::count_bs(s, self.points.len())?;
        fields::vec(s, n, &mut self.points, |s, p| s.rd2(p))?;
        s.bd3(&mut self.extrusion)?;
        s.bd3(&mut self.origin)?;
        s.bs(&mut self.display_boundary)?;
        s.bs(&mut self.front_clip_on)?;
        if self.front_clip_on == 1 {
            s.bd(&mut self.front_distance)?;
        }
        s.bs(&mut self.back_clip_on)?;
        if self.back_clip_on == 1 {
            s.bd(&mut self.back_distance)?;
        }
        for x in self
            .inverse_block_transform
            .iter_mut()
            .chain(&mut self.clip_bound_transform)
        {
            s.bd(x)?;
        }
        Ok(())
    }
}

/// §20.4.95 SPATIAL_INDEX: two timestamps, then undocumented bits.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpatialIndex {
    /// Timestamp as two `BL`s (Julian day and milliseconds).
    pub timestamp: (i32, i32),
    /// Undocumented trailing bits, kept as opaque data.
    pub data: BitWriter,
}

impl Body for SpatialIndex {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bl(&mut self.timestamp.0)?;
        s.bl(&mut self.timestamp.1)?;
        s.opaque_data(&mut self.data)
    }
}

/// ACDBPLACEHOLDER (type 0x50): no data of its own.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Placeholder;

impl Body for Placeholder {
    fn io<S: BitIo>(&mut self, _s: &mut S) -> Result<()> {
        Ok(())
    }
}

/// One geo mesh point (source, destination).
pub type GeoMeshPoint = (Point2, Point2);

/// §20.4.78 GEODATA.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GeoData {
    /// 1 = AutoCAD 2009, 2 = 2010, 3 = 2013 (same layout as 2010).
    pub object_version: i32,
    /// Handle of the block the geo data belongs to.
    pub host_block: HandleRef,
    /// Coordinate type code (DXF 70).
    pub coordinate_type: i16,
    /// Design point in model coordinates (DXF 10).
    pub design_point: Point3,
    /// Reference point in the geographic coordinate system (DXF 11).
    pub reference_point: Point3,
    /// Horizontal unit scale (DXF 40).
    pub horizontal_unit_scale: f64,
    /// Horizontal units code (DXF 91).
    pub horizontal_units: i32,
    /// Vertical unit scale (DXF 41).
    pub vertical_unit_scale: f64,
    /// Vertical units code (DXF 92).
    pub vertical_units: i32,
    /// Up direction vector (DXF 210).
    pub up_direction: Point3,
    /// 2010+: a vector; 2009: (angle, 0, 0).
    pub north_direction: Point3,
    /// Scale estimation method code (DXF 95).
    pub scale_estimation: i32,
    /// User-specified scale factor (DXF 141).
    pub user_scale_factor: f64,
    /// Whether sea level correction is applied (DXF 294).
    pub sea_level_correction: bool,
    /// Sea level elevation (DXF 142).
    pub sea_level_elevation: f64,
    /// Coordinate projection radius (DXF 143).
    pub projection_radius: f64,
    /// Coordinate system definition, as XML text (DXF 301).
    pub coordinate_system: String,
    /// GeoRSS tag (DXF 302).
    pub geo_rss_tag: String,
    /// 2009 only: obsolete fields.
    pub obsolete_points: (Point3, Point3),
    /// Obsolete strings stored by the 2009 layout.
    pub obsolete_strings: (String, String),
    /// Observation strings stored after the main fields.
    pub observation_tags: (String, String, String),
    /// Geo mesh points as (source, destination) pairs.
    pub mesh_points: Vec<GeoMeshPoint>,
    /// Geo mesh faces as triples of point indices.
    pub mesh_faces: Vec<[i32; 3]>,
    /// R2007 and earlier: civil data, kept as decoded fields.
    pub civil: Option<GeoCivil>,
}

/// Civil data stored by R2007 and earlier GEODATA objects, kept as decoded fields.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GeoCivil {
    /// Whether civil data is present.
    pub has_civil: bool,
    /// Undocumented flag bit, kept for round trip.
    pub flag: bool,
    /// Four reference doubles as stored.
    pub ref_points: [f64; 4],
    /// Two `BL`s that are zero in known files.
    pub zeros: (i32, i32),
    /// Two 2D points that are zero in known files.
    pub zero_points: (Point2, Point2),
    /// Undocumented flag bit, kept for round trip.
    pub flag2: bool,
    /// North direction angle in degrees.
    pub north_degrees: f64,
    /// North direction angle in radians.
    pub north_radians: f64,
    /// Scale estimation method code.
    pub scale_estimation: i32,
    /// User-specified scale factor.
    pub user_scale_factor: f64,
    /// Whether sea level correction is applied.
    pub sea_level_correction: bool,
    /// Sea level elevation.
    pub sea_level_elevation: f64,
    /// Coordinate projection radius.
    pub projection_radius: f64,
}

impl Body for GeoData {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bl(&mut self.object_version)?;
        s.handle(&mut self.host_block)?;
        s.bs(&mut self.coordinate_type)?;
        if self.object_version >= 2 {
            s.bd3(&mut self.design_point)?;
            s.bd3(&mut self.reference_point)?;
            s.bd(&mut self.horizontal_unit_scale)?;
            s.bl(&mut self.horizontal_units)?;
            s.bd(&mut self.vertical_unit_scale)?;
            s.bl(&mut self.vertical_units)?;
            s.bd3(&mut self.up_direction)?;
            s.rd3(&mut self.north_direction)?;
            s.bl(&mut self.scale_estimation)?;
            s.bd(&mut self.user_scale_factor)?;
            s.b(&mut self.sea_level_correction)?;
            s.bd(&mut self.sea_level_elevation)?;
            s.bd(&mut self.projection_radius)?;
            s.tv(&mut self.coordinate_system)?;
            s.tv(&mut self.geo_rss_tag)?;
        } else {
            s.bd3(&mut self.reference_point)?;
            s.bl(&mut self.horizontal_units)?;
            s.bd3(&mut self.design_point)?;
            s.bd3(&mut self.obsolete_points.0)?;
            s.bd3(&mut self.up_direction)?;
            s.bd(&mut self.north_direction.x)?;
            s.bd3(&mut self.obsolete_points.1)?;
            s.tv(&mut self.coordinate_system)?;
            s.tv(&mut self.geo_rss_tag)?;
            s.bd(&mut self.horizontal_unit_scale)?;
            s.tv(&mut self.obsolete_strings.0)?;
            s.tv(&mut self.obsolete_strings.1)?;
        }
        s.tv(&mut self.observation_tags.0)?;
        s.tv(&mut self.observation_tags.1)?;
        s.tv(&mut self.observation_tags.2)?;
        let n = fields::count_bl(s, self.mesh_points.len())?;
        fields::vec(s, n, &mut self.mesh_points, |s, (a, b)| {
            s.rd2(a)?;
            s.rd2(b)
        })?;
        let n = fields::count_bl(s, self.mesh_faces.len())?;
        fields::vec(s, n, &mut self.mesh_faces, |s, f| {
            for i in f {
                s.bl(i)?;
            }
            Ok(())
        })?;
        if s.version() <= Version::R2007 {
            let c = self.civil.get_or_insert_with(Default::default);
            s.b(&mut c.has_civil)?;
            s.b(&mut c.flag)?;
            for r in &mut c.ref_points {
                s.rd(r)?;
            }
            s.bl(&mut c.zeros.0)?;
            s.bl(&mut c.zeros.1)?;
            s.rd2(&mut c.zero_points.0)?;
            s.rd2(&mut c.zero_points.1)?;
            s.b(&mut c.flag2)?;
            s.bd(&mut c.north_degrees)?;
            s.bd(&mut c.north_radians)?;
            s.bl(&mut c.scale_estimation)?;
            s.bd(&mut c.user_scale_factor)?;
            s.b(&mut c.sea_level_correction)?;
            s.bd(&mut c.sea_level_elevation)?;
            s.bd(&mut c.projection_radius)?;
        }
        Ok(())
    }
}
