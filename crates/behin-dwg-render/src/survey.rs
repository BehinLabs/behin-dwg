//! Survey geodesy: where a drawing sits on the Earth.
//!
//! A drawing's coordinates become grid coordinates (a projected coordinate
//! system's eastings and northings) and longitude / latitude in three steps,
//! each optional:
//!
//! 1. a ground → grid scale about a base point (a combined scale factor the
//!    surveyor enters: the drawing is at ground distances);
//! 2. the drawing's geolocation (GEODATA): a design point placed at a
//!    reference point, turned so the drawing's north is the grid's, and scaled
//!    from drawing units to metres; without one, drawing units are scaled to
//!    the system's units;
//! 3. the coordinate system (`proj4rs`) to WGS 84.
//!
//! [`resolve_crs`] turns what drawings and users write (EPSG codes, WKT,
//! Autodesk's XML and names such as `UTM84-39N`) into a system `proj4rs` knows.

use behin_dwg::Drawing;
use behin_dwg::objects::ObjectData;
use behin_dwg::objects::nonentities::GeoData;
use proj4rs::proj::Proj;

/// What a drawing's GEODATA says its coordinates are (`coordinate_type`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeoKind {
    /// 0: not said.
    Unknown,
    /// 1: a local grid with no coordinate system.
    LocalGrid,
    /// 2: the reference point is in the coordinate system's grid.
    ProjectedGrid,
    /// 3: the reference point is longitude / latitude (degrees).
    Geographic,
}

impl GeoKind {
    fn from_code(c: i16) -> GeoKind {
        match c {
            1 => GeoKind::LocalGrid,
            2 => GeoKind::ProjectedGrid,
            3 => GeoKind::Geographic,
            _ => GeoKind::Unknown,
        }
    }

    /// A short lowercase name, for display.
    pub fn name(self) -> &'static str {
        match self {
            GeoKind::Unknown => "unknown",
            GeoKind::LocalGrid => "local grid",
            GeoKind::ProjectedGrid => "projected grid",
            GeoKind::Geographic => "geographic",
        }
    }
}

/// A drawing's geolocation, from its GEODATA object.
#[derive(Debug, Clone, PartialEq)]
pub struct GeoLocation {
    /// What `reference` is: a local grid, a projected grid or longitude / latitude.
    pub kind: GeoKind,
    /// The coordinate system as written (a name, WKT or Autodesk's XML).
    pub cs_text: String,
    /// [`resolve_crs`] of `cs_text`.
    pub crs: Option<String>,
    /// A point of the drawing (drawing units)…
    pub design: [f64; 2],
    /// …and where it is: grid coordinates, or longitude / latitude in degrees
    /// for [`GeoKind::Geographic`].
    pub reference: [f64; 2],
    /// The drawing's north (a direction in drawing coordinates).
    pub north: [f64; 2],
    /// Metres per drawing unit.
    pub unit_scale: f64,
}

impl GeoLocation {
    /// Reads the location from a GEODATA object: the north direction, the unit scale (metres per
    /// drawing unit) and the coordinate system.
    pub fn from_geodata(g: &GeoData) -> GeoLocation {
        let north = if g.object_version >= 2 {
            [g.north_direction.x, g.north_direction.y]
        } else {
            // AutoCAD 2009 kept an angle from the X axis.
            let a = g.north_direction.x;
            [a.cos(), a.sin()]
        };
        let unit_scale = if g.horizontal_unit_scale.is_finite() && g.horizontal_unit_scale > 0.0 {
            g.horizontal_unit_scale
        } else {
            unit_metres(i64::from(g.horizontal_units)).unwrap_or(1.0)
        };
        let cs_text = g.coordinate_system.trim().to_string();
        GeoLocation {
            kind: GeoKind::from_code(g.coordinate_type),
            crs: resolve_crs(&cs_text),
            cs_text,
            design: [g.design_point.x, g.design_point.y],
            reference: [g.reference_point.x, g.reference_point.y],
            north,
            unit_scale,
        }
    }

    /// The angle (radians, counter-clockwise) that turns the drawing's north
    /// onto +Y.
    fn rotation(&self) -> f64 {
        let [x, y] = self.north;
        if x == 0.0 && y == 0.0 || !x.is_finite() || !y.is_finite() {
            0.0
        } else {
            x.atan2(y)
        }
    }
}

/// The geolocation of the drawing's model space, if it has one.
pub fn geolocation(d: &Drawing) -> Option<GeoLocation> {
    d.objects.iter().find_map(|o| match &o.data {
        ObjectData::GeoData(g) => Some(GeoLocation::from_geodata(g)),
        _ => None,
    })
}

/// The header's `INSUNITS` (0: unitless).
pub fn insunits(d: &Drawing) -> i64 {
    d.header.int("INSUNITS").unwrap_or(0)
}

/// Metres per unit of an `INSUNITS` code; `None` for unitless and unknown.
pub fn unit_metres(code: i64) -> Option<f64> {
    const US_FT: f64 = 1200.0 / 3937.0;
    Some(match code {
        1 => 0.0254,
        2 => 0.3048,
        3 => 1609.344,
        4 => 0.001,
        5 => 0.01,
        6 => 1.0,
        7 => 1000.0,
        8 => 0.0254e-6,
        9 => 0.0254e-3,
        10 => 0.9144,
        11 => 1e-10,
        12 => 1e-9,
        13 => 1e-6,
        14 => 0.1,
        15 => 10.0,
        16 => 100.0,
        17 => 1e9,
        18 => 149_597_870_700.0,
        19 => 9_460_730_472_580_800.0,
        20 => 3.085_677_581_491_367e16,
        21 => US_FT,
        22 => US_FT / 12.0,
        23 => US_FT * 3.0,
        24 => US_FT * 5280.0,
        _ => return None,
    })
}

