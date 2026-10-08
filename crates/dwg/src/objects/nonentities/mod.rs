//! Non-entity object bodies (§20.4). Common object data and handles are handled
//! by [`super::ObjectCommon`].

mod dictionary;
mod dimstyle;
mod tables;

pub use dictionary::*;
pub use dimstyle::*;
pub use tables::*;
