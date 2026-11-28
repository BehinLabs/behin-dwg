//! Table support structures and objects (§20.4.97–103): TABLECONTENT,
//! TABLESTYLE, CELLSTYLEMAP, TABLEGEOMETRY, and the shared cell style / content
//! format / linked table data used by the ACAD_TABLE entity.
//!
//! Functions return `Ok(false)` when a value of an undocumented type stops
//! decoding; the remaining bits then stay in the object's `rest`.

use super::support::Value;
use crate::bits::{BitIo, CmColor, HandleRef, Point3};
use crate::error::Result;
use crate::objects::Body;
use crate::objects::fields;
use crate::version::Version;

/// Propagate "stop decoding" from a helper returning `Result<bool>`.
macro_rules! step {
    ($e:expr) => {
        if !$e? {
            return Ok(false);
        }
    };
}

/// §20.4.100 custom data collection.
pub type CustomData = Vec<(String, Value)>;

fn io_custom_data<S: BitIo>(s: &mut S, v: &mut CustomData) -> Result<bool> {
    let n = fields::count_bl(s, v.len())?;
    if s.is_reading() {
        v.clear();
    }
    for i in 0..n {
        if s.is_reading() {
            v.push(Default::default());
        }
        let (name, value) = &mut v[i];
        s.tv(name)?;
        step!(value.io(s));
    }
    Ok(true)
}

/// §20.4.101.3 content format.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ContentFormat {
    /// Bit mask of the format properties this format overrides.
    pub property_override_flags: i32,
    /// Bit mask of further format property flags.
    pub property_flags: i32,
    /// Data type code of the cell value.
    pub value_data_type: i32,
    /// Unit type code of the cell value.
    pub value_unit_type: i32,
    /// Format string applied to the value.
    pub value_format: String,
    /// Rotation of the cell content.
    pub rotation: f64,
    /// Scale applied to block content.
    pub block_scale: f64,
    /// Cell content alignment code.
    pub alignment: i32,
    /// Content colour.
    pub color: CmColor,
    /// Handle of the text style.
    pub text_style: HandleRef,
    /// Text height in drawing units.
    pub text_height: f64,
}

impl ContentFormat {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bl(&mut self.property_override_flags)?;
        s.bl(&mut self.property_flags)?;
        s.bl(&mut self.value_data_type)?;
        s.bl(&mut self.value_unit_type)?;
        s.tv(&mut self.value_format)?;
        s.bd(&mut self.rotation)?;
        s.bd(&mut self.block_scale)?;
        s.bl(&mut self.alignment)?;
        s.tc(&mut self.color)?;
        s.handle(&mut self.text_style)?;
        s.bd(&mut self.text_height)
    }
}

/// One border of a cell style.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Border {
    /// Which edge this border is (bit flags); 0 means the border carries no further data.
    pub edge_flags: i32,
    /// Bit mask of the border properties that are overridden.
    pub property_override_flags: i32,
    /// Border type code.
    pub border_type: i32,
    /// Border colour.
    pub color: CmColor,
    /// Border lineweight, as the raw `BL`.
    pub lineweight: i32,
    /// Handle of the border linetype.
    pub linetype: HandleRef,
    /// Non-zero when the border is not drawn.
    pub invisible: i32,
    /// Spacing between the two lines of a double border.
    pub double_line_spacing: f64,
}

/// The optional data of a cell style.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CellStyleData {
    /// Bit mask of the cell style properties that are overridden.
    pub property_override_flags: i32,
    /// Cell merge flags.
    pub merge_flags: i32,
    /// Cell background fill colour.
    pub background_color: CmColor,
    /// Content layout code.
    pub content_layout: i32,
    /// Format of the cell content.
    pub content_format: ContentFormat,
    /// Bit 0 (value 1) set: the six margins are stored.
    pub margin_override_flags: i16,
    /// Vertical, horizontal, bottom, right, horizontal spacing, vertical spacing.
    pub margins: [f64; 6],
    /// Borders of the cell, in stored order.
    pub borders: Vec<Border>,
}

