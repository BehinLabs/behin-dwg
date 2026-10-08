use crate::bits::{BitIo, CmColor, HandleRef};
use crate::error::Result;
use crate::objects::Body;
use crate::objects::fields;
use crate::version::Version;

/// §20.4.72 GROUP (72).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Group {
    pub name: String,
    pub unnamed: i16,
    pub selectable: i16,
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
    pub offset: f64,
    pub color: CmColor,
    /// Before R2018: the linetype index.
    pub ltype_index: i16,
    /// R2018+: the linetype handle.
    pub ltype: HandleRef,
}

/// §20.4.73 MLINESTYLE (73).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MlineStyle {
    pub name: String,
    pub description: String,
    /// The DWG flag bits (see the bit mapping to DXF in §20.4.73).
    pub flags: i16,
    pub fill_color: CmColor,
    pub start_angle: f64,
    pub end_angle: f64,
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
    pub int_value: u8,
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
    pub unknown: i16,
    pub name: String,
    pub paper_units: f64,
    pub drawing_units: f64,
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
    pub data: Vec<u8>,
    /// R2000+.
    pub cloning_flag: i16,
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
