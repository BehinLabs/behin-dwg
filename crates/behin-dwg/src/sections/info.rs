//! Byte-level informational sections: AcDb:SummaryInfo (§13), AcDb:AppInfo
//! (§16), AcDb:FileDepList (§17), AcDb:RevHistory (§18), AcDb:Security (§19),
//! AcDb:ObjFreeSpace (§21), AcDb:Template (§22), AcDb:AuxHeader (§27).
//!
//! Every parser keeps bytes it does not interpret in `tail`, so `write` returns
//! the original bytes for unedited sections.

use crate::bits::{BitReader, BitWriter};
use crate::error::Result;
use crate::text::Codepage;
use crate::version::Version;

/// A 16-bit-length string: codepage bytes before R2007, UTF-16 from R2007. The
/// stored length includes the terminating NUL.
fn read_str16(r: &mut BitReader, v: Version, cp: Codepage) -> Result<String> {
    let n = r.rs()? as u16 as usize;
    if v.has_string_stream() {
        r.check_bytes(n as u64 * 2)?;
        let units: Vec<u16> = (0..n)
            .map(|_| r.rs().map(|u| u as u16))
            .collect::<Result<_>>()?;
        let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
        Ok(String::from_utf16_lossy(&units[..end]))
    } else {
        Ok(cp.decode(&r.bytes(n)?))
    }
}

fn write_str16(w: &mut BitWriter, s: &str, v: Version, cp: Codepage) {
    if v.has_string_stream() {
        let units: Vec<u16> = s.encode_utf16().chain([0]).collect();
        w.rs(units.len() as i16);
        for u in units {
            w.rs(u as i16);
        }
    } else {
        let mut b = cp.encode(s);
        b.push(0);
        w.rs(b.len() as i16);
        w.bytes(&b);
    }
}

/// A 32-bit-length string without a terminator (codepage bytes).
fn read_str32(r: &mut BitReader, cp: Codepage) -> Result<String> {
    let n = r.rl()? as u32 as usize;
    Ok(cp.decode(&r.bytes(n)?))
}

fn write_str32(w: &mut BitWriter, s: &str, cp: Codepage) {
    let b = cp.encode(s);
    w.rl(b.len() as i32);
    w.bytes(&b);
}

fn tail(r: &mut BitReader) -> Result<Vec<u8>> {
    let n = r.remaining_bytes() as usize;
    r.bytes(n)
}

/// A Julian date and milliseconds, as stored in several sections.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct JulianDate {
    /// Julian day number.
    pub day: i32,
    /// Milliseconds into that day.
    pub ms: i32,
}

impl JulianDate {
    fn read(r: &mut BitReader) -> Result<Self> {
        Ok(JulianDate {
            day: r.rl()?,
            ms: r.rl()?,
        })
    }
    fn write(&self, w: &mut BitWriter) {
        w.rl(self.day);
        w.rl(self.ms);
    }
}

/// §13 AcDb:SummaryInfo.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SummaryInfo {
    /// Drawing title.
    pub title: String,
    /// Drawing subject.
    pub subject: String,
    /// Author.
    pub author: String,
    /// Keywords.
    pub keywords: String,
    /// Comments.
    pub comments: String,
    /// Name of the user who last saved the drawing.
    pub last_saved_by: String,
    /// Revision number text.
    pub revision_number: String,
    /// Hyperlink base.
    pub hyperlink_base: String,
    /// Total editing time.
    pub total_editing_time: JulianDate,
    /// Creation date and time.
    pub created: JulianDate,
    /// Date and time of the last modification.
    pub modified: JulianDate,
    /// Custom summary properties as (name, value) pairs.
    pub properties: Vec<(String, String)>,
    /// Two longs the spec does not explain.
    pub unknown: (i32, i32),
    /// Bytes after the last field, kept verbatim for writing.
    pub tail: Vec<u8>,
}

