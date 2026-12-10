//! ACAD_TABLE and TABLESTYLE in DXF.
//!
//! DXF keeps the pre-R2010 layout for both (AutoCAD and the ODA write it for
//! every version): the table as a grid of cells after its block reference,
//! the style as three row styles (data, title, header). R2010+ drawings keep
//! tables as TABLECONTENT data and styles as cell styles; for those the grid
//! and row styles are derived when writing. Reading fills the pre-R2010
//! structures, which is what DWG files before R2010 hold.

use super::bodies::{BodyCtx, DxfBody};
use super::io::{DxfIo, NameTable};
use crate::bits::{CmColor, HandleRef, Point3};
use crate::error::Result;
use crate::objects::entities::{OldCell, Table};
use crate::objects::nonentities::{
    Border, CellContentKind, CellStyle, CellStyleData, CellStyleMap, ContentFormat, Field,
    NamedCellStyle, RowStyle, TableContent, TableStyle, Value, ValueData,
};
use crate::version::Version;

/// One cell of the legacy grid.
#[derive(Debug, Clone, Default)]
struct GridCell {
    cell_type: i16,
    edge_flags: u8,
    merged: bool,
    autofit: bool,
    merged_width: i32,
    merged_height: i32,
    rotation: f64,
    handle: HandleRef,
    value: Value,
    text: String,
    block_scale: f64,
    attributes: Vec<(i16, String, HandleRef)>,
    /// The cell's property overrides (flags, virtual edges, and the values).
    ov: crate::objects::entities::CellOverrides,
}

impl GridCell {
    fn from_old(c: &OldCell) -> GridCell {
        GridCell {
            cell_type: c.cell_type,
            edge_flags: c.edge_flags,
            merged: c.merged,
            autofit: c.autofit,
            merged_width: c.merged_width,
            merged_height: c.merged_height,
            rotation: c.rotation,
            handle: c.handle,
            value: c.value.clone(),
            text: c.text.clone(),
            block_scale: c.block_scale,
            attributes: c.attributes.clone(),
            ov: c.overrides.clone().unwrap_or_default(),
        }
    }

    fn into_old(self) -> OldCell {
        OldCell {
            cell_type: self.cell_type,
            edge_flags: self.edge_flags,
            merged: self.merged,
            autofit: self.autofit,
            merged_width: self.merged_width,
            merged_height: self.merged_height,
            rotation: self.rotation,
            handle: self.handle,
            text: self.text,
            block_scale: self.block_scale,
            has_attributes: !self.attributes.is_empty(),
            attributes: self.attributes,
            overrides: (self.ov.flags != 0 || self.ov.virtual_edges != 0).then_some(self.ov),
            unknown: 0,
            value: self.value,
        }
    }
}

/// The text of a value.
fn value_text(v: &Value) -> String {
    match &v.data {
        ValueData::Text(t) => t.clone(),
        ValueData::Text16(b) => {
            let units: Vec<u16> = b
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            String::from_utf16_lossy(&units)
                .trim_end_matches('\0')
                .to_string()
        }
        _ => v.value_string.clone(),
    }
}

