use crate::bits::{BitIo, HandleRef, Point2, Point3};
use crate::error::Result;
use crate::objects::Body;
use crate::version::Version;

/// §20.4.22 COMMON DIMENSION DATA.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DimCommon {
    /// R2010+ (0 = R2010).
    pub version: u8,
    /// Extrusion direction (the dimension plane's normal, DXF group 210).
    pub extrusion: Point3,
    /// Middle point of the dimension text in the OCS (DXF group 11).
    pub text_midpoint: Point2,
    /// OCS Z shared by the dimension's points (DXF group 31).
    pub elevation: f64,
    /// Dimension flag byte as stored; bits follow DXF group 70 (e.g. text position set by the
    /// user).
    pub flags1: u8,
    /// Dimension text override (DXF group 1); empty means the measurement, `<>` stands for it.
    pub user_text: String,
    /// Rotation of the dimension text in radians (DXF group 53 holds degrees).
    pub text_rotation: f64,
    /// Direction of the dimension's horizontal in radians (DXF group 51 holds degrees).
    pub horizontal_direction: f64,
    /// Scale factors of the dimension block's insertion (DXF groups 41 to 43).
    pub insert_scale: Point3,
    /// Rotation of the dimension block's insertion in radians.
    pub insert_rotation: f64,
    /// R2000+.
    pub attachment_point: i16,
    /// Text line spacing style (DXF group 72): 1 at least, 2 exact.
    pub linespacing_style: i16,
    /// Text line spacing factor (DXF group 41).
    pub linespacing_factor: f64,
    /// The measured value, in drawing units or radians (DXF group 42).
    pub actual_measurement: f64,
    /// R2007+.
    pub unknown: bool,
    /// The first arrowhead is flipped to the other side of its extension line.
    pub flip_arrow1: bool,
    /// The second arrowhead is flipped to the other side of its extension line.
    pub flip_arrow2: bool,
    /// Insertion point for clones of the dimension, in the OCS (DXF group 12).
    pub pt12: Point2,
}

impl DimCommon {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let v = s.version();
        if v >= Version::R2010 {
            s.rc(&mut self.version)?;
        }
        s.bd3(&mut self.extrusion)?;
        s.rd2(&mut self.text_midpoint)?;
        s.bd(&mut self.elevation)?;
        s.rc(&mut self.flags1)?;
        s.tv(&mut self.user_text)?;
        s.bd(&mut self.text_rotation)?;
        s.bd(&mut self.horizontal_direction)?;
        s.bd3(&mut self.insert_scale)?;
        s.bd(&mut self.insert_rotation)?;
        if v >= Version::R2000 {
            s.bs(&mut self.attachment_point)?;
            s.bs(&mut self.linespacing_style)?;
            s.bd(&mut self.linespacing_factor)?;
            s.bd(&mut self.actual_measurement)?;
        }
        if v >= Version::R2007 {
            s.b(&mut self.unknown)?;
            s.b(&mut self.flip_arrow1)?;
            s.b(&mut self.flip_arrow2)?;
        }
        s.rd2(&mut self.pt12)
    }
}

