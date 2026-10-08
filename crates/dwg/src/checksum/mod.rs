//! Checksums and CRCs used by the various DWG containers.
//!
//! | Function              | Spec   | Used by                                   |
//! |-----------------------|--------|-------------------------------------------|
//! | [`crc8`]              | §2.14.1| R13–R15 header/sections, object CRCs (all) |
//! | [`crc32`]             | §2.14.2| R2004+ file header                         |
//! | [`page_checksum`]     | §4.2   | R2004-family page headers                  |
//! | [`page_checksum_r21`] | §5.4.1 | R2007 data pages                           |
//! | [`crc64_normal`], [`crc64_mirrored`] | §5.12 | R2007 file header and pages |

mod adler;
mod crc;
mod random;

pub use adler::{page_checksum, page_checksum_r21};
pub use crc::{crc8, crc32, crc64_mirrored, crc64_normal, update_seed1, update_seed2};
pub use random::RandomEncoder;