/// The legacy grid of an R2010+ table (from its TABLECONTENT data).
fn grid_from_content(c: &TableContent) -> (Vec<f64>, Vec<f64>, Vec<GridCell>) {
    let heights: Vec<f64> = c.rows.iter().map(|r| r.height).collect();
    let widths: Vec<f64> = c.columns.iter().map(|col| col.width).collect();
    let ncols = widths.len();
    let mut cells = Vec::new();
    for (ri, row) in c.rows.iter().enumerate() {
        for ci in 0..ncols {
            let mut g = GridCell {
                cell_type: 1,
                block_scale: 1.0,
                merged_width: 1,
                merged_height: 1,
                ..Default::default()
            };
            if let Some(cell) = row.cells.get(ci)
                && let Some(content) = cell.contents.first()
            {
                {
                    match &content.kind {
                        CellContentKind::Value(v) => {
                            g.text = value_text(v);
                            g.value = v.clone();
                        }
                        CellContentKind::Field(h) => g.handle = *h,
                        CellContentKind::Block(h) => {
                            g.cell_type = 2;
                            g.handle = *h;
                            g.attributes = content
                                .attributes
                                .iter()
                                .map(|a| (a.index as i16, a.value.clone(), a.attdef))
                                .collect();
                        }
                        CellContentKind::None => {}
                    }
                }
            }
            // Merged ranges: the top-left cell spans them, the others are merged.
            for m in &c.merged_ranges {
                let [top, left, bottom, right] = *m;
                let (r, col) = (ri as i32, ci as i32);
                if (top..=bottom).contains(&r) && (left..=right).contains(&col) {
                    g.merged = true;
                    if r == top && col == left {
                        g.merged = false;
                        g.merged_width = right - left + 1;
                        g.merged_height = bottom - top + 1;
                    }
                }
            }
            cells.push(g);
        }
    }
    (heights, widths, cells)
}

/// The R2007+ value block (`301 CELL_VALUE` … `304 ACVALUE_END`).
fn value_block<S: DxfIo>(
    s: &mut S,
    v: &mut Value,
    text: &mut String,
    cell_marker: bool,
) -> Result<()> {
    if cell_marker {
        let mut m = "CELL_VALUE".to_string();
        s.str(301, &mut m)?;
    }
    s.num(93, &mut v.flags)?;
    s.num(90, &mut v.data_type)?;
    if s.is_reading() {
        if s.has(1, false) {
            s.str(1, text)?;
            // R2007+ DWG stores value strings as UTF-16LE with a NUL.
            v.data = if s.version() >= Version::R2007 {
                ValueData::Text16(
                    text.encode_utf16()
                        .chain([0])
                        .flat_map(u16::to_le_bytes)
                        .collect(),
                )
            } else {
                ValueData::Text(text.clone())
            };
        } else if s.has(91, false) {
            let mut x = 0i32;
            s.num(91, &mut x)?;
            v.data = if v.data_type == 0 {
                ValueData::None
            } else {
                ValueData::Long(x)
            };
        } else if s.has(140, false) {
            let mut x = 0.0;
            s.num(140, &mut x)?;
            v.data = ValueData::Double(x);
        }
    } else {
        match &v.data {
            ValueData::Long(x) => s.num(91, &mut x.clone())?,
            ValueData::Double(x) => s.num(140, &mut x.clone())?,
            ValueData::Point2(p) => s.point2(11, &mut p.clone())?,
            ValueData::Point3(p) => s.point(11, &mut p.clone())?,
            ValueData::Handle(h) => s.handle(330, &mut h.clone())?,
            ValueData::Text(_) | ValueData::Text16(_) => s.str(1, &mut value_text(v))?,
            _ if v.data_type == 4 => s.str(1, &mut value_text(v))?,
            _ => s.num(91, &mut 0i32)?,
        }
    }
    s.num(94, &mut v.unit_type)?;
    s.str(300, &mut v.format_string)?;
    s.str(302, &mut v.value_string)?;
    let mut end = "ACVALUE_END".to_string();
    s.str(304, &mut end)
}