impl SummaryInfo {
    /// Parses the section; strings are codepage text before R2007 and UTF-16 from R2007.
    pub fn read(data: &[u8], v: Version, cp: Codepage) -> Result<Self> {
        let mut r = BitReader::new(data);
        let mut s = SummaryInfo::default();
        for f in [
            &mut s.title,
            &mut s.subject,
            &mut s.author,
            &mut s.keywords,
            &mut s.comments,
            &mut s.last_saved_by,
            &mut s.revision_number,
            &mut s.hyperlink_base,
        ] {
            *f = read_str16(&mut r, v, cp)?;
        }
        s.total_editing_time = JulianDate::read(&mut r)?;
        s.created = JulianDate::read(&mut r)?;
        s.modified = JulianDate::read(&mut r)?;
        let n = r.rs()? as u16;
        for _ in 0..n {
            s.properties
                .push((read_str16(&mut r, v, cp)?, read_str16(&mut r, v, cp)?));
        }
        s.unknown = (r.rl()?, r.rl()?);
        s.tail = tail(&mut r)?;
        Ok(s)
    }

    /// Serialises the section; the inverse of [`SummaryInfo::read`].
    pub fn write(&self, v: Version, cp: Codepage) -> Vec<u8> {
        let mut w = BitWriter::new();
        for f in [
            &self.title,
            &self.subject,
            &self.author,
            &self.keywords,
            &self.comments,
            &self.last_saved_by,
            &self.revision_number,
            &self.hyperlink_base,
        ] {
            write_str16(&mut w, f, v, cp);
        }
        self.total_editing_time.write(&mut w);
        self.created.write(&mut w);
        self.modified.write(&mut w);
        w.rs(self.properties.len() as i16);
        for (k, val) in &self.properties {
            write_str16(&mut w, k, v, cp);
            write_str16(&mut w, val, v, cp);
        }
        w.rl(self.unknown.0);
        w.rl(self.unknown.1);
        w.bytes(&self.tail);
        w.into_bytes()
    }
}

/// §16 AcDb:AppInfo. The layout depends on the version of the application that
/// wrote it (the R21 form has a leading `RL` and 16-byte checksums).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AppInfo {
    /// R21 form only: the leading unknown (2).
    pub unknown0: Option<u32>,
    /// Application name.
    pub name: String,
    /// A long the spec does not explain.
    pub unknown1: u32,
    /// R18 form: unknown string ("4001"); R21 form: (version checksum, version).
    pub version: String,
    /// R21 form only: 16-byte checksum of `version`.
    pub version_checksum: [u8; 16],
    /// R21 form only: 16-byte checksum of `comment`.
    pub comment_checksum: [u8; 16],
    /// Comment string (R21 form only).
    pub comment: String,
    /// R21 form only: 16-byte checksum of `product`.
    pub product_checksum: [u8; 16],
    /// Product string.
    pub product: String,
    /// Application version string, when stored.
    pub app_version: Option<String>,
    /// Bytes after the last field, kept verbatim for writing.
    pub tail: Vec<u8>,
}

impl AppInfo {
    /// Parses the section, detecting the R18 or R21 form from its leading bytes.
    pub fn read(data: &[u8], _v: Version, cp: Codepage) -> Result<Self> {
        let mut r = BitReader::new(data);
        let mut a = AppInfo::default();
        // The R21 form starts with an RL (the ODA writes 2, AutoCAD 3); the R18
        // form starts with a string length followed by the text.
        let r21 = data.len() >= 4 && data[2] == 0 && data[3] == 0;
        let sv = if r21 { Version::R2007 } else { Version::R2004 };
        if r21 {
            a.unknown0 = Some(r.rl()? as u32);
            a.name = read_str16(&mut r, sv, cp)?;
            a.unknown1 = r.rl()? as u32;
            a.version_checksum = r.array()?;
            a.version = read_str16(&mut r, sv, cp)?;
            a.comment_checksum = r.array()?;
            a.comment = read_str16(&mut r, sv, cp)?;
            a.product_checksum = r.array()?;
            a.product = read_str16(&mut r, sv, cp)?;
            // AutoCAD's R21 form ends here; the ODA adds a version string.
            if r.remaining_bytes() >= 2 {
                a.app_version = Some(read_str16(&mut r, sv, cp)?);
            }
        } else {
            a.name = read_str16(&mut r, sv, cp)?;
            a.unknown1 = r.rl()? as u32;
            a.version = read_str16(&mut r, sv, cp)?;
            a.product = read_str16(&mut r, sv, cp)?;
            a.app_version = Some(read_str16(&mut r, sv, cp)?);
        }
        a.tail = tail(&mut r)?;
        Ok(a)
    }

