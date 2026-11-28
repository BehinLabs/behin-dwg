//! Everything between a decoded drawing and pixels or vector files, with no
//! window system: the scene (primitives per view), shading, text outlines and
//! the SVG, PDF, GeoJSON and KML writers. Used by the viewer and by `behin-dwg`.

#![warn(missing_docs)]

pub mod basemap;
pub mod export;
pub mod fonts;
pub mod geojson;
pub mod kml;
pub mod label;
pub mod measure;
pub mod pdf;
pub mod picture;
pub mod points;
pub mod raster;
pub mod scene;
pub mod shade;
pub mod shaping;
pub mod shx;
pub mod shx_text;
pub mod snap;
pub mod survey;
pub mod svg;
pub mod texture;
pub mod turn;
