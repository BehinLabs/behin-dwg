//! The modeller (ACIS) data of a drawing's solids, regions and surfaces: in
//! the AcDs section for R2013+, else in each object.

use std::borrow::Cow;
use std::collections::HashMap;

use behin_dwg::Drawing;
use behin_dwg::objects::Object;
use behin_dwg::sections::datastorage::DataStorage;

/// The AcDs section and where each object's record is in it: a solid's data
/// is found at once, not by a walk over every record (thousands, once per
/// solid).
#[derive(Default)]
pub(super) struct Modeller {
    ds: Option<DataStorage>,
    /// Index into the section's records by object handle: the first record
    /// of each handle, as [`DataStorage::record`] finds it.
    at: HashMap<u64, usize>,
}

impl Modeller {
    /// The drawing's AcDs section, indexed. One that cannot be read is
    /// reported and taken as absent: each object's own data is used.
    pub fn read(drawing: &Drawing) -> Modeller {
        let ds = match drawing.data_storage() {
            None => None,
            Some(Ok(ds)) => Some(ds),
            Some(Err(e)) => {
                eprintln!("behin-dwg-render: the AcDs section (modeller data) is unreadable: {e}");
                None
            }
        };
        Modeller::of(ds)
    }

    fn of(ds: Option<DataStorage>) -> Modeller {
        let mut at = HashMap::new();
        if let Some(d) = &ds {
            for (k, (h, _)) in d.records.iter().enumerate() {
                at.entry(*h).or_insert(k);
            }
        }
        Modeller { ds, at }
    }

    fn record(&self, handle: u64) -> Option<&[u8]> {
        let k = *self.at.get(&handle)?;
        self.ds.as_ref().map(|d| &d.records[k].1[..])
    }

    /// The bytes [`Drawing::modeller_data`] gives `o`, borrowed when they
    /// are the section's.
    pub fn bytes(&self, drawing: &Drawing, o: &Object) -> Option<Cow<'_, [u8]>> {
        match self.record(o.handle.value) {
            Some(r) => Some(Cow::Borrowed(r)),
            None => drawing.modeller_data(o, None).map(Cow::Owned),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section(records: &[(u64, &[u8])]) -> DataStorage {
        DataStorage {
            records: records.iter().map(|&(h, b)| (h, b.to_vec())).collect(),
            ..Default::default()
        }
    }

    /// Each handle finds the record the section's own lookup finds (the
    /// first, when a handle has two), and its size.
    #[test]
    fn a_handle_finds_the_record_the_section_would() {
        let ds = section(&[(7, b"seven"), (3, b"three!"), (7, b"again"), (9, b"")]);
        let m = Modeller::of(Some(ds.clone()));
        for h in [3, 7, 9, 4] {
            assert_eq!(m.record(h), ds.record(h), "handle {h}");
        }
        assert_eq!(m.record(7), Some(&b"seven"[..]));
    }

    #[test]
    fn no_section_finds_nothing() {
        let m = Modeller::of(None);
        assert_eq!(m.record(1), None);
    }
}
