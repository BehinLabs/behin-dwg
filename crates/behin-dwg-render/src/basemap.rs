//! A map under the drawing: which XYZ (slippy map) tiles cover a window of a
//! placed drawing, where each tile lies in drawing coordinates, and the tile
//! URLs and cache paths. Fetching is the app's (it owns the network and the
//! policy); this module is pure so the selection and the warp can be tested.
//!
//! Tiles are Web Mercator (EPSG:3857) squares. A tile is placed by projecting
//! its four corners through the drawing's [`Georef`], so a rotated or
//! projected drawing gets tiles turned and skewed to fit; over one tile at
//! the zoom picked for the screen the warp is affine to well under a pixel.

use std::collections::HashSet;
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
    /// Zoom level (0 is the whole world in one tile).
    pub z: u8,
    /// Tile column, counted from the west edge.
    pub x: u32,
    /// Tile row, counted from the north edge.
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
    loop {
        // The tile of each corner of the box (y grows to the south).
        let (x0, y1) = tile_coords(west, south, z);
        let (x1, y0) = tile_coords(east, north, z);
        let n = 1u32 << z;
        let last = n - 1;
        let clamp = |v: f64| (v.floor().max(0.0) as u32).min(last);
        let (xa, xb, ya, yb) = (clamp(x0), clamp(x1), clamp(y0), clamp(y1));
        let count = (xb - xa + 1) as usize * (yb - ya + 1) as usize;
        if count <= max_tiles || z == 0 {
            return (ya..=yb)
                .flat_map(|y| (xa..=xb).map(move |x| TileId { z, x, y }))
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

/// How far the warp of a cell may stray from the parallelogram that draws it,
/// as a share of its diagonal (about a pixel of a 256 px tile).
const AFFINE_TOLERANCE: f64 = 0.004;

/// A cell that is still bent this much after the finest split is drawn
/// anyway (a few pixels off), not left as a hole.
const LAST_RESORT_TOLERANCE: f64 = 0.05;

/// The finest split of a tile: 2^3 = 8 cells a side.
const MAX_SPLIT: u32 = 3;

/// The corners of the part `r` (u0, v0, u1, v1: fractions of the tile, v
/// down) of a tile in drawing coordinates, and the part's centre: north-west,
/// north-east, south-east, south-west. `None` where the drawing cannot place
/// one of them.
fn region(georef: &Georef, id: TileId, r: [f64; 4]) -> Option<([[f64; 2]; 4], [f64; 2])> {
    let at = |u: f64, v: f64| {
        georef.drawing_at(tile_lon_lat(f64::from(id.x) + u, f64::from(id.y) + v, id.z))
    };
    Some((
        [
            at(r[0], r[1])?,
            at(r[2], r[1])?,
            at(r[2], r[3])?,
            at(r[0], r[3])?,
        ],
        at((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0)?,
    ))
}

/// How far a part strays from the parallelogram of its corners, as a share
/// of its diagonal: the corners' two diagonals share a midpoint, and the
/// part's own centre lies on it.
fn bend(c: &[[f64; 2]; 4], centre: [f64; 2]) -> f64 {
    let diag = (c[2][0] - c[0][0]).hypot(c[2][1] - c[0][1]);
    if !(diag.is_finite() && diag > 0.0) {
        return f64::INFINITY;
    }
    let mid = [(c[0][0] + c[2][0]) / 2.0, (c[0][1] + c[2][1]) / 2.0];
    let other = [(c[1][0] + c[3][0]) / 2.0, (c[1][1] + c[3][1]) / 2.0];
    let err = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
    err(mid, centre).max(err(mid, other)) / diag
}

/// A tile as pictures of the drawing (under its shapes: they have no layer):
/// the whole tile when a parallelogram draws it faithfully, else split into
/// cells (four, then four each, down to `MAX_SPLIT`) until each is flat
/// enough, so a tile bends with the projection instead of being drawn as one
/// quad. All cells share the raster. A part the drawing cannot place at all
/// is left out.
pub fn tile_pictures(georef: &Georef, id: TileId, raster: &Arc<Raster>) -> Vec<Picture> {
    let mut out = Vec::new();
    split(georef, id, [0.0, 0.0, 1.0, 1.0], 0, raster, &mut out);
    out
}

/// The parts of tile `id` (u0, v0, u1, v1: fractions of the tile) that no
/// other tile of `tiles` covers: a coarse stand-in is drawn only there, so
/// at a map opacity below 1 it does not show through the finer tiles over it.
/// `below` holds every tile that has a finer tile of the set under it.
fn open_parts(id: TileId, tiles: &HashSet<TileId>, below: &HashSet<TileId>) -> Vec<[f64; 4]> {
    fn walk(
        base: TileId,
        node: TileId,
        tiles: &HashSet<TileId>,
        below: &HashSet<TileId>,
        out: &mut Vec<[f64; 4]>,
    ) {
        if node != base && tiles.contains(&node) {
            return;
        }
        if !below.contains(&node) {
            let dz = node.z - base.z;
            let size = 1.0 / f64::from(1u32 << dz);
            let u = (f64::from(node.x) - f64::from(base.x << dz)) * size;
            let v = (f64::from(node.y) - f64::from(base.y << dz)) * size;
            out.push([u, v, u + size, v + size]);
            return;
        }
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let child = TileId {
                z: node.z + 1,
                x: node.x * 2 + dx,
                y: node.y * 2 + dy,
            };
            walk(base, child, tiles, below, out);
        }
    }
    let mut out = Vec::new();
    walk(id, id, tiles, below, &mut out);
    out
}

/// The pictures of a set of tiles, each with its zoom, so that no part of the
/// map is drawn twice: where a finer tile is present, the coarser tile under
/// it is left out (so the map has one opacity everywhere, not a brighter one
/// where a stand-in lies under finer tiles). Order is the input's.
pub fn tile_set_pictures(georef: &Georef, tiles: &[(TileId, Arc<Raster>)]) -> Vec<(u8, Picture)> {
    let present: HashSet<TileId> = tiles.iter().map(|(id, _)| *id).collect();
    let mut below = HashSet::new();
    for id in &present {
        let mut t = *id;
        while t.z > 0 {
            t = TileId {
                z: t.z - 1,
                x: t.x / 2,
                y: t.y / 2,
            };
            if !below.insert(t) {
                break;
            }
        }
    }
    let mut out = Vec::new();
    for (id, raster) in tiles {
        for r in open_parts(*id, &present, &below) {
            let mut cells = Vec::new();
            split_part(georef, *id, r, raster, &mut cells);
            out.extend(cells.into_iter().map(|p| (id.z, p)));
        }
    }
    out
}

fn split_part(
    georef: &Georef,
    id: TileId,
    r: [f64; 4],
    raster: &Arc<Raster>,
    out: &mut Vec<Picture>,
) {
    split(georef, id, r, 0, raster, out);
}

fn split(
    georef: &Georef,
    id: TileId,
    r: [f64; 4],
    depth: u32,
    raster: &Arc<Raster>,
    out: &mut Vec<Picture>,
) {
    let Some((corners, centre)) = region(georef, id, r) else {
        return;
    };
    let bent = bend(&corners, centre);
    if bent <= AFFINE_TOLERANCE || (depth >= MAX_SPLIT && bent <= LAST_RESORT_TOLERANCE) {
        out.push(Picture {
            corners,
            layer: u32::MAX,
            entity: 0,
            source: 0,
            raster: raster.clone(),
            uv: r.map(|v| v as f32),
        });
        return;
    }
    if depth >= MAX_SPLIT {
        return;
    }
    let (mu, mv) = ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
    for q in [
        [r[0], r[1], mu, mv],
        [mu, r[1], r[2], mv],
        [r[0], mv, mu, r[3]],
        [mu, mv, r[2], r[3]],
    ] {
        split(georef, id, q, depth + 1, raster, out);
    }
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

    fn pic_count(g: &Georef, id: TileId) -> usize {
        let r = Arc::new(Raster {
            width: 1,
            height: 1,
            rgba: vec![0; 4],
        });
        tile_pictures(g, id, &r).len()
    }

    #[test]
    fn a_stand_in_is_drawn_only_where_no_finer_tile_covers_it() {
        let g = utm39();
        let r = Arc::new(Raster {
            width: 1,
            height: 1,
            rgba: vec![0; 4],
        });
        let parent = TileId {
            z: 14,
            x: 5_000,
            y: 3_350,
        };
        let child = |dx, dy| TileId {
            z: 15,
            x: parent.x * 2 + dx,
            y: parent.y * 2 + dy,
        };
        let area = |v: &[(u8, Picture)], z: u8| -> f64 {
            v.iter()
                .filter(|(pz, _)| *pz == z)
                .map(|(_, p)| (p.uv[2] - p.uv[0]) as f64 * (p.uv[3] - p.uv[1]) as f64)
                .sum()
        };
        // Alone: the whole tile.
        let alone = tile_set_pictures(&g, &[(parent, r.clone())]);
        assert!((area(&alone, 14) - 1.0).abs() < 1e-6);
        // Three of four children present: only the missing quarter remains.
        let three = tile_set_pictures(
            &g,
            &[
                (parent, r.clone()),
                (child(0, 0), r.clone()),
                (child(1, 0), r.clone()),
                (child(0, 1), r.clone()),
            ],
        );
        assert!(
            (area(&three, 14) - 0.25).abs() < 1e-6,
            "{}",
            area(&three, 14)
        );
        assert!((area(&three, 15) - 3.0).abs() < 1e-6);
        // A grandchild alone leaves three quarters plus three of its siblings' share.
        let gc = TileId {
            z: 16,
            x: child(0, 0).x * 2,
            y: child(0, 0).y * 2,
        };
        let deep = tile_set_pictures(&g, &[(parent, r.clone()), (gc, r.clone())]);
        assert!(
            (area(&deep, 14) - (1.0 - 1.0 / 16.0)).abs() < 1e-6,
            "{}",
            area(&deep, 14)
        );
        // All four: nothing of the stand-in.
        let all = tile_set_pictures(
            &g,
            &[
                (parent, r.clone()),
                (child(0, 0), r.clone()),
                (child(1, 0), r.clone()),
                (child(0, 1), r.clone()),
                (child(1, 1), r),
            ],
        );
        assert_eq!(area(&all, 14), 0.0);
    }

    #[test]
    fn a_small_tile_is_one_quad_and_a_big_one_is_cells_that_bend_with_the_projection() {
        let g = utm39();
        let small = TileId {
            z: 14,
            x: 10_000,
            y: 6_700,
        };
        assert_eq!(pic_count(&g, small), 1);
        // A quarter of the world in UTM: split, but never into more than the
        // finest split's cells.
        let big = TileId { z: 2, x: 2, y: 1 };
        let n = pic_count(&g, big);
        assert!(n > 1 && n <= 4usize.pow(MAX_SPLIT), "{n}");
    }

    #[test]
    fn cells_share_the_raster_and_tile_it_without_overlap() {
        let g = utm39();
        let r = Arc::new(Raster {
            width: 1,
            height: 1,
            rgba: vec![0; 4],
        });
        let cells = tile_pictures(&g, TileId { z: 6, x: 40, y: 26 }, &r);
        assert!(cells.len() > 1);
        assert!(cells.iter().all(|c| Arc::ptr_eq(&c.raster, &r)));
        // Each cell's part of the raster is a rectangle inside it, and no two
        // cells show the same part.
        for c in &cells {
            assert!(c.uv[0] < c.uv[2] && c.uv[1] < c.uv[3]);
            assert!(c.uv.iter().all(|v| (0.0..=1.0).contains(v)));
        }
        let mut parts: Vec<_> = cells
            .iter()
            .map(|c| c.uv.map(|v| (v * 1e6) as i64))
            .collect();
        parts.sort();
        parts.dedup();
        assert_eq!(parts.len(), cells.len());
        // A cell's first corner is where its part's first corner is in the world.
        let c = &cells[0];
        let ll = g.lon_lat(c.corners[0]).unwrap();
        let want = tile_lon_lat(40.0 + f64::from(c.uv[0]), 26.0 + f64::from(c.uv[1]), 6);
        assert!((ll[0] - want[0]).abs() < 1e-6 && (ll[1] - want[1]).abs() < 1e-6);
    }

    #[test]
    fn zooming_far_out_asks_for_coarse_tiles_and_stays_bounded() {
        let g = utm39();
        let w = [-2_000_000.0, 2_000_000.0, 3_000_000.0, 7_000_000.0];
        let tiles = tiles_for_window(&g, w, 5_000.0, 24);
        assert!(!tiles.is_empty() && tiles.len() <= 24);
        let r = Arc::new(Raster {
            width: 1,
            height: 1,
            rgba: vec![0; 4],
        });
        let cells: usize = tiles.iter().map(|t| tile_pictures(&g, *t, &r).len()).sum();
        assert!(cells <= 24 * 4usize.pow(MAX_SPLIT), "{cells}");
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
