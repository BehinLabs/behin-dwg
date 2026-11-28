//! Text encodings: pre-R2007 `T` strings use the drawing codepage (`DWGCODEPAGE`,
//! §3.2.5); R2007+ uses UTF-16LE `TU` strings.

use encoding_rs::Encoding;

/// The `DWGCODEPAGE` index stored in the file header.
///
/// The index → codepage table follows the numbering used by AutoCAD (30 =
/// ANSI_1252 is by far the most common). The spec does not list it; see ERRATA.md.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Codepage(pub u16);

impl Default for Codepage {
    fn default() -> Self {
        Codepage::ANSI_1252
    }
}

impl Codepage {
    /// Codepage 30 (DXF name `ANSI_1252`), the default.
    pub const ANSI_1252: Codepage = Codepage(30);
    const UTF16: u16 = 43;

    /// The DXF name of the codepage, e.g. `"ANSI_1252"`.
    pub fn name(self) -> Option<&'static str> {
        NAMES.get(self.0 as usize).copied()
    }

    /// The codepage with this DXF name (case-insensitive, e.g. `"ansi_1252"`).
    pub fn from_name(name: &str) -> Option<Codepage> {
        NAMES
            .iter()
            .position(|n| n.eq_ignore_ascii_case(name.trim()))
            .map(|i| Codepage(i as u16))
    }

    /// Whether `s` can be stored in this codepage without loss.
    pub fn can_encode(self, s: &str) -> bool {
        s.is_ascii() || self.0 == Self::UTF16 || !self.encoding().encode(s).2
    }

    fn encoding(self) -> &'static Encoding {
        use encoding_rs::*;
        match self.0 {
            3 => ISO_8859_2,
            4 => ISO_8859_3,
            5 => ISO_8859_4,
            6 => ISO_8859_5,
            7 => ISO_8859_6,
            8 => ISO_8859_7,
            9 => ISO_8859_8,
            10 | 33 => WINDOWS_1254,
            22 | 38 => SHIFT_JIS,
            23 => MACINTOSH,
            24 | 41 => BIG5,
            25 | 40 => EUC_KR,
            27 => IBM866,
            28 => WINDOWS_1250,
            29 => WINDOWS_1251,
            31 | 39 => GBK,
            32 => WINDOWS_1253,
            34 => WINDOWS_1255,
            35 => WINDOWS_1256,
            36 => WINDOWS_1257,
            37 => WINDOWS_874,
            44 => WINDOWS_1258,
            // ASCII, ISO-8859-1, 1252, and codepages encoding_rs lacks (DOS 437/850/…,
            // Johab). Non-ASCII bytes in the latter decode imperfectly.
            _ => WINDOWS_1252,
        }
    }

    /// Decode codepage bytes, dropping trailing NULs.
    pub fn decode(self, bytes: &[u8]) -> String {
        let end = bytes.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
        let bytes = &bytes[..end];
        if self.0 == Self::UTF16 {
            let units: Vec<u16> = bytes
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            return String::from_utf16_lossy(&units);
        }
        if bytes.is_ascii() {
            return String::from_utf8_lossy(bytes).into_owned();
        }
        self.encoding()
            .decode_without_bom_handling(bytes)
            .0
            .into_owned()
    }

    /// Encode for a `T` field. AutoCAD does not NUL-terminate `T` strings.
    pub fn encode(self, s: &str) -> Vec<u8> {
        if s.is_empty() {
            return Vec::new();
        }
        if self.0 == Self::UTF16 {
            s.encode_utf16().flat_map(u16::to_le_bytes).collect()
        } else if s.is_ascii() {
            s.as_bytes().to_vec()
        } else {
            self.encoding().encode(s).0.into_owned()
        }
    }
}

const NAMES: [&str; 45] = [
    "UTF8",
    "US_ASCII",
    "ISO_8859_1",
    "ISO_8859_2",
    "ISO_8859_3",
    "ISO_8859_4",
    "ISO_8859_5",
    "ISO_8859_6",
    "ISO_8859_7",
    "ISO_8859_8",
    "ISO_8859_9",
    "DOS437",
    "DOS850",
    "DOS852",
    "DOS855",
    "DOS857",
    "DOS860",
    "DOS861",
    "DOS863",
    "DOS864",
    "DOS865",
    "DOS869",
    "DOS932",
    "MACINTOSH",
    "BIG5",
    "KSC5601",
    "JOHAB",
    "DOS866",
    "ANSI_1250",
    "ANSI_1251",
    "ANSI_1252",
    "GB2312",
    "ANSI_1253",
    "ANSI_1254",
    "ANSI_1255",
    "ANSI_1256",
    "ANSI_1257",
    "ANSI_874",
    "ANSI_932",
    "ANSI_936",
    "ANSI_949",
    "ANSI_950",
    "ANSI_1361",
    "ANSI_1200",
    "ANSI_1258",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let cp = Codepage::ANSI_1252;
        assert_eq!(cp.name(), Some("ANSI_1252"));
        assert_eq!(cp.encode("Ø 1€"), b"\xD8 1\x80");
        assert_eq!(cp.decode(b"\xD8 1\x80\0"), "Ø 1€");
        assert_eq!(cp.encode(""), b"");
        assert_eq!(Codepage(29).decode(&Codepage(29).encode("Слой")), "Слой");
    }
}
