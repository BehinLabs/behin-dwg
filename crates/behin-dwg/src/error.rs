use thiserror::Error;

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Everything that can go wrong reading, converting or writing a drawing.
///
/// New variants may be added in a minor release: match with a wildcard arm.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
    /// A read ran past the end of the available data (or past an imposed bit limit).
    #[error("unexpected end of data at bit {bit} (needed {needed} more bits)")]
    Eof { bit: u64, needed: u64 },

    #[error("unsupported or unknown version string {0:?}")]
    UnsupportedVersion([u8; 6]),

    /// Structurally invalid data: bad sentinel, impossible size, unused bit code, etc.
    #[error("invalid {what}: {detail}")]
    Invalid { what: &'static str, detail: String },

    #[error("checksum mismatch in {what}: expected {expected:#x}, computed {computed:#x}")]
    Checksum {
        what: &'static str,
        expected: u64,
        computed: u64,
    },

    /// Password-protected drawings; the spec does not describe the encryption.
    #[error("encrypted drawings are not supported")]
    Encrypted,

    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl Error {
    pub(crate) fn invalid(what: &'static str, detail: impl Into<String>) -> Self {
        Error::Invalid {
            what,
            detail: detail.into(),
        }
    }
}
