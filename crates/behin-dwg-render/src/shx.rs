//! AutoCAD SHX stroke fonts.
//!
//! An SHX font is a table of shapes, one per character code. A shape is a
//! small program for a pen: vectors in 16 directions, arcs, subshapes, and
//! pen up/down. Running it gives strokes (polylines) in font units, and the
//! pen's final position is where the next character starts.
//!
//! Both file kinds are read: `AutoCAD-86 shapes 1.0` (and 1.1), whose
//! shape numbers are character codes, and `AutoCAD-86 unifont 1.0`, which
//! numbers shapes by Unicode code point.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

/// A point `[x, y]` in font units.
pub type P = [f64; 2];

/// One character: polylines in font units, and where the pen ended.
#[derive(Debug, Clone, PartialEq)]
pub struct Glyph {
    /// The polylines the pen drew, in font units.
    pub strokes: Vec<Vec<P>>,
    /// Where the pen ended: where the next character starts.
    pub end: P,
}

/// A font's glyphs by code, each worked out when first asked for.
type GlyphTable = Box<[OnceLock<Option<Arc<Glyph>>>]>;

/// A parsed SHX font: shapes by character code, with the height above and below the baseline.
#[derive(Debug)]
pub struct ShxFont {
    shapes: HashMap<u16, Vec<u8>>,
    /// Height of capitals above the baseline, in font units.
    pub above: f64,
    /// Depth of descenders below the baseline.
    pub below: f64,
    /// Subshape numbers are two bytes (unifont) rather than one.
    wide: bool,
    /// Glyphs already worked out, by code (see [`ShxFont::glyph_shared`]),
    /// shared by the threads that draw with the font.
    glyphs: OnceLock<GlyphTable>,
}

/// `(dx, dy)` per unit of length for the 16 vector directions.
const DIRS: [(f64, f64); 16] = [
    (1.0, 0.0),
    (1.0, 0.5),
    (1.0, 1.0),
    (0.5, 1.0),
    (0.0, 1.0),
    (-0.5, 1.0),
    (-1.0, 1.0),
    (-1.0, 0.5),
    (-1.0, 0.0),
    (-1.0, -0.5),
    (-1.0, -1.0),
    (-0.5, -1.0),
    (0.0, -1.0),
    (0.5, -1.0),
    (1.0, -1.0),
    (1.0, -0.5),
];

fn u16_at(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*d.get(at)?, *d.get(at + 1)?]))
}

impl ShxFont {
    /// Reads an SHX file's bytes; `None` when it is neither an `AutoCAD-86 shapes` nor an
    /// `AutoCAD-86 unifont` file, or is malformed.
    pub fn parse(data: &[u8]) -> Option<ShxFont> {
        let magic_end = data.iter().position(|&b| b == 0x1A)?;
        let magic = std::str::from_utf8(&data[..magic_end]).ok()?;
        if magic.starts_with("AutoCAD-86 unifont") {
            Self::parse_unifont(data, magic_end + 1)
        } else if magic.starts_with("AutoCAD-86 shapes") {
            Self::parse_shapes(data, magic_end + 1)
        } else {
            None
        }
    }

    fn parse_shapes(d: &[u8], mut at: usize) -> Option<ShxFont> {
        // first and last shape number, then the number of shapes.
        let count = u16_at(d, at + 4)? as usize;
        at += 6;
        let mut index = Vec::with_capacity(count);
        for i in 0..count {
            let p = at + i * 4;
            index.push((u16_at(d, p)?, u16_at(d, p + 2)? as usize));
        }
        let mut off = at + count * 4;
        let mut shapes = HashMap::new();
        for (num, len) in index {
            let body = d.get(off..off + len)?;
            off += len;
            // A shape is its name (NUL-terminated), then the commands.
            let name_end = body.iter().position(|&b| b == 0)?;
            shapes.insert(num, body[name_end + 1..].to_vec());
        }
        Self::finish(shapes, false)
    }

