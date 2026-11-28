//! §20.4.96 TABLE (ACAD_TABLE).

use crate::bits::{BitIo, CmColor, HandleRef, Point3};
use crate::error::Result;
use crate::objects::Body;
use crate::objects::entities::Insert;
use crate::objects::fields;
use crate::objects::nonentities::{TableContent, Value};
use crate::version::Version;

macro_rules! step {
    ($e:expr) => {
        if !$e? {
            return Ok(false);
        }
    };
}

/// Per-edge cell override values: (grid colour, lineweight, visibility).
pub type EdgeOverride = (CmColor, i16, i16);

/// A pre-R24 cell's property overrides (§20.4.96.1).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CellOverrides {
    /// Bit mask of the overrides that are stored (DXF group 177): 0x01 alignment, 0x02 fill, 0x04
    /// background colour, 0x08 content colour, 0x10 text style, 0x20 text height, then edge
    /// colours, lineweights and visibilities.
    pub flags: i32,
    /// Virtual edge flags as stored (DXF group 178).
    pub virtual_edges: u8,
    /// Cell alignment override.
    pub alignment: i16,
    /// The cell has no background fill.
    pub background_fill_none: bool,
    /// Cell background colour override.
    pub background_color: CmColor,
    /// Cell content (text) colour override.
    pub content_color: CmColor,
    /// Handle of the cell text style override.
    pub text_style: HandleRef,
    /// Cell text height override.
    pub text_height: f64,
    /// Top, right, bottom, left.
    pub edges: [EdgeOverride; 4],
}

/// A pre-R24 table cell.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OldCell {
    /// 1 text, 2 block.
    pub cell_type: i16,
    /// Edge flags as stored (DXF group 172).
    pub edge_flags: u8,
    /// The cell is merged with neighbours (DXF group 173).
    pub merged: bool,
    /// The cell is auto-fit (DXF group 174).
    pub autofit: bool,
    /// Number of columns the merged cell spans (DXF group 175).
    pub merged_width: i32,
    /// Number of rows the merged cell spans (DXF group 176).
    pub merged_height: i32,
    /// Cell content rotation in radians (DXF group 145).
    pub rotation: f64,
    /// Text cells: the field (344); block cells: the block (340).
    pub handle: HandleRef,
    /// Cell text (DXF group 1), stored inline before R2007 when the cell has no field.
    pub text: String,
    /// Block cells: scale of the block (DXF group 144).
    pub block_scale: f64,
    /// Block cells: the cell has attribute texts.
    pub has_attributes: bool,
    /// Block cells: (index, text, ATTDEF handle).
    pub attributes: Vec<(i16, String, HandleRef)>,
    /// Property overrides of the cell, when stored.
    pub overrides: Option<CellOverrides>,
    /// R2007+.
    pub unknown: i32,
    /// The cell's value (R2007+).
    pub value: Value,
}

impl OldCell {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<bool> {
        s.bs(&mut self.cell_type)?;
        s.rc(&mut self.edge_flags)?;
        s.b(&mut self.merged)?;
        s.b(&mut self.autofit)?;
        s.bl(&mut self.merged_width)?;
        s.bl(&mut self.merged_height)?;
        s.bd(&mut self.rotation)?;
        s.handle(&mut self.handle)?;
        match self.cell_type {
            1 => {
                // From R2007 the text is part of the cell value instead.
                if self.handle.is_null() && s.version() < Version::R2007 {
                    s.tv(&mut self.text)?;
                }
            }
            2 => {
                s.bd(&mut self.block_scale)?;
                s.b(&mut self.has_attributes)?;
                if self.has_attributes {
                    let n = fields::count_bs(s, self.attributes.len())?;
                    fields::vec(s, n, &mut self.attributes, |s, (i, t, h)| {
                        s.bs(i)?;
                        s.tv(t)?;
                        s.handle(h)
                    })?;
                }
            }
            _ => {}
        }
        let mut has = self.overrides.is_some();
        s.b(&mut has)?;
        if has {
            let o = self.overrides.get_or_insert_with(Default::default);
            s.bl(&mut o.flags)?;
            s.rc(&mut o.virtual_edges)?;
            let f = o.flags;
            if f & 0x01 != 0 {
                // A bitshort, not the RS of the spec (found in AutoCAD 2008 tables).
                s.bs(&mut o.alignment)?;
            }
            if f & 0x02 != 0 {
                s.b(&mut o.background_fill_none)?;
            }
            if f & 0x04 != 0 {
                s.cmc(&mut o.background_color)?;
            }
            if f & 0x08 != 0 {
                s.cmc(&mut o.content_color)?;
            }
            if f & 0x10 != 0 {
                s.handle(&mut o.text_style)?;
            }
            if f & 0x20 != 0 {
                s.bd(&mut o.text_height)?;
            }
            for (i, (color, lw, vis)) in o.edges.iter_mut().enumerate() {
                if f & (0x40 << i) != 0 {
                    s.cmc(color)?;
                }
                if f & (0x400 << i) != 0 {
                    s.bs(lw)?;
                }
                if f & (0x4000 << i) != 0 {
                    s.bs(vis)?;
                }
            }
        } else {
            self.overrides = None;
        }
        if s.version() >= Version::R2007 {
            s.bl(&mut self.unknown)?;
            step!(self.value.io(s));
        }
        Ok(true)
    }
}