/// §20.4.101.4 cell style.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CellStyle {
    /// 1 cell, 2 row, 3 column, 4 formatted table data, 5 table.
    pub style_type: i32,
    /// Style data; `None` when the style carries no overrides.
    pub data: Option<CellStyleData>,
}

impl CellStyle {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bl(&mut self.style_type)?;
        let mut flags = self.data.is_some() as i16;
        s.bs(&mut flags)?;
        if flags == 0 {
            self.data = None;
            return Ok(());
        }
        let d = self.data.get_or_insert_with(Default::default);
        s.bl(&mut d.property_override_flags)?;
        s.bl(&mut d.merge_flags)?;
        s.tc(&mut d.background_color)?;
        s.bl(&mut d.content_layout)?;
        d.content_format.io(s)?;
        s.bs(&mut d.margin_override_flags)?;
        if d.margin_override_flags & 1 != 0 {
            for m in &mut d.margins {
                s.bd(m)?;
            }
        }
        let n = fields::count_bl(s, d.borders.len())?;
        fields::vec(s, n, &mut d.borders, |s, b| {
            s.bl(&mut b.edge_flags)?;
            if b.edge_flags != 0 {
                s.bl(&mut b.property_override_flags)?;
                s.bl(&mut b.border_type)?;
                s.tc(&mut b.color)?;
                s.bl(&mut b.lineweight)?;
                s.handle(&mut b.linetype)?;
                s.bl(&mut b.invisible)?;
                s.bd(&mut b.double_line_spacing)?;
            }
            Ok(())
        })
    }
}

/// A named cell style as stored in TABLESTYLE / CELLSTYLEMAP.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NamedCellStyle {
    /// The style definition.
    pub style: CellStyle,
    /// 1 title, 2 header, 3 data, 4 table; custom styles from 101.
    pub id: i32,
    /// 1 data, 2 label.
    pub class: i32,
    /// Style name.
    pub name: String,
}

impl NamedCellStyle {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        self.style.io(s)?;
        s.bl(&mut self.id)?;
        s.bl(&mut self.class)?;
        s.tv(&mut self.name)
    }
}

/// One column of a table content: name, custom data, style and width.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TableColumn {
    /// Column name.
    pub name: String,
    /// `BL` stored before the custom data; meaning not documented.
    pub custom: i32,
    /// Custom name/value pairs attached to the column.
    pub custom_data: CustomData,
    /// Cell style applied to the column.
    pub style: CellStyle,
    /// Id of the cell style the column uses (see [`NamedCellStyle::id`]).
    pub style_id: i32,
    /// Column width in drawing units.
    pub width: f64,
}

/// Attribute value attached to block cell content.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CellContentAttr {
    /// Handle of the block attribute definition.
    pub attdef: HandleRef,
    /// Attribute text value.
    pub value: String,
    /// Attribute index as stored.
    pub index: i32,
}

/// What a cell content holds.
#[derive(Debug, Clone, PartialEq)]
pub enum CellContentKind {
    /// A literal value.
    Value(Value),
    /// A field object, by handle.
    Field(HandleRef),
    /// A block table record, by handle.
    Block(HandleRef),
    /// No content (or an unknown content type).
    None,
}

/// One content item of a table cell, with its optional format overrides.
#[derive(Debug, Clone, PartialEq)]
pub struct CellContent {
    /// 0 unknown, 1 value, 2 field, 4 block.
    pub content_type: i32,
    /// The content itself; matches `content_type`.
    pub kind: CellContentKind,
    /// Attribute values for block content.
    pub attributes: Vec<CellContentAttr>,
    /// Non-zero when `format` is stored.
    pub has_format_overrides: i16,
    /// Format overrides; meaningful when `has_format_overrides` is non-zero.
    pub format: ContentFormat,
}