    fn parse_unifont(d: &[u8], at: usize) -> Option<ShxFont> {
        let count = u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?) as usize;
        let head_len = u16_at(d, at + 4)? as usize;
        let mut off = at + 6;
        let head = d.get(off..off + head_len)?;
        off += head_len;
        let mut shapes = HashMap::new();
        // The header is a name, then above, below, mode.
        let name_end = head.iter().position(|&b| b == 0)?;
        shapes.insert(0u16, head[name_end + 1..].to_vec());
        for _ in 0..count.min(70_000) {
            let num = u16_at(d, off)?;
            let len = u16_at(d, off + 2)? as usize;
            off += 4;
            let body = d.get(off..off + len)?;
            off += len;
            let name_end = body.iter().position(|&b| b == 0)?;
            shapes.insert(num, body[name_end + 1..].to_vec());
        }
        Self::finish(shapes, true)
    }

    fn finish(shapes: HashMap<u16, Vec<u8>>, wide: bool) -> Option<ShxFont> {
        // Shape 0 is the font header: above, below, modes.
        let head = shapes.get(&0)?;
        let above = f64::from(*head.first()?);
        let below = f64::from(*head.get(1)?);
        if above <= 0.0 {
            return None;
        }
        Some(ShxFont {
            shapes,
            above,
            below,
            wide,
            glyphs: OnceLock::new(),
        })
    }

    /// Whether shape numbers are Unicode code points (unifont) rather than
    /// 8-bit character codes.
    pub fn is_unicode(&self) -> bool {
        self.wide
    }

    /// The strokes of one character, in font units with the pen starting at
    /// the origin.
    pub fn glyph(&self, code: u16) -> Option<Glyph> {
        if code == 0 {
            return None;
        }
        let def = self.shapes.get(&code)?;
        let mut pen = Pen {
            pos: [0.0, 0.0],
            down: true,
            scale: 1.0,
            stack: Vec::new(),
            strokes: Vec::new(),
            cur: Vec::new(),
            steps: 0,
        };
        pen.cur.push(pen.pos);
        self.run(def, &mut pen, 0);
        pen.flush();
        Some(Glyph {
            strokes: pen.strokes,
            end: pen.pos,
        })
    }

    /// [`ShxFont::glyph`], worked out once per code and then shared: a font
    /// draws the same characters over and over.
    pub fn glyph_shared(&self, code: u16) -> Option<Arc<Glyph>> {
        let table = self.glyphs.get_or_init(|| {
            let n = self.shapes.keys().max().map_or(0, |&k| usize::from(k) + 1);
            (0..n).map(|_| OnceLock::new()).collect()
        });
        table
            .get(usize::from(code))?
            .get_or_init(|| self.glyph(code).map(Arc::new))
            .clone()
    }

    fn run(&self, def: &[u8], pen: &mut Pen, depth: usize) {
        let mut pc = 0;
        let byte = |i: usize| def.get(i).copied();
        let signed = |i: usize| def.get(i).map(|&b| f64::from(b as i8));
        while pc < def.len() {
            pen.steps += 1;
            if pen.steps > 100_000 {
                return;
            }
            let b = def[pc];
            pc += 1;
            match b {
                0 => return,
                1 => {
                    if !pen.down {
                        pen.down = true;
                        pen.cur.clear();
                        pen.cur.push(pen.pos);
                    }
                }
                2 => {
                    pen.flush();
                    pen.down = false;
                }
                3 => {
                    let Some(n) = byte(pc) else { return };
                    pc += 1;
                    if n != 0 {
                        pen.scale /= f64::from(n);
                    }
                }
                4 => {
                    let Some(n) = byte(pc) else { return };
                    pc += 1;
                    pen.scale *= f64::from(n);
                }
                5 => {
                    if pen.stack.len() < 8 {
                        pen.stack.push(pen.pos);
                    }
                }
                6 => {
                    if let Some(p) = pen.stack.pop() {
                        pen.flush();
                        pen.pos = p;
                        if pen.down {
                            pen.cur.push(p);
                        }
                    }
                }
                7 => {
                    let n = if self.wide {
                        let Some(v) = u16_at(def, pc) else { return };
                        pc += 2;
                        v
                    } else {
                        let Some(v) = byte(pc) else { return };
                        pc += 1;
                        u16::from(v)
                    };
                    if depth < 6
                        && let Some(sub) = self.shapes.get(&n)
                    {
                        self.run(sub, pen, depth + 1);
                    }
                }
                8 => {
                    let (Some(dx), Some(dy)) = (signed(pc), signed(pc + 1)) else {
                        return;
                    };
                    pc += 2;
                    pen.line(dx, dy);
                }
                9 => loop {
                    let (Some(dx), Some(dy)) = (signed(pc), signed(pc + 1)) else {
                        return;
                    };
                    pc += 2;
                    if dx == 0.0 && dy == 0.0 {
                        break;
                    }
                    pen.line(dx, dy);
                },
                0x0A => {
                    let (Some(r), Some(oc)) = (byte(pc), byte(pc + 1)) else {
                        return;
                    };
                    pc += 2;
                    let (ccw, octant, count) = octant_byte(oc);
                    let start = f64::from(octant) * 45.0;
                    let sweep = f64::from(count) * 45.0;
                    pen.arc(f64::from(r), start, sweep, ccw);
                }
                0x0B => {
                    let (Some(s), Some(e), Some(hi), Some(lo), Some(oc)) = (
                        byte(pc),
                        byte(pc + 1),
                        byte(pc + 2),
                        byte(pc + 3),
                        byte(pc + 4),
                    ) else {
                        return;
                    };
                    pc += 5;
                    let (ccw, octant, count) = octant_byte(oc);
                    let radius = f64::from(hi) * 256.0 + f64::from(lo);
                    let first = f64::from(octant) * 45.0 + f64::from(s) * 45.0 / 256.0;
                    // The end offset is within the last octant; 0 means its end.
                    let last_octant = f64::from(octant) + f64::from(count) - 1.0;
                    let last = last_octant * 45.0
                        + if e == 0 {
                            45.0
                        } else {
                            f64::from(e) * 45.0 / 256.0
                        };
                    pen.arc(radius, first, last - first, ccw);
                }
                0x0C => {
                    let (Some(dx), Some(dy), Some(bulge)) =
                        (signed(pc), signed(pc + 1), signed(pc + 2))
                    else {
                        return;
                    };
                    pc += 3;
                    pen.bulge(dx, dy, bulge / 127.0);
                }
                0x0D => loop {
                    let (Some(dx), Some(dy)) = (signed(pc), signed(pc + 1)) else {
                        return;
                    };
                    pc += 2;
                    if dx == 0.0 && dy == 0.0 {
                        break;
                    }
                    let Some(bulge) = signed(pc) else { return };
                    pc += 1;
                    pen.bulge(dx, dy, bulge / 127.0);
                },
                0x0E => {
                    // "Only for vertical text": skip the command after it.
                    pc = skip_command(def, pc, self.wide);
                }
                _ => {
                    let len = f64::from(b >> 4);
                    let (dx, dy) = DIRS[(b & 0x0F) as usize];
                    pen.line(dx * len, dy * len);
                }
            }
        }
    }
}

