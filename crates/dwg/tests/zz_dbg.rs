#[test]
fn dbg() {
    for f in ["example_2000.dwg", "example_2013.dwg"] {
        let path = format!("{}/../../corpus/libredwg/{f}", env!("CARGO_MANIFEST_DIR"));
        let d = dwg::Drawing::open(path).unwrap();
        for (h, e) in d.errors.iter() {
            let loc = d.object_map.entries.iter().find(|x| x.0 == *h).unwrap().1;
            let mut r = dwg::bits::BitReader::new(&d.sections.objects[loc as usize..]);
            r.ms().unwrap();
            if d.version >= dwg::Version::R2010 {
                r.umc().unwrap();
            }
            let t = r.ot(d.version).unwrap();
            eprintln!(
                "{f}: {h:?} type {t} {} : {e}",
                dwg::objects::types::fixed_name(t)
                    .map(String::from)
                    .or(d.classes.by_type(t).map(|c| c.dxf_name.clone()))
                    .unwrap_or_default()
            );
        }
        for o in d.objects.iter().filter(|o| o.type_name == "MLEADERSTYLE") {
            eprintln!(
                "{f}: {:X} rest data {} {:02x?} handles {}",
                o.handle.value,
                o.rest.data.bit_len(),
                o.rest.data.as_bytes(),
                o.rest.handles.bit_len()
            );
        }
    }
}