/// The values of a cell's property overrides, each present when its flag bit
/// is set (the bits of the DWG's cell flags).
fn cell_overrides<S: DxfIo>(
    s: &mut S,
    o: &mut crate::objects::entities::CellOverrides,
) -> Result<()> {
    let f = o.flags;
    if f & 0x01 != 0 {
        s.num(170, &mut o.alignment)?;
    }
    if f & 0x02 != 0 {
        s.num(283, &mut o.background_fill_none)?;
    }
    if f & 0x04 != 0 {
        s.cm_color(63, 421, &mut o.background_color)?;
    }
    if f & 0x08 != 0 {
        s.cm_color(64, 422, &mut o.content_color)?;
    }
    if f & 0x10 != 0 {
        s.handle(7, &mut o.text_style)?;
    }
    if f & 0x20 != 0 {
        s.num(140, &mut o.text_height)?;
    }
    // Top, right, bottom, left: grid colour, lineweight, visibility.
    const CODES: [(i16, i16, i16); 4] = [
        (69, 279, 289),
        (65, 275, 285),
        (66, 276, 286),
        (68, 278, 288),
    ];
    for (i, (color, lw, vis)) in o.edges.iter_mut().enumerate() {
        let (cc, lc, vc) = CODES[i];
        if f & (0x40 << i) != 0 {
            s.color_index(cc, color)?;
        }
        if f & (0x400 << i) != 0 {
            s.num(lc, lw)?;
        }
        if f & (0x4000 << i) != 0 {
            s.num(vc, vis)?;
        }
    }
    Ok(())
}

fn grid_cell<S: DxfIo>(s: &mut S, g: &mut GridCell) -> Result<()> {
    let v = s.version();
    s.num(171, &mut g.cell_type)?;
    s.num(172, &mut g.edge_flags)?;
    s.num(173, &mut g.merged)?;
    s.num(174, &mut g.autofit)?;
    s.num(175, &mut g.merged_width)?;
    s.num(176, &mut g.merged_height)?;
    if v >= Version::R2007 {
        s.num(91, &mut g.ov.flags)?;
    } else {
        s.num(177, &mut g.ov.flags)?;
    }
    s.num(178, &mut g.ov.virtual_edges)?;
    s.num(145, &mut g.rotation)?;
    cell_overrides(s, &mut g.ov)?;
    if g.cell_type == 2 {
        s.handle(340, &mut g.handle)?;
        s.num(144, &mut g.block_scale)?;
        s.list(179, &mut g.attributes, |s, (i, t, h)| {
            s.handle(331, h)?;
            s.str(300, t)?;
            let _ = i;
            Ok(())
        })?;
    } else if v >= Version::R2007 {
        let mut ext = 0i32;
        s.num(92, &mut ext)?;
        let mut text = g.text.clone();
        value_block(s, &mut g.value, &mut text, true)?;
        g.text = text;
        field_handle(s, &mut g.handle)?;
    } else {
        super::bodies::long_text(s, &mut g.text)?;
        field_handle(s, &mut g.handle)?;
    }
    Ok(())
}

/// A cell's field (344), written when it has one. Reading takes it only if it
/// is the cell's next group: a search would take a later cell's.
fn field_handle<S: DxfIo>(s: &mut S, h: &mut HandleRef) -> Result<()> {
    if s.is_reading() {
        if s.has(344, false) {
            s.handle(344, h)?;
        }
    } else {
        s.handle_opt(344, h)?;
    }
    Ok(())
}

