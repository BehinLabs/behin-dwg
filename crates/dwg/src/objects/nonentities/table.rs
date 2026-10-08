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
    pub property_override_flags: i32,
    pub property_flags: i32,
    pub value_data_type: i32,
    pub value_unit_type: i32,
    pub value_format: String,
    pub rotation: f64,
    pub block_scale: f64,
    pub alignment: i32,
    pub color: CmColor,
    pub text_style: HandleRef,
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
    pub edge_flags: i32,
    pub property_override_flags: i32,
    pub border_type: i32,
    pub color: CmColor,
    pub lineweight: i32,
    pub linetype: HandleRef,
    pub invisible: i32,
    pub double_line_spacing: f64,
}

/// The optional data of a cell style.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CellStyleData {
    pub property_override_flags: i32,
    pub merge_flags: i32,
    pub background_color: CmColor,
    pub content_layout: i32,
    pub content_format: ContentFormat,
    pub margin_override_flags: i16,
    /// Vertical, horizontal, bottom, right, horizontal spacing, vertical spacing.
    pub margins: [f64; 6],
    pub borders: Vec<Border>,
}

/// §20.4.101.4 cell style.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CellStyle {
    /// 1 cell, 2 row, 3 column, 4 formatted table data, 5 table.
    pub style_type: i32,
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
    pub style: CellStyle,
    /// 1 title, 2 header, 3 data, 4 table; custom styles from 101.
    pub id: i32,
    /// 1 data, 2 label.
    pub class: i32,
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

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TableColumn {
    pub name: String,
    pub custom: i32,
    pub custom_data: CustomData,
    pub style: CellStyle,
    pub style_id: i32,
    pub width: f64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CellContentAttr {
    pub attdef: HandleRef,
    pub value: String,
    pub index: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CellContentKind {
    Value(Value),
    Field(HandleRef),
    Block(HandleRef),
    None,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CellContent {
    /// 0 unknown, 1 value, 2 field, 4 block.
    pub content_type: i32,
    pub kind: CellContentKind,
    pub attributes: Vec<CellContentAttr>,
    pub has_format_overrides: i16,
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
    pub distance_top_left: Point3,
    pub distance_center: Point3,
    pub content_width: f64,
    pub content_height: f64,
    pub width: f64,
    pub height: f64,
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

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CellExtra {
    pub unknown: i32,
    pub d1: f64,
    pub d2: f64,
    pub geometry_flags: i32,
    pub handle: HandleRef,
    pub geometry: Option<ContentGeometry>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LinkedData {
    pub data_link: HandleRef,
    pub row_count: i32,
    pub column_count: i32,
    pub unknown: i32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TableCell {
    pub state_flags: i32,
    pub tooltip: String,
    pub custom: i32,
    pub custom_data: CustomData,
    pub linked: Option<LinkedData>,
    pub contents: Vec<CellContent>,
    pub style: CellStyle,
    pub style_id: i32,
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

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TableRow {
    pub cells: Vec<TableCell>,
    pub custom: i32,
    pub custom_data: CustomData,
    pub style: CellStyle,
    pub style_id: i32,
    pub height: f64,
}

/// §20.4.97 TABLECONTENT: AcDbLinkedData, AcDbLinkedTableData,
/// AcDbFormattedTableData and AcDbTableContent fields.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TableContent {
    pub name: String,
    pub description: String,
    pub columns: Vec<TableColumn>,
    pub rows: Vec<TableRow>,
    pub field_refs: Vec<HandleRef>,
    pub table_style_overrides: CellStyle,
    /// (top row, left column, bottom row, right column).
    pub merged_ranges: Vec<[i32; 4]>,
    pub table_style: HandleRef,
    pub truncated: bool,
}

impl TableContent {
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
    pub text_style: HandleRef,
    pub text_height: f64,
    pub text_alignment: i16,
    pub text_color: CmColor,
    pub fill_color: CmColor,
    pub background_enabled: bool,
    /// Top, horizontal inside, bottom, left, vertical inside, right:
    /// (lineweight, visible, colour).
    pub borders: [(i16, bool, CmColor); 6],
    /// R2007+.
    pub data_type: i32,
    pub unit_type: i32,
    pub format: String,
}

/// §20.4.101 TABLESTYLE (both formats).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TableStyle {
    pub description: String,
    // Pre-R24:
    pub flow_direction: i16,
    pub flags: i16,
    pub horizontal_margin: f64,
    pub vertical_margin: f64,
    pub suppress_title: bool,
    pub suppress_header: bool,
    pub row_styles: [RowStyle; 3],
    // R24+:
    pub unknown_rc: u8,
    pub unknown_bl: (i32, i32),
    pub unknown_handle: HandleRef,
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
    pub styles: Vec<NamedCellStyle>,
}

impl Body for CellStyleMap {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let n = fields::count_bl(s, self.styles.len())?;
        fields::vec(s, n, &mut self.styles, |s, c| c.io(s))
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GeometryCell {
    pub flags: i32,
    pub width_with_gap: f64,
    pub height_with_gap: f64,
    pub unknown: HandleRef,
    /// Each content: geometry plus a trailing unknown double.
    pub contents: Vec<(ContentGeometryNoFlags, f64)>,
}

/// Cell content geometry as stored in TABLEGEOMETRY (no trailing flags).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ContentGeometryNoFlags {
    pub distance_top_left: Point3,
    pub distance_center: Point3,
    pub content_width: f64,
    pub content_height: f64,
    pub width: f64,
    pub height: f64,
}

/// §20.4.103 TABLEGEOMETRY.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TableGeometry {
    pub row_count: i32,
    pub column_count: i32,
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
