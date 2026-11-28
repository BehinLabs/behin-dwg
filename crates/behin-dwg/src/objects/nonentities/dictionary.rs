use crate::bits::{BitIo, HandleRef};
use crate::error::Result;
use crate::objects::Body;
use crate::objects::common::io_opt_handle;
use crate::objects::fields;
use crate::version::Version;

/// §20.4.44 DICTIONARY (42) and §20.4.45 DICTIONARYWDFLT.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Dictionary {
    /// R14 only: an unknown byte (always 0).
    pub r14_unknown: u8,
    /// R2000+.
    pub cloning_flag: i16,
    /// Hard-owner flag (DXF 280): non-zero when the entries are hard-owned by the dictionary.
    pub hard_owner: u8,
    /// (name, item handle) pairs.
    pub entries: Vec<(String, HandleRef)>,
    /// DICTIONARYWDFLT: the default entry.
    pub default_entry: Option<HandleRef>,
    with_default: bool,
}

impl Dictionary {
    /// An empty DICTIONARYWDFLT (dictionary with a default entry).
    pub fn with_default() -> Self {
        Dictionary {
            with_default: true,
            ..Default::default()
        }
    }
}

impl Body for Dictionary {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let v = s.version();
        let n = fields::count_bl(s, self.entries.len())?;
        // DICTIONARYWDFLT uses the R2000 layout even in R13/R14 files.
        if v == Version::R14 && !self.with_default {
            s.rc(&mut self.r14_unknown)?;
        }
        if v >= Version::R2000 || self.with_default {
            s.bs(&mut self.cloning_flag)?;
            s.rc(&mut self.hard_owner)?;
        }
        if s.is_reading() {
            self.entries = Vec::new();
            for _ in 0..n {
                let mut name = String::new();
                s.tv(&mut name)?;
                self.entries.push((name, HandleRef::default()));
            }
        } else {
            for (name, _) in &mut self.entries {
                s.tv(name)?;
            }
        }
        for (_, h) in &mut self.entries {
            s.handle(h)?;
        }
        io_opt_handle(s, self.with_default, &mut self.default_entry)
    }
}