/// A short name for an `INSUNITS` code.
pub fn unit_name(code: i64) -> &'static str {
    match code {
        1 => "in",
        2 => "ft",
        3 => "mi",
        4 => "mm",
        5 => "cm",
        6 => "m",
        7 => "km",
        8 => "µin",
        9 => "mil",
        10 => "yd",
        11 => "Å",
        12 => "nm",
        13 => "µm",
        14 => "dm",
        15 => "dam",
        16 => "hm",
        17 => "Gm",
        18 => "AU",
        19 => "ly",
        20 => "pc",
        21 => "US ft",
        22 => "US in",
        23 => "US yd",
        24 => "US mi",
        _ => "",
    }
}

/// A coordinate system `proj4rs` knows, as `EPSG:n` or a PROJ string, from
/// what a drawing or a user wrote; `None` if none is recognised.
pub fn resolve_crs(text: &str) -> Option<String> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    let found = if t.starts_with('+') {
        Some(t.to_string())
    } else if let Some(code) = epsg_code(t) {
        Some(format!("EPSG:{code}"))
    } else if t.contains('<') || t.contains('[') {
        embedded_epsg(t)
            .or_else(|| embedded_name(t).and_then(|n| autodesk_name(&n)))
            .map(|c| format!("EPSG:{c}"))
    } else {
        autodesk_name(t).map(|c| format!("EPSG:{c}"))
    };
    found.filter(|s| crate::geojson::parse_crs(s).is_ok())
}

/// Transforms a point between two coordinate systems (names [`resolve_crs`]
/// understands). The axes are each system's own: easting, northing for a
/// projected system; longitude, latitude (degrees) for a geographic one.
/// `None` when a system is unknown or the point does not transform.
pub fn transform_point(crs_from: &str, crs_to: &str, x: f64, y: f64) -> Option<[f64; 2]> {
    let src = crate::geojson::parse_crs(&resolve_crs(crs_from)?).ok()?;
    let dst = crate::geojson::parse_crs(&resolve_crs(crs_to)?).ok()?;
    let mut q = if src.is_latlong() {
        (x.to_radians(), y.to_radians())
    } else {
        (x, y)
    };
    proj4rs::transform::transform(&src, &dst, &mut q).ok()?;
    let out = if dst.is_latlong() {
        [q.0.to_degrees(), q.1.to_degrees()]
    } else {
        [q.0, q.1]
    };
    // A geographic target's latitude must be one: beyond the poles the
    // inverse projection still yields numbers (as `drawing_at` rejects).
    (out[0].is_finite() && out[1].is_finite() && (!dst.is_latlong() || out[1].abs() <= 90.0))
        .then_some(out)
}

/// Whether a coordinate system (a name [`resolve_crs`] understands) is
/// geographic: its axes are longitude / latitude, not easting / northing.
/// `None` when it is not recognised.
pub fn crs_geographic(crs: &str) -> Option<bool> {
    Some(
        crate::geojson::parse_crs(&resolve_crs(crs)?)
            .ok()?
            .is_latlong(),
    )
}

/// `32639` or `EPSG:32639` (any case).
fn epsg_code(t: &str) -> Option<u32> {
    let digits = match t.split_once(':') {
        Some((a, b)) if a.trim().eq_ignore_ascii_case("EPSG") => b.trim(),
        Some(_) => return None,
        None => t,
    };
    (!digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()))
        .then(|| digits.parse().ok())
        .flatten()
}

/// The EPSG code of the outermost system in WKT (its own `AUTHORITY` or
/// `ID`, not one of a system nested in it) or in Autodesk's XML (an `Alias`
/// of type `CoordinateSystem` in the EPSG namespace).
fn embedded_epsg(t: &str) -> Option<u32> {
    if let Some(code) = wkt_outer_epsg(t) {
        return Some(code);
    }
    let mut rest = t;
    while let Some(i) = rest.find("<Alias") {
        rest = &rest[i + 6..];
        let end = rest.find("</Alias>").unwrap_or(rest.len());
        let alias = &rest[..end];
        let head = &alias[..alias.find('>').unwrap_or(alias.len())];
        if head.contains("type=\"CoordinateSystem\"")
            && alias.to_ascii_uppercase().contains("EPSG")
            && let Some(code) = attribute(head, "id").and_then(|v| v.parse().ok())
        {
            return Some(code);
        }
    }
    None
}

/// The EPSG code given by the outermost WKT node itself: an `AUTHORITY` or
/// `ID` one bracket deep. A projected system without one gives `None`, not
/// the code of the geographic system inside it (that would place grid
/// metres as degrees).
fn wkt_outer_epsg(t: &str) -> Option<u32> {
    let bytes = t.as_bytes();
    let mut depth = 0usize;
    let mut quoted = false;
    let mut word_start = None;
    for (i, &b) in bytes.iter().enumerate() {
        if quoted {
            // `""` is a quote inside a WKT string: it toggles twice.
            quoted = b != b'"';
            continue;
        }
        match b {
            b'"' => quoted = true,
            b'[' | b'(' => {
                if depth == 1
                    && let Some(w) = word_start
                    && let Some(code) = epsg_node(&t[w..i], &t[i + 1..])
                {
                    return Some(code);
                }
                depth += 1;
            }
            b']' | b')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        word_start = match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'_' => word_start.or(Some(i)),
            _ => None,
        };
    }
    None
}

