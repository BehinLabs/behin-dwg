//! MATERIAL (R2007+): its name, colours, diffuse map, opacity and the group-175
//! flag, decoded from the object's unparsed streams and encoded back.
//!
//! Layout of a standard material's data (bits, counted from the start):
//!
//! - 0: ambient colour and 2-10: its factor, then the `BL` colour when the
//!   method is 1 (an override, `0xC2RRGGBB`); diffuse colour follows (44 bits
//!   for each colour that is overridden)
//! - 88: diffuse map block: blend `BD` (ODA group 42), three `RC`s, and a
//!   16-`BD` transform (the identity is 32 bits)
//! - 146: an `RC`, the diffuse map flag (ODA group 72)
//! - the specular colour (`RC` method, `BD` factor, `BL` when the method
//!   is 1) and its map block, an `RC`, a `BD` (the shininess), the
//!   reflection map block, an `RC`, then the opacity `BD` (ODA group 140)
//!   and the opacity map block
//! - seven bits after that block: the group-175 flag
//!
//! A `BD` is two bits when it is 0 or 1 and 66 when it is anything else (a
//! float stored as a double), so every field after one moves. The positions
//! above are those of a material whose values are all 0 or 1, as in the
//! camion drawing; the fields are read in order, not from fixed bits.
//!
//! The rest is the same bits in every standard material of a drawing, and the
//! built-in ByLayer, ByBlock and Global materials have their own; those bits
//! are carried as AutoCAD writes them. Their meaning is not decoded yet (ODA
//! writes some of them as groups 44, 73, 75, 76, 77, 78, 172, 176, 270, 274
//! and 94), and an encoded material keeps them as they are.
//!
//! The strings stream holds the name, then (for a standard material with more
//! than the name) the description (empty, or text such as "Generic material."
//! for a library material), then one string per map that is set: the diffuse
//! map's file first when the diffuse map flag is set (empty when the flag is
//! set without a file), then the others (specular, reflection, opacity, bump)
//! as the data's flags say; a six-bit tail ends it. The built-in ones have
//! no description and a twelve-bit tail.

use crate::bits::{BitIo, BitReader, Ctx, Decoder, Encoder, Rest};

/// A MATERIAL object's decoded data: name, ambient and diffuse colours, diffuse map, opacity and
/// shininess.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Material {
    /// The material's name (from the strings stream), if it reads.
    pub name: String,
    /// 0xRRGGBB, when the material sets it.
    pub ambient: Option<u32>,
    /// Diffuse colour as 0xRRGGBB, when the material overrides it.
    pub diffuse: Option<u32>,
    /// The colour methods' factors (ambient, diffuse), as stored.
    pub factors: [f64; 2],
    /// The diffuse map's blend factor (0 for a material without a map).
    pub diffuse_blend: f64,
    /// The diffuse map's file, when the material has one.
    pub diffuse_map: Option<String>,
    /// A flag ODA writes as group 175 (0) when it is set; not yet named.
    pub flag_175: bool,
    /// The opacity (ODA group 140): 1 for an opaque material.
    pub opacity: f64,
    /// The shininess (a `BD` before the reflection map; 0.52 for glass), when
    /// the material was read from a DWG. `None` keeps the template's value.
    pub gloss: Option<f64>,
}

/// Where the standard layout holds the diffuse blend (a `BD`, bit 88) and the
/// diffuse-map flag (an `RC`, bit 146), counted from the start of the data.
const BLEND_AT: u64 = 88;
const MAP_FLAG_AT: u64 = 146;
/// The bit of the group-175 flag (set when the group is absent), and the bit
/// where the opacity (a `BD`, 1.0 when opaque) starts.
const FLAG_175_AT: u64 = 399;
const OPACITY_AT: u64 = 332;
/// Where the template holds the shininess (a `BD`).
const GLOSS_AT: u64 = 264;

