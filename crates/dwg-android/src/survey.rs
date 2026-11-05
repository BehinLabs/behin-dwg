//! Where the drawing sits on the Earth, for the survey tools: its
//! geolocation and units ([`Drawing::geo_info`]), and a [`Georef`] that turns
//! drawing points into grid coordinates and longitude / latitude (see
//! `dwg_render::survey`).

use std::sync::Arc;

use dwg_render::survey as sv;

use crate::{Drawing, DwgError, Point};

/// What the drawing says about its place and units.
#[derive(uniffi::Record)]
pub struct GeoInfo {
    /// The GEODATA's coordinate type ("projected grid", "geographic", "local
    /// grid", "unknown"); empty without one.
    pub kind: String,
    /// The coordinate system as the drawing writes it (a name, WKT or XML).
    pub cs_text: String,
    /// That system as `EPSG:n` (or a PROJ string) when it is recognised.
    pub crs: Option<String>,
    /// The header's `INSUNITS` (0: unitless).
    pub insunits: i64,
    /// Its short name ("m", "US ft"); empty when unitless.
    pub unit_name: String,
    /// Metres per drawing unit, when `INSUNITS` says.
    pub unit_metres: Option<f64>,
}

/// How the user places the drawing (all optional).
#[derive(uniffi::Record)]
pub struct GeorefSettings {
    /// The coordinate system the user chose (EPSG code, Autodesk name, PROJ
    /// string). `None`: the drawing's own.
    pub crs: Option<String>,
    /// Metres per drawing unit. `None`: the drawing's `INSUNITS`.
    pub unit_metres: Option<f64>,
    /// Ground → grid combined scale factor (1: none) about `ground_base`.
    pub ground_factor: f64,
    pub ground_base: Point,
}

/// A GPS position placed on the drawing ([`Georef::locate`]).
#[derive(Clone, Copy, Debug, PartialEq, uniffi::Record)]
pub struct Located {
    pub x: f64,
    pub y: f64,
    /// The direction of true north: radians counter-clockwise from the
    /// drawing's +X.
    pub north: f64,
    /// Drawing units per metre on the ground there.
    pub units_per_metre: f64,
}

/// A drawing placed on the Earth.
#[derive(uniffi::Object)]
pub struct Georef(pub(crate) sv::Georef);

#[uniffi::export]
impl Georef {
    /// Whether longitude / latitude are known.
    pub fn has_crs(&self) -> bool {
        self.0.has_crs()
    }

    /// The grid's coordinate system (`EPSG:32639`, or a PROJ string).
    pub fn crs(&self) -> Option<String> {
        self.0.crs().map(str::to_string)
    }

    /// Whether grid coordinates are the drawing's own.
    pub fn is_identity(&self) -> bool {
        self.0.is_identity()
    }

    /// Grid coordinates of a drawing point.
    pub fn grid(&self, x: f64, y: f64) -> Point {
        let [x, y] = self.0.grid([x, y]);
        Point { x, y }
    }

    /// Grid units per drawing unit, for a height.
    pub fn grid_scale(&self) -> f64 {
        self.0.grid_scale()
    }

    /// Metres per grid unit when grid coordinates are in the system's units;
    /// `None` when they are in the drawing's.
    pub fn grid_unit_metres(&self) -> Option<f64> {
        self.0.grid_unit_metres()
    }

    /// Longitude (x) and latitude (y), WGS 84 degrees, of a drawing point.
    pub fn lon_lat(&self, x: f64, y: f64) -> Option<Point> {
        self.0.lon_lat([x, y]).map(|[x, y]| Point { x, y })
    }

    /// The drawing point at a longitude / latitude (WGS 84 degrees).
    pub fn drawing_at(&self, lon: f64, lat: f64) -> Option<Point> {
        self.0.drawing_at([lon, lat]).map(|[x, y]| Point { x, y })
    }

    /// A GPS position (WGS 84 degrees) on the drawing: its point, the way to
    /// true north and the drawing's scale there; `None` when the drawing is
    /// not placed. One call per fix.
    pub fn locate(&self, lon: f64, lat: f64) -> Option<Located> {
        self.0.locate([lon, lat]).map(|l| Located {
            x: l.p[0],
            y: l.p[1],
            north: l.north,
            units_per_metre: l.units_per_metre,
        })
    }
}

/// A coordinate system `proj4rs` knows, from an EPSG code, an Autodesk name
/// (`UTM84-39N`), WKT or a PROJ string; `None` when it is not recognised.
#[uniffi::export]
pub fn resolve_crs(text: String) -> Option<String> {
    sv::resolve_crs(&text)
}

#[uniffi::export]
impl Drawing {
    /// The drawing's geolocation and units. Walks the objects once: call it
    /// when a drawing opens, not per frame.
    pub fn geo_info(&self) -> GeoInfo {
        let d = &self.doc.drawing;
        let units = sv::insunits(d);
        let location = sv::geolocation(d);
        GeoInfo {
            kind: location
                .as_ref()
                .map_or(String::new(), |l| l.kind.name().to_string()),
            cs_text: location
                .as_ref()
                .map_or(String::new(), |l| l.cs_text.clone()),
            crs: location.and_then(|l| l.crs),
            insunits: units,
            unit_name: sv::unit_name(units).to_string(),
            unit_metres: sv::unit_metres(units),
        }
    }

    /// Places the drawing: its geolocation (if any) with the user's choices
    /// over it. Errors say what is wrong (an unknown system, a bad factor).
    pub fn georef(&self, settings: GeorefSettings) -> Result<Arc<Georef>, DwgError> {
        let d = &self.doc.drawing;
        let ground = (settings.ground_factor != 1.0).then_some(sv::GroundScale {
            base: [settings.ground_base.x, settings.ground_base.y],
            factor: settings.ground_factor,
        });
        let options = sv::GeorefOptions {
            crs: settings.crs.filter(|c| !c.trim().is_empty()),
            unit_metres: settings
                .unit_metres
                .or_else(|| sv::unit_metres(sv::insunits(d))),
            ground,
            location: sv::geolocation(d),
        };
        sv::Georef::new(&options)
            .map(|g| Arc::new(Georef(g)))
            // The Kotlin side logs and shows the message.
            .map_err(DwgError::Open)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locate_matches_drawing_at() {
        let g = Georef(
            sv::Georef::new(&sv::GeorefOptions {
                crs: Some("32639".into()),
                unit_metres: Some(1.0),
                ..Default::default()
            })
            .unwrap(),
        );
        let l = g.locate(51.0, 35.5).unwrap();
        let p = g.drawing_at(51.0, 35.5).unwrap();
        assert_eq!((l.x, l.y), (p.x, p.y));
        assert!((l.north - std::f64::consts::FRAC_PI_2).abs() < 1e-7);
        assert!(g.locate(51.0, 95.0).is_none());
    }
}