/// `AUTHORITY["EPSG","32639"` or `ID["EPSG",32639`: the code, given the
/// node's keyword and what follows its opening bracket.
fn epsg_node(keyword: &str, args: &str) -> Option<u32> {
    if !(keyword.eq_ignore_ascii_case("AUTHORITY") || keyword.eq_ignore_ascii_case("ID")) {
        return None;
    }
    let (name, rest) = args.split_once(',')?;
    if !name.trim().trim_matches('"').eq_ignore_ascii_case("EPSG") {
        return None;
    }
    let digits: String = rest
        .trim_start()
        .trim_start_matches('"')
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// The system's name in Autodesk's XML (`<ProjectedCoordinateSystem
/// id="UTM84-39N">`) or in WKT (`PROJCS["WGS 84 / UTM zone 39N"`).
fn embedded_name(t: &str) -> Option<String> {
    for tag in ["<ProjectedCoordinateSystem", "<GeographicCoordinateSystem"] {
        if let Some(i) = t.find(tag) {
            let head = &t[i..];
            let head = &head[..head.find('>').unwrap_or(head.len())];
            if let Some(v) = attribute(head, "id") {
                return Some(v.to_string());
            }
        }
    }
    for key in ["PROJCS[\"", "PROJCRS[\"", "GEOGCS[\"", "GEOGCRS[\""] {
        if let Some(i) = t.find(key) {
            let rest = &t[i + key.len()..];
            return rest.find('"').map(|e| rest[..e].to_string());
        }
    }
    None
}

fn attribute<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("{name}=\"");
    let i = head.find(&key)? + key.len();
    let rest = &head[i..];
    rest.find('"').map(|e| &rest[..e])
}

/// EPSG codes of the Autodesk (CS-MAP) and WKT names surveyors meet most.
fn autodesk_name(name: &str) -> Option<u32> {
    let n = name.trim().to_ascii_uppercase();
    let fixed = match n.as_str() {
        "LL84" | "LL-WGS84" | "WGS84" | "WGS 84" => Some(4326),
        "LL83" | "NAD83" => Some(4269),
        "LL-ETRS89" | "ETRS89.LL" | "ETRS89" => Some(4258),
        "WGS84.PSEUDOMERCATOR" | "PSEUDO-MERCATOR" | "WEBMERCATOR" | "WGS 84 / PSEUDO-MERCATOR" => {
            Some(3857)
        }
        _ => None,
    };
    if fixed.is_some() {
        return fixed;
    }
    let zone_of = |s: &str| -> Option<(u32, Option<bool>)> {
        let s = s.trim();
        let (digits, hemi) = match s.chars().last()? {
            'N' => (&s[..s.len() - 1], Some(true)),
            'S' => (&s[..s.len() - 1], Some(false)),
            _ => (s, None),
        };
        let z: u32 = digits.trim().parse().ok()?;
        (1..=60).contains(&z).then_some((z, hemi))
    };
    if let Some(rest) = n
        .strip_prefix("UTM84-")
        .or_else(|| n.strip_prefix("WGS 84 / UTM ZONE "))
    {
        let (z, hemi) = zone_of(rest)?;
        return Some(if hemi == Some(false) { 32700 } else { 32600 } + z);
    }
    if let Some(rest) = n
        .strip_prefix("UTM83-")
        .or_else(|| n.strip_prefix("NAD83 / UTM ZONE "))
    {
        let (z, hemi) = zone_of(rest)?;
        return (z <= 23 && hemi != Some(false)).then_some(26900 + z);
    }
    if let Some(rest) = n
        .strip_prefix("UTM27-")
        .or_else(|| n.strip_prefix("NAD27 / UTM ZONE "))
    {
        let (z, hemi) = zone_of(rest)?;
        return (z <= 22 && hemi != Some(false)).then_some(26700 + z);
    }
    if let Some(rest) = n
        .strip_prefix("ETRS89.UTM-")
        .or_else(|| n.strip_prefix("ETRS89-UTM"))
        .or_else(|| n.strip_prefix("ETRS89 / UTM ZONE "))
    {
        let (z, hemi) = zone_of(rest)?;
        return ((28..=38).contains(&z) && hemi != Some(false)).then_some(25800 + z);
    }
    None
}

/// A combined (ground → grid) scale factor about a base point (drawing
/// coordinates): grid = base + (p − base) × factor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GroundScale {
    /// The base point, in drawing coordinates.
    pub base: [f64; 2],
    /// The factor applied to the distance from the base point; above zero.
    pub factor: f64,
}

/// What places a drawing: each part optional (see the module's steps).
#[derive(Debug, Clone, Default)]
pub struct GeorefOptions {
    /// The coordinate system (anything [`resolve_crs`] takes). `None`: the
    /// geolocation's own, if any.
    pub crs: Option<String>,
    /// Metres per drawing unit, where no geolocation says (from `INSUNITS`
    /// or the user). `None`: drawing units are the system's units.
    pub unit_metres: Option<f64>,
    /// The scale about a base point that turns ground distances into grid ones.
    pub ground: Option<GroundScale>,
    /// The drawing's own geolocation (from its GEODATA), if any.
    pub location: Option<GeoLocation>,
}

/// Drawing units → grid: a design point placed at a reference point, turned
/// and scaled.
#[derive(Debug, Clone, Copy)]
struct Frame {
    design: [f64; 2],
    reference: [f64; 2],
    cos: f64,
    sin: f64,
    scale: f64,
}

impl Frame {
    fn forward(&self, p: [f64; 2]) -> [f64; 2] {
        let dx = (p[0] - self.design[0]) * self.scale;
        let dy = (p[1] - self.design[1]) * self.scale;
        [
            self.reference[0] + dx * self.cos - dy * self.sin,
            self.reference[1] + dx * self.sin + dy * self.cos,
        ]
    }

    fn inverse(&self, g: [f64; 2]) -> [f64; 2] {
        let dx = g[0] - self.reference[0];
        let dy = g[1] - self.reference[1];
        [
            self.design[0] + (dx * self.cos + dy * self.sin) / self.scale,
            self.design[1] + (-dx * self.sin + dy * self.cos) / self.scale,
        ]
    }
}

/// A drawing placed on the Earth (see the module's steps).
pub struct Georef {
    ground: Option<GroundScale>,
    frame: Option<Frame>,
    /// Ground-corrected drawing units → grid units, without a frame.
    linear: f64,
    /// The grid's system: `None` when nothing places the drawing.
    grid: Option<Proj>,
    wgs84: Proj,
    /// The grid's system as named (`EPSG:32639`), or how it was made.
    crs: Option<String>,
}