/// `(S)(OOO)(CCC)`: direction (set = clockwise), start octant, octant count
/// (0 means a full circle).
fn octant_byte(b: u8) -> (bool, u8, u8) {
    let signed = b as i8;
    let ccw = signed >= 0;
    let mag = signed.unsigned_abs();
    let count = mag & 0x0F;
    (ccw, (mag >> 4) & 0x07, if count == 0 { 8 } else { count })
}

/// The index after the command starting at `pc`.
fn skip_command(def: &[u8], pc: usize, wide: bool) -> usize {
    let Some(&b) = def.get(pc) else {
        return def.len();
    };
    let args = match b {
        3 | 4 => 1,
        7 => {
            if wide {
                2
            } else {
                1
            }
        }
        8 => 2,
        0x0A => 2,
        0x0B => 5,
        0x0C => 3,
        9 | 0x0D => {
            // Pairs (triples for bulges) until a zero displacement.
            let step = if b == 9 { 2 } else { 3 };
            let mut i = pc + 1;
            while i + 1 < def.len() {
                let zero = def[i] == 0 && def[i + 1] == 0;
                i += if zero { 2 } else { step };
                if zero {
                    break;
                }
            }
            return i;
        }
        _ => 0,
    };
    pc + 1 + args
}

struct Pen {
    pos: P,
    down: bool,
    scale: f64,
    stack: Vec<P>,
    strokes: Vec<Vec<P>>,
    cur: Vec<P>,
    steps: usize,
}

