//! §20.4.68 DIMSTYLE (69): the dimension variables as a table, like the header.

use std::collections::BTreeMap;

use super::tables::TableEntry;
use crate::bits::{BitIo, HandleRef};
use crate::error::Result;
use crate::objects::Body;
use crate::sections::Value;
use crate::sections::header::io_table;
use crate::sections::header_vars::Var;
use crate::version::Version;

/// The DIMSTYLE variables, in stored order per version range; same descriptor format as the header variables.
pub static DIMSTYLE_VARS: &[Var] = crate::vars! {
    [R13, R14]
        B "DIMTOL", B "DIMLIM", B "DIMTIH", B "DIMTOH", B "DIMSE1", B "DIMSE2", B "DIMALT",
        B "DIMTOFL", B "DIMSAH", B "DIMTIX", B "DIMSOXD", RC "DIMALTD", RC "DIMZIN",
        B "DIMSD1", B "DIMSD2", RC "DIMTOLJ", RC "DIMJUST", RC "DIMFIT", B "DIMUPT",
        RC "DIMTZIN", RC "DIMALTZ", RC "DIMALTTZ", RC "DIMTAD", BS "DIMUNIT", BS "DIMAUNIT",
        BS "DIMDEC", BS "DIMTDEC", BS "DIMALTU", BS "DIMALTTD", BD "DIMSCALE", BD "DIMASZ",
        BD "DIMEXO", BD "DIMDLI", BD "DIMEXE", BD "DIMRND", BD "DIMDLE", BD "DIMTP", BD "DIMTM",
        BD "DIMTXT", BD "DIMCEN", BD "DIMTSZ", BD "DIMALTF", BD "DIMLFAC", BD "DIMTVP",
        BD "DIMTFAC", BD "DIMGAP", TV "DIMPOST", TV "DIMAPOST", TV "DIMBLK", TV "DIMBLK1",
        TV "DIMBLK2", CMC "DIMCLRD", CMC "DIMCLRE", CMC "DIMCLRT";
    [R2000, R2018]
        TV "DIMPOST", TV "DIMAPOST", BD "DIMSCALE", BD "DIMASZ", BD "DIMEXO", BD "DIMDLI",
        BD "DIMEXE", BD "DIMRND", BD "DIMDLE", BD "DIMTP", BD "DIMTM";
    [R2007, R2018] BD "DIMFXL", BD "DIMJOGANG", BS "DIMTFILL", CMC "DIMTFILLCLR";
    [R2000, R2018]
        B "DIMTOL", B "DIMLIM", B "DIMTIH", B "DIMTOH", B "DIMSE1", B "DIMSE2", BS "DIMTAD",
        BS "DIMZIN", BS "DIMAZIN";
    [R2007, R2018] BS "DIMARCSYM";
    [R2000, R2018]
        BD "DIMTXT", BD "DIMCEN", BD "DIMTSZ", BD "DIMALTF", BD "DIMLFAC", BD "DIMTVP",
        BD "DIMTFAC", BD "DIMGAP", BD "DIMALTRND", B "DIMALT", BS "DIMALTD", B "DIMTOFL",
        B "DIMSAH", B "DIMTIX", B "DIMSOXD", CMC "DIMCLRD", CMC "DIMCLRE", CMC "DIMCLRT",
        BS "DIMADEC", BS "DIMDEC", BS "DIMTDEC", BS "DIMALTU", BS "DIMALTTD", BS "DIMAUNIT",
        BS "DIMFRAC", BS "DIMLUNIT", BS "DIMDSEP", BS "DIMTMOVE", BS "DIMJUST", B "DIMSD1",
        B "DIMSD2", BS "DIMTOLJ", BS "DIMTZIN", BS "DIMALTZ", BS "DIMALTTZ", B "DIMUPT",
        BS "DIMFIT";
    [R2007, R2018] B "DIMFXLON";
    [R2010, R2018]
        B "DIMTXTDIRECTION", BD "DIMALTMZF", TV "DIMALTMZS", BD "DIMMZF", TV "DIMMZS";
    [R2000, R2018] BS "DIMLWD", BS "DIMLWE";
    [R13, R2018] B "FLAG0";
};

/// A DIMSTYLE table entry: the dimension variables plus the handles they reference.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DimStyle {
    /// Common table entry data (name, flags, xref block handle).
    pub entry: TableEntry,
    /// Dimension variable values keyed by variable name (`DIMSCALE`, `DIMTXT`, ...).
    pub vars: BTreeMap<&'static str, Value>,
    /// Text style handle (DIMTXSTY, DXF 340).
    pub dimtxsty: HandleRef,
    /// R2000+.
    pub dimldrblk: HandleRef,
    /// Arrow block handle (DIMBLK, DXF 342).
    pub dimblk: HandleRef,
    /// First arrow block handle (DIMBLK1, DXF 343).
    pub dimblk1: HandleRef,
    /// Second arrow block handle (DIMBLK2, DXF 344).
    pub dimblk2: HandleRef,
    /// R2007+.
    pub dimltype: HandleRef,
    /// First extension line linetype handle (DIMLTEX1, DXF 346).
    pub dimltex1: HandleRef,
    /// Second extension line linetype handle (DIMLTEX2, DXF 347).
    pub dimltex2: HandleRef,
}

impl Body for DimStyle {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let v = s.version();
        self.entry_io(s)?;
        io_table(&mut self.vars, DIMSTYLE_VARS, s, "DIMSTYLE variable")?;
        self.entry_handle(s)?;
        s.handle(&mut self.dimtxsty)?;
        if v >= Version::R2000 {
            s.handle(&mut self.dimldrblk)?;
            s.handle(&mut self.dimblk)?;
            s.handle(&mut self.dimblk1)?;
            s.handle(&mut self.dimblk2)?;
        }
        if v >= Version::R2007 {
            s.handle(&mut self.dimltype)?;
            s.handle(&mut self.dimltex1)?;
            s.handle(&mut self.dimltex2)?;
        }
        Ok(())
    }
}

impl DimStyle {
    fn entry_io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        self.entry.io(s)
    }

    fn entry_handle<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.handle(&mut self.entry.xref_block)
    }
}