impl std::fmt::Debug for Georef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Georef")
            .field("ground", &self.ground)
            .field("frame", &self.frame)
            .field("linear", &self.linear)
            .field("crs", &self.crs)
            .finish_non_exhaustive()
    }
}

fn proj(text: &str) -> Result<Proj, String> {
    crate::geojson::parse_crs(text)
}

impl Georef {
    /// Builds the placement; `Err` with a message when the coordinate system cannot be resolved or
    /// the ground scale factor is not above zero.
    pub fn new(o: &GeorefOptions) -> Result<Georef, String> {
        let wgs84 = proj("EPSG:4326")?;
        if let Some(g) = &o.ground
            && !(g.factor.is_finite() && g.factor > 0.0)
        {
            return Err(format!(
                "the scale factor must be above zero, not {}",
                g.factor
            ));
        }
        let named = match &o.crs {
            Some(text) => Some(
                resolve_crs(text)
                    .ok_or_else(|| format!("not a known coordinate system: {text}"))?,
            ),
            None => o.location.as_ref().and_then(|l| l.crs.clone()),
        };
        let grid = named.as_deref().map(proj).transpose()?;
        let to_meter = grid
            .as_ref()
            .filter(|p| !p.is_latlong())
            .map_or(1.0, Proj::to_meter);
        let mut out = Georef {
            ground: o.ground,
            frame: None,
            linear: 1.0,
            grid,
            wgs84,
            crs: named,
        };
        let placed = o
            .location
            .as_ref()
            .filter(|l| matches!(l.kind, GeoKind::ProjectedGrid | GeoKind::Geographic));
        match placed {
            Some(l) => {
                let a = l.rotation();
                let mut frame = Frame {
                    design: l.design,
                    reference: l.reference,
                    cos: a.cos(),
                    sin: a.sin(),
                    scale: l.unit_scale / to_meter,
                };
                // A grid frame on a longitude / latitude system: its grid
                // point is a longitude and latitude, and its offsets are
                // metres, not degrees. Placed as a geographic reference is.
                let geographic = l.kind == GeoKind::Geographic
                    || out.grid.as_ref().is_some_and(Proj::is_latlong);
                if geographic {
                    let [lon, lat] = l.reference;
                    if !(lon.is_finite() && lat.is_finite() && lat.abs() <= 90.0) {
                        return Err(format!(
                            "the reference point is not a longitude / latitude: {lon}, {lat}"
                        ));
                    }
                    match out.grid.as_ref().filter(|p| !p.is_latlong()) {
                        Some(g) => {
                            let mut q = (lon.to_radians(), lat.to_radians());
                            proj4rs::transform::transform(&out.wgs84, g, &mut q).map_err(|e| {
                                format!("the reference point cannot be projected: {e}")
                            })?;
                            frame.reference = [q.0, q.1];
                        }
                        None => {
                            // No projected system: metres on a plane
                            // touching the Earth at the reference point.
                            let local = format!(
                                "+proj=aeqd +lat_0={lat} +lon_0={lon} +datum=WGS84 +units=m +no_defs"
                            );
                            out.grid = Some(proj(&local)?);
                            out.crs.get_or_insert(local);
                            frame.reference = [0.0, 0.0];
                            frame.scale = l.unit_scale;
                        }
                    }
                } else if out.grid.is_none() {
                    return Err(
                        "the drawing's coordinate system is not known: enter its EPSG code".into(),
                    );
                }
                out.frame = Some(frame);
            }
            None => {
                if out.grid.as_ref().is_some_and(|p| !p.is_latlong())
                    && let Some(m) = o.unit_metres
                {
                    out.linear = m / to_meter;
                }
            }
        }
        if !(out.linear.is_finite() && out.linear > 0.0)
            || out
                .frame
                .is_some_and(|f| !(f.scale.is_finite() && f.scale > 0.0))
        {
            return Err("the drawing's unit scale is not usable".into());
        }
        Ok(out)
    }

    /// Whether the drawing is on the Earth (longitude / latitude are known).
    pub fn has_crs(&self) -> bool {
        self.grid.is_some()
    }

    /// The grid's system (`EPSG:32639`, or a PROJ string).
    pub fn crs(&self) -> Option<&str> {
        self.crs.as_deref()
    }

    /// Whether grid coordinates are the drawing's own (nothing moves, turns or
    /// scales them).
    pub fn is_identity(&self) -> bool {
        self.ground.is_none_or(|g| g.factor == 1.0) && self.frame.is_none() && self.linear == 1.0
    }

    /// Grid units per drawing unit, for a height (the ground factor is a
    /// horizontal scale: it does not apply).
    pub fn grid_scale(&self) -> f64 {
        self.frame.map_or(self.linear, |f| f.scale)
    }

    /// Metres per grid unit, when grid coordinates are in the system's own
    /// units (a frame or a unit scale puts them there); `None` when they are
    /// the drawing's units (only a ground factor, or nothing, applies).
    pub fn grid_unit_metres(&self) -> Option<f64> {
        if self.frame.is_none() && self.linear == 1.0 {
            return None;
        }
        self.grid
            .as_ref()
            .filter(|p| !p.is_latlong())
            .map(Proj::to_meter)
    }

    /// Grid coordinates (the system's units) of a drawing point.
    pub fn grid(&self, p: [f64; 2]) -> [f64; 2] {
        let p = match self.ground {
            Some(g) => [
                g.base[0] + (p[0] - g.base[0]) * g.factor,
                g.base[1] + (p[1] - g.base[1]) * g.factor,
            ],
            None => p,
        };
        match &self.frame {
            Some(f) => f.forward(p),
            None => [p[0] * self.linear, p[1] * self.linear],
        }
    }

