//! A map under the drawing: which XYZ (slippy map) tiles cover a window of a
//! placed drawing, where each tile lies in drawing coordinates, and the tile
//! URLs and cache paths. Fetching is the app's (it owns the network and the
//! policy); this module is pure so the selection and the warp can be tested.
//!
//! Tiles are Web Mercator (EPSG:3857) squares. A tile is placed by projecting
//! its four corners through the drawing's [`Georef`], so a rotated or
//! projected drawing gets tiles turned and skewed to fit; over one tile at
//! the zoom picked for the screen the warp is affine to well under a pixel.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::picture::{Picture, Raster};
use crate::survey::Georef;

/// The deepest zoom asked for (OpenStreetMap's own limit).
pub const MAX_ZOOM: u8 = 19;

/// Pixels in a tile's side.
pub const TILE_PX: f64 = 256.0;

/// Metres per pixel at the equator at zoom 0.
const EQUATOR_M_PER_PX: f64 = 156_543.033_928_041;

/// Web Mercator's latitude limit (degrees).
pub const MAX_LAT: f64 = 85.051_128_779_806_6;

/// A tile of the world at a zoom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileId {
    pub z: u8,
    pub x: u32,
    pub y: u32,
}

/// The tile grid's fractional position of a longitude / latitude at `z`
/// (x to the east, y to the south, in tiles).
pub fn tile_coords(lon: f64, lat: f64, z: u8) -> (f64, f64) {
    let n = f64::from(1u32 << z);
    let lat = lat.clamp(-MAX_LAT, MAX_LAT).to_radians();
    let x = (lon + 180.0) / 360.0 * n;
    let y = (1.0 - (lat.tan() + 1.0 / lat.cos()).ln() / std::f64::consts::PI) / 2.0 * n;
    (x, y)
}

/// Longitude / latitude (degrees) of a grid position (the inverse of
/// [`tile_coords`]).
pub fn tile_lon_lat(x: f64, y: f64, z: u8) -> [f64; 2] {
    let n = f64::from(1u32 << z);
    let lon = x / n * 360.0 - 180.0;
    let lat = (std::f64::consts::PI * (1.0 - 2.0 * y / n)).sinh().atan();
    [lon, lat.to_degrees()]
}

/// The zoom whose tile pixels are nearest the screen's, for `metres_per_pixel`
/// on the ground at latitude `lat`.
pub fn zoom_for(metres_per_pixel: f64, lat: f64) -> u8 {
    if !(metres_per_pixel.is_finite() && metres_per_pixel > 0.0) {
        return MAX_ZOOM;
    }
    let at_equator = metres_per_pixel / lat.to_radians().cos().abs().max(1e-6);
    let z = (EQUATOR_M_PER_PX / at_equator).log2().round();
    z.clamp(0.0, f64::from(MAX_ZOOM)) as u8
}

