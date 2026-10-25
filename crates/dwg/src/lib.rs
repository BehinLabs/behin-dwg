//! Read and write AutoCAD `.dwg` files, versions R13 through R2018 (AC1012–AC1032),
//! following the *Open Design Specification for .dwg files*.
//!
//! Section numbers in comments (e.g. "§2.13") refer to that specification.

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
pub mod error;
pub mod graphics;
pub mod objects;
pub mod ole;
pub mod r12;
pub mod rs;
pub mod sections;
pub mod text;
pub mod version;

pub use drawing::{Drawing, LoadStage};
pub use error::{Error, Result};
pub use version::Version;
