//! Golden tests built from the hex dumps printed in the specification.

use behin_dwg::Version;
use behin_dwg::container::r13;
use behin_dwg::sections::Header;

/// §9: "Here is a dump of a complete R14 header" (empty14.dwg, the file header plus
/// the header-variables section).
const EMPTY14: &[u8] = include_bytes!("data/spec_empty14_head.bin");

#[test]
fn spec_r14_header_dump() {
    let fh = r13::read_file_header(EMPTY14).unwrap();
    assert_eq!(fh.info.codepage, 30);
    assert_eq!(fh.locators.len(), 5);
    let loc = fh.locators[0];
    assert_eq!((loc.number, loc.seeker, loc.size), (0, 0x58, 0x1ED));

    let section = &EMPTY14[loc.seeker as usize..(loc.seeker + loc.size) as usize];
    let h = Header::read(section, Version::R14, &fh.info).unwrap();
    assert_eq!(h.f64("LTSCALE"), Some(1.0));
    assert_eq!(h.f64("DIMSCALE"), Some(1.0));
    assert_eq!(h.int("TILEMODE"), Some(1));
    assert_eq!(h.handle("BLOCK_CONTROL_OBJECT").map(|r| r.value), Some(1));
    assert_eq!(h.handle("LAYER_CONTROL_OBJECT").map(|r| r.value), Some(2));
    assert_eq!(h.handle("CLAYER").map(|r| r.value), Some(0xF));
    assert_eq!(h.write(Version::R14, &fh.info).unwrap(), section);
}