/// The tiles that cover `window` (min x, min y, max x, max y in drawing
/// coordinates) of a placed drawing, for a screen showing
/// `units_per_pixel` drawing units per pixel. At most `max_tiles`: a larger
/// set is met by a coarser zoom. Empty when the drawing is not placed on
/// the earth.
pub fn tiles_for_window(
    georef: &Georef,
    window: [f64; 4],
    units_per_pixel: f64,
    max_tiles: usize,
) -> Vec<TileId> {
    const SAMPLES: usize = 5;
    let mut lon_lat = Vec::with_capacity(SAMPLES * SAMPLES);
    for i in 0..SAMPLES {
        for j in 0..SAMPLES {
            let f = |a: f64, b: f64, k: usize| a + (b - a) * k as f64 / (SAMPLES - 1) as f64;
            if let Some(ll) =
                georef.lon_lat([f(window[0], window[2], i), f(window[1], window[3], j)])
            {
                lon_lat.push(ll);
            }
        }
    }
    if lon_lat.len() < SAMPLES {
        return Vec::new();
    }
    let (mut west, mut east) = (f64::MAX, f64::MIN);
    let (mut south, mut north) = (f64::MAX, f64::MIN);
    for ll in &lon_lat {
        west = west.min(ll[0]);
        east = east.max(ll[0]);
        south = south.min(ll[1]);
        north = north.max(ll[1]);
    }
    let centre = [(window[0] + window[2]) / 2.0, (window[1] + window[3]) / 2.0];
    let Some(ll) = georef.lon_lat(centre) else {
        return Vec::new();
    };
    let Some(here) = georef.locate(ll) else {
        return Vec::new();
    };
    let mut z = zoom_for(units_per_pixel / here.units_per_metre, ll[1]);
    // Never coarser than the first zoom whose tiles the drawing can hold
    // flat: zoomed out past that, the map covers the middle only.
    let centre_tile = |z: u8| {
        let (x, y) = tile_coords(ll[0], ll[1], z);
        TileId {
            z,
            x: x.floor() as u32,
            y: y.floor() as u32,
        }
    };
    let mut floor = 0;
    while floor < MAX_ZOOM && affine_corners(georef, centre_tile(floor)).is_none() {
        floor += 1;
    }
    z = z.max(floor);
    loop {
        // The tile of each corner of the box (y grows to the south).
        let (x0, y1) = tile_coords(west, south, z);
        let (x1, y0) = tile_coords(east, north, z);
        let n = 1u32 << z;
        let last = n - 1;
        let clamp = |v: f64| (v.floor().max(0.0) as u32).min(last);
        let (xa, xb, ya, yb) = (clamp(x0), clamp(x1), clamp(y0), clamp(y1));
        let count = (xb - xa + 1) as usize * (yb - ya + 1) as usize;
        if count <= max_tiles || z <= floor {
            // Tiles at the edge of a huge window may still not be flat.
            return (ya..=yb)
                .flat_map(|y| (xa..=xb).map(move |x| TileId { z, x, y }))
                .filter(|&t| affine_corners(georef, t).is_some())
                .take(max_tiles)
                .collect();
        }
        z -= 1;
    }
}

/// The corners of a tile in drawing coordinates: north-west, north-east,
/// south-east, south-west (a picture's upper-left, upper-right, lower-right,
/// lower-left). `None` where the drawing cannot place one of them.
pub fn tile_corners(georef: &Georef, id: TileId) -> Option<[[f64; 2]; 4]> {
    let (x, y) = (f64::from(id.x), f64::from(id.y));
    [(x, y), (x + 1.0, y), (x + 1.0, y + 1.0), (x, y + 1.0)]
        .map(|(cx, cy)| georef.drawing_at(tile_lon_lat(cx, cy, id.z)))
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .and_then(|v| v.try_into().ok())
}

/// How far the warp of a tile may stray from the flat quad that draws it, as
/// a share of its diagonal (about a pixel of a 256 px tile).
const AFFINE_TOLERANCE: f64 = 0.004;

/// The tile's corners when a quad draws it faithfully: the corners and the
/// tile's own centre, projected, agree with a parallelogram. A continent-wide
/// tile in a projected system is bent far beyond that, and drawn as a quad it
/// would smear across the drawing.
pub fn affine_corners(georef: &Georef, id: TileId) -> Option<[[f64; 2]; 4]> {
    let c = tile_corners(georef, id)?;
    let centre = georef.drawing_at(tile_lon_lat(
        f64::from(id.x) + 0.5,
        f64::from(id.y) + 0.5,
        id.z,
    ))?;
    let diag = (c[2][0] - c[0][0]).hypot(c[2][1] - c[0][1]);
    let mid = [(c[0][0] + c[2][0]) / 2.0, (c[0][1] + c[2][1]) / 2.0];
    // The two diagonals of a parallelogram share a midpoint.
    let other = [(c[1][0] + c[3][0]) / 2.0, (c[1][1] + c[3][1]) / 2.0];
    let err = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
    (diag.is_finite()
        && diag > 0.0
        && err(mid, centre) <= AFFINE_TOLERANCE * diag
        && err(mid, other) <= AFFINE_TOLERANCE * diag)
        .then_some(c)
}

/// A tile as a picture of the drawing (under its shapes: it has no layer);
/// `None` where the drawing cannot place it faithfully ([`affine_corners`]).
pub fn tile_picture(georef: &Georef, id: TileId, raster: Arc<Raster>) -> Option<Picture> {
    Some(Picture {
        corners: affine_corners(georef, id)?,
        layer: u32::MAX,
        entity: 0,
        source: 0,
        raster,
    })
}