impl Pen {
    fn flush(&mut self) {
        if self.cur.len() >= 2 {
            self.strokes.push(std::mem::take(&mut self.cur));
        } else {
            self.cur.clear();
        }
    }

    fn move_to(&mut self, p: P) {
        self.pos = p;
        if self.down {
            self.cur.push(p);
        }
    }

    fn line(&mut self, dx: f64, dy: f64) {
        let p = [self.pos[0] + dx * self.scale, self.pos[1] + dy * self.scale];
        if self.down && self.cur.is_empty() {
            self.cur.push(self.pos);
        }
        self.move_to(p);
    }

    /// An arc from the pen: it starts at `start` degrees on a circle of
    /// `radius`, and sweeps `sweep` degrees.
    fn arc(&mut self, radius: f64, start: f64, sweep: f64, ccw: bool) {
        let r = radius * self.scale;
        if r <= 0.0 {
            return;
        }
        let a0 = start.to_radians();
        let signed = if ccw { sweep } else { -sweep }.to_radians();
        let centre = [self.pos[0] - r * a0.cos(), self.pos[1] - r * a0.sin()];
        let steps = ((signed.abs() / std::f64::consts::TAU * 48.0).ceil() as usize).max(2);
        if self.down && self.cur.is_empty() {
            self.cur.push(self.pos);
        }
        for i in 1..=steps {
            let a = a0 + signed * i as f64 / steps as f64;
            self.move_to([centre[0] + r * a.cos(), centre[1] + r * a.sin()]);
        }
    }