/// The data bits after the colours, for the standard materials (`TAIL_STD`),
/// and for the three built-in ones, which have no colour overrides (ByLayer,
/// ByBlock and Global). Each is the bit count and the bits, most significant
/// bit first. The fields in them are not decoded yet.
const TAIL_STD: (usize, &[u8]) = (
    466,
    &[
        0x80, 0x80, 0x40, 0x9A, 0xA6, 0xA9, 0xAA, 0x40, 0x00, 0x50, 0x00, 0x00, 0x03, 0x09, 0x02,
        0x01, 0x01, 0x6A, 0x9A, 0xA6, 0xA9, 0x00, 0x50, 0x20, 0x10, 0x16, 0xA9, 0xAA, 0x6A, 0x90,
        0x15, 0x02, 0x01, 0x01, 0x6A, 0x9A, 0xA6, 0xA9, 0x01, 0x40, 0x80, 0x40, 0x5A, 0xA6, 0xA9,
        0xAA, 0x40, 0x54, 0x08, 0x04, 0x05, 0xAA, 0x6A, 0x9A, 0xA4, 0x02, 0xA9, 0x7F, 0x80,
    ],
);
const TAIL_BYLAYER: (usize, &[u8]) = (
    496,
    &[
        0x40, 0x80, 0x40, 0x5A, 0xA6, 0xA9, 0xAA, 0x40, 0x40, 0x14, 0x08, 0x04, 0x05, 0xAA, 0x6A,
        0x9A, 0xA4, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xE0, 0x3F, 0x40, 0x80, 0x40, 0x5A,
        0xA6, 0xA9, 0xAA, 0x40, 0x54, 0x08, 0x04, 0x05, 0xAA, 0x6A, 0x9A, 0xA4, 0x05, 0x02, 0x01,
        0x01, 0x6A, 0x9A, 0xA6, 0xA9, 0x01, 0x50, 0x20, 0x10, 0x16, 0xA9, 0xAA, 0x6A, 0x90, 0x0A,
        0xA4, 0xFE,
    ],
);
const TAIL_BYBLOCK: (usize, &[u8]) = (
    496,
    &[
        0x40, 0x80, 0x40, 0x5A, 0xA6, 0xA9, 0xAA, 0x40, 0x40, 0x14, 0x08, 0x04, 0x05, 0xAA, 0x6A,
        0x9A, 0xA4, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xE0, 0x3F, 0x40, 0x80, 0x40, 0x5A,
        0xA6, 0xA9, 0xAA, 0x40, 0x54, 0x08, 0x04, 0x05, 0xAA, 0x6A, 0x9A, 0xA4, 0x05, 0x02, 0x01,
        0x01, 0x6A, 0x9A, 0xA6, 0xA9, 0x01, 0x50, 0x20, 0x10, 0x16, 0xA9, 0xAA, 0x6A, 0x90, 0x0A,
        0xA4, 0xFE,
    ],
);
const TAIL_GLOBAL: (usize, &[u8]) = (
    1008,
    &[
        0x40, 0x80, 0x40, 0x40, 0x00, 0x00, 0x0E, 0x0E, 0x23, 0x64, 0xA3, 0xFA, 0xA0, 0x00, 0x00,
        0x03, 0x83, 0x88, 0xD9, 0x28, 0xFE, 0xA9, 0xAA, 0x40, 0x40, 0x14, 0x08, 0x04, 0x05, 0xAA,
        0x6A, 0x9A, 0xA4, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xE0, 0x3F, 0x40, 0x80, 0x40,
        0x40, 0x00, 0x00, 0x0E, 0x0E, 0x23, 0x64, 0xA3, 0xFA, 0xA0, 0x00, 0x00, 0x03, 0x83, 0x88,
        0xD9, 0x28, 0xFE, 0xA9, 0xAA, 0x40, 0x54, 0x08, 0x04, 0x04, 0x00, 0x00, 0x00, 0xE0, 0xE2,
        0x36, 0x4A, 0x3F, 0xAA, 0x00, 0x00, 0x00, 0x38, 0x38, 0x8D, 0x92, 0x8F, 0xEA, 0x9A, 0xA4,
        0x05, 0x02, 0x01, 0x01, 0x00, 0x00, 0x00, 0x38, 0x38, 0x8D, 0x92, 0x8F, 0xEA, 0x80, 0x00,
        0x00, 0x0E, 0x0E, 0x23, 0x64, 0xA3, 0xFA, 0xA6, 0xA9, 0x01, 0x50, 0x20, 0x10, 0x16, 0xA9,
        0xAA, 0x6A, 0x90, 0x0A, 0xA4, 0xFE,
    ],
);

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
    /// Decodes a material from the unparsed body of a MATERIAL object; `None` when the data does
    /// not have the known layout.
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
        // Before R2007 there is no strings stream: the name, and for a
        // standard material an empty description, lead the data.
        let inline = !ctx.version.has_string_stream();
        let mut name = String::new();
        if d.strings.is_some() || inline {
            let _ = d.tv(&mut name);
        }
        if inline {
            // The built-in materials' inline layout is not decoded.
            if tail_of(&name).0 != TAIL_STD.0 {
                return None;
            }
            let mut description = String::new();
            d.tv(&mut description).ok()?;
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
        let standard = tail_of(&name).0 == TAIL_STD.0 && bits > FLAG_175_AT;
        let (mut diffuse_blend, mut map_flag, mut flag_175, mut opacity, mut gloss) =
            (0.0, false, true, 1.0, None);
        if standard {
            // A map block: blend, three RCs, a transform of 16 BDs.
            let block = |d: &mut Decoder| -> Option<f64> {
                let mut blend = 0f64;
                d.bd(&mut blend).ok()?;
                let mut rc = 0u8;
                for _ in 0..3 {
                    d.rc(&mut rc).ok()?;
                }
                let mut v = 0f64;
                for _ in 0..16 {
                    d.bd(&mut v).ok()?;
                }
                Some(blend)
            };
            diffuse_blend = block(&mut d)?;
            let mut flag = 0u8;
            d.rc(&mut flag).ok()?;
            map_flag = flag == 1;
            colour(&mut d)?;
            block(&mut d)?;
            d.rc(&mut flag).ok()?;
            let mut g = 0f64;
            d.bd(&mut g).ok()?;
            gloss = Some(g);
            block(&mut d)?;
            d.rc(&mut flag).ok()?;
            d.bd(&mut opacity).ok()?;
            block(&mut d)?;
            d.data.set_position(d.data.position() + 7).ok()?;
            let mut bit = false;
            d.b(&mut bit).ok()?;
            flag_175 = bit;
        }
        // The strings after the name: an empty description, then the map's
        // file when there is one (the tail is six bits).
        let mut diffuse_map = None;
        if d.strings.is_some() && standard {
            // The description follows the name whenever there is more than
            // the name (also with the flag clear: a library material has
            // "Generic material." there, and its map files come after).
            if flag_175 || d.strings.as_ref().is_some_and(|s| s.remaining_bits() > 6) {
                let mut description = String::new();
                d.tu(&mut description).ok()?;
            }
            if map_flag && d.strings.as_ref().is_some_and(|s| s.remaining_bits() > 6) {
                let mut path = String::new();
                d.tu(&mut path).ok()?;
                diffuse_map = Some(path);
            }
        }
        Some(Material {
            name,
            ambient,
            diffuse,
            factors: [factor_a, factor_d],
            diffuse_blend,
            diffuse_map,
            flag_175,
            opacity,
            gloss,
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
        let standard = bits == TAIL_STD.0;
        let map = self.diffuse_map.is_some();
        if standard {
            // The standard tail with its blend, map flag, opacity and group-175
            // flag filled in; the template's own values are spliced out.
            let bit = |i: usize| (tail[i / 8] >> (7 - i % 8)) & 1 == 1;
            let at = |abs: u64| (abs - BLEND_AT) as usize;
            e.data.bd(self.diffuse_blend);
            for i in at(BLEND_AT) + 2..at(MAP_FLAG_AT) {
                e.data.b(bit(i));
            }
            e.data.rc(map as u8);
            for i in at(MAP_FLAG_AT) + 8..at(GLOSS_AT) {
                e.data.b(bit(i));
            }
            match self.gloss {
                Some(g) => e.data.bd(g),
                None => {
                    for i in at(GLOSS_AT)..at(GLOSS_AT) + 2 {
                        e.data.b(bit(i));
                    }
                }
            }
            for i in at(GLOSS_AT) + 2..at(OPACITY_AT) {
                e.data.b(bit(i));
            }
            e.data.bd(self.opacity);
            for i in at(OPACITY_AT) + 2..at(FLAG_175_AT) {
                e.data.b(bit(i));
            }
            // The group-175 bit is set when the group is absent.
            e.data.b(self.flag_175);
            for i in at(FLAG_175_AT) + 1..bits {
                e.data.b(bit(i));
            }
        } else {
            for i in 0..bits {
                e.data.b((tail[i / 8] >> (7 - i % 8)) & 1 == 1);
            }
        }
        // The strings: the name, an empty description, the map's file (if
        // any), then the six-bit tail.
        let mut name = self.name.clone();
        let _ = e.tu(&mut name);
        if standard {
            if self.flag_175 {
                let mut description = String::new();
                let _ = e.tu(&mut description);
            }
            if let Some(path) = &self.diffuse_map {
                let mut path = path.clone();
                let _ = e.tu(&mut path);
            }
            if let Some(s) = e.strings.as_mut() {
                s.bits(0b10_1010, 6);
            }
        } else if let Some(s) = e.strings.as_mut() {
            // The built-in materials: no description, a twelve-bit tail.
            s.bits(0b1010_1010_1010, 12);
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
            diffuse_blend: 0.0,
            diffuse_map: None,
            flag_175: true,
            opacity: 1.0,
            gloss: None,
        };
        let ctx = Ctx::new(Version::R2018);
        let back = Material::from_rest(&m.to_rest(ctx), ctx).unwrap();
        // The template's shininess is 1.
        assert_eq!(
            back,
            Material {
                gloss: Some(1.0),
                ..m
            }
        );
    }

    /// Values that are not 0 or 1 take 66 bits each and move what follows:
    /// opacity and shininess still read back after them.
    #[test]
    fn glass_opacity_survives_encoding_and_decoding() {
        let m = Material {
            name: "GREEN GLASS".into(),
            ambient: Some(0x67C854),
            diffuse: Some(0x67C854),
            factors: [1.0, 0.98],
            diffuse_blend: 0.5,
            diffuse_map: None,
            flag_175: false,
            opacity: 0.2,
            gloss: Some(0.52),
        };
        let ctx = Ctx::new(Version::R2018);
        let back = Material::from_rest(&m.to_rest(ctx), ctx).unwrap();
        assert_eq!(back, m);
    }
}
