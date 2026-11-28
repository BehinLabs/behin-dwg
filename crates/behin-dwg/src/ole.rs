//! Reads one stream out of an OLE compound file (MS-CFB, "structured storage"),
//! the container an OLE2FRAME keeps its object in. Only what that needs: the
//! header, the FAT and MiniFAT, the root directory, and both the regular and
//! the mini stream. Nothing is written, and a damaged file is an error, never
//! a panic.

use crate::error::{Error, Result};

const SIGNATURE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const HEADER_LEN: usize = 512;
const DIFAT_IN_HEADER: usize = 109;
const DIR_ENTRY_LEN: usize = 128;
/// Streams smaller than this live in the mini stream.
const MINI_CUTOFF: u64 = 4096;
const KIND_STREAM: u8 = 2;
const FREE: u32 = 0xFFFF_FFFF;
const FATSECT: u32 = 0xFFFF_FFFD;
const DIFSECT: u32 = 0xFFFF_FFFC;
/// Sector numbers from here up are marks, not sectors.
const ENDOFCHAIN: u32 = 0xFFFF_FFFE;

/// The stream called `name` (the name in the directory, such as `CONTENTS`),
/// or None when the file has no direct child of that name. Storages are not
/// searched.
pub fn stream(file: &[u8], name: &str) -> Result<Option<Vec<u8>>> {
    let cf = Compound::open(file)?;
    let dir = cf.directory()?;
    let Some(root) = dir.first() else {
        return Err(bad("no root entry"));
    };
    let Some(entry) = dir.iter().find(|e| e.kind == KIND_STREAM && e.name == name) else {
        return Ok(None);
    };
    let mut out = if entry.size < MINI_CUTOFF {
        let mini = cf.chain_bytes(root.start)?;
        let minifat = cf.minifat()?;
        let mut out = Vec::new();
        for s in cf.chain(&minifat, entry.start)? {
            let at = s as usize * cf.mini_sector;
            let part = mini
                .get(at..at + cf.mini_sector)
                .ok_or_else(|| bad("mini sector past the mini stream"))?;
            out.extend_from_slice(part);
        }
        out
    } else {
        cf.chain_bytes(entry.start)?
    };
    if (out.len() as u64) < entry.size {
        return Err(bad("stream shorter than its directory size"));
    }
    out.truncate(entry.size as usize);
    Ok(Some(out))
}

#[derive(Debug)]
struct Entry {
    name: String,
    kind: u8,
    start: u32,
    size: u64,
}

struct Compound<'a> {
    data: &'a [u8],
    sector: usize,
    mini_sector: usize,
    fat: Vec<u32>,
    first_dir: u32,
    first_minifat: u32,
}

impl<'a> Compound<'a> {
    fn open(data: &'a [u8]) -> Result<Self> {
        if data.len() < HEADER_LEN || data[..8] != SIGNATURE {
            return Err(bad("not a compound file"));
        }
        let sector_shift = u16_at(data, 0x1E);
        let mini_shift = u16_at(data, 0x20);
        if !(7..=16).contains(&sector_shift) || mini_shift > sector_shift {
            return Err(bad("sector size"));
        }
        let sector = 1usize << sector_shift;
        let n_fat = u32_at(data, 0x2C) as usize;
        let first_dir = u32_at(data, 0x30);
        let first_minifat = u32_at(data, 0x3C);
        let first_difat = u32_at(data, 0x44);
        let n_difat = u32_at(data, 0x48) as usize;

        // The FAT's sectors: the 109 listed in the header, then the DIFAT chain.
        let mut fat_sectors: Vec<u32> = (0..DIFAT_IN_HEADER)
            .map(|i| u32_at(data, 0x4C + 4 * i))
            .collect();
        let mut difat = first_difat;
        for _ in 0..n_difat {
            if difat >= ENDOFCHAIN {
                break;
            }
            let block = sector_bytes(data, sector, difat)?;
            let per = sector / 4 - 1;
            fat_sectors.extend((0..per).map(|i| u32_at(block, 4 * i)));
            difat = u32_at(block, 4 * per);
        }
        fat_sectors.retain(|&s| s != FREE && s != FATSECT && s != DIFSECT);
        fat_sectors.truncate(n_fat);

        let mut fat = Vec::with_capacity(fat_sectors.len() * sector / 4);
        for &s in &fat_sectors {
            let block = sector_bytes(data, sector, s)?;
            fat.extend((0..sector / 4).map(|i| u32_at(block, 4 * i)));
        }
        Ok(Compound {
            data,
            sector,
            mini_sector: 1usize << mini_shift,
            fat,
            first_dir,
            first_minifat,
        })
    }