/// The type-specific points of each dimension kind (§20.4.19, 20.4.23–30).
/// Field names follow the DXF group codes.
#[derive(Debug, Clone, PartialEq)]
pub enum DimKind {
    /// ORDINATE dimension (DXF subclass AcDbOrdinateDimension).
    Ordinate {
        /// Definition point, the origin of the ordinate (DXF group 10).
        pt10: Point3,
        /// Feature location the ordinate measures (DXF group 13).
        pt13: Point3,
        /// Leader end point (DXF group 14).
        pt14: Point3,
        /// Ordinate type flags as stored; they select an X-datum or Y-datum ordinate.
        flags2: u8,
    },
    /// LINEAR dimension: measured along a rotated direction.
    Linear {
        /// Origin of the first extension line (DXF group 13).
        pt13: Point3,
        /// Origin of the second extension line (DXF group 14).
        pt14: Point3,
        /// Definition point on the dimension line (DXF group 10).
        pt10: Point3,
        /// Oblique angle of the extension lines in radians (DXF group 52 holds degrees).
        ext_line_rotation: f64,
        /// Rotation of the dimension line in radians (DXF group 50 holds degrees).
        dim_rotation: f64,
    },
    /// ALIGNED dimension: measured parallel to the line through its two origins.
    Aligned {
        /// Origin of the first extension line (DXF group 13).
        pt13: Point3,
        /// Origin of the second extension line (DXF group 14).
        pt14: Point3,
        /// Definition point on the dimension line (DXF group 10).
        pt10: Point3,
        /// Oblique angle of the extension lines in radians (DXF group 52 holds degrees).
        ext_line_rotation: f64,
    },
    /// ANGULAR dimension defined by three points.
    Angular3Pt {
        /// Definition point on the dimension arc (DXF group 10).
        pt10: Point3,
        /// First point defining the angle (DXF group 13).
        pt13: Point3,
        /// Second point defining the angle (DXF group 14).
        pt14: Point3,
        /// Vertex of the angle (DXF group 15).
        pt15: Point3,
    },
    /// ANGULAR dimension defined by two lines.
    Angular2Line {
        /// Point on the dimension arc (DXF group 16).
        pt16: Point2,
        /// Start point of the first line (DXF group 13).
        pt13: Point3,
        /// End point of the first line (DXF group 14).
        pt14: Point3,
        /// Start point of the second line (DXF group 15).
        pt15: Point3,
        /// End point of the second line (DXF group 10).
        pt10: Point3,
    },
    /// RADIUS dimension.
    Radius {
        /// Definition point, the circle's centre (DXF group 10).
        pt10: Point3,
        /// Point on the circle or arc being measured (DXF group 15).
        pt15: Point3,
        /// Length of the leader from the circle to the text (DXF group 40).
        leader_length: f64,
    },
    /// DIAMETER dimension.
    Diameter {
        /// Point on the circle or arc being measured (DXF group 15).
        pt15: Point3,
        /// Definition point on the circle opposite `pt15` (DXF group 10).
        pt10: Point3,
        /// Length of the leader from the circle to the text (DXF group 40).
        leader_length: f64,
    },
    /// ARC_DIMENSION: the length of an arc.
    Arc {
        /// Definition point on the dimension arc (DXF group 10).
        pt10: Point3,
        /// Origin of the first extension line (DXF group 13).
        pt13: Point3,
        /// Origin of the second extension line (DXF group 14).
        pt14: Point3,
        /// Centre of the measured arc (DXF group 15).
        pt15: Point3,
        /// The dimension covers only part of the arc.
        is_partial: bool,
        /// Start angle of a partial dimension in radians.
        start_angle: f64,
        /// End angle of a partial dimension in radians.
        end_angle: f64,
        /// The dimension has a leader.
        has_leader: bool,
        /// First point of the leader (DXF group 16).
        pt16: Point3,
        /// Second point of the leader (DXF group 17).
        pt17: Point3,
    },
    /// LARGE_RADIAL_DIMENSION: a jogged radius dimension.
    LargeRadial {
        /// Point stored first (DXF group 10).
        pt10: Point3,
        /// Point stored second (DXF group 13).
        pt13: Point3,
        /// A value of unknown meaning, kept for round trips.
        unknown: f64,
        /// Point stored third (DXF group 14).
        pt14: Point3,
        /// Point stored fourth (DXF group 15).
        pt15: Point3,
    },
}

