//! The top-level reading API.

use std::collections::HashMap;
use std::path::Path;

use crate::bits::{Ctx, Handle};
use crate::container::{self, FileInfo, Sections};
use crate::error::{Error, Result};
use crate::objects::Object;
use crate::sections::{Classes, Header, ObjectMap};
use crate::text::Codepage;
use crate::version::Version;
use rayon::prelude::*;

/// Objects decoded between two progress reports (and in parallel at a time).
const OBJECT_BATCH: usize = 2048;

/// The stages of loading a drawing, reported by
/// [`Drawing::from_bytes_with_progress`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LoadStage {
    /// Reading the container: decompressing and checking the sections.
    Container,
    /// Header variables, classes and the object map.
    Sections,
    /// Decoding the objects: `done` of `total`.
    Objects,
}

/// A decoded drawing.
#[derive(Debug)]
pub struct Drawing {
    /// File format version the drawing was read as (or will be written as).
    pub version: Version,
    /// Fixed file header fields kept beyond the container itself (maintenance versions, writing application version, and similar).
    pub info: FileInfo,
    /// Header (system) variables.
    pub header: Header,
    /// Class table: the custom (non-built-in) object classes the drawing uses.
    pub classes: Classes,
    /// Objects in object-map order.
    pub objects: Vec<Object>,
    /// Objects that could not be decoded (corrupt data), with the reason. Their
    /// original bytes are written back unchanged.
    pub errors: Vec<(Handle, Error)>,
    raw_errors: HashMap<u64, Vec<u8>>,
    /// The object map as read (keeps its chunk layout for writing).
    pub object_map: ObjectMap,
    /// The raw sections the drawing was decoded from.
    pub sections: Sections,
    index: HashMap<u64, usize>,
}

/// The raw bytes of a named section, from a container's sections.
fn named_section<'a>(sections: &'a Sections, name: &str) -> Option<&'a [u8]> {
    match &sections.layout {
        container::Layout::R13(l) => {
            let n = match name {
                "AcDb:Template" => 4,
                "AcDb:AuxHeader" => 5,
                "AcDb:Preview" => return (!l.image.is_empty()).then_some(&l.image[..]),
                _ => return None,
            };
            l.raw_locators.iter().find(|r| r.0 == n).map(|r| &r.1[..])
        }
        container::Layout::R2004(c) => c.sections.iter().find(|s| s.0 == name).map(|s| &s.1[..]),
        container::Layout::R2007(c) => c.data.iter().find(|s| s.0 == name).map(|s| &s.1[..]),
    }
}

impl Drawing {
    /// Reads and decodes the drawing at `path`; see [`Drawing::from_bytes`].
    pub fn open(path: impl AsRef<Path>) -> Result<Drawing> {
        Drawing::from_bytes(&std::fs::read(path)?)
    }

    /// Decodes a drawing from the complete bytes of a DWG file.
    pub fn from_bytes(file: &[u8]) -> Result<Drawing> {
        Drawing::from_bytes_with_progress(file, &mut |_, _, _| {})
    }

