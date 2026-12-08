use super::*;
use crate::text::Codepage;
use crate::version::Version;
use proptest::prelude::*;

/// Pack a string of '0'/'1' (spaces ignored) into bytes, MSB first.
fn bits(s: &str) -> Vec<u8> {
    let mut w = BitWriter::new();
    for c in s.chars().filter(|c| !c.is_whitespace()) {
        w.b(c == '1');
    }
    w.into_bytes()
}

// ---- worked examples from the spec ---------------------------------------------

#[test]
fn spec_2_2_bitshort_example() {
    let data = bits("0000000001000000011011010000111110");
    let mut r = BitReader::new(&data);
    let got: Vec<i16> = (0..5).map(|_| r.bs().unwrap()).collect();
    assert_eq!(got, [257, 0, 256, 15, 0]);
    // Re-encoding produces the same bit string.
    let mut w = BitWriter::new();
    for v in got {
        w.bs(v);
    }
    assert_eq!(w.bit_len(), 34);
    assert_eq!(w.into_bytes(), data);
}

#[test]
fn spec_2_2_negative_bitshort_uses_full_form() {
    let mut w = BitWriter::new();
    w.bs(-1);
    assert_eq!(w.into_bytes(), bits("00 11111111 11111111"));
}

#[test]
fn spec_2_3_bitlong_example() {
    let data = bits("000000000100000001000000000000000010010000111110");
    let mut r = BitReader::new(&data);
    let got: Vec<i32> = (0..4).map(|_| r.bl().unwrap()).collect();
    assert_eq!(got, [257, 0, 15, 0]);
    let mut w = BitWriter::new();
    for v in got {
        w.bl(v);
    }
    assert_eq!(w.into_bytes(), data);
}

#[test]
fn spec_2_6_modular_char_examples() {
    assert_eq!(BitReader::new(&[0x82, 0x24]).umc().unwrap(), 4610);
    assert_eq!(BitReader::new(&[0x82, 0x24]).mc().unwrap(), 4610);
    assert_eq!(
        BitReader::new(&[0xE9, 0x97, 0xE6, 0x35]).mc().unwrap(),
        112_823_273
    );
    assert_eq!(BitReader::new(&[0x85, 0x4B]).mc().unwrap(), -1413);

    let enc = |v: i64| {
        let mut w = BitWriter::new();
        w.mc(v);
        w.into_bytes()
    };
    assert_eq!(enc(4610), [0x82, 0x24]);
    assert_eq!(enc(112_823_273), [0xE9, 0x97, 0xE6, 0x35]);
    assert_eq!(enc(-1413), [0x85, 0x4B]);
}

#[test]
fn spec_2_7_modular_short_example() {
    let data = [0x31, 0xF4, 0x8D, 0x00];
    assert_eq!(BitReader::new(&data).ms().unwrap(), 4_650_033);
    let mut w = BitWriter::new();
    w.ms(4_650_033);
    assert_eq!(w.into_bytes(), data);
}

#[test]
fn spec_2_13_handle_example() {
    // 5.2.05E7: a hard pointer to handle 0x5E7.
    let data = bits("0101 0010 00000101 11100111");
    let h = BitReader::new(&data).handle().unwrap();
    assert_eq!(h, HandleRef::new(5, 0x5E7));
    let mut w = BitWriter::new();
    w.handle(h);
    assert_eq!(w.into_bytes(), data);
    // 5.1.0F: layer "0" in R13 drawings.
    assert_eq!(
        BitReader::new(&[0x51, 0x0F]).handle().unwrap(),
        HandleRef::new(5, 0xF)
    );
}

#[test]
fn spec_2_13_offset_handles() {
    let base = Handle(0x100);
    assert_eq!(HandleRef::new(0x6, 0).resolve(base), Some(Handle(0x101)));
    assert_eq!(HandleRef::new(0x8, 0).resolve(base), Some(Handle(0xFF)));
    assert_eq!(HandleRef::new(0xA, 5).resolve(base), Some(Handle(0x105)));
    assert_eq!(HandleRef::new(0xC, 5).resolve(base), Some(Handle(0xFB)));
    assert_eq!(HandleRef::new(0x4, 7).resolve(base), Some(Handle(7)));
    assert_eq!(HandleRef::new(0xF, 7).resolve(base), None);
    // Offset codes 6 and 8 carry no bytes.
    let mut w = BitWriter::new();
    w.handle(HandleRef::new(0x6, 0));
    assert_eq!(w.into_bytes(), [0x60]);
}

