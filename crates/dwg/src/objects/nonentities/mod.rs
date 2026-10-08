//! Non-entity object bodies (§20.4). Common object data and handles are handled
//! by [`super::ObjectCommon`].

mod dictionary;
mod dimstyle;
mod layout;
mod misc;
mod support;
mod table;
mod tables;

pub use dictionary::*;
pub use dimstyle::*;
pub use layout::*;
pub use misc::*;
pub use support::*;
pub use table::*;
pub use tables::*;