    /// Serialises the section in the form given by whether `unknown0` is set; the inverse of [`AppInfo::read`].
    pub fn write(&self, _v: Version, cp: Codepage) -> Vec<u8> {
        let mut w = BitWriter::new();
        if let Some(u) = self.unknown0 {
            let sv = Version::R2007;
            w.rl(u as i32);
            write_str16(&mut w, &self.name, sv, cp);
            w.rl(self.unknown1 as i32);
            w.bytes(&self.version_checksum);
            write_str16(&mut w, &self.version, sv, cp);
            w.bytes(&self.comment_checksum);
            write_str16(&mut w, &self.comment, sv, cp);
            w.bytes(&self.product_checksum);
            write_str16(&mut w, &self.product, sv, cp);
            if let Some(av) = &self.app_version {
                write_str16(&mut w, av, sv, cp);
            }
        } else {
            let sv = Version::R2004;
            write_str16(&mut w, &self.name, sv, cp);
            w.rl(self.unknown1 as i32);
            write_str16(&mut w, &self.version, sv, cp);
            write_str16(&mut w, &self.product, sv, cp);
            write_str16(&mut w, self.app_version.as_deref().unwrap_or(""), sv, cp);
        }
        w.bytes(&self.tail);
        w.into_bytes()
    }
}

/// One AcDb:FileDepList entry.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileDependency {
    /// Full file name of the dependency.
    pub full_filename: String,
    /// Path where the file was found.
    pub found_path: String,
    /// Fingerprint GUID text.
    pub fingerprint_guid: String,
    /// Version GUID text.
    pub version_guid: String,
    /// Index into the list of features ([`FileDepList::features`]).
    pub feature_index: i32,
    /// File timestamp as stored.
    pub timestamp: i32,
    /// File size as stored.
    pub filesize: i32,
    /// Non-zero when the file affects graphics.
    pub affects_graphics: i16,
    /// Number of references to the file.
    pub reference_count: i32,
}

/// §17 AcDb:FileDepList.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileDepList {
    /// Feature names that the files are grouped by.
    pub features: Vec<String>,
    /// The file dependencies.
    pub files: Vec<FileDependency>,
    /// Bytes after the last entry, kept verbatim for writing.
    pub tail: Vec<u8>,
}

impl FileDepList {
    /// Parses the section; strings are codepage text.
    pub fn read(data: &[u8], cp: Codepage) -> Result<Self> {
        let mut r = BitReader::new(data);
        let mut f = FileDepList::default();
        let n = r.rl()?.max(0);
        for _ in 0..n {
            f.features.push(read_str32(&mut r, cp)?);
        }
        let n = r.rl()?.max(0);
        for _ in 0..n {
            f.files.push(FileDependency {
                full_filename: read_str32(&mut r, cp)?,
                found_path: read_str32(&mut r, cp)?,
                fingerprint_guid: read_str32(&mut r, cp)?,
                version_guid: read_str32(&mut r, cp)?,
                feature_index: r.rl()?,
                timestamp: r.rl()?,
                filesize: r.rl()?,
                affects_graphics: r.rs()?,
                reference_count: r.rl()?,
            });
        }
        f.tail = tail(&mut r)?;
        Ok(f)
    }

