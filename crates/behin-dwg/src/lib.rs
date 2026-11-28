//! Read and write AutoCAD `.dwg` files, versions R13 through R2018 (AC1012–AC1032),
//! following the *Open Design Specification for .dwg files*.
//!
//! Section numbers in comments (e.g. "§2.13") refer to that specification.
//!
//! "AutoCAD", "DWG" and "DXF" are trademarks of their owners; this crate is not
//! affiliated with or endorsed by Autodesk or the Open Design Alliance.
//!
//! # Example
//!
//! Open a drawing, count its entities, convert it to DXF and read that back:
//!
//! ```
//! use behin_dwg::Drawing;
//!
//! # fn main() -> behin_dwg::Result<()> {
//! let drawing = Drawing::open("tests/data/subset_entities.dwg")?;
//! let entities = drawing.entities().count();
//! assert!(entities > 0);
//!
//! let dxf = drawing.to_dxf()?;
//! let again = Drawing::from_dxf(&dxf)?;
//! assert!(again.entities().count() > 0);
//!
//! // Writing back keeps unedited objects byte-identical.
//! let bytes = drawing.to_bytes()?;
//! assert_eq!(Drawing::from_bytes(&bytes)?.entities().count(), entities);
//! # Ok(())
//! # }
//! ```

#![warn(missing_docs)]
#![allow(clippy::chunks_exact_to_as_chunks)] // `chunks_exact` reads as well and predates `as_chunks`

pub mod acis;
pub mod bits;
pub mod checksum;
pub mod compare;
pub mod compress;
pub mod container;
pub mod drawing;
pub mod dxf;
pub mod eed;
/// Error and result types shared by every reader, writer and converter.
pub mod error;
pub mod graphics;
pub mod objects;
pub mod ole;
pub mod r12;
pub mod rs;
pub mod sections;
pub mod text;
/// DWG file format versions (R13 to R2018) and the version-dependent rules.
pub mod version;

pub use drawing::{Drawing, LoadStage};
pub use error::{Error, Result};
pub use version::Version;
