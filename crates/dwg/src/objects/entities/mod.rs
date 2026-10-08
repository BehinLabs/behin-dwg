//! Entity bodies (§20.4). Each `io` follows its spec table line by line.
//!
//! Common entity data and handles are handled by [`super::EntityCommon`]; these
//! contain only the type-specific fields.

mod basic;
mod block;
mod dimension;
mod insert;
mod polyline;
mod text;

pub use basic::*;
pub use block::*;
pub use dimension::*;
pub use insert::*;
pub use polyline::*;
pub use text::*;
