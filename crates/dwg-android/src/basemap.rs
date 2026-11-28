//! The map under the drawing (see `behin_dwg_render::basemap`): which tiles the
//! view needs, their URLs and cache files, and the [`Basemap`] the viewers
//! draw from the tiles the app has fetched.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use behin_dwg_render::basemap as bm;
use behin_dwg_render::picture::{Picture, Raster};

use crate::survey::Georef;
use crate::{Drawing, Window};

/// A tile of the world.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Record)]
pub struct Tile {
    pub z: u32,
    pub x: u32,
    pub y: u32,
}

impl From<bm::TileId> for Tile {
    fn from(t: bm::TileId) -> Self {
        Tile {
            z: u32::from(t.z),
            x: t.x,
            y: t.y,
        }
    }
}

impl Tile {
    fn id(self) -> Option<bm::TileId> {
        let z = u8::try_from(self.z).ok().filter(|&z| z <= bm::MAX_ZOOM)?;
        (u64::from(self.x) < (1u64 << z) && u64::from(self.y) < (1u64 << z)).then_some(bm::TileId {
            z,
            x: self.x,
            y: self.y,
        })
    }
}

/// A tile and the file its picture is kept in.
#[derive(Debug, Clone, uniffi::Record)]
pub struct TileFile {
    pub tile: Tile,
    pub path: String,
}

/// The tiles that cover `window` (drawing units) of a placed drawing on a
/// screen of `units_per_pixel`, at most `max_tiles`; none when the drawing is
/// not placed.
#[uniffi::export]
pub fn basemap_tiles(
    georef: &Georef,
    window: Window,
    units_per_pixel: f64,
    max_tiles: u32,
) -> Vec<Tile> {
    bm::tiles_for_window(
        &georef.0,
        [window.min_x, window.min_y, window.max_x, window.max_y],
        units_per_pixel,
        max_tiles as usize,
    )
    .into_iter()
    .map(Tile::from)
    .collect()
}

/// The provider's URL of a tile; `None` for a template that does not name
/// `{z}`, `{x}` and `{y}`, or a tile that is not on the grid.
#[uniffi::export]
pub fn basemap_tile_url(template: String, tile: Tile) -> Option<String> {
    bm::tile_url(&template, tile.id()?)
}

/// Where the tile is kept under the cache folder `root`.
#[uniffi::export]
pub fn basemap_tile_path(root: String, template: String, tile: Tile) -> Option<String> {
    Some(
        bm::tile_path(Path::new(&root), &template, tile.id()?)
            .to_string_lossy()
            .into_owned(),
    )
}

/// Whether the bytes are a tile image (not an error page from a provider).
#[uniffi::export]
pub fn basemap_tile_valid(bytes: Vec<u8>) -> bool {
    bm::decode_tile(&bytes).is_some()
}

struct Inner {
    /// Decoded tiles by their file, kept while the view moves about. The
    /// file names the provider (see `bm::tile_path`), so a tile of another
    /// map source is never taken for this one's.
    decoded: HashMap<String, Arc<Raster>>,
    pictures: Arc<Vec<Picture>>,
    alpha: f32,
}

/// The map as the viewers draw it: the tiles' pictures placed on the drawing,
/// and how opaque they are.
#[derive(uniffi::Object)]
pub struct Basemap {
    inner: Mutex<Inner>,
    /// Changes whenever the pictures or the opacity do.
    version: AtomicU64,
}

/// Most decoded tiles kept (256 × 256 RGBA is 256 KiB).
const KEEP_TILES: usize = 96;

#[uniffi::export]
impl Basemap {
    #[uniffi::constructor]
    pub fn new() -> Arc<Basemap> {
        Arc::new(Basemap {
            inner: Mutex::new(Inner {
                decoded: HashMap::new(),
                pictures: Arc::new(Vec::new()),
                alpha: 1.0,
            }),
            version: AtomicU64::new(1),
        })
    }

