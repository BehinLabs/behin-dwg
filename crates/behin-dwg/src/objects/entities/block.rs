use crate::bits::BitIo;
use crate::error::Result;
use crate::objects::Body;

/// §20.4.6 BLOCK (4).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Block {
    /// Block name (DXF group 2).
    pub name: String,
}

impl Body for Block {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.tv(&mut self.name)
    }
}

/// §20.4.7 ENDBLK (5) and §20.4.8 SEQEND (6): no type-specific data.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Marker;

impl Body for Marker {
    fn io<S: BitIo>(&mut self, _s: &mut S) -> Result<()> {
        Ok(())
    }
}