impl DxfBody for Table {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        let reading = s.is_reading();
        s.subclass("AcDbBlockReference")?;
        s.name_ref(2, &mut self.insert.block_header, NameTable::Block)?;
        s.point(10, &mut self.insert.insertion)?;
        if reading {
            self.insert.scale = Point3::new(1.0, 1.0, 1.0);
        }
        s.num_or(41, &mut self.insert.scale.x, 1.0)?;
        s.num_or(42, &mut self.insert.scale.y, 1.0)?;
        s.num_or(43, &mut self.insert.scale.z, 1.0)?;
        s.angle_or0(50, &mut self.insert.rotation)?;
        s.extrusion(&mut self.insert.extrusion)?;
        s.subclass("AcDbTable")?;
        // R2010+ tables keep their style and block in the TABLECONTENT data.
        if !reading && self.table_style.is_null() {
            self.table_style = self.content.table_style;
        }
        s.handle(342, &mut self.table_style)?;
        let mut block = self.insert.block_header;
        s.handle(343, &mut block)?;
        s.point(11, &mut self.horizontal_direction)?;
        let (mut heights, mut widths, mut cells) =
            if !reading && self.cells.is_empty() && !self.content.rows.is_empty() {
                grid_from_content(&self.content)
            } else {
                (
                    self.row_heights.clone(),
                    self.column_widths.clone(),
                    self.cells.iter().map(GridCell::from_old).collect(),
                )
            };
        s.num(90, &mut self.flags)?;
        let mut nrows = heights.len() as i32;
        let mut ncols = widths.len() as i32;
        s.num(91, &mut nrows)?;
        s.num(92, &mut ncols)?;
        let mut overrides = self.table_overrides.as_ref().map_or(0, |o| o.flags);
        s.num(93, &mut overrides)?;
        let mut b = [
            self.border_colors.as_ref().map_or(0, |o| o.flags),
            self.border_lineweights.as_ref().map_or(0, |o| o.flags),
            self.border_visibility.as_ref().map_or(0, |o| o.flags),
        ];
        s.num(94, &mut b[0])?;
        s.num(95, &mut b[1])?;
        s.num(96, &mut b[2])?;
        if reading {
            heights = vec![0.0; nrows.clamp(0, 1 << 16) as usize];
            widths = vec![0.0; ncols.clamp(0, 1 << 16) as usize];
            cells = vec![GridCell::default(); heights.len() * widths.len()];
        }
        for h in &mut heights {
            s.num(141, h)?;
        }
        for w in &mut widths {
            s.num(142, w)?;
        }
        for c in &mut cells {
            grid_cell(s, c)?;
        }
        if reading {
            self.row_heights = heights;
            self.column_widths = widths;
            self.cells = cells.into_iter().map(GridCell::into_old).collect();
            self.insert.scale_flags = 0;
        }
        Ok(())
    }
}

/// Edge flags of the six legacy borders, in DXF order.
const LEGACY_BORDERS: [i32; 6] = [1, 32, 4, 8, 16, 2];

fn row_from_cell_style(cs: &CellStyle) -> Option<RowStyle> {
    let d = cs.data.as_ref()?;
    let f = &d.content_format;
    let background_enabled = d.background_color.rgb >> 24 != 0xC8 && d.background_color.rgb != 0;
    let mut r = RowStyle {
        text_style: f.text_style,
        text_height: f.text_height,
        text_alignment: f.alignment as i16,
        text_color: f.color.clone(),
        fill_color: if background_enabled {
            d.background_color.clone()
        } else {
            // AutoCAD writes ACI 7 with the background switched off.
            crate::dxf::header::cmc_from_index(7, None, Version::R2000)
        },
        background_enabled,
        data_type: f.value_data_type,
        unit_type: f.value_unit_type,
        format: f.value_format.clone(),
        ..Default::default()
    };
    for (slot, flag) in r.borders.iter_mut().zip(LEGACY_BORDERS) {
        if let Some(b) = d.borders.iter().find(|b| b.edge_flags & flag != 0) {
            *slot = (b.lineweight as i16, b.invisible == 0, b.color.clone());
        } else {
            *slot = (-2, true, CmColor::default());
        }
    }
    Some(r)
}

