use thiserror::Error;

/// `Result` with this crate's [`Error`](enum@Error) as the default error type.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Everything that can go wrong reading, converting or writing a drawing.
///
/// New variants may be added in a minor release: match with a wildcard arm.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
    /// A read ran past the end of the available data (or past an imposed bit limit).
    #[error("unexpected end of data at bit {bit} (needed {needed} more bits)")]
    Eof {
        /// Bit position (from the start of the stream) where the read failed.
        bit: u64,
        /// How many more bits the read needed.
        needed: u64,
    },

    /// The six leading bytes of the file are not a known `ACxxxx` version string.
    #[error("unsupported or unknown version string {0:?}")]
    UnsupportedVersion([u8; 6]),

    /// Structurally invalid data: bad sentinel, impossible size, unused bit code, etc.
    #[error("invalid {what}: {detail}")]
    Invalid {
        /// What was being read or validated.
        what: &'static str,
        /// What is wrong with it.
        detail: String,
    },

    /// A stored checksum or CRC disagrees with the one computed from the data.
    #[error("checksum mismatch in {what}: expected {expected:#x}, computed {computed:#x}")]
    Checksum {
        /// What the checksum covers.
        what: &'static str,
        /// The value stored in the file.
        expected: u64,
        /// The value computed from the data.
        computed: u64,
    },

    /// Password-protected drawings; the spec does not describe the encryption.
    #[error("encrypted drawings are not supported")]
    Encrypted,

    /// An I/O error from reading or writing a file.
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