    /// An arc to `(pos + d)` with the given bulge (tan of a quarter of the
    /// included angle, signed: positive is counter-clockwise).
    fn bulge(&mut self, dx: f64, dy: f64, bulge: f64) {
        let (dx, dy) = (dx * self.scale, dy * self.scale);
        let p0 = self.pos;
        let p1 = [p0[0] + dx, p0[1] + dy];
        let len = dx.hypot(dy);
        if len == 0.0 || bulge == 0.0 {
            self.line(dx / self.scale, dy / self.scale);
            return;
        }
        let theta = 4.0 * bulge.atan();
        let r = len / (2.0 * (theta / 2.0).sin().abs());
        let mid = [(p0[0] + p1[0]) / 2.0, (p0[1] + p1[1]) / 2.0];
        let d = r * (theta / 2.0).cos();
        let perp = [-dy / len, dx / len];
        let sign = if bulge > 0.0 { 1.0 } else { -1.0 };
        let c = [mid[0] + sign * d * perp[0], mid[1] + sign * d * perp[1]];
        let a0 = (p0[1] - c[1]).atan2(p0[0] - c[0]);
        let steps = ((theta.abs() / std::f64::consts::TAU * 48.0).ceil() as usize).max(2);
        if self.down && self.cur.is_empty() {
            self.cur.push(self.pos);
        }
        for i in 1..steps {
            let t = a0 + theta * i as f64 / steps as f64;
            self.move_to([c[0] + r * t.cos(), c[1] + r * t.sin()]);
        }
        self.move_to(p1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A shapes-1.0 file from `(number, name, commands)`.
    fn file(shapes: &[(u16, &str, Vec<u8>)]) -> Vec<u8> {
        let mut out = b"AutoCAD-86 shapes 1.0\r\n\x1a".to_vec();
        let mut all: Vec<(u16, Vec<u8>)> = vec![(0, {
            let mut v = b"font\0".to_vec();
            v.extend([10, 4, 0, 0]);
            v
        })];
        for (n, name, cmds) in shapes {
            let mut v = name.as_bytes().to_vec();
            v.push(0);
            v.extend(cmds);
            v.push(0);
            all.push((*n, v));
        }
        out.extend(0u16.to_le_bytes());
        out.extend(255u16.to_le_bytes());
        out.extend((all.len() as u16).to_le_bytes());
        for (n, v) in &all {
            out.extend(n.to_le_bytes());
            out.extend((v.len() as u16).to_le_bytes());
        }
        for (_, v) in &all {
            out.extend(v);
        }
        out
    }

    #[test]
    fn vectors_directions_and_pen() {
        // 3 units east, 2 north, then pen up, 1 east (an advance).
        let f = ShxFont::parse(&file(&[(65, "A", vec![0x30, 0x24, 2, 0x10])])).unwrap();
        assert_eq!((f.above, f.below), (10.0, 4.0));
        let g = f.glyph(65).unwrap();
        assert_eq!(g.strokes, vec![vec![[0.0, 0.0], [3.0, 0.0], [3.0, 2.0]]]);
        assert_eq!(g.end, [4.0, 2.0]);
    }

    #[test]
    fn displacement_scale_and_push_pop() {
        // push; (4,0); pop; scale x2 (command 4); (1,1) displacement
        let cmds = vec![5, 8, 4, 0, 6, 4, 2, 8, 1, 1];
        let f = ShxFont::parse(&file(&[(66, "B", cmds)])).unwrap();
        let g = f.glyph(66).unwrap();
        assert_eq!(g.end, [2.0, 2.0]);
        assert_eq!(g.strokes.len(), 2, "{g:?}");
        assert_eq!(g.strokes[0], vec![[0.0, 0.0], [4.0, 0.0]]);
    }

    #[test]
    fn subshape_and_full_circle() {
        let sub = vec![0x20]; // 2 east
        // Full circle of radius 5 (octant byte 0 = 8 octants): back to the start.
        let circle = vec![0x0A, 5, 0x00];
        let f = ShxFont::parse(&file(&[
            (1, "s", sub),
            (67, "C", vec![7, 1, 7, 1]),
            (68, "D", circle),
        ]))
        .unwrap();
        assert_eq!(f.glyph(67).unwrap().end, [4.0, 0.0]);
        let g = f.glyph(68).unwrap();
        assert!(
            g.end[0].abs() < 1e-9 && g.end[1].abs() < 1e-9,
            "{:?}",
            g.end
        );
        // It starts at its east point, so it spans a diameter to the west.
        let min_x = g.strokes[0].iter().map(|p| p[0]).fold(f64::MAX, f64::min);
        assert!((min_x + 10.0).abs() < 1e-6, "{min_x}");
    }

    #[test]
    fn bulge_arc_is_a_semicircle() {
        // From (0,0) to (4,0) with bulge 127 (= 1.0): counter-clockwise
        // semicircle below the chord.
        let f = ShxFont::parse(&file(&[(69, "E", vec![0x0C, 4, 0, 127])])).unwrap();
        let g = f.glyph(69).unwrap();
        let min_y = g.strokes[0].iter().map(|p| p[1]).fold(f64::MAX, f64::min);
        assert!((min_y + 2.0).abs() < 1e-6, "{min_y}");
        assert_eq!(g.end, [4.0, 0.0]);
    }

    /// A shared glyph is the glyph, worked out once and then the same one
    /// for every thread that asks; codes without a shape have none.
    #[test]
    fn shared_glyphs_are_worked_out_once() {
        let f = ShxFont::parse(&file(&[
            (65, "A", vec![0x30, 0x24, 2, 0x10]),
            (69, "E", vec![0x0C, 4, 0, 127]),
        ]))
        .unwrap();
        for code in [65, 69] {
            let a = f.glyph_shared(code).unwrap();
            assert_eq!(*a, f.glyph(code).unwrap());
            let others: Vec<Arc<Glyph>> = std::thread::scope(|s| {
                let hs: Vec<_> = (0..4)
                    .map(|_| s.spawn(|| f.glyph_shared(code).unwrap()))
                    .collect();
                hs.into_iter().map(|h| h.join().unwrap()).collect()
            });
            assert!(
                others.iter().all(|o| Arc::ptr_eq(o, &a)),
                "{code}: one glyph"
            );
        }
        for code in [0, 66, 70, u16::MAX] {
            assert!(f.glyph_shared(code).is_none(), "{code}");
        }
    }

    #[test]
    fn rejects_other_files() {
        assert!(ShxFont::parse(b"not a font").is_none());
        assert!(ShxFont::parse(b"AutoCAD-86 shapes 1.0\r\n\x1a").is_none());
    }
}