/// Pre-R24 table-wide overrides; each array is (title, header, data).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TableOverrides {
    /// Bit mask of the overrides that are stored (DXF group 93).
    pub flags: i32,
    /// The title row is suppressed.
    pub title_suppressed: bool,
    /// Table flow direction.
    pub flow_direction: i16,
    /// Cell horizontal margin.
    pub horizontal_margin: f64,
    /// Cell vertical margin.
    pub vertical_margin: f64,
    /// Content colour per row type.
    pub row_colors: [CmColor; 3],
    /// Whether each row type has no background fill.
    pub row_fill_none: [bool; 3],
    /// Background fill colour per row type.
    pub row_fill_colors: [CmColor; 3],
    /// Cell alignment per row type.
    pub row_alignments: [i16; 3],
    /// Handle of the text style per row type.
    pub row_text_styles: [HandleRef; 3],
    /// Text height per row type.
    pub row_heights: [f64; 3],
}

/// Border overrides: a flag word and 18 values (6 per title/header/data row).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BorderOverrides<T> {
    /// Bit mask of the values that are stored: bit `i` set means `values[i]` is present.
    pub flags: i32,
    /// The 18 values; entries whose flag bit is clear keep their default.
    pub values: [T; 18],
}

/// A manual table break position.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BreakPosition {
    /// Position of the break (WCS).
    pub position: Point3,
    /// Height of the break.
    pub height: f64,
    /// Break flags as stored.
    pub flags: i32,
}

/// R24 table break settings.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BreakData {
    /// Break option flags as stored.
    pub options: i32,
    /// Flow direction of the table's parts.
    pub flow_direction: i32,
    /// Spacing between the table's parts.
    pub spacing: f64,
    /// Two values of unknown meaning, kept for round trips.
    pub unknown: (i32, i32),
    /// Manual break positions.
    pub manual_positions: Vec<BreakPosition>,
}

/// §20.4.96 TABLE.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Table {
    // Up to R2007: the INSERT part and the old cell structures.
    /// The INSERT part of the table (position, scale and the block that draws it).
    pub insert: Insert,
    /// Table flags as stored (DXF group 90).
    pub flags: i16,
    /// Horizontal direction of the table (DXF group 11).
    pub horizontal_direction: Point3,
    /// Width of each column (DXF group 142); pre-R2010 only.
    pub column_widths: Vec<f64>,
    /// Height of each row (DXF group 141); pre-R2010 only.
    pub row_heights: Vec<f64>,
    /// Cells in row-major order; pre-R2010 only.
    pub cells: Vec<OldCell>,
    /// Table-wide property overrides; pre-R2010 only.
    pub table_overrides: Option<TableOverrides>,
    /// Border colour overrides; pre-R2010 only.
    pub border_colors: Option<BorderOverrides<CmColor>>,
    /// Border lineweight overrides; pre-R2010 only.
    pub border_lineweights: Option<BorderOverrides<i16>>,
    /// Border visibility overrides; pre-R2010 only.
    pub border_visibility: Option<BorderOverrides<i16>>,
    /// Handle of the table style (DXF group 342); pre-R2010 only.
    pub table_style: HandleRef,
    // R2010+:
    /// R2010+: a byte of unknown meaning, kept for round trips.
    pub unknown_rc: u8,
    /// R2010+: a handle of unknown purpose, kept for round trips.
    pub unknown_handle: HandleRef,
    /// R2010+: a value of unknown meaning, kept for round trips.
    pub unknown_bl: i32,
    /// R2010 only: a bit of unknown meaning, kept for round trips.
    pub unknown_b: bool,
    /// R2013+: a value of unknown meaning, kept for round trips.
    pub unknown_bl2: i32,
    /// R2010+: the table content (style, rows, columns and cells).
    pub content: TableContent,
    /// R2010+: a value of unknown meaning, kept for round trips.
    pub unknown_bs: i16,
    /// R2010+: table break settings, when the table is broken.
    pub breaks: Option<BreakData>,
    /// R2010+: (position, first row, last row) entries for the table's parts.
    pub row_ranges: Vec<(Point3, i32, i32)>,
    /// Decoding stopped at an undocumented value type; the rest is in `rest`.
    pub truncated: bool,
}

fn io_border<S: BitIo, T: Default + Clone>(
    s: &mut S,
    v: &mut Option<BorderOverrides<T>>,
    mut io: impl FnMut(&mut S, &mut T) -> Result<()>,
) -> Result<()> {
    let mut has = v.is_some();
    s.b(&mut has)?;
    if !has {
        *v = None;
        return Ok(());
    }
    let b = v.get_or_insert_with(Default::default);
    s.bl(&mut b.flags)?;
    for (i, x) in b.values.iter_mut().enumerate() {
        if b.flags & (1 << i) != 0 {
            io(s, x)?;
        }
    }
    Ok(())
}