impl Default for CellContent {
    fn default() -> Self {
        CellContent {
            content_type: 0,
            kind: CellContentKind::None,
            attributes: Vec::new(),
            has_format_overrides: 0,
            format: ContentFormat::default(),
        }
    }
}

impl CellContent {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<bool> {
        s.bl(&mut self.content_type)?;
        let reading = s.is_reading();
        match self.content_type {
            1 => {
                if reading || !matches!(self.kind, CellContentKind::Value(_)) {
                    self.kind = CellContentKind::Value(Value::default());
                }
                if let CellContentKind::Value(v) = &mut self.kind {
                    step!(v.io(s));
                }
            }
            2 | 4 => {
                let mut h = match self.kind {
                    CellContentKind::Field(h) | CellContentKind::Block(h) => h,
                    _ => HandleRef::default(),
                };
                s.handle(&mut h)?;
                self.kind = if self.content_type == 2 {
                    CellContentKind::Field(h)
                } else {
                    CellContentKind::Block(h)
                };
            }
            _ => self.kind = CellContentKind::None,
        }
        let n = fields::count_bl(s, self.attributes.len())?;
        fields::vec(s, n, &mut self.attributes, |s, a| {
            s.handle(&mut a.attdef)?;
            s.tv(&mut a.value)?;
            s.bl(&mut a.index)
        })?;
        s.bs(&mut self.has_format_overrides)?;
        if self.has_format_overrides != 0 {
            self.format.io(s)?;
        }
        Ok(true)
    }
}

/// §20.4.98 cell content geometry.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ContentGeometry {
    /// Offset from the cell's top-left corner to the content.
    pub distance_top_left: Point3,
    /// Offset from the cell centre to the content.
    pub distance_center: Point3,
    /// Width of the content.
    pub content_width: f64,
    /// Height of the content.
    pub content_height: f64,
    /// Width of the cell including margins.
    pub width: f64,
    /// Height of the cell including margins.
    pub height: f64,
    /// Undocumented `BL`, kept for round trip.
    pub unknown: i32,
}

impl ContentGeometry {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bd3(&mut self.distance_top_left)?;
        s.bd3(&mut self.distance_center)?;
        s.bd(&mut self.content_width)?;
        s.bd(&mut self.content_height)?;
        s.bd(&mut self.width)?;
        s.bd(&mut self.height)?;
        s.bl(&mut self.unknown)
    }
}

/// Extra per-cell data stored after the cell style.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CellExtra {
    /// Undocumented `BL`, kept for round trip.
    pub unknown: i32,
    /// Undocumented `BD`, kept for round trip.
    pub d1: f64,
    /// Undocumented `BD`, kept for round trip.
    pub d2: f64,
    /// Non-zero when `geometry` is stored.
    pub geometry_flags: i32,
    /// Handle stored with the extra data (purpose not documented).
    pub handle: HandleRef,
    /// Content geometry, present when `geometry_flags` is non-zero.
    pub geometry: Option<ContentGeometry>,
}

/// Link from a cell to an external data link (for example a spreadsheet range).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LinkedData {
    /// Handle of the data link object.
    pub data_link: HandleRef,
    /// Number of linked rows.
    pub row_count: i32,
    /// Number of linked columns.
    pub column_count: i32,
    /// Undocumented `BL`, kept for round trip.
    pub unknown: i32,
}

/// One cell of a table row.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TableCell {
    /// Cell state flags.
    pub state_flags: i32,
    /// Tooltip text.
    pub tooltip: String,
    /// `BL` stored before the custom data; meaning not documented.
    pub custom: i32,
    /// Custom name/value pairs attached to the cell.
    pub custom_data: CustomData,
    /// Data link, if the cell is linked.
    pub linked: Option<LinkedData>,
    /// Content items of the cell.
    pub contents: Vec<CellContent>,
    /// Cell style overrides of the cell.
    pub style: CellStyle,
    /// Id of the cell style the cell uses.
    pub style_id: i32,
    /// Extra cell data, if stored.
    pub extra: Option<CellExtra>,
}

