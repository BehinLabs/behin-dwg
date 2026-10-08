//! The AutoCAD Color Index palette, for writing the index that accompanies a
//! true colour in DXF (readers that ignore the RGB value use it).

/// The RGB value (0xRRGGBB) of an ACI colour 1–255.
pub fn rgb(index: u8) -> u32 {
    let pack = |r: f64, g: f64, b: f64| ((r as u32) << 16) | ((g as u32) << 8) | b as u32;
    match index {
        0 => 0,
        1 => 0xFF0000,
        2 => 0xFFFF00,
        3 => 0x00FF00,
        4 => 0x00FFFF,
        5 => 0x0000FF,
        6 => 0xFF00FF,
        7 => 0xFFFFFF,
        8 => 0x808080,
        9 => 0xC0C0C0,
        10..=249 => {
            // 24 hues in 15° steps; five brightness levels, each full and
            // half saturation.
            let i = index - 10;
            let hue = (i / 10) as f64 * 15.0;
            let k = i % 10;
            let v = [255.0, 165.0, 127.0, 76.0, 38.0][(k / 2) as usize];
            let s = if k.is_multiple_of(2) { 1.0 } else { 0.5 };
            let (max, min) = (v, v * (1.0 - s));
            let sector = (hue / 60.0).floor() as u32;
            let f = hue / 60.0 - sector as f64;
            let up = min + (max - min) * f;
            let down = max - (max - min) * f;
            let (r, g, b) = match sector {
                0 => (max, up, min),
                1 => (down, max, min),
                2 => (min, max, up),
                3 => (min, down, max),
                4 => (up, min, max),
                _ => (max, min, down),
            };
            pack(r.floor(), g.floor(), b.floor())
        }
        250..=255 => {
            let g = [51.0, 91.0, 132.0, 173.0, 214.0, 255.0][(index - 250) as usize];
            pack(g, g, g)
        }
    }
}

/// The ACI colour (1–255) nearest to an RGB value.
pub fn nearest(rgb_value: u32) -> i16 {
    let split = |c: u32| {
        (
            ((c >> 16) & 0xFF) as i32,
            ((c >> 8) & 0xFF) as i32,
            (c & 0xFF) as i32,
        )
    };
    let (r, g, b) = split(rgb_value);
    (1..=255u8)
        .min_by_key(|&i| {
            let (r2, g2, b2) = split(rgb(i));
            (r - r2).pow(2) + (g - g2).pow(2) + (b - b2).pow(2)
        })
        .unwrap_or(7) as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette() {
        assert_eq!(rgb(10), 0xFF0000);
        assert_eq!(rgb(11), 0xFF7F7F);
        assert_eq!(rgb(13), 0xA55252);
        assert_eq!(rgb(20), 0xFF3F00);
        assert_eq!(rgb(21), 0xFF9F7F);
        assert_eq!(rgb(30), 0xFF7F00);
        assert_eq!(rgb(250), 0x333333);
        assert_eq!(nearest(0x333333), 250);
        assert_eq!(nearest(0xFE0101), 1);
    }
}