impl DimKind {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        match self {
            DimKind::Ordinate {
                pt10,
                pt13,
                pt14,
                flags2,
            } => {
                s.bd3(pt10)?;
                s.bd3(pt13)?;
                s.bd3(pt14)?;
                s.rc(flags2)
            }
            DimKind::Linear {
                pt13,
                pt14,
                pt10,
                ext_line_rotation,
                dim_rotation,
            } => {
                s.bd3(pt13)?;
                s.bd3(pt14)?;
                s.bd3(pt10)?;
                s.bd(ext_line_rotation)?;
                s.bd(dim_rotation)
            }
            DimKind::Aligned {
                pt13,
                pt14,
                pt10,
                ext_line_rotation,
            } => {
                s.bd3(pt13)?;
                s.bd3(pt14)?;
                s.bd3(pt10)?;
                s.bd(ext_line_rotation)
            }
            DimKind::Angular3Pt {
                pt10,
                pt13,
                pt14,
                pt15,
            } => {
                s.bd3(pt10)?;
                s.bd3(pt13)?;
                s.bd3(pt14)?;
                s.bd3(pt15)
            }
            DimKind::Angular2Line {
                pt16,
                pt13,
                pt14,
                pt15,
                pt10,
            } => {
                s.rd2(pt16)?;
                s.bd3(pt13)?;
                s.bd3(pt14)?;
                s.bd3(pt15)?;
                s.bd3(pt10)
            }
            DimKind::Radius {
                pt10,
                pt15,
                leader_length,
            } => {
                s.bd3(pt10)?;
                s.bd3(pt15)?;
                s.bd(leader_length)
            }
            DimKind::Diameter {
                pt15,
                pt10,
                leader_length,
            } => {
                s.bd3(pt15)?;
                s.bd3(pt10)?;
                s.bd(leader_length)
            }
            DimKind::Arc {
                pt10,
                pt13,
                pt14,
                pt15,
                is_partial,
                start_angle,
                end_angle,
                has_leader,
                pt16,
                pt17,
            } => {
                s.bd3(pt10)?;
                s.bd3(pt13)?;
                s.bd3(pt14)?;
                s.bd3(pt15)?;
                s.b(is_partial)?;
                s.bd(start_angle)?;
                s.bd(end_angle)?;
                s.b(has_leader)?;
                s.bd3(pt16)?;
                s.bd3(pt17)
            }
            DimKind::LargeRadial {
                pt10,
                pt13,
                unknown,
                pt14,
                pt15,
            } => {
                s.bd3(pt10)?;
                s.bd3(pt13)?;
                s.bd(unknown)?;
                s.bd3(pt14)?;
                s.bd3(pt15)
            }
        }
    }
}

/// All DIMENSION entities, ARC_DIMENSION and LARGE_RADIAL_DIMENSION.
#[derive(Debug, Clone, PartialEq)]
pub struct Dimension {
    /// Data shared by every dimension kind.
    pub common: DimCommon,
    /// The kind of dimension with its type-specific points.
    pub kind: DimKind,
    /// Handle of the dimension style (DIMSTYLE table entry, DXF group 3 holds its name).
    pub dimstyle: HandleRef,
    /// Handle of the anonymous block holding the dimension's drawn geometry (DXF group 2).
    pub block: HandleRef,
}

impl Dimension {
    /// A dimension of the given kind with default common data and null handles.
    pub fn new(kind: DimKind) -> Self {
        Dimension {
            common: DimCommon::default(),
            kind,
            dimstyle: HandleRef::default(),
            block: HandleRef::default(),
        }
    }

    /// An empty dimension of the kind named by its DXF/type name.
    pub fn for_name(name: &str) -> Self {
        let p = Point3::default();
        Dimension::new(match name {
            "DIMENSION_ORDINATE" => DimKind::Ordinate {
                pt10: p,
                pt13: p,
                pt14: p,
                flags2: 0,
            },
            "DIMENSION_LINEAR" => DimKind::Linear {
                pt13: p,
                pt14: p,
                pt10: p,
                ext_line_rotation: 0.0,
                dim_rotation: 0.0,
            },
            "DIMENSION_ALIGNED" => DimKind::Aligned {
                pt13: p,
                pt14: p,
                pt10: p,
                ext_line_rotation: 0.0,
            },
            "DIMENSION_ANG3PT" => DimKind::Angular3Pt {
                pt10: p,
                pt13: p,
                pt14: p,
                pt15: p,
            },
            "DIMENSION_ANG2LN" => DimKind::Angular2Line {
                pt16: Point2::default(),
                pt13: p,
                pt14: p,
                pt15: p,
                pt10: p,
            },
            "DIMENSION_RADIUS" => DimKind::Radius {
                pt10: p,
                pt15: p,
                leader_length: 0.0,
            },
            "DIMENSION_DIAMETER" => DimKind::Diameter {
                pt15: p,
                pt10: p,
                leader_length: 0.0,
            },
            "ARC_DIMENSION" => DimKind::Arc {
                pt10: p,
                pt13: p,
                pt14: p,
                pt15: p,
                is_partial: false,
                start_angle: 0.0,
                end_angle: 0.0,
                has_leader: false,
                pt16: p,
                pt17: p,
            },
            _ => DimKind::LargeRadial {
                pt10: p,
                pt13: p,
                unknown: 0.0,
                pt14: p,
                pt15: p,
            },
        })
    }
}

impl Body for Dimension {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        self.common.io(s)?;
        self.kind.io(s)?;
        s.handle(&mut self.dimstyle)?;
        s.handle(&mut self.block)
    }
}

impl Default for Dimension {
    fn default() -> Self {
        Dimension::for_name("DIMENSION_LINEAR")
    }
}