impl TableCell {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<bool> {
        s.bl(&mut self.state_flags)?;
        s.tv(&mut self.tooltip)?;
        s.bl(&mut self.custom)?;
        step!(io_custom_data(s, &mut self.custom_data));
        let mut has_linked = self.linked.is_some() as i32;
        s.bl(&mut has_linked)?;
        if has_linked != 0 {
            let l = self.linked.get_or_insert_with(Default::default);
            s.handle(&mut l.data_link)?;
            s.bl(&mut l.row_count)?;
            s.bl(&mut l.column_count)?;
            s.bl(&mut l.unknown)?;
        } else {
            self.linked = None;
        }
        let n = fields::count_bl(s, self.contents.len())?;
        if s.is_reading() {
            self.contents.clear();
        }
        for i in 0..n {
            if s.is_reading() {
                self.contents.push(CellContent::default());
            }
            step!(self.contents[i].io(s));
        }
        self.style.io(s)?;
        s.bl(&mut self.style_id)?;
        let mut flag = self.extra.as_ref().map_or(0, |_| 1);
        s.bl(&mut flag)?;
        if flag != 0 {
            let e = self.extra.get_or_insert_with(Default::default);
            s.bl(&mut e.unknown)?;
            s.bd(&mut e.d1)?;
            s.bd(&mut e.d2)?;
            s.bl(&mut e.geometry_flags)?;
            s.handle(&mut e.handle)?;
            if e.geometry_flags != 0 {
                e.geometry.get_or_insert_with(Default::default).io(s)?;
            } else {
                e.geometry = None;
            }
        } else {
            self.extra = None;
        }
        Ok(true)
    }
}

/// One row of a table content.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TableRow {
    /// Cells of the row.
    pub cells: Vec<TableCell>,
    /// `BL` stored before the custom data; meaning not documented.
    pub custom: i32,
    /// Custom name/value pairs attached to the row.
    pub custom_data: CustomData,
    /// Cell style applied to the row.
    pub style: CellStyle,
    /// Id of the cell style the row uses.
    pub style_id: i32,
    /// Row height in drawing units.
    pub height: f64,
}

/// §20.4.97 TABLECONTENT: AcDbLinkedData, AcDbLinkedTableData,
/// AcDbFormattedTableData and AcDbTableContent fields.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TableContent {
    /// Table name.
    pub name: String,
    /// Table description.
    pub description: String,
    /// Columns, in order.
    pub columns: Vec<TableColumn>,
    /// Rows, in order.
    pub rows: Vec<TableRow>,
    /// Handles of the field objects used by the table.
    pub field_refs: Vec<HandleRef>,
    /// Overrides of the table style at table level.
    pub table_style_overrides: CellStyle,
    /// (top row, left column, bottom row, right column).
    pub merged_ranges: Vec<[i32; 4]>,
    /// Handle of the TABLESTYLE the table uses.
    pub table_style: HandleRef,
    /// Set when decoding stopped early at an undocumented value; the rest stays in the object's `rest`.
    pub truncated: bool,
}

