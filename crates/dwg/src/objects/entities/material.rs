//! MATERIAL (R2007+): its name and colours, decoded from the object's
//! unparsed streams, and encoded back.
//!
//! The data stream starts with the ambient and then the diffuse colour, each
//! `RC method, BD factor`, and a `BL` colour (`0xC2RRGGBB`) when the method is
//! 1 (an override). The name leads the strings stream.
//!
//! What follows the colours is not decoded yet. For the standard materials of
//! a drawing it is the same bits in every one, and the built-in ByLayer,
//! ByBlock and Global materials have their own; an encoded material carries
//! those bits as AutoCAD writes them. Textured and translucent materials
//! (their maps and opacity are in the bits after the colours) are written with
//! the standard bits, so they lose their maps and transparency.

use crate::bits::{BitIo, BitReader, Ctx, Decoder, Encoder, Rest};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Material {
    /// The material's name (from the strings stream), if it reads.
    pub name: String,
    /// 0xRRGGBB, when the material sets it.
    pub ambient: Option<u32>,
    pub diffuse: Option<u32>,
    /// The colour methods' factors (ambient, diffuse), as stored.
    pub factors: [f64; 2],
}

/// The data bits after the colours, for the standard materials (`TAIL_STD`),
/// and for the three built-in ones, which have no colour overrides (ByLayer,
/// ByBlock and Global). Each is the bit count and the bits, most significant
/// bit first. The fields in them are not decoded yet.
const TAIL_STD: (usize, &[u8]) = (466, &[0x80, 0x80, 0x40, 0x9A, 0xA6, 0xA9, 0xAA, 0x40, 0x00, 0x50, 0x00, 0x00, 0x03, 0x09, 0x02, 0x01, 0x01, 0x6A, 0x9A, 0xA6, 0xA9, 0x00, 0x50, 0x20, 0x10, 0x16, 0xA9, 0xAA, 0x6A, 0x90, 0x15, 0x02, 0x01, 0x01, 0x6A, 0x9A, 0xA6, 0xA9, 0x01, 0x40, 0x80, 0x40, 0x5A, 0xA6, 0xA9, 0xAA, 0x40, 0x54, 0x08, 0x04, 0x05, 0xAA, 0x6A, 0x9A, 0xA4, 0x02, 0xA9, 0x7F, 0x80]);
const TAIL_BYLAYER: (usize, &[u8]) = (496, &[0x40, 0x80, 0x40, 0x5A, 0xA6, 0xA9, 0xAA, 0x40, 0x40, 0x14, 0x08, 0x04, 0x05, 0xAA, 0x6A, 0x9A, 0xA4, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xE0, 0x3F, 0x40, 0x80, 0x40, 0x5A, 0xA6, 0xA9, 0xAA, 0x40, 0x54, 0x08, 0x04, 0x05, 0xAA, 0x6A, 0x9A, 0xA4, 0x05, 0x02, 0x01, 0x01, 0x6A, 0x9A, 0xA6, 0xA9, 0x01, 0x50, 0x20, 0x10, 0x16, 0xA9, 0xAA, 0x6A, 0x90, 0x0A, 0xA4, 0xFE]);
const TAIL_BYBLOCK: (usize, &[u8]) = (496, &[0x40, 0x80, 0x40, 0x5A, 0xA6, 0xA9, 0xAA, 0x40, 0x40, 0x14, 0x08, 0x04, 0x05, 0xAA, 0x6A, 0x9A, 0xA4, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xE0, 0x3F, 0x40, 0x80, 0x40, 0x5A, 0xA6, 0xA9, 0xAA, 0x40, 0x54, 0x08, 0x04, 0x05, 0xAA, 0x6A, 0x9A, 0xA4, 0x05, 0x02, 0x01, 0x01, 0x6A, 0x9A, 0xA6, 0xA9, 0x01, 0x50, 0x20, 0x10, 0x16, 0xA9, 0xAA, 0x6A, 0x90, 0x0A, 0xA4, 0xFE]);
const TAIL_GLOBAL: (usize, &[u8]) = (1008, &[0x40, 0x80, 0x40, 0x40, 0x00, 0x00, 0x0E, 0x0E, 0x23, 0x64, 0xA3, 0xFA, 0xA0, 0x00, 0x00, 0x03, 0x83, 0x88, 0xD9, 0x28, 0xFE, 0xA9, 0xAA, 0x40, 0x40, 0x14, 0x08, 0x04, 0x05, 0xAA, 0x6A, 0x9A, 0xA4, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xE0, 0x3F, 0x40, 0x80, 0x40, 0x40, 0x00, 0x00, 0x0E, 0x0E, 0x23, 0x64, 0xA3, 0xFA, 0xA0, 0x00, 0x00, 0x03, 0x83, 0x88, 0xD9, 0x28, 0xFE, 0xA9, 0xAA, 0x40, 0x54, 0x08, 0x04, 0x04, 0x00, 0x00, 0x00, 0xE0, 0xE2, 0x36, 0x4A, 0x3F, 0xAA, 0x00, 0x00, 0x00, 0x38, 0x38, 0x8D, 0x92, 0x8F, 0xEA, 0x9A, 0xA4, 0x05, 0x02, 0x01, 0x01, 0x00, 0x00, 0x00, 0x38, 0x38, 0x8D, 0x92, 0x8F, 0xEA, 0x80, 0x00, 0x00, 0x0E, 0x0E, 0x23, 0x64, 0xA3, 0xFA, 0xA6, 0xA9, 0x01, 0x50, 0x20, 0x10, 0x16, 0xA9, 0xAA, 0x6A, 0x90, 0x0A, 0xA4, 0xFE]);