#[test]
fn spec_2_14_1_unused_bits_before_crc() {
    // "01000000 11100000": a bitshort with one char (3), then 6 unused bits.
    let data = bits("01000000 11100000 01010101 01010101");
    let mut r = BitReader::new(&data);
    assert_eq!(r.bs().unwrap(), 3);
    r.align_to_byte();
    assert_eq!(r.rs().unwrap() as u16, 0x5555);
}

#[test]
fn spec_2_1_three_bit_codes() {
    for (s, v) in [("0", 0), ("10", 2), ("110", 6), ("111", 7)] {
        let data = bits(s);
        let mut r = BitReader::with_end(&data, s.len() as u64);
        assert_eq!(r.b3().unwrap(), v);
        assert_eq!(r.remaining_bits(), 0);
    }
}

#[test]
fn spec_2_9_bitdouble_with_default() {
    let default = 12.5f64;
    let cases = [
        (12.5, 2),                                       // 00: default
        (f64::from_bits(0x4029_0000_1234_5678), 2 + 32), // 01: low 4 bytes differ
        (f64::from_bits(0x4029_ABCD_1234_5678), 2 + 48), // 10: low 6 bytes differ
        (-3.25, 2 + 64),                                 // 11: full RD
    ];
    for (v, expected_bits) in cases {
        let mut w = BitWriter::new();
        w.dd(v, default);
        assert_eq!(w.bit_len(), expected_bits, "{v}");
        let data = w.into_bytes();
        assert_eq!(
            BitReader::new(&data).dd(default).unwrap().to_bits(),
            v.to_bits()
        );
    }
}

#[test]
fn bit_thickness_and_extrusion_by_version() {
    let mut w = BitWriter::new();
    w.bt(0.0, Version::R2000);
    w.be(Point3::Z_AXIS, Version::R2000);
    assert_eq!(w.bit_len(), 2);
    let mut w = BitWriter::new();
    w.bt(0.0, Version::R14);
    w.be(Point3::Z_AXIS, Version::R14);
    assert_eq!(w.bit_len(), 2 + 6); // BD 0.0 and three BDs (0, 0, 1)
}

#[test]
fn object_type_encoding() {
    for (t, v, nbits) in [
        (0x4D, Version::R2010, 10),
        (0x1F2, Version::R2010, 10),
        (0x1F3 + 0x100, Version::R2010, 18),
        (0x4D, Version::R2000, 10),
        (500, Version::R2004, 18),
    ] {
        let mut w = BitWriter::new();
        w.ot(t, v);
        assert_eq!(w.bit_len(), nbits, "type {t:#x} {v:?}");
        let data = w.into_bytes();
        assert_eq!(BitReader::new(&data).ot(v).unwrap(), t);
    }
}

#[test]
fn eof_is_an_error_not_a_panic() {
    let mut r = BitReader::new(&[0xFF]);
    assert!(r.rs().is_err());
    let mut r = BitReader::with_end(&[0x00, 0x00], 9);
    assert!(r.rc().is_ok());
    assert!(r.b().is_ok());
    assert!(r.b().is_err());
    // A huge declared text length must not allocate.
    let data = bits("00 11111111 01111111");
    assert!(BitReader::new(&data).tu().is_err());
}

#[test]
fn bitio_routes_strings_and_handles() {
    let ctx = Ctx::new(Version::R2007);
    let mut e = Encoder::split(ctx);
    let (mut s, mut h, mut n) = ("Layer".to_string(), HandleRef::new(5, 0x1F), 42i16);
    e.tv(&mut s).unwrap();
    e.handle(&mut h).unwrap();
    e.bs(&mut n).unwrap();
    // Only the BS went to the data stream.
    assert_eq!(e.data.bit_len(), 10);
    let (data, strings, handles) = (
        e.data.into_bytes(),
        e.strings.unwrap().into_bytes(),
        e.handles.unwrap().into_bytes(),
    );

    let mut d = Decoder::split(
        BitReader::new(&data),
        Some(BitReader::new(&strings)),
        Some(BitReader::new(&handles)),
        ctx,
    );
    let (mut s2, mut h2, mut n2) = (String::new(), HandleRef::default(), 0i16);
    d.tv(&mut s2).unwrap();
    d.handle(&mut h2).unwrap();
    d.bs(&mut n2).unwrap();
    assert_eq!((s2.as_str(), h2, n2), ("Layer", h, n));
}

#[test]
fn bitio_cmc_r2004() {
    let ctx = Ctx::new(Version::R2004).with_codepage(Codepage::ANSI_1252);
    let mut c = CmColor {
        index: 0,
        rgb: 0xC2FF_8000,
        flags: 3,
        name: "Orange".into(),
        book: "Book".into(),
    };
    let mut e = Encoder::new(ctx);
    e.cmc(&mut c).unwrap();
    let data = e.data.into_bytes();
    let mut back = CmColor::default();
    Decoder::new(BitReader::new(&data), ctx)
        .cmc(&mut back)
        .unwrap();
    assert_eq!(back, c);
}