    /// The drawing point at grid coordinates.
    pub fn drawing(&self, g: [f64; 2]) -> [f64; 2] {
        let p = match &self.frame {
            Some(f) => f.inverse(g),
            None => [g[0] / self.linear, g[1] / self.linear],
        };
        match self.ground {
            Some(s) => [
                s.base[0] + (p[0] - s.base[0]) / s.factor,
                s.base[1] + (p[1] - s.base[1]) / s.factor,
            ],
            None => p,
        }
    }

    /// Longitude / latitude (WGS 84, degrees) of a drawing point.
    pub fn lon_lat(&self, p: [f64; 2]) -> Option<[f64; 2]> {
        let grid = self.grid.as_ref()?;
        let g = self.grid(p);
        let mut q = if grid.is_latlong() {
            (g[0].to_radians(), g[1].to_radians())
        } else {
            (g[0], g[1])
        };
        proj4rs::transform::transform(grid, &self.wgs84, &mut q).ok()?;
        let out = [q.0.to_degrees(), q.1.to_degrees()];
        (out[0].is_finite() && out[1].is_finite() && out[1].abs() <= 90.0).then_some(out)
    }

    /// The drawing point at a longitude / latitude (WGS 84, degrees).
    pub fn drawing_at(&self, ll: [f64; 2]) -> Option<[f64; 2]> {
        let grid = self.grid.as_ref()?;
        if !(ll[0].is_finite() && ll[1].is_finite() && ll[1].abs() <= 90.0) {
            return None;
        }
        let mut q = (ll[0].to_radians(), ll[1].to_radians());
        proj4rs::transform::transform(&self.wgs84, grid, &mut q).ok()?;
        let g = if grid.is_latlong() {
            [q.0.to_degrees(), q.1.to_degrees()]
        } else {
            [q.0, q.1]
        };
        let p = self.drawing(g);
        (p[0].is_finite() && p[1].is_finite()).then_some(p)
    }

    /// A WGS 84 position on the drawing: its point, the way to true north
    /// there and the drawing's scale there (see [`Located`]). Read from a
    /// short step north along the meridian, so it takes in the grid's
    /// convergence and scale, the frame's turn and the ground factor alike.
    pub fn locate(&self, ll: [f64; 2]) -> Option<Located> {
        let p = self.drawing_at(ll)?;
        let lat = ll[1].to_radians();
        // The WGS 84 meridian's radius of curvature there (metres).
        let m = WGS84_A * (1.0 - WGS84_E2) / (1.0 - WGS84_E2 * lat.sin().powi(2)).powf(1.5);
        let step = (LOCATE_STEP_M / m).to_degrees();
        // Near the north pole the step goes south instead.
        let sign = if ll[1] + step > 90.0 { -1.0 } else { 1.0 };
        let q = self.drawing_at([ll[0], ll[1] + sign * step])?;
        let d = [(q[0] - p[0]) * sign, (q[1] - p[1]) * sign];
        let len = d[0].hypot(d[1]);
        (len > 0.0 && len.is_finite()).then(|| Located {
            p,
            north: d[1].atan2(d[0]),
            units_per_metre: len / LOCATE_STEP_M,
        })
    }
}

/// A WGS 84 position placed on the drawing ([`Georef::locate`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Located {
    /// The drawing point.
    pub p: [f64; 2],
    /// The direction of true north there: radians counter-clockwise from the
    /// drawing's +X (π/2 when the drawing's +Y is true north).
    pub north: f64,
    /// Drawing units per metre on the ellipsoid there (an accuracy radius,
    /// a GPS height in drawing units).
    pub units_per_metre: f64,
}

/// WGS 84's semi-major axis (m) and first eccentricity squared.
const WGS84_A: f64 = 6_378_137.0;
const WGS84_E2: f64 = 0.006_694_379_990_14;

/// How far north [`Georef::locate`] steps to read the direction and scale (m).
const LOCATE_STEP_M: f64 = 10.0;

#[cfg(test)]
mod tests {
    use super::*;
    use behin_dwg::bits::Point3;
    use std::f64::consts::FRAC_PI_2;

    fn close(a: [f64; 2], b: [f64; 2], tol: f64) {
        assert!(
            (a[0] - b[0]).abs() <= tol && (a[1] - b[1]).abs() <= tol,
            "{a:?} != {b:?} (±{tol})"
        );
    }

    #[test]
    fn resolves_codes_names_wkt_and_xml() {
        let r = |s: &str| resolve_crs(s);
        assert_eq!(r("32639").as_deref(), Some("EPSG:32639"));
        assert_eq!(r(" epsg:32639 ").as_deref(), Some("EPSG:32639"));
        assert_eq!(r("UTM84-39N").as_deref(), Some("EPSG:32639"));
        assert_eq!(r("utm84-39s").as_deref(), Some("EPSG:32739"));
        assert_eq!(r("UTM83-17").as_deref(), Some("EPSG:26917"));
        assert_eq!(r("ETRS89.UTM-32N").as_deref(), Some("EPSG:25832"));
        assert_eq!(r("LL84").as_deref(), Some("EPSG:4326"));
        assert_eq!(r("WGS84.PseudoMercator").as_deref(), Some("EPSG:3857"));
        assert_eq!(
            r("+proj=utm +zone=39 +datum=WGS84 +units=m +no_defs").as_deref(),
            Some("+proj=utm +zone=39 +datum=WGS84 +units=m +no_defs")
        );
        let wkt = r#"PROJCS["WGS 84 / UTM zone 39N",GEOGCS["WGS 84",DATUM["WGS_1984",SPHEROID["WGS 84",6378137,298.257223563,AUTHORITY["EPSG","7030"]],AUTHORITY["EPSG","6326"]],AUTHORITY["EPSG","4326"]],PROJECTION["Transverse_Mercator"],AUTHORITY["EPSG","32639"]]"#;
        assert_eq!(r(wkt).as_deref(), Some("EPSG:32639"));
        let wkt_no_id = r#"PROJCS["WGS 84 / UTM zone 40N",GEOGCS["WGS 84"]]"#;
        assert_eq!(r(wkt_no_id).as_deref(), Some("EPSG:32640"));
        let wkt2 = r#"PROJCRS["WGS 84 / UTM zone 38N",BASEGEOGCRS["WGS 84",ID["EPSG",4326]],CONVERSION["UTM zone 38N",ID["EPSG",16038]],ID["EPSG",32638]]"#;
        assert_eq!(r(wkt2).as_deref(), Some("EPSG:32638"));
        let geog = r#"GEOGCS["WGS 84",DATUM["WGS_1984",AUTHORITY["EPSG","6326"]],AUTHORITY["EPSG","4326"]]"#;
        assert_eq!(r(geog).as_deref(), Some("EPSG:4326"));
        let xml = r#"<?xml version="1.0"?><Dictionary><ProjectedCoordinateSystem id="UTM84-38N"><Name>UTM84-38N</Name></ProjectedCoordinateSystem><Alias id="32638" type="CoordinateSystem"><ObjectId>UTM84-38N</ObjectId><Namespace>EPSG Code</Namespace></Alias></Dictionary>"#;
        assert_eq!(r(xml).as_deref(), Some("EPSG:32638"));
        let xml_no_alias =
            r#"<Dictionary><ProjectedCoordinateSystem id="UTM84-41N"/></Dictionary>"#;
        assert_eq!(r(xml_no_alias).as_deref(), Some("EPSG:32641"));
    }