    /// Like [`Drawing::from_bytes`], reporting `(stage, done, total)` as it
    /// goes. While decoding objects it is called about every half percent.
    pub fn from_bytes_with_progress(
        file: &[u8],
        progress: &mut dyn FnMut(LoadStage, usize, usize),
    ) -> Result<Drawing> {
        progress(LoadStage::Container, 0, 1);
        if crate::r12::is_r12(file) {
            return crate::r12::read(file);
        }
        let sections = container::read(file)?;
        progress(LoadStage::Sections, 0, 1);
        let version = sections.version;
        let info = sections.info.clone();
        let header = Header::read(&sections.header, version, &info)?;
        let classes = Classes::read(&sections.classes, version, &info)?;
        let object_map = ObjectMap::read(&sections.handles)?;
        let ctx = Ctx::new(version)
            .with_codepage(Codepage(info.codepage))
            .with_t_nul(header.t_nul);
        let total = object_map.entries.len();
        let mut objects = Vec::with_capacity(total);
        let mut errors = Vec::new();
        let mut raw_errors = HashMap::new();
        let mut index = HashMap::with_capacity(total);
        // Objects decode independently of each other, so each batch is decoded
        // in parallel and then filed in the map's order.
        let decode = |&(handle, loc): &(Handle, u64)| {
            let bytes = usize::try_from(loc)
                .ok()
                .and_then(|l| sections.objects.get(l..))
                .ok_or_else(|| {
                    Error::invalid("object map", format!("location {loc} outside objects"))
                });
            match bytes.and_then(|b| Object::decode(b, ctx, &classes)) {
                Ok(obj) => (handle, Ok(obj)),
                Err(e) => {
                    let raw = usize::try_from(loc)
                        .ok()
                        .and_then(|l| sections.objects.get(l..))
                        .and_then(|b| object_bytes(b, version))
                        .map(|r| r.to_vec());
                    (handle, Err((e, raw)))
                }
            }
        };
        for (b, batch) in object_map.entries.chunks(OBJECT_BATCH).enumerate() {
            progress(LoadStage::Objects, b * OBJECT_BATCH, total);
            let decoded: Vec<_> = batch.par_iter().map(decode).collect();
            for (handle, result) in decoded {
                match result {
                    Ok(obj) => {
                        index.insert(handle.0, objects.len());
                        objects.push(obj);
                    }
                    Err((e, raw)) => {
                        if let Some(raw) = raw {
                            raw_errors.insert(handle.0, raw);
                        }
                        errors.push((handle, e));
                    }
                }
            }
        }
        progress(LoadStage::Objects, total, total);
        Ok(Drawing {
            version,
            info,
            header,
            classes,
            objects,
            errors,
            raw_errors,
            object_map,
            sections,
            index,
        })
    }

    /// A drawing built from parts (for example converted from DXF) with new
    /// containers. `objects` may be in any order; the object map is sorted by
    /// handle.
    pub fn from_parts(
        version: Version,
        info: FileInfo,
        header: Header,
        classes: Classes,
        mut objects: Vec<Object>,
        sections: Sections,
    ) -> Drawing {
        objects.sort_by_key(|o| o.handle.value);
        // R2004+ object sections start with RL 0x0DCA, which locations count
        // from; R13–R15 locations are file offsets assigned when writing.
        let prefix = if version >= Version::R2004 { 4 } else { 0 };
        let mut sections = sections;
        if version >= Version::R2004 {
            sections.objects = 0x0DCAu32.to_le_bytes().to_vec();
        }
        let object_map = ObjectMap {
            entries: objects
                .iter()
                .map(|o| (Handle(o.handle.value), prefix))
                .collect(),
            chunk_lens: Vec::new(),
            tail: Vec::new(),
        };
        let index = objects
            .iter()
            .enumerate()
            .map(|(i, o)| (o.handle.value, i))
            .collect();
        Drawing {
            version,
            info,
            header,
            classes,
            objects,
            errors: Vec::new(),
            raw_errors: HashMap::new(),
            object_map,
            sections,
            index,
        }
    }

    /// Frees the raw objects buffer the drawing was decoded from (for R13–R15
    /// the whole file, for R2004+ the decompressed `AcDb:AcDbObjects`
    /// section), keeping only the bytes before the first object, which
    /// [`Drawing::to_bytes`] writes back. The objects are already decoded, so
    /// a viewer has no further use for it; on a large drawing it is tens of
    /// megabytes. Writing gives the same bytes as before. Re-decoding from
    /// [`Sections::objects`] (as `behin-dwg trace` does) needs a drawing that
    /// kept it.
    pub fn release_object_bytes(&mut self) {
        let first = self
            .object_map
            .entries
            .iter()
            .map(|e| e.1)
            .min()
            .and_then(|l| usize::try_from(l).ok())
            .unwrap_or(0);
        let objects = &mut self.sections.objects;
        objects.truncate(first);
        objects.shrink_to_fit();
    }

    /// Looks up an object by handle; `None` if the handle is not in the drawing.
    pub fn object(&self, handle: Handle) -> Option<&Object> {
        self.index.get(&handle.0).map(|&i| &self.objects[i])
    }