/// Decodes a tile (PNG, JPEG, GIF or BMP) to pixels; `None` for anything else
/// (an HTML error page from a provider, a truncated download).
pub fn decode_tile(bytes: &[u8]) -> Option<Raster> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (width, height) = img.dimensions();
    if width == 0 || height == 0 || width > 1024 || height > 1024 {
        return None;
    }
    Some(Raster {
        width,
        height,
        rgba: img.into_raw(),
    })
}

/// A provider's URL for a tile from its template: `{z}`, `{x}`, `{y}` and
/// `{s}` (a subdomain, `a`..`c`, by the tile so a tile always asks the same
/// host). `None` when the template names no tile.
pub fn tile_url(template: &str, id: TileId) -> Option<String> {
    if !(template.contains("{x}") && template.contains("{y}") && template.contains("{z}")) {
        return None;
    }
    let sub = ["a", "b", "c"][((id.x + id.y) % 3) as usize];
    Some(
        template
            .replace("{z}", &id.z.to_string())
            .replace("{x}", &id.x.to_string())
            .replace("{y}", &id.y.to_string())
            .replace("{s}", sub),
    )
}

/// A stable name for a provider's template, for its folder in the cache
/// (FNV-1a, so the same template always names the same folder).
pub fn provider_key(template: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in template.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Where a tile is kept in the cache folder `root`: `<provider>/<z>/<x>/<y>.tile`.
pub fn tile_path(root: &Path, template: &str, id: TileId) -> PathBuf {
    root.join(provider_key(template))
        .join(id.z.to_string())
        .join(id.x.to_string())
        .join(format!("{}.tile", id.y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::survey::GeorefOptions;

    fn utm39() -> Georef {
        Georef::new(&GeorefOptions {
            crs: Some("32639".into()),
            unit_metres: Some(1.0),
            ..Default::default()
        })
        .unwrap()
    }

    #[test]
    fn tile_math_matches_known_tiles() {
        // The origin is the corner of the four tiles of zoom 1.
        let (x, y) = tile_coords(0.0, 0.0, 1);
        assert!((x - 1.0).abs() < 1e-9 && (y - 1.0).abs() < 1e-9);
        // The Greenwich Observatory, just west of the meridian, at zoom 14.
        let (x, y) = tile_coords(-0.0015, 51.4779, 14);
        assert_eq!((x.floor() as u32, y.floor() as u32), (8191, 5450));
        // And back.
        let ll = tile_lon_lat(x, y, 14);
        assert!((ll[0] + 0.0015).abs() < 1e-9 && (ll[1] - 51.4779).abs() < 1e-9);
    }

    #[test]
    fn zoom_follows_the_ground_resolution() {
        assert_eq!(zoom_for(EQUATOR_M_PER_PX, 0.0), 0);
        assert_eq!(zoom_for(EQUATOR_M_PER_PX / 1024.0, 0.0), 10);
        // Nearer the poles a pixel covers fewer metres of ground per
        // Mercator metre: the same ground resolution needs a lower zoom.
        assert!(zoom_for(10.0, 60.0) < zoom_for(10.0, 0.0) + 1);
        assert_eq!(zoom_for(0.0, 0.0), MAX_ZOOM);
        assert_eq!(zoom_for(1e-9, 0.0), MAX_ZOOM);
        assert_eq!(zoom_for(1e9, 0.0), 0);
    }

    #[test]
    fn a_window_is_covered_by_its_tiles_and_no_more_than_asked() {
        let g = utm39();
        // 2 km square near Isfahan, 2 m per pixel on a 1000 px screen.
        let w = [420_000.0, 3_600_000.0, 422_000.0, 3_602_000.0];
        let tiles = tiles_for_window(&g, w, 2.0, 64);
        assert!(!tiles.is_empty() && tiles.len() <= 64);
        let z = tiles[0].z;
        assert!(tiles.iter().all(|t| t.z == z));
        // Every sampled point of the window lies in one of the tiles.
        for p in [
            [420_000.0, 3_600_000.0],
            [421_000.0, 3_601_000.0],
            [422_000.0, 3_602_000.0],
        ] {
            let ll = g.lon_lat(p).unwrap();
            let (x, y) = tile_coords(ll[0], ll[1], z);
            assert!(
                tiles.iter().any(|t| t.x == x as u32 && t.y == y as u32),
                "{p:?} uncovered"
            );
        }
        // The cap forces a coarser zoom.
        let few = tiles_for_window(&g, w, 2.0, 2);
        assert!(few.len() <= 2 && few[0].z < z);
    }

    #[test]
    fn a_continent_wide_tile_is_not_drawn_as_a_quad() {
        let g = utm39();
        // Zoom 2 spans a quarter of the world: UTM bends it far beyond a quad.
        assert!(affine_corners(&g, TileId { z: 2, x: 2, y: 1 }).is_none());
        assert!(
            affine_corners(
                &g,
                TileId {
                    z: 14,
                    x: 10_000,
                    y: 6_700
                }
            )
            .is_some()
        );
        let r = Arc::new(Raster {
            width: 1,
            height: 1,
            rgba: vec![0; 4],
        });
        assert!(tile_picture(&g, TileId { z: 2, x: 2, y: 1 }, r).is_none());
    }

    #[test]
    fn zooming_far_out_never_asks_for_world_tiles() {
        let g = utm39();
        // A 5000 km window at 5 km per pixel would want zoom 5 or less.
        let w = [-2_000_000.0, 2_000_000.0, 3_000_000.0, 7_000_000.0];
        let tiles = tiles_for_window(&g, w, 5_000.0, 24);
        assert!(
            tiles.iter().all(|t| affine_corners(&g, *t).is_some()),
            "{tiles:?}"
        );
        assert!(tiles.len() <= 24);
    }

    #[test]
    fn an_unplaced_drawing_has_no_tiles() {
        let g = Georef::new(&GeorefOptions::default()).unwrap();
        assert!(tiles_for_window(&g, [0.0, 0.0, 100.0, 100.0], 0.1, 16).is_empty());
    }

    #[test]
    fn a_tile_lands_where_the_world_puts_it() {
        let g = utm39();
        let id = TileId {
            z: 14,
            x: 10_000,
            y: 6_700,
        };
        let c = tile_corners(&g, id).unwrap();
        // North-west is up and left of south-east in a UTM drawing.
        assert!(c[0][0] < c[1][0] && c[0][1] > c[3][1]);
        // The corners go back to the tile's own longitude / latitude.
        let ll = g.lon_lat(c[2]).unwrap();
        let want = tile_lon_lat(10_001.0, 6_701.0, 14);
        assert!((ll[0] - want[0]).abs() < 1e-7 && (ll[1] - want[1]).abs() < 1e-7);
        // A z14 tile is 2.4 km at the equator, about 2.06 km of ground at 31°N,
        // and UTM's scale 11° from its meridian adds 1.3%.
        let side = (c[1][0] - c[0][0]).hypot(c[1][1] - c[0][1]);
        assert!((2_080.0..2_160.0).contains(&side), "{side}");
    }

    #[test]
    fn templates_name_tiles_and_cache_paths_are_stable() {
        let id = TileId { z: 3, x: 4, y: 5 };
        assert_eq!(
            tile_url("https://{s}.tile.example/{z}/{x}/{y}.png", id).as_deref(),
            Some("https://a.tile.example/3/4/5.png")
        );
        assert_eq!(tile_url("https://example/{z}/{x}.png", id), None);
        let a = tile_path(Path::new("/c"), "t1/{z}/{x}/{y}", id);
        assert_eq!(a, tile_path(Path::new("/c"), "t1/{z}/{x}/{y}", id));
        assert_ne!(a, tile_path(Path::new("/c"), "t2/{z}/{x}/{y}", id));
        assert!(a.ends_with("3/4/5.tile"));
    }

    #[test]
    fn tiles_decode_and_junk_does_not() {
        let r = Raster {
            width: 2,
            height: 1,
            rgba: vec![255, 0, 0, 255, 0, 255, 0, 255],
        };
        let back = decode_tile(&crate::picture::png(&r)).unwrap();
        assert_eq!((back.width, back.height, back.rgba), (2, 1, r.rgba));
        assert!(decode_tile(b"<html>429 Too Many Requests</html>").is_none());
        assert!(decode_tile(&[]).is_none());
    }
}
