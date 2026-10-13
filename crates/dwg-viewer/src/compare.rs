//! Comparing two drawings by object: what was added, removed, or changed
//! between them. Objects are matched by handle, which a DWG or DXF keeps
//! from one save to the next.

use std::collections::HashMap;

use dwg::objects::Object;
use dwg::Drawing;

/// One object in a comparison: its handle and type, for listing.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub handle: u64,
    pub type_name: String,
}

/// The differences from drawing A to drawing B.
#[derive(Debug, Default, PartialEq)]
pub struct Diff {
    /// In B only.
    pub added: Vec<Entry>,
    /// In A only.
    pub removed: Vec<Entry>,
    /// In both, with different data.
    pub changed: Vec<Entry>,
}

/// Compares `a` (the drawing open now) with `b` (the other one).
pub fn diff(a: &Drawing, b: &Drawing) -> Diff {
    let in_a: HashMap<u64, &Object> = a.objects.iter().map(|o| (o.handle.value, o)).collect();
    let in_b: HashMap<u64, &Object> = b.objects.iter().map(|o| (o.handle.value, o)).collect();
    let entry = |h: u64, o: &Object| Entry {
        handle: h,
        type_name: o.type_name.clone(),
    };
    let mut d = Diff::default();
    for o in &b.objects {
        let h = o.handle.value;
        match in_a.get(&h) {
            None => d.added.push(entry(h, o)),
            Some(old) if *old != o => d.changed.push(entry(h, o)),
            Some(_) => {}
        }
    }
    for o in &a.objects {
        if !in_b.contains_key(&o.handle.value) {
            d.removed.push(entry(o.handle.value, o));
        }
    }
    for list in [&mut d.added, &mut d.removed, &mut d.changed] {
        list.sort_by(|x, y| x.type_name.cmp(&y.type_name).then(x.handle.cmp(&y.handle)));
    }
    d
}

/// Reads a DWG or DXF file into a drawing (no geometry is built).
pub fn open(path: &std::path::Path) -> Result<Drawing, String> {
    let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if data.starts_with(b"AC10") {
        Drawing::from_bytes(&data).map_err(|e| format!("{}: {e}", path.display()))
    } else {
        dwg::dxf::read::read(&data, &dwg::dxf::read::ReadOptions::default())
            .map(|(d, _)| d)
            .map_err(|e| format!("{}: {e}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drawing_compared_with_itself_has_no_differences() {
        let dxf = b"0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1027\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nENDSEC\n0\nEOF\n";
        let (d, _) = dwg::dxf::read::read(dxf, &dwg::dxf::read::ReadOptions::default())
            .expect("a minimal DXF reads");
        assert_eq!(diff(&d, &d), Diff::default());
    }
}