    /// The sector numbers of the chain from `start`, through `table` (the FAT
    /// or the MiniFAT).
    fn chain(&self, table: &[u32], start: u32) -> Result<Vec<u32>> {
        let mut out = Vec::new();
        let mut s = start;
        while s < ENDOFCHAIN {
            if out.len() > table.len() {
                return Err(bad("a chain that loops"));
            }
            out.push(s);
            s = *table
                .get(s as usize)
                .ok_or_else(|| bad("FAT entry out of range"))?;
        }
        Ok(out)
    }

    /// The bytes of the regular sectors of the chain from `start`.
    fn chain_bytes(&self, start: u32) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        for s in self.chain(&self.fat, start)? {
            out.extend_from_slice(sector_bytes(self.data, self.sector, s)?);
        }
        Ok(out)
    }

    fn minifat(&self) -> Result<Vec<u32>> {
        if self.first_minifat >= ENDOFCHAIN {
            return Ok(Vec::new());
        }
        let bytes = self.chain_bytes(self.first_minifat)?;
        Ok(bytes
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect())
    }

    fn directory(&self) -> Result<Vec<Entry>> {
        let bytes = self.chain_bytes(self.first_dir)?;
        Ok(bytes
            .chunks_exact(DIR_ENTRY_LEN)
            .map(|raw| {
                let name_len = (u16_at(raw, 64) as usize).min(64);
                let units: Vec<u16> = raw[..name_len]
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .take_while(|&u| u != 0)
                    .collect();
                Entry {
                    name: String::from_utf16_lossy(&units),
                    kind: raw[66],
                    start: u32_at(raw, 116),
                    size: u64::from_le_bytes(raw[120..128].try_into().unwrap_or([0; 8])),
                }
            })
            .collect())
    }
}