    /// The raw bytes of a named section (`"AcDb:SummaryInfo"`, …). For R13–R15,
    /// `AcDb:AuxHeader` and `AcDb:Template` are the locator-5 and locator-4 data,
    /// and `AcDb:Preview` the image at the image seeker.
    pub fn section(&self, name: &str) -> Option<&[u8]> {
        named_section(&self.sections, name)
    }

    /// The thumbnail images (§14).
    pub fn preview(&self) -> Option<Result<Vec<crate::sections::preview::PreviewImage>>> {
        let data = self.section("AcDb:Preview")?;
        let base = crate::sections::preview::base_of(data)?;
        Some(crate::sections::preview::read(data, base))
    }

    /// The R2013+ DataStorage section (§24): SAB streams of REGION/3DSOLID/BODY
    /// and layout thumbnails, keyed by handle.
    pub fn data_storage(&self) -> Option<Result<crate::sections::datastorage::DataStorage>> {
        self.section("AcDb:AcDsPrototype_1b")
            .map(crate::sections::datastorage::DataStorage::read)
    }

    /// The ACIS data of a REGION, 3DSOLID, BODY or one of the surface types,
    /// as bytes for [`crate::acis::parse`]: from the AcDs section (`ds`, R2013+)
    /// or from the object itself. SAT text is returned decoded.
    pub fn modeller_data(
        &self,
        o: &Object,
        ds: Option<&crate::sections::datastorage::DataStorage>,
    ) -> Option<Vec<u8>> {
        use crate::objects::ObjectData;
        if let Some(r) = ds.and_then(|d| d.record(o.handle.value)) {
            return Some(r.to_vec());
        }
        let data = match (&o.data, o.data.acis()) {
            (_, Some(a)) => a.data.clone(),
            (ObjectData::Unknown, _) if crate::acis::is_modeller_type(&o.type_name) => {
                crate::objects::entities::AcisData::from_rest(&o.rest, self.ctx())
            }
            _ => None,
        }?;
        Some(if data.version == 1 {
            crate::acis::decode_sat_blocks(&data.blocks)
        } else {
            data.blocks.concat()
        })
    }

    /// The colour of an `AcDbColor` object (a colour-book colour an entity
    /// refers to), decoded from its unparsed body: index, true colour and the
    /// colour and book names.
    pub fn color_object(&self, handle: Handle) -> Option<crate::bits::CmColor> {
        use crate::bits::{BitIo, BitReader, Decoder};
        let o = self.object(handle)?;
        if o.type_name != "DBCOLOR" {
            return None;
        }
        let bits = o.rest.data.bit_len();
        if bits < 8 {
            return None;
        }
        let data = BitReader::with_end(o.rest.data.as_bytes(), bits);
        let sb = o.rest.strings.bit_len();
        let strings = (sb > 0).then(|| BitReader::with_end(o.rest.strings.as_bytes(), sb));
        let mut dec = Decoder::split(data, strings, None, self.ctx());
        let mut c = crate::bits::CmColor::default();
        dec.tc(&mut c).ok()?;
        Some(c)
    }

    /// All entities, in object-map order.
    pub fn entities(&self) -> impl Iterator<Item = &Object> {
        self.objects.iter().filter(|o| o.common.is_entity())
    }

    fn ctx(&self) -> Ctx {
        Ctx::new(self.version)
            .with_codepage(Codepage(self.info.codepage))
            .with_t_nul(self.header.t_nul)
    }

    /// Encoded objects in their original file order; new objects (not in the
    /// object map) go last.
    fn encoded_objects(&self) -> Result<Vec<(Handle, Vec<u8>)>> {
        let ctx = self.ctx();
        let mut order: Vec<(u64, Handle)> = self
            .object_map
            .entries
            .iter()
            .map(|&(h, l)| (l, h))
            .collect();
        order.sort();
        // Objects encode independently of each other, so they are encoded in
        // parallel; the first error in file order is the one returned, as
        // when they were encoded one after another.
        let encoded: Vec<Option<Result<Vec<u8>>>> = order
            .par_iter()
            .map(|&(_, h)| match self.object(h) {
                Some(o) => Some(o.encode(ctx)),
                None => self.raw_errors.get(&h.0).map(|raw| Ok(raw.clone())),
            })
            .collect();
        order
            .iter()
            .zip(encoded)
            .filter_map(|(&(_, h), e)| e.map(|bytes| bytes.map(|b| (h, b))))
            .collect()
    }