    /// Serialises the section; the inverse of [`FileDepList::read`].
    pub fn write(&self, cp: Codepage) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.rl(self.features.len() as i32);
        for s in &self.features {
            write_str32(&mut w, s, cp);
        }
        w.rl(self.files.len() as i32);
        for d in &self.files {
            write_str32(&mut w, &d.full_filename, cp);
            write_str32(&mut w, &d.found_path, cp);
            write_str32(&mut w, &d.fingerprint_guid, cp);
            write_str32(&mut w, &d.version_guid, cp);
            w.rl(d.feature_index);
            w.rl(d.timestamp);
            w.rl(d.filesize);
            w.rs(d.affects_graphics);
            w.rl(d.reference_count);
        }
        w.bytes(&self.tail);
        w.into_bytes()
    }
}

/// §19 AcDb:Security (present in password-protected drawings).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Security {
    /// Three longs the spec does not explain.
    pub unknown: [i32; 3],
    /// Encryption provider id.
    pub provider_id: u32,
    /// Encryption provider name.
    pub provider_name: String,
    /// Encryption algorithm id.
    pub algorithm_id: u32,
    /// Key length as stored.
    pub key_length: u32,
    /// The encrypted test string ("SamirBajajSamirB" when decrypted).
    pub encrypted_test: Vec<u8>,
    /// Bytes after the test string, kept verbatim for writing.
    pub tail: Vec<u8>,
}

impl Security {
    /// Parses the section; strings are codepage text.
    pub fn read(data: &[u8], cp: Codepage) -> Result<Self> {
        let mut r = BitReader::new(data);
        let unknown = [r.rl()?, r.rl()?, r.rl()?];
        let provider_id = r.rl()? as u32;
        let provider_name = read_str32(&mut r, cp)?;
        let algorithm_id = r.rl()? as u32;
        let key_length = r.rl()? as u32;
        let n = r.rl()?.max(0) as usize;
        let encrypted_test = r.bytes(n)?;
        Ok(Security {
            unknown,
            provider_id,
            provider_name,
            algorithm_id,
            key_length,
            encrypted_test,
            tail: tail(&mut r)?,
        })
    }

    /// Serialises the section; the inverse of [`Security::read`].
    pub fn write(&self, cp: Codepage) -> Vec<u8> {
        let mut w = BitWriter::new();
        for u in self.unknown {
            w.rl(u);
        }
        w.rl(self.provider_id as i32);
        write_str32(&mut w, &self.provider_name, cp);
        w.rl(self.algorithm_id as i32);
        w.rl(self.key_length as i32);
        w.rl(self.encrypted_test.len() as i32);
        w.bytes(&self.encrypted_test);
        w.bytes(&self.tail);
        w.into_bytes()
    }
}

/// §18 AcDb:RevHistory: undocumented `RL`s.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RevHistory {
    /// The 32-bit values in file order.
    pub values: Vec<u32>,
    /// Bytes left after the last whole `RL`, kept verbatim for writing.
    pub tail: Vec<u8>,
}

impl RevHistory {
    /// Parses the section as a run of `RL` values.
    pub fn read(data: &[u8]) -> Result<Self> {
        let mut r = BitReader::new(data);
        let mut values = Vec::new();
        while r.remaining_bytes() >= 4 {
            values.push(r.rl()? as u32);
        }
        Ok(RevHistory {
            values,
            tail: tail(&mut r)?,
        })
    }

    /// Serialises the section; the inverse of [`RevHistory::read`].
    pub fn write(&self) -> Vec<u8> {
        let mut w = BitWriter::new();
        for &v in &self.values {
            w.rl(v as i32);
        }
        w.bytes(&self.tail);
        w.into_bytes()
    }
}

/// §21 AcDb:ObjFreeSpace. From R2007 the fields widen to 64 bits and the
/// objects offset is absent (not in the spec; see ERRATA.md).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ObjFreeSpace {
    /// A field the spec calls zero (32-bit up to R2004, 64-bit from R2007).
    pub zero: u64,
    /// Approximate number of objects.
    pub approx_objects: u64,
    /// Date and time of the last update.
    pub updated: JulianDate,
    /// Up to R2004.
    pub objects_offset: Option<u32>,
    /// The (low, high) pairs that follow (32-bit halves up to R2004, 64-bit after).
    pub values: Vec<(u64, u64)>,
    /// Bytes after the last pair, kept verbatim for writing.
    pub tail: Vec<u8>,
}