impl Table {
    fn io_old<S: BitIo>(&mut self, s: &mut S) -> Result<bool> {
        // The INSERT part, including its handles (block header, attributes, SEQEND).
        self.insert.io(s)?;
        s.bs(&mut self.flags)?;
        s.bd3(&mut self.horizontal_direction)?;
        let ncols = fields::count_bl(s, self.column_widths.len())?;
        let nrows = fields::count_bl(s, self.row_heights.len())?;
        fields::vec(s, ncols, &mut self.column_widths, |s, w| s.bd(w))?;
        fields::vec(s, nrows, &mut self.row_heights, |s, h| s.bd(h))?;
        s.handle(&mut self.table_style)?;
        if s.is_reading() {
            self.cells.clear();
        }
        for i in 0..ncols * nrows {
            if s.is_reading() {
                self.cells.push(OldCell::default());
            }
            step!(self.cells[i].io(s));
        }
        let mut has = self.table_overrides.is_some();
        s.b(&mut has)?;
        if has {
            let o = self.table_overrides.get_or_insert_with(Default::default);
            s.bl(&mut o.flags)?;
            let f = o.flags;
            if f & 0x0001 != 0 {
                s.b(&mut o.title_suppressed)?;
            }
            if f & 0x0004 != 0 {
                s.bs(&mut o.flow_direction)?;
            }
            if f & 0x0008 != 0 {
                s.bd(&mut o.horizontal_margin)?;
            }
            if f & 0x0010 != 0 {
                s.bd(&mut o.vertical_margin)?;
            }
            for (i, v) in o.row_colors.iter_mut().enumerate() {
                if f & (0x0020 << i) != 0 {
                    s.cmc(v)?;
                }
            }
            for (i, v) in o.row_fill_none.iter_mut().enumerate() {
                if f & (0x0100 << i) != 0 {
                    s.b(v)?;
                }
            }
            for (i, v) in o.row_fill_colors.iter_mut().enumerate() {
                if f & (0x0800 << i) != 0 {
                    s.cmc(v)?;
                }
            }
            for (i, v) in o.row_alignments.iter_mut().enumerate() {
                if f & (0x4000 << i) != 0 {
                    s.bs(v)?;
                }
            }
            for (i, v) in o.row_text_styles.iter_mut().enumerate() {
                if f & (0x20000 << i) != 0 {
                    s.handle(v)?;
                }
            }
            for (i, v) in o.row_heights.iter_mut().enumerate() {
                if f & (0x100000 << i) != 0 {
                    s.bd(v)?;
                }
            }
        } else {
            self.table_overrides = None;
        }
        io_border(s, &mut self.border_colors, |s, c| s.cmc(c))?;
        io_border(s, &mut self.border_lineweights, |s, x| s.bs(x))?;
        io_border(s, &mut self.border_visibility, |s, x| s.bs(x))?;
        Ok(true)
    }

    fn io_r24<S: BitIo>(&mut self, s: &mut S) -> Result<bool> {
        let v = s.version();
        // The INSERT part is still present in R24 (not listed in §20.4.96.2).
        self.insert.io(s)?;
        s.rc(&mut self.unknown_rc)?;
        s.handle(&mut self.unknown_handle)?;
        s.bl(&mut self.unknown_bl)?;
        if v == Version::R2010 {
            s.b(&mut self.unknown_b)?;
        } else {
            s.bl(&mut self.unknown_bl2)?;
        }
        step!(self.content.io_fields(s));
        s.bs(&mut self.unknown_bs)?;
        s.bd3(&mut self.horizontal_direction)?;
        let mut has_breaks = self.breaks.is_some() as i32;
        s.bl(&mut has_breaks)?;
        if has_breaks != 0 {
            let b = self.breaks.get_or_insert_with(Default::default);
            s.bl(&mut b.options)?;
            s.bl(&mut b.flow_direction)?;
            s.bd(&mut b.spacing)?;
            s.bl(&mut b.unknown.0)?;
            s.bl(&mut b.unknown.1)?;
            let n = fields::count_bl(s, b.manual_positions.len())?;
            fields::vec(s, n, &mut b.manual_positions, |s, p| {
                s.bd3(&mut p.position)?;
                s.bd(&mut p.height)?;
                s.bl(&mut p.flags)
            })?;
        } else {
            self.breaks = None;
        }
        let n = fields::count_bl(s, self.row_ranges.len())?;
        fields::vec(s, n, &mut self.row_ranges, |s, (p, a, b)| {
            s.bd3(p)?;
            s.bl(a)?;
            s.bl(b)
        })?;
        Ok(true)
    }
}

impl Body for Table {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let complete = if s.version() >= Version::R2010 {
            self.io_r24(s)?
        } else {
            self.io_old(s)?
        };
        self.truncated = !complete;
        Ok(())
    }
}