/// The tail for a material: the built-in ones have their own.
fn tail_of(name: &str) -> (usize, &'static [u8]) {
    match name {
        "ByLayer" => TAIL_BYLAYER,
        "ByBlock" => TAIL_BYBLOCK,
        "Global" => TAIL_GLOBAL,
        _ => TAIL_STD,
    }
}

impl Material {
    pub fn from_rest(rest: &Rest, ctx: Ctx) -> Option<Material> {
        let bits = rest.data.bit_len();
        if bits < 16 {
            return None;
        }
        let r = BitReader::with_end(rest.data.as_bytes(), bits);
        let sbits = rest.strings.bit_len();
        let strings = (sbits > 0).then(|| BitReader::with_end(rest.strings.as_bytes(), sbits));
        let mut d = Decoder::split(r, strings, None, ctx);
        // The name leads the strings stream (when there is one).
        let mut name = String::new();
        if d.strings.is_some() {
            let _ = d.tv(&mut name);
        }
        // One colour: its method, factor, and (for an override) its RGB.
        let colour = |d: &mut Decoder| -> Option<(Option<u32>, f64)> {
            let (mut method, mut factor) = (0u8, 0f64);
            d.rc(&mut method).ok()?;
            d.bd(&mut factor).ok()?;
            if method != 1 {
                return Some((None, factor));
            }
            let mut rgb = 0i32;
            d.bl(&mut rgb).ok()?;
            // 0xC2 marks an RGB colour.
            Some((
                ((rgb as u32) >> 24 == 0xC2).then_some(rgb as u32 & 0xFF_FFFF),
                factor,
            ))
        };
        let (ambient, factor_a) = colour(&mut d)?;
        let (diffuse, factor_d) = colour(&mut d)?;
        Some(Material {
            name,
            ambient,
            diffuse,
            factors: [factor_a, factor_d],
        })
    }

    /// The material as DWG data, with the name in the strings stream (R2007+).
    pub fn to_rest(&self, ctx: Ctx) -> Rest {
        let mut e = Encoder::split(ctx);
        let colour = |e: &mut Encoder, rgb: Option<u32>, factor: f64| {
            e.data.rc(if rgb.is_some() { 1 } else { 0 });
            e.data.bd(factor);
            if let Some(rgb) = rgb {
                e.data.bl((0xC2u32 << 24 | rgb) as i32);
            }
        };
        colour(&mut e, self.ambient, self.factors[0]);
        colour(&mut e, self.diffuse, self.factors[1]);
        let (bits, tail) = tail_of(&self.name);
        for i in 0..bits {
            e.data.b((tail[i / 8] >> (7 - i % 8)) & 1 == 1);
        }
        // The strings: the name, then the marker AutoCAD writes after it.
        let mut name = self.name.clone();
        let _ = e.tu(&mut name);
        if let Some(s) = e.strings.as_mut() {
            s.bits(0b1010_1010, 8);
        }
        Rest {
            data: e.data,
            strings: e.strings.unwrap_or_default(),
            handles: e.handles.unwrap_or_default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bits::BitWriter;
    use crate::version::Version;

    #[test]
    fn diffuse_colour_override() {
        let mut w = BitWriter::new();
        // Ambient: override, factor 1, 0xC2000000; diffuse: override, 1,
        // gold; then some more that is not read.
        w.rc(1);
        w.bd(1.0);
        w.bl(0xC2000000u32 as i32);
        w.rc(1);
        w.bd(1.0);
        w.bl(0xC2FFD700u32 as i32);
        w.bd(1.0);
        let rest = Rest {
            data: w,
            ..Rest::default()
        };
        let m = Material::from_rest(&rest, Ctx::new(Version::R2018)).unwrap();
        assert_eq!(m.ambient, Some(0));
        assert_eq!(m.diffuse, Some(0xFFD700));
    }

    #[test]
    fn no_override_means_no_colour() {
        let mut w = BitWriter::new();
        w.rc(0);
        w.bd(1.0);
        w.rc(0);
        w.bd(1.0);
        w.bd(0.5);
        let rest = Rest {
            data: w,
            ..Rest::default()
        };
        let m = Material::from_rest(&rest, Ctx::new(Version::R2018)).unwrap();
        assert_eq!(m.ambient, None);
        assert_eq!(m.diffuse, None);
        assert_eq!(m.factors, [1.0, 1.0]);
    }

    /// A material written and read again: the same name and colours.
    #[test]
    fn a_material_survives_encoding_and_decoding() {
        let m = Material {
            name: "[Color_A03]1".into(),
            ambient: Some(0),
            diffuse: Some(0xFF0005),
            factors: [1.0, 1.0],
        };
        let ctx = Ctx::new(Version::R2018);
        let back = Material::from_rest(&m.to_rest(ctx), ctx).unwrap();
        assert_eq!(back, m);
    }
}
