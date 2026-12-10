//! Survey points for the app: attributes of a tapped point or block, search
//! by number, code or text, and the CSV export (see `behin_dwg_render::points`).

use behin_dwg_render::points::{self as pt, ColumnOrder, CsvOptions, SurveyPoint};

use std::sync::Arc;

use crate::survey::Georef;
use crate::{Drawing, DwgError, EntityField};

/// A survey point as the app lists it.
#[derive(Debug, Clone, uniffi::Record)]
pub struct PointInfo {
    pub handle: u64,
    pub x: f64,
    pub y: f64,
    pub z: Option<f64>,
    pub number: String,
    pub code: String,
    pub description: String,
    pub block: String,
    pub layer: String,
}

impl From<&SurveyPoint> for PointInfo {
    fn from(p: &SurveyPoint) -> Self {
        PointInfo {
            handle: p.handle,
            x: p.x,
            y: p.y,
            z: p.z,
            number: p.number.clone(),
            code: p.code.clone(),
            description: p.description.clone(),
            block: p.block.clone(),
            layer: p.layer.clone(),
        }
    }
}

/// The columns of a point file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PointColumns {
    Pnezd,
    Penzd,
    Full,
}

/// How the CSV is written (the app's coordinate settings).
#[derive(Debug, Clone, uniffi::Record)]
pub struct PointCsvOptions {
    pub columns: PointColumns,
    /// One character; a longer string uses its first.
    pub delimiter: String,
    pub decimals: u32,
    /// Display units per drawing unit.
    pub scale: f64,
    pub header: bool,
}

/// Which points the export takes.
#[derive(Debug, Clone, uniffi::Enum)]
pub enum PointScope {
    /// Every point of the layout.
    All,
    /// Those on layers that are shown.
    VisibleLayers,
    /// Exactly these entities (those that are points).
    Selection { handles: Vec<u64> },
}

fn options(o: &PointCsvOptions) -> CsvOptions {
    CsvOptions {
        order: match o.columns {
            PointColumns::Pnezd => ColumnOrder::Pnezd,
            PointColumns::Penzd => ColumnOrder::Penzd,
            PointColumns::Full => ColumnOrder::Full,
        },
        delimiter: o.delimiter.chars().next().unwrap_or(','),
        decimals: o.decimals.min(12) as usize,
        scale: if o.scale.is_finite() && o.scale > 0.0 {
            o.scale
        } else {
            1.0
        },
        header: o.header,
    }
}

impl Drawing {
    fn scoped_points(&self, layout: u32, scope: &PointScope) -> Vec<SurveyPoint> {
        let all = pt::survey_points(&self.doc, layout as usize);
        match scope {
            PointScope::All => all,
            PointScope::VisibleLayers => {
                let shown = self.layer_shown_all();
                all.into_iter()
                    .filter(|p| {
                        p.layer_index
                            .is_none_or(|i| shown.get(i).copied().unwrap_or(true))
                    })
                    .collect()
            }
            PointScope::Selection { handles } => {
                let want: std::collections::HashSet<u64> = handles.iter().copied().collect();
                all.into_iter()
                    .filter(|p| want.contains(&p.handle))
                    .collect()
            }
        }
    }
}

#[uniffi::export]
impl Drawing {
    /// How many survey points `layout` holds (to show or hide the tools).
    pub fn point_count(&self, layout: u32) -> u32 {
        pt::survey_points(&self.doc, layout as usize).len() as u32
    }

    /// The survey point `handle` is (a POINT, or a block with attributes).
    pub fn point_info(&self, handle: u64) -> Option<PointInfo> {
        pt::point_of(&self.doc, handle)
            .as_ref()
            .map(PointInfo::from)
    }

