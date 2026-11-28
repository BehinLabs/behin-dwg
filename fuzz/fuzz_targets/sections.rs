//! The byte-level section parsers, EED and proxy graphics. The first byte picks
//! the parser and the version.
#![no_main]
use behin_dwg::Version;
use behin_dwg::sections::{datastorage, info, preview};
use behin_dwg::text::Codepage;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| {
    let Some((&sel, data)) = input.split_first() else {
        return;
    };
    let v = [
        Version::R2000,
        Version::R2004,
        Version::R2007,
        Version::R2018,
    ][(sel >> 4) as usize % 4];
    let cp = Codepage(30);
    match sel % 12 {
        0 => drop(info::SummaryInfo::read(data, v, cp).map(|s| s.write(v, cp))),
        1 => drop(info::AppInfo::read(data, v, cp).map(|s| s.write(v, cp))),
        2 => drop(info::FileDepList::read(data, cp).map(|s| s.write(cp))),
        3 => drop(info::Security::read(data, cp).map(|s| s.write(cp))),
        4 => drop(info::ObjFreeSpace::read(data, v).map(|s| s.write(v))),
        5 => drop(info::AuxHeader::read(data, v).map(|s| s.write())),
        6 => drop(info::Template::read(data, v).map(|s| s.write(v))),
        7 => drop(datastorage::DataStorage::read(data)),
        8 => drop(preview::base_of(data).map(|b| preview::read(data, b))),
        9 => {
            if let Ok(items) = behin_dwg::eed::decode(data, v, cp) {
                drop(behin_dwg::eed::encode(&items, v, cp));
            }
        }
        _ => {
            if let Ok(g) = behin_dwg::graphics::decode(data, cp) {
                assert_eq!(
                    behin_dwg::graphics::encode(&g, cp),
                    data,
                    "graphics re-encode differs"
                );
            }
        }
    }
});
