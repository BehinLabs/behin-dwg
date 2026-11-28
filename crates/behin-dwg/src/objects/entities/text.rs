use crate::bits::{BitIo, HandleRef, Point2, Point3};
use crate::error::Result;
use crate::objects::Body;
use crate::objects::fields::{SameBits, flagged, writable_flags};
use crate::version::Version;

/// §20.4.3 TEXT (1); also the "Common TEXT Entity Data" of ATTRIB and ATTDEF.
#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    /// R2000+: which optional fields were omitted (kept for round trips).
    pub data_flags: u8,
    /// OCS Z of the text (DXF group 30); 0 when omitted.
    pub elevation: f64,
    /// Insertion point in the OCS (DXF group 10).
    pub insertion: Point2,
    /// Second alignment point in the OCS (DXF group 11); used by non-default justifications.
    pub alignment: Point2,
    /// Extrusion direction (the OCS normal, DXF group 210).
    pub extrusion: Point3,
    /// Extrusion thickness along the extrusion direction (DXF group 39); 0 for none.
    pub thickness: f64,
    /// Oblique angle in radians (DXF group 51 holds degrees).
    pub oblique_angle: f64,
    /// Rotation in radians (DXF group 50 holds degrees).
    pub rotation: f64,
    /// Text height in drawing units (DXF group 40).
    pub height: f64,
    /// Relative X scale factor, 1 for none (DXF group 41).
    pub width_factor: f64,
    /// The text string (DXF group 1).
    pub value: String,
    /// Text generation flags (DXF group 71): 2 mirrored in X, 4 mirrored in Y.
    pub generation: i16,
    /// Horizontal justification (DXF group 72): 0 left, 1 centre, 2 right, 3 aligned, 4 middle, 5
    /// fit.
    pub horizontal_alignment: i16,
    /// Vertical justification (DXF group 73): 0 baseline, 1 bottom, 2 middle, 3 top.
    pub vertical_alignment: i16,
    /// Handle of the text style (STYLE table entry, DXF group 7).
    pub style: HandleRef,
}

impl Default for Text {
    fn default() -> Self {
        Text {
            data_flags: 0,
            elevation: 0.0,
            insertion: Point2::default(),
            alignment: Point2::default(),
            extrusion: Point3::Z_AXIS,
            thickness: 0.0,
            oblique_angle: 0.0,
            rotation: 0.0,
            height: 0.0,
            width_factor: 1.0,
            value: String::new(),
            generation: 0,
            horizontal_alignment: 0,
            vertical_alignment: 0,
            style: HandleRef::default(),
        }
    }
}

impl Body for Text {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        if s.version() <= Version::R14 {
            s.bd(&mut self.elevation)?;
            s.rd2(&mut self.insertion)?;
            s.rd2(&mut self.alignment)?;
            s.bd3(&mut self.extrusion)?;
            s.bd(&mut self.thickness)?;
            s.bd(&mut self.oblique_angle)?;
            s.bd(&mut self.rotation)?;
            s.bd(&mut self.height)?;
            s.bd(&mut self.width_factor)?;
            s.tv(&mut self.value)?;
            s.bs(&mut self.generation)?;
            s.bs(&mut self.horizontal_alignment)?;
            s.bs(&mut self.vertical_alignment)?;
        } else {
            // Flags of 0 (every optional field present, what DXF-derived text
            // has) are written as AutoCAD and the ODA do: a bit for each field
            // that has its default value.
            let stored = if self.data_flags == 0 {
                0xFF
            } else {
                self.data_flags
            };
            let mut f = if s.is_reading() {
                0
            } else {
                writable_flags(
                    stored,
                    &[
                        (0x01, self.elevation.same_bits(&0.0)),
                        (0x02, self.alignment.same_bits(&Point2::default())),
                        (0x04, self.oblique_angle.same_bits(&0.0)),
                        (0x08, self.rotation.same_bits(&0.0)),
                        (0x10, self.width_factor.same_bits(&1.0)),
                        (0x20, self.generation == 0),
                        (0x40, self.horizontal_alignment == 0),
                        (0x80, self.vertical_alignment == 0),
                    ],
                )
            };
            s.rc(&mut f)?;
            self.data_flags = f;
            flagged(s, f, 0x01, &mut self.elevation, 0.0, |s, v| s.rd(v))?;
            s.rd2(&mut self.insertion)?;
            let ins = self.insertion;
            flagged(
                s,
                f,
                0x02,
                &mut self.alignment,
                Point2::default(),
                |s, v| s.dd2(v, ins),
            )?;
            s.be(&mut self.extrusion)?;
            s.bt(&mut self.thickness)?;
            flagged(s, f, 0x04, &mut self.oblique_angle, 0.0, |s, v| s.rd(v))?;
            flagged(s, f, 0x08, &mut self.rotation, 0.0, |s, v| s.rd(v))?;
            s.rd(&mut self.height)?;
            flagged(s, f, 0x10, &mut self.width_factor, 1.0, |s, v| s.rd(v))?;
            s.tv(&mut self.value)?;
            flagged(s, f, 0x20, &mut self.generation, 0, |s, v| s.bs(v))?;
            flagged(s, f, 0x40, &mut self.horizontal_alignment, 0, |s, v| {
                s.bs(v)
            })?;
            flagged(s, f, 0x80, &mut self.vertical_alignment, 0, |s, v| s.bs(v))?;
        }
        s.handle(&mut self.style)
    }
}

/// §20.4.4 ATTRIB (2).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Attrib {
    /// The common TEXT data shared with plain text entities.
    pub text: Text,
    /// R2010+.
    pub version: u8,
    /// R2018+: 1 single line, 2 multi-line ATTRIB, 4 multi-line ATTDEF.
    pub attribute_type: u8,
    /// Attribute tag (DXF group 2).
    pub tag: String,
    /// Field length (DXF group 73); 0 is the default.
    pub field_length: i16,
    /// Attribute flags (DXF group 70): 1 invisible, 2 constant, 4 verify, 8 preset.
    pub flags: u8,
    /// R2007+.
    pub lock_position: bool,
    /// R2018+ multi-line attributes: the embedded MTEXT is not decoded yet; its
    /// bits stay in the object's `rest`.
    pub multiline_pending: bool,
}

impl Attrib {
    fn io_attrib<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let v = s.version();
        self.text.io(s)?;
        if v >= Version::R2010 {
            s.rc(&mut self.version)?;
        }
        if v >= Version::R2018 {
            s.rc(&mut self.attribute_type)?;
        }
        if v >= Version::R2018 && self.attribute_type > 1 {
            self.multiline_pending = true;
            return Ok(());
        }
        s.tv(&mut self.tag)?;
        s.bs(&mut self.field_length)?;
        s.rc(&mut self.flags)?;
        if v >= Version::R2007 {
            s.b(&mut self.lock_position)?;
        }
        Ok(())
    }
}

impl Body for Attrib {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        self.io_attrib(s)
    }
}

/// §20.4.5 ATTDEF (3).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Attdef {
    /// The attribute data shared with ATTRIB (text, tag and flags).
    pub attrib: Attrib,
    /// R2010+: a second version byte.
    pub version: u8,
    /// Prompt string shown when the attribute is entered (DXF group 3).
    pub prompt: String,
}

impl Body for Attdef {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        self.attrib.io_attrib(s)?;
        if self.attrib.multiline_pending {
            return Ok(());
        }
        if s.version() >= Version::R2010 {
            s.rc(&mut self.version)?;
        }
        s.tv(&mut self.prompt)
    }
}
