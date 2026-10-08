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
    /// Objects that could not be decoded (corrupt data), with the reason.
    pub errors: Vec<(Handle, Error)>,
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
                Err(e) => errors.push((handle, e)),
            }
        }
        Ok(Drawing {
            version,
            info,
            header,
            classes,
            objects,
            errors,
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
}