    /// A point's attributes as rows (tag, value), for the details sheet.
    pub fn point_attributes(&self, handle: u64) -> Vec<EntityField> {
        pt::point_of(&self.doc, handle)
            .map(|p| {
                p.attributes
                    .into_iter()
                    .map(|(key, value)| EntityField { key, value })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The points matching `query` (number, code, description, block or any
    /// attribute), at most `limit`, those whose number is exactly `query`
    /// first.
    pub fn search_points(&self, layout: u32, query: String, limit: u32) -> Vec<PointInfo> {
        let q = query.trim().to_lowercase();
        let mut hits: Vec<SurveyPoint> = pt::survey_points(&self.doc, layout as usize)
            .into_iter()
            .filter(|p| pt::matches(p, &query))
            .collect();
        hits.sort_by_key(|p| p.number.to_lowercase() != q);
        hits.truncate(limit as usize);
        hits.iter().map(PointInfo::from).collect()
    }

    /// The CSV text of the points in `scope` (see `behin_dwg_render::points`):
    /// on `georef`'s grid when it places the drawing (then `options_.scale`
    /// is display units per grid unit), else in drawing coordinates.
    pub fn points_csv(
        &self,
        layout: u32,
        scope: PointScope,
        options_: PointCsvOptions,
        georef: Option<Arc<Georef>>,
    ) -> Result<String, DwgError> {
        let pts = self.scoped_points(layout, &scope);
        if pts.is_empty() {
            return Err(DwgError::Empty);
        }
        Ok(pt::points_csv_on(
            &pts,
            &options(&options_),
            georef.as_deref().map(|g| &g.0),
        ))
    }

    /// How many points `points_csv` would write.
    pub fn points_in_scope(&self, layout: u32, scope: PointScope) -> u32 {
        self.scoped_points(layout, &scope).len() as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_are_sanitised() {
        let o = options(&PointCsvOptions {
            columns: PointColumns::Penzd,
            delimiter: String::new(),
            decimals: 99,
            scale: f64::NAN,
            header: true,
        });
        assert_eq!((o.delimiter, o.decimals, o.scale), (',', 12, 1.0));
        assert_eq!(o.order, ColumnOrder::Penzd);
    }

    fn two_points() -> std::sync::Arc<Drawing> {
        crate::tests::cube_with(
            "0\nPOINT\n5\n400\n8\n0\n10\n10\n20\n20\n30\n5\n\
             0\nPOINT\n5\n401\n8\n0\n10\n30\n20\n40\n30\n0\n",
        )
    }

    fn csv_options(scale: f64) -> PointCsvOptions {
        PointCsvOptions {
            columns: PointColumns::Pnezd,
            delimiter: ";".into(),
            decimals: 1,
            scale,
            header: false,
        }
    }

    #[test]
    fn export_scopes_pick_the_points() {
        let d = two_points();
        assert_eq!(d.point_count(0), 2);
        assert_eq!(d.points_in_scope(0, PointScope::All), 2);
        assert_eq!(d.points_in_scope(0, PointScope::VisibleLayers), 2);
        let only = PointScope::Selection {
            handles: vec![0x401, 0x100],
        };
        assert_eq!(d.points_in_scope(0, only.clone()), 1);
        // The bare fixture has no LAYER table: its points are on layer 0, which
        // the reader creates (as AutoCAD does), and a bare POINT is described by
        // its layer.
        assert_eq!(
            d.points_csv(0, only, csv_options(1.0), None).unwrap(),
            "1;40.0;30.0;;0\n"
        );
        // A selection that is no point exports nothing, which is an error to show.
        assert!(
            d.points_csv(
                0,
                PointScope::Selection {
                    handles: vec![0x100]
                },
                csv_options(1.0),
                None
            )
            .is_err()
        );
    }

    #[test]
    fn export_scales_to_the_display_unit() {
        let csv = two_points()
            .points_csv(0, PointScope::All, csv_options(2.0), None)
            .unwrap();
        // The bare fixture has no LAYER table: its points are on layer 0, which
        // the reader creates (as AutoCAD does), and a bare POINT is described by
        // its layer.
        assert_eq!(csv, "1;40.0;20.0;10.0;0\n2;80.0;60.0;;0\n");
    }

    #[test]
    fn export_on_a_placed_drawing_writes_the_grid() {
        // Drawing units are millimetres on UTM: the file has grid metres.
        let d = two_points();
        let g = d
            .georef(crate::survey::GeorefSettings {
                crs: Some("32639".into()),
                unit_metres: Some(0.001),
                ground_base: crate::Point { x: 0.0, y: 0.0 },
                ground_factor: 1.0,
            })
            .unwrap();
        let mut fine = csv_options(1.0);
        fine.decimals = 3;
        let csv = d.points_csv(0, PointScope::All, fine, Some(g)).unwrap();
        // The bare fixture has no LAYER table: its points are on layer 0, which
        // the reader creates (as AutoCAD does), and a bare POINT is described by
        // its layer.
        assert_eq!(csv, "1;0.020;0.010;0.005;0\n2;0.040;0.030;;0\n");
    }

    #[test]
    fn search_finds_nothing_in_bare_points_and_info_reads_one() {
        let d = two_points();
        assert!(d.search_points(0, "nothing".into(), 10).is_empty());
        assert_eq!(d.point_info(0x400).map(|p| p.z), Some(Some(5.0)));
        assert!(d.point_info(0x100).is_none());
    }
}
