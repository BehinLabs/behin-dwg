use crate::error::{Error, Result};

/// DWG file format versions covered by the Open Design Specification (§3.2.1).
///
/// Variants are ordered chronologically, so `v >= Version::R2007` style checks
/// mirror the spec's "R2007+" annotations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Version {
    /// AC1012.
    R13,
    /// AC1014.
    R14,
    /// R2000, also called R15.
    R2000,
    /// R2004, also called R18.
    R2004,
    /// R2007, also called R21.
    R2007,
    /// R2010, also called R24.
    R2010,
    /// R2013, also called R27.
    R2013,
    /// R2018 (AC1032).
    R2018,
}

impl Version {
    /// Every supported version, oldest first.
    pub const ALL: [Version; 8] = [
        Version::R13,
        Version::R14,
        Version::R2000,
        Version::R2004,
        Version::R2007,
        Version::R2010,
        Version::R2013,
        Version::R2018,
    ];

    /// The 6-byte magic at the start of the file, e.g. `b"AC1015"`.
    pub const fn magic(self) -> &'static [u8; 6] {
        match self {
            Version::R13 => b"AC1012",
            Version::R14 => b"AC1014",
            Version::R2000 => b"AC1015",
            Version::R2004 => b"AC1018",
            Version::R2007 => b"AC1021",
            Version::R2010 => b"AC1024",
            Version::R2013 => b"AC1027",
            Version::R2018 => b"AC1032",
        }
    }

    /// The version whose [`Version::magic`] matches the first six bytes of `magic` (shorter input is zero padded); [`Error::UnsupportedVersion`] otherwise.
    pub fn from_magic(magic: &[u8]) -> Result<Version> {
        let mut m = [0u8; 6];
        let n = magic.len().min(6);
        m[..n].copy_from_slice(&magic[..n]);
        Version::ALL
            .into_iter()
            .find(|v| v.magic() == &m)
            .ok_or(Error::UnsupportedVersion(m))
    }

    /// Detect the version from the start of a file.
    /// Parse a version name: `R2000`, `2000`, `AC1015`, `r14`, `R2018`, …
    pub fn parse(name: &str) -> Option<Version> {
        let n = name.trim().to_ascii_uppercase();
        if n.starts_with("AC") {
            return Version::from_magic(n.as_bytes()).ok();
        }
        Some(match n.trim_start_matches('R') {
            "13" => Version::R13,
            "14" => Version::R14,
            "2000" | "2002" | "15" => Version::R2000,
            "2004" | "2005" | "2006" | "18" => Version::R2004,
            "2007" | "2008" | "2009" | "21" => Version::R2007,
            "2010" | "2011" | "2012" | "24" => Version::R2010,
            "2013" | "2014" | "2015" | "2016" | "2017" | "27" => Version::R2013,
            "2018" | "2019" | "2020" | "2021" | "2022" | "2023" | "2024" | "2025" | "32" => {
                Version::R2018
            }
            _ => return None,
        })
    }

    /// The version from the first six bytes of `file`; [`Error::UnsupportedVersion`] if they are not a known magic.
    pub fn detect(file: &[u8]) -> Result<Version> {
        Version::from_magic(file.get(..6).unwrap_or(file))
    }

    /// The container layout used to store sections in the file.
    pub const fn container(self) -> Container {
        match self {
            Version::R13 | Version::R14 | Version::R2000 => Container::R13,
            Version::R2007 => Container::R2007,
            Version::R2004 | Version::R2010 | Version::R2013 | Version::R2018 => Container::R2004,
        }
    }

    /// R2007+ objects keep strings in a separate string stream, encoded as UTF-16LE (`TU`).
    pub const fn has_string_stream(self) -> bool {
        matches!(
            self,
            Version::R2007 | Version::R2010 | Version::R2013 | Version::R2018
        )
    }
}

/// The three physical file organisations described by the spec.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Container {
    /// R13–R15: flat file with section-locator records (§3).
    R13,
    /// R2004, R2010, R2013, R2018: paged, LZ77 compressed (§4, §6–8).
    R2004,
    /// R2007: paged, Reed-Solomon encoded, different LZ77 (§5).
    R2007,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn magic_roundtrip_and_order() {
        for v in Version::ALL {
            assert_eq!(Version::from_magic(v.magic()).unwrap(), v);
        }
        assert!(Version::R2000 < Version::R2004);
        assert!(Version::R2018 > Version::R2013);
        assert!(matches!(
            Version::from_magic(b"AC1009"),
            Err(Error::UnsupportedVersion(_))
        ));
        assert_eq!(Version::R2010.container(), Container::R2004);
    }
}