// ---- property-based round trips ---------------------------------------------------

/// Variant names follow the spec's bit-code names.
#[allow(clippy::upper_case_acronyms)]
#[derive(Debug, Clone)]
enum Val {
    B(bool),
    BB(u8),
    B3(u8),
    BS(i16),
    BL(i32),
    BLL(u64),
    BD(f64),
    DD(f64, f64),
    RC(u8),
    RS(i16),
    RL(i32),
    RD(f64),
    MC(i64),
    UMC(u64),
    MS(u32),
    H(u8, u64),
    T(String),
    TU(String),
    BT(f64),
    BE(Point3),
    OT(u16),
}

fn double() -> impl Strategy<Value = f64> {
    prop_oneof![
        Just(0.0),
        Just(1.0),
        Just(-0.0),
        any::<f64>(),
        (-1e6f64..1e6),
        any::<u64>().prop_map(f64::from_bits),
    ]
}

fn val() -> impl Strategy<Value = Val> {
    prop_oneof![
        any::<bool>().prop_map(Val::B),
        (0u8..4).prop_map(Val::BB),
        prop::sample::select(vec![0u8, 2, 6, 7]).prop_map(Val::B3),
        any::<i16>().prop_map(Val::BS),
        any::<i32>().prop_map(Val::BL),
        (0u64..(1 << 56)).prop_map(Val::BLL),
        double().prop_map(Val::BD),
        (double(), double()).prop_map(|(a, b)| Val::DD(a, b)),
        any::<u8>().prop_map(Val::RC),
        any::<i16>().prop_map(Val::RS),
        any::<i32>().prop_map(Val::RL),
        double().prop_map(Val::RD),
        (-(1i64 << 62)..(1i64 << 62)).prop_map(Val::MC),
        any::<u64>().prop_map(Val::UMC),
        (0u32..(1 << 30)).prop_map(Val::MS),
        (
            prop::sample::select(vec![2u8, 3, 4, 5, 0xA, 0xC]),
            any::<u64>()
        )
            .prop_map(|(c, v)| Val::H(c, v)),
        "[ -~]{0,40}".prop_map(Val::T),
        "\\PC{0,40}".prop_map(Val::TU),
        double().prop_map(Val::BT),
        (double(), double(), double()).prop_map(|(x, y, z)| Val::BE(Point3::new(x, y, z))),
        prop_oneof![0u16..0x100, 0x1F0u16..0x2F0, any::<u16>()].prop_map(Val::OT),
    ]
}

fn same_f64(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits()
}

fn io_val(io: &mut impl BitIo, v: &mut Val) -> crate::Result<()> {
    match v {
        Val::B(x) => io.b(x),
        Val::BB(x) => io.bb(x),
        Val::B3(x) => io.b3(x),
        Val::BS(x) => io.bs(x),
        Val::BL(x) => io.bl(x),
        Val::BLL(x) => io.bll(x),
        Val::BD(x) => io.bd(x),
        Val::DD(x, d) => io.dd(x, *d),
        Val::RC(x) => io.rc(x),
        Val::RS(x) => io.rs(x),
        Val::RL(x) => io.rl(x),
        Val::RD(x) => io.rd(x),
        Val::MC(x) => io.mc(x),
        Val::UMC(x) => io.umc(x),
        Val::MS(x) => io.ms(x),
        Val::H(c, x) => {
            let mut h = HandleRef::new(*c, *x);
            io.handle(&mut h)?;
            (*c, *x) = (h.code, h.value);
            Ok(())
        }
        Val::T(x) => io.t(x),
        Val::TU(x) => io.tu(x),
        Val::BT(x) => io.bt(x),
        Val::BE(p) => io.be(p),
        Val::OT(x) => io.ot(x),
    }
}

/// A blank value of the same kind, for the decoder to fill in.
fn blank(v: &Val) -> Val {
    match v {
        Val::DD(_, d) => Val::DD(0.0, *d),
        Val::H(..) => Val::H(0, 0),
        Val::T(_) => Val::T(String::new()),
        Val::TU(_) => Val::TU(String::new()),
        Val::BE(_) => Val::BE(Point3::default()),
        other => other.clone(),
    }
}

fn eq(a: &Val, b: &Val) -> bool {
    use Val::*;
    match (a, b) {
        (BD(x), BD(y)) | (RD(x), RD(y)) | (BT(x), BT(y)) | (DD(x, _), DD(y, _)) => same_f64(*x, *y),
        (BE(p), BE(q)) => p.bits_eq(q),
        _ => format!("{a:?}") == format!("{b:?}"),
    }
}

