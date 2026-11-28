use crate::bits::{BitIo, CmColor, HandleRef};
use crate::error::Result;
use crate::objects::Body;
use crate::objects::fields;
use crate::version::Version;

/// §20.4.72 GROUP (72).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Group {
    /// Group name (the DXF group description, code 300).
    pub name: String,
    /// Non-zero when the group is unnamed (anonymous; DXF 70).
    pub unnamed: i16,
    /// Non-zero when the group is selectable (DXF 71).
    pub selectable: i16,
    /// Handles of the member entities.
    pub entities: Vec<HandleRef>,
}

impl Body for Group {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.tv(&mut self.name)?;
        s.bs(&mut self.unnamed)?;
        s.bs(&mut self.selectable)?;
        let n = fields::count_bl(s, self.entities.len())?;
        fields::handles(s, n, &mut self.entities)
    }
}

/// One element (line) of an MLINESTYLE.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MlineElement {
    /// Offset of the element from the multiline origin (DXF 49).
    pub offset: f64,
    /// Element colour (DXF 62).
    pub color: CmColor,
    /// Before R2018: the linetype index.
    pub ltype_index: i16,
    /// R2018+: the linetype handle.
    pub ltype: HandleRef,
}

/// §20.4.73 MLINESTYLE (73).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MlineStyle {
    /// Style name (DXF 2).
    pub name: String,
    /// Style description (DXF 3).
    pub description: String,
    /// The DWG flag bits (see the bit mapping to DXF in §20.4.73).
    pub flags: i16,
    /// Fill colour (DXF 62).
    pub fill_color: CmColor,
    /// Start cap angle (DXF 51).
    pub start_angle: f64,
    /// End cap angle (DXF 52).
    pub end_angle: f64,
    /// Elements (lines) of the style, in stored order.
    pub elements: Vec<MlineElement>,
}

impl Body for MlineStyle {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let v = s.version();
        s.tv(&mut self.name)?;
        s.tv(&mut self.description)?;
        s.bs(&mut self.flags)?;
        s.cmc(&mut self.fill_color)?;
        s.bd(&mut self.start_angle)?;
        s.bd(&mut self.end_angle)?;
        let mut n = self.elements.len() as u8;
        s.rc(&mut n)?;
        fields::vec(s, n as usize, &mut self.elements, |s, e| {
            s.bd(&mut e.offset)?;
            s.cmc(&mut e.color)?;
            if v >= Version::R2018 {
                s.handle(&mut e.ltype)
            } else {
                s.bs(&mut e.ltype_index)
            }
        })
    }
}

/// §20.4.74 DICTIONARYVAR.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DictionaryVar {
    /// Integer value byte (DXF 280).
    pub int_value: u8,
    /// Value string (DXF 1).
    pub value: String,
}

impl Body for DictionaryVar {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.rc(&mut self.int_value)?;
        s.tv(&mut self.value)
    }
}

/// §20.4.92 SCALE.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scale {
    /// Undocumented `BS`, kept for round trip.
    pub unknown: i16,
    /// Scale name (DXF 300).
    pub name: String,
    /// Paper units of the ratio (DXF 140).
    pub paper_units: f64,
    /// Drawing units of the ratio (DXF 141).
    pub drawing_units: f64,
    /// Whether this is the unit scale, 1:1 (DXF 290).
    pub has_unit_scale: bool,
}

impl Body for Scale {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bs(&mut self.unknown)?;
        s.tv(&mut self.name)?;
        s.bd(&mut self.paper_units)?;
        s.bd(&mut self.drawing_units)?;
        s.b(&mut self.has_unit_scale)
    }
}

/// §20.4.104 XRECORD. The data is kept as raw bytes (pairs of an `RS` group code
/// and a value, see the spec).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Xrecord {
    /// Raw XRECORD data: pairs of an `RS` group code and a value.
    pub data: Vec<u8>,
    /// R2000+.
    pub cloning_flag: i16,
    /// Handles of the objects referenced by the record.
    pub objects: Vec<HandleRef>,
}

impl Body for Xrecord {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let n = fields::count_bl(s, self.data.len())?;
        s.bytes(&mut self.data, n)?;
        if s.version() >= Version::R2000 {
            s.bs(&mut self.cloning_flag)?;
        }
        fields::handles_to_end(s, &mut self.objects)
    }
}
