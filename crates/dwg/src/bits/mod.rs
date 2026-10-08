//! Bit-level codecs for the data forms of spec §2.

mod io;
mod reader;
mod streams;
mod trace;
mod types;
mod writer;

pub use io::{BitIo, Ctx, Decoder, Encoder, Rest, StrStyle};
pub use reader::BitReader;
pub use streams::{append_string_stream, find_string_stream};
pub use trace::Traced;
pub use types::{CmColor, Handle, HandleRef, Point2, Point3};
pub use writer::BitWriter;

#[cfg(test)]
mod tests;