impl ObjFreeSpace {
    /// Parses the section; fields are 32-bit up to R2004 and 64-bit from R2007.
    pub fn read(data: &[u8], v: Version) -> Result<Self> {
        let mut r = BitReader::new(data);
        let wide = v >= Version::R2007;
        let word = |r: &mut BitReader| -> Result<u64> {
            Ok(if wide {
                r.rll()?
            } else {
                r.rl()? as u32 as u64
            })
        };
        let zero = word(&mut r)?;
        let approx_objects = word(&mut r)?;
        let updated = JulianDate::read(&mut r)?;
        let objects_offset = if wide { None } else { Some(r.rl()? as u32) };
        let n = r.rc()?;
        let mut values = Vec::new();
        for _ in 0..n {
            values.push((word(&mut r)?, word(&mut r)?));
        }
        Ok(ObjFreeSpace {
            zero,
            approx_objects,
            updated,
            objects_offset,
            values,
            tail: tail(&mut r)?,
        })
    }

    /// Serialises the section for `v`; the inverse of [`ObjFreeSpace::read`].
    pub fn write(&self, v: Version) -> Vec<u8> {
        let mut w = BitWriter::new();
        let wide = v >= Version::R2007;
        let word = |w: &mut BitWriter, x: u64| {
            if wide {
                w.rll(x)
            } else {
                w.rl(x as u32 as i32)
            }
        };
        word(&mut w, self.zero);
        word(&mut w, self.approx_objects);
        self.updated.write(&mut w);
        if !wide {
            w.rl(self.objects_offset.unwrap_or(0) as i32);
        }
        w.rc(self.values.len() as u8);
        for &(a, b) in &self.values {
            word(&mut w, a);
            word(&mut w, b);
        }
        w.bytes(&self.tail);
        w.into_bytes()
    }
}

/// §22 AcDb:Template. From R2007 the description is UTF-16 and its length
/// counts characters (including a NUL); before, it counts codepage bytes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Template {
    /// The description as stored: codepage bytes before R2007, UTF-16LE from R2007 (NUL included).
    pub description: Vec<u8>,
    /// MEASUREMENT: 0 English, 1 metric.
    pub measurement: u16,
    /// Bytes after the measurement, kept verbatim for writing.
    pub tail: Vec<u8>,
}

impl Template {
    /// Parses the section; the description is kept as raw bytes.
    pub fn read(data: &[u8], v: Version) -> Result<Self> {
        let mut r = BitReader::new(data);
        let n = r.rs()? as u16 as usize;
        let description = r.bytes(if v.has_string_stream() { n * 2 } else { n })?;
        let measurement = r.rs()? as u16;
        Ok(Template {
            description,
            measurement,
            tail: tail(&mut r)?,
        })
    }

    /// Serialises the section for `v`; the inverse of [`Template::read`].
    pub fn write(&self, v: Version) -> Vec<u8> {
        let mut w = BitWriter::new();
        let n = if v.has_string_stream() {
            self.description.len() / 2
        } else {
            self.description.len()
        };
        w.rs(n as i16);
        w.bytes(&self.description);
        w.rs(self.measurement as i16);
        w.bytes(&self.tail);
        w.into_bytes()
    }
}