impl DxfBody for TableStyle {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        let v = s.version();
        let reading = s.is_reading();
        s.subclass("AcDbTableStyle")?;
        if v >= Version::R2010 {
            let mut version = 0i16;
            s.num(280, &mut version)?;
        }
        // R2010+ styles: rows and margins from the _DATA/_TITLE/_HEADER cell styles.
        let mut rows = self.row_styles.clone();
        let (mut hm, mut vm) = (self.horizontal_margin, self.vertical_margin);
        if !reading && rows.iter().all(|r| r.text_height == 0.0) && !self.cell_styles.is_empty() {
            for (slot, name) in rows.iter_mut().zip(["_DATA", "_TITLE", "_HEADER"]) {
                if let Some((_, ncs)) = self.cell_styles.iter().find(|(_, n)| n.name == name)
                    && let Some(r) = row_from_cell_style(&ncs.style)
                {
                    *slot = r;
                }
            }
            if let Some(d) = &self.table_cell_style.style.data {
                (hm, vm) = (d.margins[0], d.margins[1]);
            }
        }
        s.str(3, &mut self.description)?;
        s.num(70, &mut self.flow_direction)?;
        s.num(71, &mut self.flags)?;
        s.num(40, &mut hm)?;
        s.num(41, &mut vm)?;
        s.num(280, &mut self.suppress_title)?;
        s.num(281, &mut self.suppress_header)?;
        for r in &mut rows {
            s.name_ref(7, &mut r.text_style, NameTable::Style)?;
            s.num(140, &mut r.text_height)?;
            s.num(170, &mut r.text_alignment)?;
            s.color_index(62, &mut r.text_color)?;
            s.color_index(63, &mut r.fill_color)?;
            s.num(283, &mut r.background_enabled)?;
            if v >= Version::R2007 {
                s.num(90, &mut r.data_type)?;
                s.num(91, &mut r.unit_type)?;
                s.str(1, &mut r.format)?;
            }
            for (i, (lw, visible, color)) in r.borders.iter_mut().enumerate() {
                let i = i as i16;
                s.num(274 + i, lw)?;
                s.num(284 + i, visible)?;
                s.color_index(64 + i, color)?;
            }
        }
        if reading {
            self.row_styles = rows;
            self.horizontal_margin = hm;
            self.vertical_margin = vm;
        }
        Ok(())
    }
}

impl DxfBody for Field {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbField")?;
        s.str(1, &mut self.evaluator_id)?;
        s.str(2, &mut self.code)?;
        s.list(90, &mut self.children, |s, h| s.handle(360, h))?;
        s.list(97, &mut self.objects, |s, h| s.handle(331, h))?;
        s.num(91, &mut self.evaluation_option)?;
        s.num(92, &mut self.filing_option)?;
        s.num(94, &mut self.state)?;
        s.num(95, &mut self.evaluation_status)?;
        s.num(96, &mut self.evaluation_error_code)?;
        s.str(300, &mut self.evaluation_error)?;
        s.list(93, &mut self.child_values, |s, (key, value)| {
            s.str(6, key)?;
            let mut text = String::new();
            value_block(s, value, &mut text, false)
        })?;
        let mut key = "ACFD_FIELD_VALUE".to_string();
        s.str(7, &mut key)?;
        let mut text = String::new();
        value_block(s, &mut self.value, &mut text, false)?;
        s.str(301, &mut self.value_string)?;
        s.num(98, &mut self.value_string_length)
    }
}

/// A `300 <name>` / `1 <name>_BEGIN` group opener and its `309` closer.
fn open<S: DxfIo>(s: &mut S, kind: i16, name: &str, begin: &str) -> Result<()> {
    let mut n = name.to_string();
    s.str(kind, &mut n)?;
    let mut b = begin.to_string();
    s.str(1, &mut b)
}

fn close<S: DxfIo>(s: &mut S, end: &str) -> Result<()> {
    let mut e = end.to_string();
    s.str(309, &mut e)
}

fn content_format<S: DxfIo>(s: &mut S, f: &mut ContentFormat) -> Result<()> {
    open(s, 300, "CONTENTFORMAT", "CONTENTFORMAT_BEGIN")?;
    s.num(90, &mut f.property_override_flags)?;
    s.num(91, &mut f.property_flags)?;
    s.num(92, &mut f.value_data_type)?;
    s.num(93, &mut f.value_unit_type)?;
    s.str(300, &mut f.value_format)?;
    s.num(40, &mut f.rotation)?;
    s.num(140, &mut f.block_scale)?;
    s.num(94, &mut f.alignment)?;
    s.cm_color(62, 420, &mut f.color)?;
    s.handle(340, &mut f.text_style)?;
    s.num(144, &mut f.text_height)?;
    close(s, "CONTENTFORMAT_END")
}