    /// Whether a REGION, 3DSOLID, BODY or surface holds ACIS data that a DWG
    /// of this version cannot carry. [`Drawing::to_bytes`] writes the R2013+
    /// DataStorage section for such bodies, so this is false unless that is
    /// turned off ([`datastorage::write_enabled`](crate::sections::datastorage::write_enabled)):
    /// then it is an R2013+ drawing read from DXF for viewing.
    pub fn has_unwritable_acis(&self) -> bool {
        !crate::sections::datastorage::write_enabled() && !self.stray_acis().is_empty()
    }

    /// R2013+ bodies whose ACIS data has no place in the file yet (bodies
    /// read from DXF: SAB data in the object, no in-stream data of their own).
    fn stray_acis(&self) -> Vec<&Object> {
        if self.version < Version::R2013 {
            return Vec::new();
        }
        self.objects
            .iter()
            .filter(|o| {
                o.data
                    .acis()
                    .is_some_and(|a| a.data.is_some() && a.r2013_data.bit_len() == 0)
            })
            .collect()
    }

    /// The R2013+ DataStorage section to write, when bodies need one: the
    /// records of the section read with the drawing, then the SAB data of
    /// each body that has no place in the file yet (replacing a record of the
    /// same handle). `None` when the section can be kept as it is.
    fn data_storage_section(&self) -> Result<Option<Vec<u8>>> {
        use crate::sections::datastorage::{self, DataStorage};
        if !datastorage::write_enabled() {
            return Ok(None);
        }
        let stray = self.stray_acis();
        if stray.is_empty() {
            return Ok(None);
        }
        let read = match self.data_storage() {
            Some(ds) => ds?.records,
            None => Vec::new(),
        };
        let mut records: Vec<(u64, std::borrow::Cow<[u8]>)> = read
            .into_iter()
            .map(|(h, d)| (h, std::borrow::Cow::Owned(d)))
            .collect();
        records.reserve(stray.len());
        for o in stray {
            let Some(data) = o.data.acis().and_then(|a| a.data.as_ref()) else {
                continue;
            };
            if data.version != 2 {
                return Err(crate::Error::invalid(
                    "ACIS data",
                    format!(
                        "{} {:X} holds SAT text; an R2013+ DWG needs SAB",
                        o.type_name, o.handle.value
                    ),
                ));
            }
            let sab = match &data.blocks[..] {
                [one] => std::borrow::Cow::Borrowed(&one[..]),
                blocks => std::borrow::Cow::Owned(blocks.concat()),
            };
            records.push((o.handle.value, sab));
        }
        DataStorage::write(&records).map(Some)
    }

    /// Serialise the drawing in its own version.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let header = self.header.write(self.version, &self.info)?;
        let classes = self.classes.write(self.version, &self.info)?;
        let objects = self.encoded_objects()?;
        match &self.sections.layout {
            container::Layout::R13(layout) => container::r13::write(
                layout,
                self.version,
                &header,
                &classes,
                &objects,
                &self.object_map,
            ),
            container::Layout::R2004(c) => {
                let (objects_section, map) = self.objects_section(&objects);
                let mut sections = vec![
                    ("AcDb:Header", header),
                    ("AcDb:Classes", classes),
                    ("AcDb:Handles", map.write()),
                    ("AcDb:AcDbObjects", objects_section),
                ];
                if let Some(ds) = self.data_storage_section()? {
                    sections.push(("AcDb:AcDsPrototype_1b", ds));
                }
                container::r2004::write(c, self.version, &sections)
            }
            container::Layout::R2007(c) => {
                let (objects_section, map) = self.objects_section(&objects);
                container::r2007::write(
                    c,
                    self.version,
                    &[
                        ("AcDb:Header", header),
                        ("AcDb:Classes", classes),
                        ("AcDb:Handles", map.write()),
                        ("AcDb:AcDbObjects", objects_section),
                    ],
                )
            }
        }
    }

    /// The R2004+ `AcDb:AcDbObjects` section (its original prefix, normally
    /// `RL 0x0DCA`, then the objects) and the matching object map.
    fn objects_section(&self, objects: &[(Handle, Vec<u8>)]) -> (Vec<u8>, ObjectMap) {
        let first = self
            .object_map
            .entries
            .iter()
            .map(|e| e.1)
            .min()
            .unwrap_or(0) as usize;
        let mut out = self.sections.objects[..first.min(self.sections.objects.len())].to_vec();
        let mut map = self.object_map.clone();
        let mut at = std::collections::HashMap::new();
        for (h, bytes) in objects {
            at.insert(h.0, out.len() as u64);
            out.extend_from_slice(bytes);
        }
        for e in &mut map.entries {
            if let Some(&a) = at.get(&e.0.0) {
                e.1 = a;
            }
        }
        (out, map)
    }

    /// Encodes the drawing (see [`Drawing::to_bytes`]) and writes it to `path`.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<()> {
        std::fs::write(path, self.to_bytes()?)?;
        Ok(())
    }
}

