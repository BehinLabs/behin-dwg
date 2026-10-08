use crate::bits::{BitIo, HandleRef, Point2, Point3};
use crate::error::Result;
use crate::objects::Body;
use crate::version::Version;

/// §20.4.22 COMMON DIMENSION DATA.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DimCommon {
    /// R2010+ (0 = R2010).
    pub version: u8,
    pub extrusion: Point3,
    pub text_midpoint: Point2,
    pub elevation: f64,
    pub flags1: u8,
    pub user_text: String,
    pub text_rotation: f64,
    pub horizontal_direction: f64,
    pub insert_scale: Point3,
    pub insert_rotation: f64,
    /// R2000+.
    pub attachment_point: i16,
    pub linespacing_style: i16,
    pub linespacing_factor: f64,
    pub actual_measurement: f64,
    /// R2007+.
    pub unknown: bool,
    pub flip_arrow1: bool,
    pub flip_arrow2: bool,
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
    Ordinate {
        pt10: Point3,
        pt13: Point3,
        pt14: Point3,
        flags2: u8,
    },
    Linear {
        pt13: Point3,
        pt14: Point3,
        pt10: Point3,
        ext_line_rotation: f64,
        dim_rotation: f64,
    },
    Aligned {
        pt13: Point3,
        pt14: Point3,
        pt10: Point3,
        ext_line_rotation: f64,
    },
    Angular3Pt {
        pt10: Point3,
        pt13: Point3,
        pt14: Point3,
        pt15: Point3,
    },
    Angular2Line {
        pt16: Point2,
        pt13: Point3,
        pt14: Point3,
        pt15: Point3,
        pt10: Point3,
    },
    Radius {
        pt10: Point3,
        pt15: Point3,
        leader_length: f64,
    },
    Diameter {
        pt15: Point3,
        pt10: Point3,
        leader_length: f64,
    },
    Arc {
        pt10: Point3,
        pt13: Point3,
        pt14: Point3,
        pt15: Point3,
        is_partial: bool,
        start_angle: f64,
        end_angle: f64,
        has_leader: bool,
        pt16: Point3,
        pt17: Point3,
    },
    LargeRadial {
        pt10: Point3,
        pt13: Point3,
        unknown: f64,
        pt14: Point3,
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
    pub common: DimCommon,
    pub kind: DimKind,
    pub dimstyle: HandleRef,
    pub block: HandleRef,
}

impl Dimension {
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