fn border<S: DxfIo>(s: &mut S, b: &mut Border) -> Result<()> {
    s.num(95, &mut b.edge_flags)?;
    open(s, 302, "GRIDFORMAT", "GRIDFORMAT_BEGIN")?;
    s.num(90, &mut b.property_override_flags)?;
    s.num(91, &mut b.border_type)?;
    s.cm_color(62, 420, &mut b.color)?;
    s.num(92, &mut b.lineweight)?;
    s.handle(340, &mut b.linetype)?;
    s.num(93, &mut b.invisible)?;
    s.num(40, &mut b.double_line_spacing)?;
    close(s, "GRIDFORMAT_END")
}

fn cell_style_data<S: DxfIo>(s: &mut S, d: &mut CellStyleData) -> Result<()> {
    s.num(91, &mut d.property_override_flags)?;
    s.num(92, &mut d.merge_flags)?;
    s.cm_color(62, 420, &mut d.background_color)?;
    s.num(93, &mut d.content_layout)?;
    content_format(s, &mut d.content_format)?;
    s.num(171, &mut d.margin_override_flags)?;
    if d.margin_override_flags & 1 != 0 {
        open(s, 301, "MARGIN", "CELLMARGIN_BEGIN")?;
        for m in &mut d.margins {
            s.num(40, m)?;
        }
        close(s, "CELLMARGIN_END")?;
    }
    s.list(94, &mut d.borders, border)
}

/// One cell style as a `TABLEFORMAT` group followed by its identity.
fn named_cell_style<S: DxfIo>(s: &mut S, n: &mut NamedCellStyle) -> Result<()> {
    open(s, 300, "CELLSTYLE", "TABLEFORMAT_BEGIN")?;
    s.num(90, &mut n.style.style_type)?;
    let mut has = n.style.data.is_some() as i16;
    s.num(170, &mut has)?;
    if has != 0 {
        cell_style_data(s, n.style.data.get_or_insert_with(Default::default))?;
    } else {
        n.style.data = None;
    }
    close(s, "TABLEFORMAT_END")?;
    let mut b = "CELLSTYLE_BEGIN".to_string();
    s.str(1, &mut b)?;
    s.num(90, &mut n.id)?;
    s.num(91, &mut n.class)?;
    s.str(300, &mut n.name)?;
    close(s, "CELLSTYLE_END")
}

impl DxfBody for CellStyleMap {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbCellStyleMap")?;
        s.list(90, &mut self.styles, named_cell_style)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dxf::io::{DxfReader, NoNames};
    use crate::dxf::tags::{Tag, Value as TagValue};

    /// Of two text cells, only the second has a field: the first does not
    /// take it.
    #[test]
    fn a_cell_without_a_field_does_not_take_the_next_ones() {
        let cell = |text: &str| {
            vec![
                Tag::new(171, TagValue::Short(1)),
                Tag::new(172, TagValue::Short(0)),
                Tag::new(173, TagValue::Short(0)),
                Tag::new(174, TagValue::Short(0)),
                Tag::new(175, TagValue::Long(1)),
                Tag::new(176, TagValue::Long(1)),
                Tag::new(177, TagValue::Short(0)),
                Tag::new(178, TagValue::Short(0)),
                Tag::new(145, TagValue::Real(0.0)),
                Tag::str(1, text),
            ]
        };
        let mut tags = cell("plain");
        tags.extend(cell("linked"));
        tags.push(Tag::new(344, TagValue::Handle(0x2A)));
        let mut r = DxfReader::new(&tags, Version::R2004, &NoNames);
        let (mut a, mut b) = (GridCell::default(), GridCell::default());
        grid_cell(&mut r, &mut a).unwrap();
        grid_cell(&mut r, &mut b).unwrap();
        assert_eq!((a.text.as_str(), a.handle.value), ("plain", 0));
        assert_eq!((b.text.as_str(), b.handle.value), ("linked", 0x2A));
    }
}
