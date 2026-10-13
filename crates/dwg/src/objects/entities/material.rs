//! MATERIAL (R2007+): only the colours are read, from the start of the
//! object's unparsed data stream: for the ambient and then the diffuse
//! colour, `RC method, BD factor`, and a `BL` colour (`0xC2RRGGBB`) when the
//! method is 1 (an override).

use crate::bits::{BitIo, BitReader, Ctx, Decoder, Rest};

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
}