    /// Sets the map to these tiles (read from their files; one that does not
    /// read is left out), placed by `georef`, `opacity` (0..=1) opaque. A
    /// finer zoom is drawn over a coarser one, so a view that is still loading
    /// shows what it has: give the coarse tiles too.
    pub fn set_tiles(&self, georef: &Georef, tiles: Vec<TileFile>, opacity: f64) {
        let tiles: Vec<(bm::TileId, TileFile)> = tiles
            .into_iter()
            .filter_map(|t| Some((t.tile.id()?, t)))
            .collect();
        // What is decoded already, taken under the lock; the rest read and
        // decoded outside it, so a frame that wants the pictures meanwhile
        // does not wait on the disk.
        let known: Vec<Option<Arc<Raster>>> = {
            let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            tiles
                .iter()
                .map(|(_, t)| g.decoded.get(&t.path).cloned())
                .collect()
        };
        let rasters: Vec<Option<(Arc<Raster>, bool)>> = tiles
            .iter()
            .zip(known)
            .map(|((id, t), known)| match known {
                Some(r) => Some((r, false)),
                None => match std::fs::read(&t.path) {
                    Ok(b) => match bm::decode_tile(&b) {
                        Some(r) => Some((Arc::new(r), true)),
                        None => {
                            eprintln!("map tile {id:?} at {} does not decode", t.path);
                            None
                        }
                    },
                    Err(e) => {
                        eprintln!("map tile {id:?} at {} not read: {e}", t.path);
                        None
                    }
                },
            })
            .collect();
        let placed: Vec<(bm::TileId, Arc<Raster>)> = tiles
            .iter()
            .zip(&rasters)
            .filter_map(|((id, _), r)| r.as_ref().map(|(raster, _)| (*id, raster.clone())))
            .collect();
        let mut list = bm::tile_set_pictures(&georef.0, &placed);
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        for ((_, t), r) in tiles.iter().zip(rasters) {
            if let Some((raster, true)) = r {
                if g.decoded.len() >= KEEP_TILES {
                    g.decoded.clear();
                }
                g.decoded.insert(t.path.clone(), raster);
            }
        }
        // Coarse first, so finer tiles cover them.
        list.sort_by_key(|(z, _)| *z);
        g.pictures = Arc::new(list.into_iter().map(|(_, p)| p).collect());
        g.alpha = if opacity.is_finite() {
            opacity.clamp(0.0, 1.0) as f32
        } else {
            1.0
        };
        self.version.fetch_add(1, Ordering::Relaxed);
    }

    /// Takes the map away (the drawing shows on its own).
    pub fn clear(&self) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.pictures = Arc::new(Vec::new());
        self.version.fetch_add(1, Ordering::Relaxed);
    }

    /// How many tiles are drawn.
    pub fn tile_count(&self) -> u32 {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pictures
            .len() as u32
    }
}

impl Basemap {
    pub(crate) fn version(&self) -> u64 {
        self.version.load(Ordering::Relaxed)
    }

    /// The pictures and their opacity as 0..=255 and 0..=1.
    pub(crate) fn pictures(&self) -> (Arc<Vec<Picture>>, f32) {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        (g.pictures.clone(), g.alpha)
    }
}

#[uniffi::export]
impl Drawing {
    /// The map the CPU path draws under the drawing (`None`: none). The
    /// GPU path takes its own (see `GlRenderer::set_basemap`).
    pub fn set_basemap(&self, basemap: Option<Arc<Basemap>>) {
        *self.basemap.lock().unwrap_or_else(|e| e.into_inner()) = basemap;
    }
}