    #[test]
    fn a_projected_wkt_without_its_own_authority_is_not_its_geographic_system() {
        // Only the inner GEOGCS names a code: that is not the grid's system.
        let wkt = r#"PROJCS["WGS 84 / UTM zone 39N",GEOGCS["WGS 84",DATUM["WGS_1984",SPHEROID["WGS 84",6378137,298.257223563]],AUTHORITY["EPSG","4326"]],PROJECTION["Transverse_Mercator"],PARAMETER["central_meridian",51]]"#;
        assert_eq!(resolve_crs(wkt).as_deref(), Some("EPSG:32639"));
        // A custom one with no known name: nothing, not 4326.
        let custom = r#"PROJCS["Site grid",GEOGCS["WGS 84",AUTHORITY["EPSG","4326"]],PROJECTION["Transverse_Mercator"]]"#;
        assert_eq!(resolve_crs(custom), None);
        // A quoted bracket in a name does not change the depth.
        let quoted = r#"PROJCS["Grid [v2]",GEOGCS["WGS 84",AUTHORITY["EPSG","4326"]],AUTHORITY["EPSG","32639"]]"#;
        assert_eq!(resolve_crs(quoted).as_deref(), Some("EPSG:32639"));
    }

    #[test]
    fn transform_point_roundtrips_through_a_grid() {
        let p = transform_point("EPSG:4326", "32639", 51.0, 35.5).unwrap();
        assert!(p[0] > 100_000.0 && p[0] < 900_000.0, "east {p:?}");
        assert!(p[1] > 3_000_000.0 && p[1] < 4_500_000.0, "north {p:?}");
        let back = transform_point("32639", "EPSG:4326", p[0], p[1]).unwrap();
        assert!((back[0] - 51.0).abs() < 1e-6 && (back[1] - 35.5).abs() < 1e-6);
        // The projected side takes easting / northing; the geographic one
        // longitude / latitude. An unknown system does not transform.
        assert!(transform_point("nope", "32639", 0.0, 0.0).is_none());
    }

    #[test]
    fn crs_geographic_says_which_axes() {
        assert_eq!(crs_geographic("4326"), Some(true));
        assert_eq!(crs_geographic("UTM84-39N"), Some(false));
        assert_eq!(
            crs_geographic("+proj=utm +zone=39 +datum=WGS84"),
            Some(false)
        );
        assert_eq!(crs_geographic("nope"), None);
    }

    #[test]
    fn rejects_what_it_does_not_know() {
        for s in [
            "",
            "   ",
            "MyLocalGrid",
            "UTM84-61N",
            "UTM83-17S",
            "EPSG:",
            "EPSG:99999999",
            "ABC:1234",
        ] {
            assert_eq!(resolve_crs(s), None, "{s:?}");
        }
    }

    #[test]
    fn unit_factors() {
        assert_eq!(unit_metres(6), Some(1.0));
        assert_eq!(unit_metres(4), Some(0.001));
        assert_eq!(unit_metres(2), Some(0.3048));
        assert!((unit_metres(21).unwrap() - 0.304_800_609_601_219_2).abs() < 1e-15);
        assert_eq!(unit_metres(0), None);
        assert_eq!(unit_metres(99), None);
        assert_eq!(unit_name(21), "US ft");
    }

    #[test]
    fn nothing_placed_keeps_drawing_coordinates() {
        let g = Georef::new(&GeorefOptions::default()).unwrap();
        assert!(!g.has_crs());
        assert!(g.is_identity());
        assert_eq!(g.grid([12.5, -3.0]), [12.5, -3.0]);
        assert_eq!(g.lon_lat([12.5, -3.0]), None);
    }

    #[test]
    fn utm_drawing_in_metres_and_millimetres() {
        let m = Georef::new(&GeorefOptions {
            crs: Some("32639".into()),
            unit_metres: Some(1.0),
            ..Default::default()
        })
        .unwrap();
        // Zone 39's central meridian is 51°E.
        close(m.lon_lat([500_000.0, 0.0]).unwrap(), [51.0, 0.0], 1e-9);
        let ll = m.lon_lat([538_000.0, 3_950_000.0]).unwrap();
        assert!(
            (51.0..52.0).contains(&ll[0]) && (35.0..36.0).contains(&ll[1]),
            "{ll:?}"
        );
        close(m.drawing_at(ll).unwrap(), [538_000.0, 3_950_000.0], 1e-4);

        let mm = Georef::new(&GeorefOptions {
            crs: Some("EPSG:32639".into()),
            unit_metres: Some(0.001),
            ..Default::default()
        })
        .unwrap();
        close(mm.lon_lat([500_000_000.0, 0.0]).unwrap(), [51.0, 0.0], 1e-9);
        assert!(!mm.is_identity());
    }