impl TableContent {
    /// Read or write the table content fields. Returns `Ok(false)` when an undocumented value stopped decoding.
    pub fn io_fields<S: BitIo>(&mut self, s: &mut S) -> Result<bool> {
        s.tv(&mut self.name)?;
        s.tv(&mut self.description)?;
        let n = fields::count_bl(s, self.columns.len())?;
        if s.is_reading() {
            self.columns.clear();
        }
        for i in 0..n {
            if s.is_reading() {
                self.columns.push(TableColumn::default());
            }
            let c = &mut self.columns[i];
            s.tv(&mut c.name)?;
            s.bl(&mut c.custom)?;
            step!(io_custom_data(s, &mut c.custom_data));
            c.style.io(s)?;
            s.bl(&mut c.style_id)?;
            s.bd(&mut c.width)?;
        }
        let n = fields::count_bl(s, self.rows.len())?;
        if s.is_reading() {
            self.rows.clear();
        }
        for i in 0..n {
            if s.is_reading() {
                self.rows.push(TableRow::default());
            }
            let r = &mut self.rows[i];
            let ncells = fields::count_bl(s, r.cells.len())?;
            if s.is_reading() {
                r.cells.clear();
            }
            for j in 0..ncells {
                if s.is_reading() {
                    r.cells.push(TableCell::default());
                }
                step!(r.cells[j].io(s));
            }
            s.bl(&mut r.custom)?;
            step!(io_custom_data(s, &mut r.custom_data));
            r.style.io(s)?;
            s.bl(&mut r.style_id)?;
            s.bd(&mut r.height)?;
        }
        let n = fields::count_bl(s, self.field_refs.len())?;
        fields::handles(s, n, &mut self.field_refs)?;
        self.table_style_overrides.io(s)?;
        let n = fields::count_bl(s, self.merged_ranges.len())?;
        fields::vec(s, n, &mut self.merged_ranges, |s, r| {
            for x in r {
                s.bl(x)?;
            }
            Ok(())
        })?;
        s.handle(&mut self.table_style)?;
        Ok(true)
    }
}

impl Body for TableContent {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        self.truncated = !self.io_fields(s)?;
        Ok(())
    }
}

/// A pre-R24 TABLESTYLE row style (data, title, header).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RowStyle {
    /// Handle of the text style.
    pub text_style: HandleRef,
    /// Text height in drawing units.
    pub text_height: f64,
    /// Text alignment code.
    pub text_alignment: i16,
    /// Text colour.
    pub text_color: CmColor,
    /// Cell fill colour.
    pub fill_color: CmColor,
    /// Whether the fill colour is used.
    pub background_enabled: bool,
    /// Top, horizontal inside, bottom, left, vertical inside, right:
    /// (lineweight, visible, colour).
    pub borders: [(i16, bool, CmColor); 6],
    /// R2007+.
    pub data_type: i32,
    /// Unit type code of the cell value.
    pub unit_type: i32,
    /// Format string applied to the value.
    pub format: String,
}

/// §20.4.101 TABLESTYLE (both formats).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TableStyle {
    /// Style description.
    pub description: String,
    // Pre-R24:
    /// Table flow direction code.
    pub flow_direction: i16,
    /// Table style flags.
    pub flags: i16,
    /// Horizontal cell margin.
    pub horizontal_margin: f64,
    /// Vertical cell margin.
    pub vertical_margin: f64,
    /// Whether the title row is suppressed.
    pub suppress_title: bool,
    /// Whether the header row is suppressed.
    pub suppress_header: bool,
    /// Row styles: data, title, header (in that order).
    pub row_styles: [RowStyle; 3],
    // R24+:
    /// Undocumented leading `RC`, kept for round trip.
    pub unknown_rc: u8,
    /// Two undocumented `BL`s, kept for round trip.
    pub unknown_bl: (i32, i32),
    /// Undocumented handle, kept for round trip.
    pub unknown_handle: HandleRef,
    /// The table-level named cell style.
    pub table_cell_style: NamedCellStyle,
    /// (unknown leading BL, style).
    pub cell_styles: Vec<(i32, NamedCellStyle)>,
}