proptest! {
    #[test]
    fn roundtrip_all_codes(
        offset in 0u32..8,
        vals in prop::collection::vec(val(), 1..40),
        version in prop::sample::select(Version::ALL.to_vec()),
    ) {
        let ctx = Ctx::new(version);
        let mut e = Encoder::new(ctx);
        e.data.bits(0, offset); // misalign the stream
        let mut written = vals.clone();
        for v in &mut written {
            io_val(&mut e, v).unwrap();
        }
        let total = e.data.bit_len();
        let data = e.data.into_bytes();

        let mut d = Decoder::new(BitReader::with_end(&data, total), ctx);
        d.data.set_position(offset as u64).unwrap();
        for v in &vals {
            let mut got = blank(v);
            io_val(&mut d, &mut got).unwrap();
            prop_assert!(eq(&got, v), "wrote {:?}, read {:?}", v, got);
        }
        prop_assert_eq!(d.data.remaining_bits(), 0);
    }

    /// `bits` and `rc` read what one bit at a time reads, at every offset,
    /// width and limit, including the last bytes where a whole word does not
    /// fit; past the limit they fail and do not move.
    #[test]
    fn bits_and_rc_match_one_bit_at_a_time(
        data in prop::collection::vec(any::<u8>(), 0..24),
        widths in prop::collection::vec(0u32..=64, 1..24),
        start in 0u64..16,
        cut in 0u64..8,
    ) {
        let end = (data.len() as u64 * 8).saturating_sub(cut);
        let one_by_one = |pos: u64, n: u32| -> Option<u64> {
            (pos + n as u64 <= end).then(|| {
                (pos..pos + n as u64).fold(0u64, |v, i| {
                    (v << 1) | ((data[(i / 8) as usize] >> (7 - i % 8)) & 1) as u64
                })
            })
        };
        let mut r = BitReader::with_end(&data, end);
        if r.set_position(start).is_err() {
            return Ok(());
        }
        for (k, &n) in widths.iter().enumerate() {
            let pos = r.position();
            // Every third read a byte, to cover `rc` at the same offsets.
            let (got, want) = if k % 3 == 2 {
                (r.rc().ok().map(u64::from), one_by_one(pos, 8))
            } else {
                (r.bits(n).ok(), one_by_one(pos, n))
            };
            prop_assert_eq!(got, want, "at bit {} of {}", pos, end);
            if got.is_none() {
                prop_assert_eq!(r.position(), pos);
            }
        }
    }

    /// `bits`, `rc`, `bytes` and `append` write what one bit at a time
    /// writes, at every offset and width.
    #[test]
    fn writer_matches_one_bit_at_a_time(
        items in prop::collection::vec((any::<u64>(), 0u32..=64, 0u8..4), 1..40),
        tail in prop::collection::vec(any::<u8>(), 0..6),
    ) {
        let mut fast = BitWriter::new();
        let mut slow = BitWriter::new();
        let one_by_one = |w: &mut BitWriter, v: u64, n: u32| {
            for i in (0..n).rev() {
                w.b((v >> i) & 1 == 1);
            }
        };
        for &(v, n, how) in &items {
            match how {
                0 | 1 => fast.bits(v, n),
                2 => fast.rc(v as u8),
                _ => fast.bytes(&v.to_le_bytes()[..(n as usize % 9)]),
            }
            match how {
                0 | 1 => one_by_one(&mut slow, v, n),
                2 => one_by_one(&mut slow, v & 0xff, 8),
                _ => {
                    for &b in &v.to_le_bytes()[..(n as usize % 9)] {
                        one_by_one(&mut slow, b as u64, 8);
                    }
                }
            }
        }
        let mut other = BitWriter::new();
        other.bytes(&tail);
        other.bits(5, 3);
        fast.append(&other);
        for &b in &tail {
            one_by_one(&mut slow, b as u64, 8);
        }
        one_by_one(&mut slow, 5, 3);
        prop_assert_eq!(fast.bit_len(), slow.bit_len());
        prop_assert_eq!(fast.as_bytes(), slow.as_bytes());
    }

    #[test]
    fn reader_never_panics(data in prop::collection::vec(any::<u8>(), 0..64)) {
        let mut r = BitReader::new(&data);
        for v in Version::ALL {
            let _ = r.bs(); let _ = r.bl(); let _ = r.bll(); let _ = r.bd(); let _ = r.mc();
            let _ = r.umc(); let _ = r.ms(); let _ = r.handle(); let _ = r.tu(); let _ = r.t_bytes();
            let _ = r.ot(v); let _ = r.be(v); let _ = r.dd(1.0);
        }
    }
}