    #[test]
    fn ground_to_grid_scale_about_the_base_point() {
        let g = Georef::new(&GeorefOptions {
            ground: Some(GroundScale {
                base: [1000.0, 1000.0],
                factor: 0.9996,
            }),
            ..Default::default()
        })
        .unwrap();
        close(g.grid([2000.0, 1000.0]), [1999.6, 1000.0], 1e-9);
        close(g.grid([1000.0, 1000.0]), [1000.0, 1000.0], 0.0);
        close(g.drawing(g.grid([1234.5, -987.0])), [1234.5, -987.0], 1e-9);
        assert!(!g.is_identity());
        assert!(
            Georef::new(&GeorefOptions {
                ground: Some(GroundScale {
                    base: [0.0, 0.0],
                    factor: 0.0
                }),
                ..Default::default()
            })
            .is_err()
        );
    }

    fn located(
        kind: GeoKind,
        crs: Option<&str>,
        reference: [f64; 2],
        north: [f64; 2],
    ) -> GeoLocation {
        GeoLocation {
            kind,
            cs_text: crs.unwrap_or_default().into(),
            crs: crs.and_then(resolve_crs),
            design: [100.0, 200.0],
            reference,
            north,
            unit_scale: 1.0,
        }
    }

    #[test]
    fn projected_frame_places_and_turns() {
        // The drawing's +X is north: its +Y is west on the grid.
        let l = located(
            GeoKind::ProjectedGrid,
            Some("UTM84-39N"),
            [500_000.0, 1000.0],
            [1.0, 0.0],
        );
        let g = Georef::new(&GeorefOptions {
            location: Some(l),
            ..Default::default()
        })
        .unwrap();
        close(g.grid([100.0, 200.0]), [500_000.0, 1000.0], 1e-9);
        close(g.grid([100.0, 210.0]), [499_990.0, 1000.0], 1e-9);
        close(g.grid([110.0, 200.0]), [500_000.0, 1010.0], 1e-9);
        close(g.drawing(g.grid([123.0, 456.0])), [123.0, 456.0], 1e-9);
        assert_eq!(g.crs(), Some("EPSG:32639"));
    }

