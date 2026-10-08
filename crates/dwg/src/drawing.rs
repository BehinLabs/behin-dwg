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

/// A decoded drawing.
#[derive(Debug)]
pub struct Drawing {
    pub version: Version,
    pub info: FileInfo,
    pub header: Header,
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

impl Drawing {
    pub fn open(path: impl AsRef<Path>) -> Result<Drawing> {
        Drawing::from_bytes(&std::fs::read(path)?)
    }

    pub fn from_bytes(file: &[u8]) -> Result<Drawing> {
        let sections = container::read(file)?;
        let version = sections.version;
        let info = sections.info.clone();
        let header = Header::read(&sections.header, version, &info)?;
        let classes = Classes::read(&sections.classes, version, &info)?;
        let object_map = ObjectMap::read(&sections.handles)?;
        let ctx = Ctx::new(version)
            .with_codepage(Codepage(info.codepage))
            .with_t_nul(header.t_nul);
        let mut objects = Vec::with_capacity(object_map.entries.len());
        let mut errors = Vec::new();
        let mut raw_errors = HashMap::new();
        let mut index = HashMap::with_capacity(object_map.entries.len());
        for &(handle, loc) in &object_map.entries {
            let bytes = usize::try_from(loc)
                .ok()
                .and_then(|l| sections.objects.get(l..))
                .ok_or_else(|| {
                    Error::invalid("object map", format!("location {loc} outside objects"))
                });
            match bytes.and_then(|b| Object::decode(b, ctx, &classes)) {
                Ok(obj) => {
                    index.insert(handle.0, objects.len());
                    objects.push(obj);
                }
                Err(e) => {
                    if let Some(raw) = usize::try_from(loc)
                        .ok()
                        .and_then(|l| sections.objects.get(l..))
                        .and_then(|b| object_bytes(b, version))
                    {
                        raw_errors.insert(handle.0, raw.to_vec());
                    }
                    errors.push((handle, e));
                }
            }
        }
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

    pub fn object(&self, handle: Handle) -> Option<&Object> {
        self.index.get(&handle.0).map(|&i| &self.objects[i])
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
        let mut out = Vec::with_capacity(order.len());
        for (_, h) in order {
            if let Some(o) = self.object(h) {
                out.push((h, o.encode(ctx)?));
            } else if let Some(raw) = self.raw_errors.get(&h.0) {
                out.push((h, raw.clone()));
            }
        }
        Ok(out)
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
            _ => Err(Error::invalid(
                "writer",
                format!("writing {:?} files is not supported yet", self.version),
            )),
        }
    }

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
