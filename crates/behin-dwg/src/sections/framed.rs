//! The framing shared by the header (§9) and classes (§10) sections:
//!
//! ```text
//! SN   start sentinel
//! RL   size of the data in bytes
//! RL   (R2010+ with maintenance version > 3, and R2018+) high 32 bits of the size
//! ...  data, bit coded; for R2007+ it starts with an RL bit size and is split into
//!      data, string and handle streams like an object (§20.1)
//! RS   CRC-8 (seed 0xC0C1) over the size field(s) and the data
//! SN   end sentinel
//! ...  anything after the end sentinel (R18+ classes: 8 unknown bytes)
//! ```

use crate::bits::{
    BitReader, BitWriter, Ctx, Decoder, Encoder, append_string_stream, find_string_stream,
};
use crate::checksum::crc8;
use crate::container::FileInfo;
use crate::error::{Error, Result};
use crate::version::Version;

const CRC_SEED: u16 = 0xC0C1;

/// The sentinels that open and close a framed section.
pub struct Sentinels {
    /// Start sentinel (16 bytes).
    pub start: [u8; 16],
    /// End sentinel (16 bytes).
    pub end: [u8; 16],
    /// Section name used in error messages.
    pub what: &'static str,
}

/// Values from the framing that must be kept to write the section back unchanged.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Frame {
    /// High 32 bits of the data size (R2010 with maintenance version above 3, and R2018+), when present.
    pub size_hi: Option<i32>,
    /// Bytes after the end sentinel.
    pub tail: Vec<u8>,
}

fn has_size_hi(version: Version, info: &FileInfo) -> bool {
    version >= Version::R2018 || (version >= Version::R2010 && info.maint_version > 3)
}

/// Validate the framing and return a decoder positioned at the start of the data.
pub fn open<'a>(
    section: &'a [u8],
    sn: &Sentinels,
    ctx: Ctx,
    info: &FileInfo,
) -> Result<(Decoder<'a>, Frame)> {
    let version = ctx.version;
    let mut r = BitReader::new(section);
    r.sentinel(&sn.start, sn.what)?;
    let size = r.rl()? as u32 as u64;
    let size_hi = if has_size_hi(version, info) {
        Some(r.rl()?)
    } else {
        None
    };
    let data_start = r.position();
    let data_end = data_start + size * 8;
    let crc_at = (data_end / 8) as usize;
    if crc_at + 2 + 16 > section.len() {
        return Err(Error::invalid(
            sn.what,
            format!("size {size} exceeds section"),
        ));
    }
    let stored = u16::from_le_bytes([section[crc_at], section[crc_at + 1]]);
    let computed = crc8(CRC_SEED, &section[16..crc_at]);
    if stored != computed {
        return Err(Error::Checksum {
            what: sn.what,
            expected: stored as u64,
            computed: computed as u64,
        });
    }
    let mut end = BitReader::new(&section[crc_at + 2..]);
    end.sentinel(&sn.end, sn.what)?;
    let frame = Frame {
        size_hi,
        tail: section[crc_at + 2 + 16..].to_vec(),
    };

    let mut data = BitReader::with_end(section, data_end);
    data.set_position(data_start)?;
    if !version.has_string_stream() {
        return Ok((Decoder::new(data, ctx), frame));
    }
    // R2007+: the bit size counts from the start of the data; the handle stream
    // follows immediately, with the strings just before it.
    let bit_size = data.rl()? as u32 as u64;
    let endbit = data_start + bit_size;
    if endbit > data_end {
        return Err(Error::invalid(sn.what, "bit size past end of data"));
    }
    let strings = match find_string_stream(section, endbit)? {
        Some((s, e)) => {
            let mut sr = BitReader::with_end(section, e);
            sr.set_position(s)?;
            data.set_end(s);
            Some(sr)
        }
        None => {
            data.set_end(endbit - 1);
            None
        }
    };
    let mut handles = BitReader::with_end(section, data_end);
    handles.set_position(endbit)?;
    Ok((Decoder::split(data, strings, Some(handles), ctx), frame))
}

/// An encoder set up for the section's version (split streams for R2007+).
pub fn encoder(ctx: Ctx) -> Encoder {
    if ctx.version.has_string_stream() {
        let mut e = Encoder::split(ctx);
        e.data.rl(0); // bit size, patched in `finish`
        e
    } else {
        Encoder::new(ctx)
    }
}

/// Assemble the framed section from an encoder filled by the section's `io`.
pub fn finish(enc: Encoder, sn: &Sentinels, info: &FileInfo, frame: &Frame) -> Vec<u8> {
    let version = enc.ctx.version;
    let mut data = enc.data;
    if version.has_string_stream() {
        append_string_stream(&mut data, enc.strings.as_ref());
        let bit_size = data.bit_len() as i32;
        data.patch_rl(0, bit_size);
        if let Some(h) = &enc.handles {
            data.append(h);
        }
    }
    data.align_to_byte();
    let data = data.into_bytes();

    let mut out = BitWriter::new();
    out.bytes(&sn.start);
    out.rl(data.len() as i32);
    if has_size_hi(version, info) {
        out.rl(frame.size_hi.unwrap_or(0));
    }
    out.bytes(&data);
    let crc = crc8(CRC_SEED, &out.as_bytes()[16..]);
    out.rs(crc as i16);
    out.bytes(&sn.end);
    out.bytes(&frame.tail);
    out.into_bytes()
}
