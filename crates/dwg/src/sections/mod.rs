//! Parsers for the logical sections (identical across containers).

pub mod classes;
pub mod framed;
pub mod handles;
pub mod header;
pub mod header_vars;

pub use classes::{Class, Classes};
pub use handles::ObjectMap;
pub use header::{Header, Value};