impl Drawing {
    /// The CPU path's underlay: the map's pictures and their opacity (0..=255).
    pub(crate) fn underlay(&self) -> (Vec<Picture>, u8) {
        match &*self.basemap.lock().unwrap_or_else(|e| e.into_inner()) {
            Some(b) => {
                let (p, a) = b.pictures();
                (p.as_ref().clone(), (a * 255.0).round() as u8)
            }
            None => (Vec::new(), 255),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::survey::GeorefSettings;
    use crate::{Angle, Point};

    const WINDOW: Window = Window {
        min_x: 420_000.0,
        min_y: 3_600_000.0,
        max_x: 420_400.0,
        max_y: 3_600_400.0,
    };

    fn placed() -> (Arc<Drawing>, Arc<Georef>) {
        let d = crate::tests::cube_with(
            "0\nLINE\n5\n500\n8\n0\n10\n420000\n20\n3600000\n30\n0\n11\n420400\n21\n3600400\n31\n0\n",
        );
        let g = d
            .georef(GeorefSettings {
                crs: Some("32639".into()),
                unit_metres: Some(1.0),
                ground_base: Point { x: 0.0, y: 0.0 },
                ground_factor: 1.0,
            })
            .unwrap();
        (d, g)
    }

    fn red_tile_files(g: &Georef, dir: &std::path::Path) -> Vec<TileFile> {
        tile_files(g, dir, [255, 0, 0, 255])
    }

    fn tile_files(g: &Georef, dir: &std::path::Path, rgba: [u8; 4]) -> Vec<TileFile> {
        let png = behin_dwg_render::picture::png(&Raster {
            width: 2,
            height: 2,
            rgba: rgba.repeat(4),
        });
        basemap_tiles(g, WINDOW, 1.0, 16)
            .into_iter()
            .map(|tile| {
                let path = dir.join(format!("{}-{}-{}.png", tile.z, tile.x, tile.y));
                std::fs::write(&path, &png).unwrap();
                TileFile {
                    tile,
                    path: path.to_string_lossy().into_owned(),
                }
            })
            .collect()
    }

    fn middle_pixel(d: &Drawing) -> [u8; 3] {
        let f = d
            .render_at(
                0,
                Angle {
                    azimuth: 0.0,
                    elevation: 90.0,
                },
                WINDOW,
                100,
                false,
                None,
            )
            .unwrap();
        // The top-left corner: the line runs from the bottom-left to the top-right.
        let i = (f.width as usize * 10 + 10) * 4;
        [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]]
    }

    #[test]
    fn tiles_are_chosen_read_and_drawn_under_the_drawing() {
        let (d, g) = placed();
        let dir = std::env::temp_dir().join(format!("basemap-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files = red_tile_files(&g, &dir);
        assert!(!files.is_empty());

        let before = middle_pixel(&d);
        assert_eq!(before, [255, 255, 255], "no map: the white background");

        let map = Basemap::new();
        map.set_tiles(&g, files, 1.0);
        assert!(map.tile_count() > 0);
        d.set_basemap(Some(map.clone()));
        let under = middle_pixel(&d);
        assert!(
            under[0] > 200 && under[1] < 40 && under[2] < 40,
            "{under:?}"
        );

        // Half opaque: red over white is pink.
        let files = red_tile_files(&g, &dir);
        map.set_tiles(&g, files, 0.5);
        let half = middle_pixel(&d);
        assert!(half[1] > 100 && half[1] < 160, "{half:?}");

        map.clear();
        assert_eq!(map.tile_count(), 0);
        assert_eq!(middle_pixel(&d), before);
        d.set_basemap(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn another_map_source_does_not_reuse_the_first_ones_tiles() {
        // Same z/x/y, two providers (two cache folders): switching shows the
        // second provider's tiles, not the decoded ones of the first.
        let (d, g) = placed();
        let root = std::env::temp_dir().join(format!("basemap-switch-{}", std::process::id()));
        let (osm, sat) = (root.join("osm"), root.join("sat"));
        std::fs::create_dir_all(&osm).unwrap();
        std::fs::create_dir_all(&sat).unwrap();
        let map = Basemap::new();
        d.set_basemap(Some(map.clone()));
        map.set_tiles(&g, tile_files(&g, &osm, [255, 0, 0, 255]), 1.0);
        let red = middle_pixel(&d);
        assert!(red[0] > 200 && red[2] < 40, "{red:?}");
        map.set_tiles(&g, tile_files(&g, &sat, [0, 0, 255, 255]), 1.0);
        let blue = middle_pixel(&d);
        assert!(blue[2] > 200 && blue[0] < 40, "{blue:?}");
        d.set_basemap(None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn transparent_map_pixels_show_the_background() {
        let (d, g) = placed();
        let dir = std::env::temp_dir().join(format!("basemap-clear-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let map = Basemap::new();
        d.set_basemap(Some(map.clone()));
        map.set_tiles(&g, tile_files(&g, &dir, [0, 0, 0, 0]), 0.8);
        assert_eq!(middle_pixel(&d), [255, 255, 255]);
        d.set_basemap(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn unreadable_tiles_and_bad_tiles_are_left_out() {
        let (_, g) = placed();
        let map = Basemap::new();
        let bad = Tile { z: 99, x: 0, y: 0 };
        let off = Tile { z: 2, x: 4, y: 0 };
        let missing = Tile { z: 2, x: 1, y: 1 };
        let files = [bad, off, missing]
            .map(|tile| TileFile {
                tile,
                path: "/nonexistent/tile".into(),
            })
            .to_vec();
        map.set_tiles(&g, files, f64::NAN);
        assert_eq!(map.tile_count(), 0);
        assert_eq!(basemap_tile_url("https://x/{z}/{x}/{y}".into(), bad), None);
        assert_eq!(
            basemap_tile_url("https://x/{z}/{x}/{y}".into(), missing).as_deref(),
            Some("https://x/2/1/1")
        );
        assert!(!basemap_tile_valid(b"<html>".to_vec()));
    }
}
