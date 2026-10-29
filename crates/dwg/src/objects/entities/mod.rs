//! Entity bodies (§20.4). Each `io` follows its spec table line by line.
//!
//! Common entity data and handles are handled by [`super::EntityCommon`]; these
//! contain only the type-specific fields.

mod acis;
mod annotation;
mod basic;
mod block;
mod curves;
mod dimension;
mod hatch;
mod image;
mod insert;
mod lwpolyline;
mod material;
mod mesh;
mod mleader;
mod polyline;
mod procedural;
mod table;
mod text;
mod viewport;

pub use acis::*;
pub use annotation::*;
pub use basic::*;
pub use block::*;
pub use curves::*;
pub use dimension::*;
pub use hatch::*;
pub use image::*;
pub use insert::*;
pub use lwpolyline::*;
pub use material::*;
pub use mesh::*;
pub use mleader::*;
pub use polyline::*;
pub use procedural::*;
pub use table::*;
pub use text::*;
pub use viewport::*;