    #[test]
    fn grid_units_and_height_scale() {
        let none = Georef::new(&GeorefOptions::default()).unwrap();
        assert_eq!(none.grid_unit_metres(), None);
        assert_eq!(none.grid_scale(), 1.0);
        // A UTM drawing in millimetres: the grid is metres, 1/1000 of a unit.
        let mm = Georef::new(&GeorefOptions {
            crs: Some("32639".into()),
            unit_metres: Some(0.001),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(mm.grid_unit_metres(), Some(1.0));
        assert!((mm.grid_scale() - 0.001).abs() < 1e-15);
        let mut l = located(
            GeoKind::ProjectedGrid,
            Some("UTM84-39N"),
            [500_000.0, 0.0],
            [0.0, 1.0],
        );
        l.unit_scale = 0.3048;
        let ft = Georef::new(&GeorefOptions {
            location: Some(l),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(ft.grid_unit_metres(), Some(1.0));
        assert!((ft.grid_scale() - 0.3048).abs() < 1e-15);
    }

    #[test]
    fn projected_frame_needs_a_system() {
        let l = located(
            GeoKind::ProjectedGrid,
            None,
            [500_000.0, 1000.0],
            [0.0, 1.0],
        );
        assert!(
            Georef::new(&GeorefOptions {
                location: Some(l.clone()),
                ..Default::default()
            })
            .is_err()
        );
        // The user's code fills the gap.
        let g = Georef::new(&GeorefOptions {
            crs: Some("32639".into()),
            location: Some(l),
            ..Default::default()
        })
        .unwrap();
        assert!(g.has_crs());
    }

    #[test]
    fn geographic_reference_without_a_projected_system() {
        let l = located(GeoKind::Geographic, None, [51.0, 35.0], [0.0, 1.0]);
        let g = Georef::new(&GeorefOptions {
            location: Some(l),
            ..Default::default()
        })
        .unwrap();
        close(g.lon_lat([100.0, 200.0]).unwrap(), [51.0, 35.0], 1e-9);
        // 1 km north is about 0.00902° of latitude there.
        let north = g.lon_lat([100.0, 1200.0]).unwrap();
        assert!((north[0] - 51.0).abs() < 1e-9);
        assert!((north[1] - 35.009_02).abs() < 2e-5, "{north:?}");
        close(g.drawing_at(north).unwrap(), [100.0, 1200.0], 1e-6);
    }

    #[test]
    fn a_grid_frame_on_a_lat_long_system_moves_by_metres_not_degrees() {
        // coordinate_type 2 with LL84: the grid point is lon / lat.
        for cs in ["LL84", "4326"] {
            let l = located(GeoKind::ProjectedGrid, Some(cs), [51.0, 35.0], [0.0, 1.0]);
            let g = Georef::new(&GeorefOptions {
                location: Some(l),
                ..Default::default()
            })
            .unwrap();
            close(g.lon_lat([100.0, 200.0]).unwrap(), [51.0, 35.0], 1e-9);
            // 100 m east is about 0.0011° of longitude there, not 100°.
            let east = g.lon_lat([200.0, 200.0]).unwrap();
            assert!((east[0] - 51.0011).abs() < 5e-5, "{cs}: {east:?}");
            assert!((east[1] - 35.0).abs() < 1e-5, "{cs}: {east:?}");
            close(g.drawing_at(east).unwrap(), [200.0, 200.0], 1e-6);
        }
    }

    #[test]
    fn geographic_reference_with_utm() {
        let l = located(
            GeoKind::Geographic,
            Some("UTM84-39N"),
            [51.5, 35.5],
            [0.0, 1.0],
        );
        let g = Georef::new(&GeorefOptions {
            location: Some(l),
            ..Default::default()
        })
        .unwrap();
        close(g.lon_lat([100.0, 200.0]).unwrap(), [51.5, 35.5], 1e-8);
        close(
            g.drawing_at([51.51, 35.49])
                .map(|p| g.lon_lat(p).unwrap())
                .unwrap(),
            [51.51, 35.49],
            1e-9,
        );
    }

    #[test]
    fn wgs84_to_drawing_round_trips_every_placement() {
        let frame = located(
            GeoKind::ProjectedGrid,
            Some("UTM84-39N"),
            [538_000.0, 3_950_000.0],
            [0.6, 0.8],
        );
        let placements = [
            GeorefOptions {
                crs: Some("32639".into()),
                unit_metres: Some(0.001),
                ..Default::default()
            },
            GeorefOptions {
                crs: Some("32639".into()),
                unit_metres: Some(1200.0 / 3937.0),
                ground: Some(GroundScale {
                    base: [1_700_000.0, 12_900_000.0],
                    factor: 0.9996,
                }),
                ..Default::default()
            },
            GeorefOptions {
                location: Some(frame),
                ..Default::default()
            },
            GeorefOptions {
                location: Some(located(GeoKind::Geographic, None, [48.9, 31.4], [0.0, 1.0])),
                ..Default::default()
            },
        ];
        for o in &placements {
            let g = Georef::new(o).unwrap();
            for ll in [[48.93, 31.37], [51.5, 35.5], [52.9, 36.1]] {
                let p = g.drawing_at(ll).unwrap();
                close(g.lon_lat(p).unwrap(), ll, 1e-9);
                close(g.locate(ll).unwrap().p, p, 0.0);
            }
        }
    }

    #[test]
    fn locate_gives_true_north_and_scale() {
        let mm = Georef::new(&GeorefOptions {
            crs: Some("32639".into()),
            unit_metres: Some(0.001),
            ..Default::default()
        })
        .unwrap();
        // On the central meridian grid north is true north, at the scale k0.
        let on = mm.locate([51.0, 35.5]).unwrap();
        assert!((on.north - FRAC_PI_2).abs() < 1e-7, "{on:?}");
        assert!((on.units_per_metre - 999.6).abs() < 0.01, "{on:?}");
        // East of it, true north leans west of grid north by the convergence
        // (about Δλ·sin φ = 1.5° × sin 35.5° ≈ 0.87°).
        let east = mm.locate([52.5, 35.5]).unwrap();
        let gamma = (east.north - FRAC_PI_2).to_degrees();
        assert!((gamma - 0.871).abs() < 0.01, "{gamma}");

        // A frame whose +X is north: true north is +X.
        let l = located(
            GeoKind::ProjectedGrid,
            Some("UTM84-39N"),
            [500_000.0, 3_930_000.0],
            [1.0, 0.0],
        );
        let g = Georef::new(&GeorefOptions {
            location: Some(l),
            ..Default::default()
        })
        .unwrap();
        let at = g.locate(g.lon_lat([100.0, 200.0]).unwrap()).unwrap();
        assert!(at.north.abs() < 1e-6, "{at:?}");
        assert!((at.units_per_metre - 0.9996).abs() < 1e-4, "{at:?}");

        // Unplaced: nothing to locate; next to the pole the step turns south.
        assert!(
            Georef::new(&GeorefOptions::default())
                .unwrap()
                .locate([51.0, 35.0])
                .is_none()
        );
        let polar = Georef::new(&GeorefOptions {
            location: Some(located(
                GeoKind::Geographic,
                None,
                [0.0, 89.999_99],
                [0.0, 1.0],
            )),
            ..Default::default()
        })
        .unwrap();
        let p = polar.locate([0.0, 89.999_99]).unwrap();
        assert!((p.north - FRAC_PI_2).abs() < 1e-3, "{p:?}");
    }

    #[test]
    fn local_grid_is_not_placed() {
        let l = located(GeoKind::LocalGrid, None, [0.0, 0.0], [0.0, 1.0]);
        let g = Georef::new(&GeorefOptions {
            location: Some(l),
            ..Default::default()
        })
        .unwrap();
        assert!(!g.has_crs());
        assert!(g.is_identity());
    }

    #[test]
    fn reads_geodata() {
        let gd = GeoData {
            object_version: 3,
            coordinate_type: 3,
            design_point: Point3 {
                x: 1.0,
                y: 2.0,
                z: 0.0,
            },
            reference_point: Point3 {
                x: 51.0,
                y: 35.0,
                z: 0.0,
            },
            horizontal_unit_scale: 0.001,
            north_direction: Point3 {
                x: 0.0,
                y: 1.0,
                z: 0.0,
            },
            coordinate_system: " UTM84-39N ".into(),
            ..Default::default()
        };
        let l = GeoLocation::from_geodata(&gd);
        assert_eq!(l.kind, GeoKind::Geographic);
        assert_eq!(l.crs.as_deref(), Some("EPSG:32639"));
        assert_eq!(l.design, [1.0, 2.0]);
        assert_eq!(l.unit_scale, 0.001);
        assert_eq!(l.rotation(), 0.0);
        // A zero scale falls back to the units' own.
        let l = GeoLocation::from_geodata(&GeoData {
            horizontal_units: 4,
            ..gd
        });
        assert_eq!(l.unit_scale, 0.001);
    }

    #[test]
    fn unknown_user_system_is_an_error() {
        let e = Georef::new(&GeorefOptions {
            crs: Some("Nowhere".into()),
            ..Default::default()
        });
        assert!(e.unwrap_err().contains("Nowhere"));
    }
}