/// Sector `s` of the file: sector 0 starts after the 512-byte header.
fn sector_bytes(data: &[u8], sector: usize, s: u32) -> Result<&[u8]> {
    let at = (s as usize + 1) * sector;
    data.get(at..at + sector)
        .ok_or_else(|| bad("sector past the end of the file"))
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    b.get(at..at + 2)
        .map_or(0, |s| u16::from_le_bytes([s[0], s[1]]))
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4)
        .map_or(0, |s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn bad(detail: &str) -> Error {
    Error::invalid("OLE compound file", detail)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The header of a file of 512-byte sectors: the FAT is sector 0, the
    /// directory starts at sector 1, and the MiniFAT at `first_minifat`.
    fn header(first_minifat: u32, n_minifat: u32) -> Vec<u8> {
        let mut f = vec![0u8; HEADER_LEN];
        f[..8].copy_from_slice(&SIGNATURE);
        f[0x1E..0x20].copy_from_slice(&9u16.to_le_bytes());
        f[0x20..0x22].copy_from_slice(&6u16.to_le_bytes());
        f[0x2C..0x30].copy_from_slice(&1u32.to_le_bytes());
        f[0x30..0x34].copy_from_slice(&1u32.to_le_bytes());
        f[0x3C..0x40].copy_from_slice(&first_minifat.to_le_bytes());
        f[0x40..0x44].copy_from_slice(&n_minifat.to_le_bytes());
        f[0x44..0x48].copy_from_slice(&ENDOFCHAIN.to_le_bytes());
        for i in 0..DIFAT_IN_HEADER {
            let v = if i == 0 { 0 } else { FREE };
            f[0x4C + 4 * i..0x50 + 4 * i].copy_from_slice(&v.to_le_bytes());
        }
        f
    }

    /// The FAT sector: `chain` gives the entries from sector 0 on, the rest
    /// are free.
    fn fat_sector(chain: &[u32]) -> Vec<u8> {
        let mut s = vec![0u8; 512];
        for i in 0..128 {
            let v = chain.get(i).copied().unwrap_or(FREE);
            s[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
        }
        s
    }

    fn put_entry(e: &mut [u8], name: &str, kind: u8, start: u32, size: u64) {
        let units: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        for (i, u) in units.iter().enumerate() {
            e[2 * i..2 * i + 2].copy_from_slice(&u.to_le_bytes());
        }
        e[64..66].copy_from_slice(&((units.len() * 2) as u16).to_le_bytes());
        e[66] = kind;
        e[116..120].copy_from_slice(&start.to_le_bytes());
        e[120..128].copy_from_slice(&size.to_le_bytes());
    }

    /// A directory sector with the root and one stream called CONTENTS.
    fn directory(root_start: u32, root_size: u64, stream: (u32, u64)) -> Vec<u8> {
        let mut dir = vec![0u8; 512];
        put_entry(&mut dir[0..128], "Root Entry", 5, root_start, root_size);
        put_entry(
            &mut dir[128..256],
            "CONTENTS",
            KIND_STREAM,
            stream.0,
            stream.1,
        );
        dir
    }

    /// A stream of nine sectors (over the mini cutoff) comes back whole. The
    /// lookup is by exact name, and an absent name is None.
    #[test]
    fn a_regular_stream_is_read_whole() {
        let payload: Vec<u8> = (0..4608u32).map(|i| (i % 251) as u8).collect();
        // Sector 0: FAT. Sector 1: directory. Sectors 2 to 10: the stream.
        let chain = [FATSECT, ENDOFCHAIN, 3, 4, 5, 6, 7, 8, 9, 10, ENDOFCHAIN];
        let mut f = header(ENDOFCHAIN, 0);
        f.extend_from_slice(&fat_sector(&chain));
        f.extend_from_slice(&directory(ENDOFCHAIN, 0, (2, payload.len() as u64)));
        for c in payload.chunks(512) {
            let mut s = vec![0u8; 512];
            s[..c.len()].copy_from_slice(c);
            f.extend_from_slice(&s);
        }
        assert_eq!(stream(&f, "CONTENTS").unwrap(), Some(payload));
        assert_eq!(stream(&f, "Contents").unwrap(), None);
    }

    /// A small stream lives in the mini stream: the root's data holds the
    /// 64-byte mini sectors, and the MiniFAT maps the stream's mini sectors
    /// into them. Here the stream is mini sectors 1 and 0, in that order.
    #[test]
    fn a_small_stream_comes_from_the_mini_stream() {
        let payload: Vec<u8> = (0..100u32).map(|i| i as u8 + 7).collect();
        // Sector 0: FAT. Sector 1: directory. Sector 2: the mini stream
        // (eight mini sectors). Sector 3: the MiniFAT.
        let mut mini = vec![0u8; 512];
        mini[64..128].copy_from_slice(&payload[..64]);
        mini[..36].copy_from_slice(&payload[64..]);
        // The stream starts at mini sector 1 and continues at mini sector 0.
        let mut minifat = vec![0u8; 512];
        minifat[0..4].copy_from_slice(&ENDOFCHAIN.to_le_bytes());
        minifat[4..8].copy_from_slice(&0u32.to_le_bytes());
        let mut f = header(3, 1);
        f.extend_from_slice(&fat_sector(&[FATSECT, ENDOFCHAIN, ENDOFCHAIN, ENDOFCHAIN]));
        f.extend_from_slice(&directory(2, 512, (1, payload.len() as u64)));
        f.extend_from_slice(&mini);
        f.extend_from_slice(&minifat);
        assert_eq!(stream(&f, "CONTENTS").unwrap(), Some(payload));
    }

    #[test]
    fn a_file_without_the_signature_is_an_error() {
        assert!(stream(&[0u8; 600], "CONTENTS").is_err());
        assert!(stream(&[0u8; 10], "CONTENTS").is_err());
    }
}