/// §27 AcDb:AuxHeader: mostly redundant copies of header values.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AuxHeader {
    /// Three constant bytes at the start of the section.
    pub magic: [u8; 3],
    /// DWG version number.
    pub dwg_version: i16,
    /// Maintenance version.
    pub maint_version: i16,
    /// Number of times the drawing was saved.
    pub num_saves: i32,
    /// A long stored as -1.
    pub minus_one: i32,
    /// First part of the save counter.
    pub num_saves_part1: i16,
    /// Second part of the save counter.
    pub num_saves_part2: i16,
    /// A long the spec calls zero.
    pub zero0: i32,
    /// Four DWG version numbers, as stored.
    pub dwg_versions: [i16; 4],
    /// Six constant shorts as stored.
    pub constants: [i16; 6],
    /// Five longs the spec calls zero.
    pub zeros: [i32; 5],
    /// Creation date and time.
    pub created: JulianDate,
    /// Date and time of the last update.
    pub updated: JulianDate,
    /// Handle seed (`HANDSEED`) as stored.
    pub handseed: i32,
    /// Plot stamp as stored.
    pub plot_stamp: i32,
    /// A short the spec calls zero.
    pub zero1: i16,
    /// Difference between the save counters, as stored.
    pub saves_difference: i16,
    /// Three longs the spec calls zero.
    pub zeros2: [i32; 3],
    /// Second copy of the save counter.
    pub num_saves2: i32,
    /// Four longs the spec calls zero.
    pub zeros3: [i32; 4],
    /// R2018+: the zero shorts after each (version, maintenance) pair.
    pub r2018: Option<[i16; 3]>,
    /// Bytes after the last field, kept verbatim for writing.
    pub tail: Vec<u8>,
}

impl AuxHeader {
    /// Parses the section; R2018 and later have an extra short after each (version, maintenance) pair.
    pub fn read(data: &[u8], v: Version) -> Result<Self> {
        let mut r = BitReader::new(data);
        let mut a = AuxHeader {
            magic: r.array()?,
            dwg_version: r.rs()?,
            maint_version: r.rs()?,
            ..Default::default()
        };
        // R2018: each (version, maintenance) pair is followed by an RS zero
        // (the spec puts the three shorts at the end; see ERRATA.md).
        let wide = v >= Version::R2018;
        let mut extra = [0i16; 3];
        if wide {
            extra[0] = r.rs()?;
        }
        a = AuxHeader {
            num_saves: r.rl()?,
            minus_one: r.rl()?,
            num_saves_part1: r.rs()?,
            num_saves_part2: r.rs()?,
            zero0: r.rl()?,
            ..a
        };
        for (i, x) in a.dwg_versions.iter_mut().enumerate() {
            *x = r.rs()?;
            if wide && i % 2 == 1 {
                extra[1 + i / 2] = r.rs()?;
            }
        }
        for x in &mut a.constants {
            *x = r.rs()?;
        }
        for x in &mut a.zeros {
            *x = r.rl()?;
        }
        a.created = JulianDate::read(&mut r)?;
        a.updated = JulianDate::read(&mut r)?;
        a.handseed = r.rl()?;
        a.plot_stamp = r.rl()?;
        a.zero1 = r.rs()?;
        a.saves_difference = r.rs()?;
        for x in &mut a.zeros2 {
            *x = r.rl()?;
        }
        a.num_saves2 = r.rl()?;
        for x in &mut a.zeros3 {
            *x = r.rl()?;
        }
        if wide {
            a.r2018 = Some(extra);
        }
        a.tail = tail(&mut r)?;
        Ok(a)
    }

    /// Serialises the section; the inverse of [`AuxHeader::read`].
    pub fn write(&self) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.bytes(&self.magic);
        w.rs(self.dwg_version);
        w.rs(self.maint_version);
        if let Some(x) = self.r2018 {
            w.rs(x[0]);
        }
        w.rl(self.num_saves);
        w.rl(self.minus_one);
        w.rs(self.num_saves_part1);
        w.rs(self.num_saves_part2);
        w.rl(self.zero0);
        for (i, &x) in self.dwg_versions.iter().enumerate() {
            w.rs(x);
            if let Some(e) = self.r2018
                && i % 2 == 1
            {
                w.rs(e[1 + i / 2]);
            }
        }
        for &x in &self.constants {
            w.rs(x);
        }
        for &x in &self.zeros {
            w.rl(x);
        }
        self.created.write(&mut w);
        self.updated.write(&mut w);
        w.rl(self.handseed);
        w.rl(self.plot_stamp);
        w.rs(self.zero1);
        w.rs(self.saves_difference);
        for &x in &self.zeros2 {
            w.rl(x);
        }
        w.rl(self.num_saves2);
        for &x in &self.zeros3 {
            w.rl(x);
        }
        w.bytes(&self.tail);
        w.into_bytes()
    }
}
