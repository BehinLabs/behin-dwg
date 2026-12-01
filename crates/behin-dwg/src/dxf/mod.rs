//! DXF: reading and writing the text and binary DXF formats, and converting
//! between DXF and the DWG object model.

pub mod aci;
pub mod bodies;
pub mod header;
pub mod header_codes;
pub mod io;
pub mod legacy;
mod procedural;
pub mod read;
pub mod sab;
pub mod spline_fit;
pub mod subset;
pub mod table_records;
pub mod tables;
pub mod tags;
pub mod write;
