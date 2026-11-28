use crate::bits::{BitIo, HandleRef, Point3};
use crate::error::Result;
use crate::objects::Body;
use crate::objects::common::io_opt_handle;
use crate::objects::fields::{self, SameBits};
use crate::version::Version;

/// §20.4.9 INSERT (7) and §20.4.10 MINSERT (8).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Insert {
    /// Insertion point (WCS, DXF group 10).
    pub insertion: Point3,
    /// Scale factors along X, Y and Z (DXF groups 41, 42, 43).
    pub scale: Point3,
    /// R2000+: how the scale was stored (kept so unedited inserts round-trip).
    pub scale_flags: u8,
    /// Rotation in radians (DXF group 50 holds degrees).
    pub rotation: f64,
    /// Extrusion direction (the OCS normal, DXF group 210).
    pub extrusion: Point3,
    /// The insert owns ATTRIB entities (DXF group 66).
    pub has_attribs: bool,
    /// MINSERT only: (columns, rows, column spacing, row spacing).
    pub grid: Option<(i16, i16, f64, f64)>,
    /// Handle of the BLOCK_HEADER of the inserted block (DXF group 2 holds its name).
    pub block_header: HandleRef,
    /// R13–R2000: first and last ATTRIB.
    pub first_attrib: Option<HandleRef>,
    /// Handle of the last owned ATTRIB (R13 to R2000); present only when `has_attribs` is set.
    pub last_attrib: Option<HandleRef>,
    /// R2004+: owned ATTRIBs.
    pub attribs: Vec<HandleRef>,
    /// Handle of the SEQEND that ends the attribute list; present only when `has_attribs` is set.
    pub seqend: Option<HandleRef>,
}

impl Insert {
    /// An empty MINSERT: an insert with a grid (1x1 default) so the array fields are written.
    pub fn minsert() -> Self {
        Insert {
            grid: Some(Default::default()),
            ..Default::default()
        }
    }

    /// The R2000+ scale flags for writing (see §20.4.9).
    fn scale_flags_for_write(&self) -> u8 {
        let one = |v: f64| v.same_bits(&1.0);
        let p = self.scale;
        let fits = |f: u8| match f {
            3 => one(p.x) && one(p.y) && one(p.z),
            1 => one(p.x),
            2 => p.y.same_bits(&p.x) && p.z.same_bits(&p.x),
            _ => true,
        };
        if fits(self.scale_flags) {
            self.scale_flags
        } else {
            [3, 1, 2, 0].into_iter().find(|&f| fits(f)).unwrap_or(0)
        }
    }
}

impl Body for Insert {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let v = s.version();
        s.bd3(&mut self.insertion)?;
        if v <= Version::R14 {
            s.bd3(&mut self.scale)?;
        } else {
            let mut flags = if s.is_reading() {
                0
            } else {
                self.scale_flags_for_write()
            };
            s.bb(&mut flags)?;
            self.scale_flags = flags;
            let p = &mut self.scale;
            match flags {
                3 => *p = Point3::new(1.0, 1.0, 1.0),
                1 => {
                    p.x = 1.0;
                    s.dd(&mut p.y, 1.0)?;
                    s.dd(&mut p.z, 1.0)?;
                }
                2 => {
                    s.rd(&mut p.x)?;
                    (p.y, p.z) = (p.x, p.x);
                }
                _ => {
                    s.rd(&mut p.x)?;
                    s.dd(&mut p.y, p.x)?;
                    s.dd(&mut p.z, p.x)?;
                }
            }
        }
        s.bd(&mut self.rotation)?;
        s.bd3(&mut self.extrusion)?;
        s.b(&mut self.has_attribs)?;
        let mut owned = self.attribs.len() as i32;
        if v >= Version::R2004 && self.has_attribs {
            s.bl(&mut owned)?;
        }
        if let Some((cols, rows, col_sp, row_sp)) = &mut self.grid {
            s.bs(cols)?;
            s.bs(rows)?;
            s.bd(col_sp)?;
            s.bd(row_sp)?;
        }
        s.handle(&mut self.block_header)?;
        if v <= Version::R2000 {
            io_opt_handle(s, self.has_attribs, &mut self.first_attrib)?;
            io_opt_handle(s, self.has_attribs, &mut self.last_attrib)?;
        } else if self.has_attribs {
            fields::handles(s, owned.max(0) as usize, &mut self.attribs)?;
        }
        io_opt_handle(s, self.has_attribs, &mut self.seqend)
    }
}