/// The bytes of the object starting at `b`: MS, (R2010+) MC, body and CRC.
fn object_bytes(b: &[u8], version: Version) -> Option<&[u8]> {
    let mut r = crate::bits::BitReader::new(b);
    let size = r.ms().ok()? as usize;
    if version >= Version::R2010 {
        r.umc().ok()?;
    }
    b.get(..(r.position() / 8) as usize + size + 2)
}

/// The thumbnail images of a file, read without decoding its drawing. Empty if
/// the file has none (R12 files have no preview).
pub fn preview_images(file: &[u8]) -> Result<Vec<crate::sections::preview::PreviewImage>> {
    if crate::r12::is_r12(file) {
        return Ok(Vec::new());
    }
    let sections = container::read(file)?;
    let Some(data) = named_section(&sections, "AcDb:Preview") else {
        return Ok(Vec::new());
    };
    match crate::sections::preview::base_of(data) {
        Some(base) => crate::sections::preview::read(data, base),
        None => Ok(Vec::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Objects encoded in parallel come out as one after another would give
    /// them: each object's bytes, in file order; and the file written from
    /// them reads back and writes the same bytes again.
    #[test]
    fn objects_encode_in_file_order() {
        for name in ["subset_entities.dwg", "ole_pictures.dwg"] {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/data")
                .join(name);
            let d = Drawing::open(&path).unwrap();
            let ctx = d.ctx();
            let mut order: Vec<(u64, Handle)> =
                d.object_map.entries.iter().map(|&(h, l)| (l, h)).collect();
            order.sort();
            let serial: Vec<(Handle, Vec<u8>)> = order
                .iter()
                .filter_map(|&(_, h)| match d.object(h) {
                    Some(o) => Some((h, o.encode(ctx).unwrap())),
                    None => d.raw_errors.get(&h.0).map(|r| (h, r.clone())),
                })
                .collect();
            assert!(serial.len() > 10, "{name}: {} objects", serial.len());
            assert!(
                d.encoded_objects().unwrap() == serial,
                "{name}: objects differ"
            );
            let bytes = d.to_bytes().unwrap();
            let again = Drawing::from_bytes(&bytes).unwrap().to_bytes().unwrap();
            assert!(bytes == again, "{name}: the rewritten file differs");
        }
    }

    /// Encoding copies only the fields that go through `io`: an entity's proxy
    /// graphics and EED, written directly, still come back whole.
    #[test]
    fn encoded_entities_keep_graphics_and_eed() {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/subset_entities.dwg");
        let d = Drawing::open(&path).unwrap();
        let ctx = d.ctx();
        let mut o = d
            .objects
            .iter()
            .find(|o| o.common.is_entity() && !o.eed.is_empty())
            .or_else(|| d.objects.iter().find(|o| o.common.is_entity()))
            .unwrap()
            .clone();
        o.graphics = Some((0..4000u32).map(|i| (i * 7) as u8).collect());
        let back = Object::decode(&o.encode(ctx).unwrap(), ctx, &d.classes).unwrap();
        assert_eq!(back.graphics, o.graphics);
        assert_eq!(back.eed, o.eed);
        assert_eq!(back.common, o.common);
        assert_eq!(back.data, o.data);
    }
}