impl Body for TableStyle {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        if s.version() >= Version::R2010 {
            s.rc(&mut self.unknown_rc)?;
            s.tv(&mut self.description)?;
            s.bl(&mut self.unknown_bl.0)?;
            s.bl(&mut self.unknown_bl.1)?;
            s.handle(&mut self.unknown_handle)?;
            self.table_cell_style.io(s)?;
            let n = fields::count_bl(s, self.cell_styles.len())?;
            // Each listed style is preceded by an unknown BL (not in the spec).
            return fields::vec(s, n, &mut self.cell_styles, |s, (unknown, c)| {
                s.bl(unknown)?;
                c.io(s)
            });
        }
        s.tv(&mut self.description)?;
        s.bs(&mut self.flow_direction)?;
        s.bs(&mut self.flags)?;
        s.bd(&mut self.horizontal_margin)?;
        s.bd(&mut self.vertical_margin)?;
        s.b(&mut self.suppress_title)?;
        s.b(&mut self.suppress_header)?;
        for r in &mut self.row_styles {
            s.handle(&mut r.text_style)?;
            s.bd(&mut r.text_height)?;
            s.bs(&mut r.text_alignment)?;
            // TABLESTYLE dates from R2004; its colours use that form even when
            // saved to older versions.
            s.tc(&mut r.text_color)?;
            s.tc(&mut r.fill_color)?;
            s.b(&mut r.background_enabled)?;
            for (lw, vis, color) in &mut r.borders {
                s.bs(lw)?;
                s.b(vis)?;
                s.tc(color)?;
            }
            if s.version() >= Version::R2007 {
                s.bl(&mut r.data_type)?;
                s.bl(&mut r.unit_type)?;
                s.tv(&mut r.format)?;
            }
        }
        Ok(())
    }
}

/// §20.4.102 CELLSTYLEMAP.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CellStyleMap {
    /// Named cell styles, in stored order.
    pub styles: Vec<NamedCellStyle>,
}

impl Body for CellStyleMap {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let n = fields::count_bl(s, self.styles.len())?;
        fields::vec(s, n, &mut self.styles, |s, c| c.io(s))
    }
}

/// Geometry of one cell in TABLEGEOMETRY.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GeometryCell {
    /// Cell flags.
    pub flags: i32,
    /// Cell width including the gap.
    pub width_with_gap: f64,
    /// Cell height including the gap.
    pub height_with_gap: f64,
    /// Undocumented handle, kept for round trip.
    pub unknown: HandleRef,
    /// Each content: geometry plus a trailing unknown double.
    pub contents: Vec<(ContentGeometryNoFlags, f64)>,
}

/// Cell content geometry as stored in TABLEGEOMETRY (no trailing flags).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ContentGeometryNoFlags {
    /// Offset from the cell's top-left corner to the content.
    pub distance_top_left: Point3,
    /// Offset from the cell centre to the content.
    pub distance_center: Point3,
    /// Width of the content.
    pub content_width: f64,
    /// Height of the content.
    pub content_height: f64,
    /// Width of the cell including margins.
    pub width: f64,
    /// Height of the cell including margins.
    pub height: f64,
}

/// §20.4.103 TABLEGEOMETRY.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TableGeometry {
    /// Number of rows.
    pub row_count: i32,
    /// Number of columns.
    pub column_count: i32,
    /// Cell geometry, in stored order.
    pub cells: Vec<GeometryCell>,
}

impl Body for TableGeometry {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bl(&mut self.row_count)?;
        s.bl(&mut self.column_count)?;
        let n = fields::count_bl(s, self.cells.len())?;
        fields::vec(s, n, &mut self.cells, |s, c| {
            s.bl(&mut c.flags)?;
            s.bd(&mut c.width_with_gap)?;
            s.bd(&mut c.height_with_gap)?;
            s.handle(&mut c.unknown)?;
            let n = fields::count_bl(s, c.contents.len())?;
            fields::vec(s, n, &mut c.contents, |s, (g, u)| {
                s.bd3(&mut g.distance_top_left)?;
                s.bd3(&mut g.distance_center)?;
                s.bd(&mut g.content_width)?;
                s.bd(&mut g.content_height)?;
                s.bd(&mut g.width)?;
                s.bd(&mut g.height)?;
                s.bd(u)
            })
        })
    }
}
