//! Table-driven CRCs. All tables are generated at compile time; tests check them
//! against the entries printed in the spec.

/// The spec calls this the "8-bit CRC" (it uses a 256-entry table) but it yields
/// 16 bits: it is CRC-16/ARC (reflected poly 0xA001) with a caller-chosen seed.
pub fn crc8(seed: u16, data: &[u8]) -> u16 {
    data.iter().fold(seed, |dx, &b| {
        (dx >> 8) ^ CRC16_TABLE[((dx ^ b as u16) & 0xFF) as usize]
    })
}

/// Standard reflected CRC-32 (poly 0xEDB88320). Chainable: pass the previous result as `seed`.
pub fn crc32(seed: u32, data: &[u8]) -> u32 {
    !data.iter().fold(!seed, |c, &b| {
        (c >> 8) ^ CRC32_TABLE[((c ^ b as u32) & 0xFF) as usize]
    })
}

/// §5.12.1: MSB-first CRC-64 (ECMA-182 polynomial), inverted at the end.
pub fn crc64_normal(seed: u64, data: &[u8]) -> u64 {
    !crc64_blocks(seed, data, |crc, b| {
        CRC64_NORMAL_TABLE[((b as u64 ^ (crc >> 56)) & 0xFF) as usize] ^ (crc << 8)
    })
}

/// §5.12.2: LSB-first CRC-64 (reflected 0xAD93D23594C935A9 "Jones" polynomial), not inverted.
pub fn crc64_mirrored(seed: u64, data: &[u8]) -> u64 {
    crc64_blocks(seed, data, |crc, b| {
        CRC64_MIRRORED_TABLE[((crc ^ b as u64) & 0xFF) as usize] ^ (crc >> 8)
    })
}

/// §5.12 seed initialisation, variant 1.
pub fn update_seed1(seed: u64, data_len: u32) -> u64 {
    let mut s = seed
        .wrapping_add(data_len as u64)
        .wrapping_mul(0x343FD)
        .wrapping_add(0x269EC3);
    s |= s.wrapping_mul(0x343FD << 32).wrapping_add(0x269EC3 << 32);
    !s
}

/// §5.12 seed initialisation, variant 2.
pub fn update_seed2(seed: u64, data_len: u32) -> u64 {
    let mut s = seed
        .wrapping_add(data_len as u64)
        .wrapping_mul(0x343FD)
        .wrapping_add(0x269EC3);
    s = s
        .wrapping_mul((1 << 32) + 0x343FD)
        .wrapping_add(data_len as u64 + 0x269EC3);
    !s
}

/// The spec processes bytes in a peculiar order: whole 8-byte blocks first, each as
/// bytes `[4..8]` then `[0..4]`, and each 4-byte block as `[2..4]` then `[0..2]`.
/// The trailing 1–7 bytes follow the table in §5.12.
fn crc64_blocks(mut crc: u64, data: &[u8], step: impl Fn(u64, u8) -> u64 + Copy) -> u64 {
    fn run(crc: u64, d: &[u8], step: impl Fn(u64, u8) -> u64 + Copy) -> u64 {
        match d.len() {
            0 => crc,
            1 => step(crc, d[0]),
            2 => step(step(crc, d[0]), d[1]),
            3 => step(run(crc, &d[..2], step), d[2]),
            4 => run(run(crc, &d[2..], step), &d[..2], step),
            5..=7 => run(run(crc, &d[..4], step), &d[4..], step),
            _ => run(run(crc, &d[4..8], step), &d[..4], step),
        }
    }
    let mut chunks = data.chunks_exact(8);
    for c in &mut chunks {
        crc = run(crc, c, step);
    }
    run(crc, chunks.remainder(), step)
}

static CRC16_TABLE: [u16; 256] = {
    let mut t = [0u16; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u16;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                (c >> 1) ^ 0xA001
            } else {
                c >> 1
            };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

static CRC32_TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                (c >> 1) ^ 0xEDB8_8320
            } else {
                c >> 1
            };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

static CRC64_NORMAL_TABLE: [u64; 256] = {
    let mut t = [0u64; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = (i as u64) << 56;
        let mut k = 0;
        while k < 8 {
            c = if c >> 63 != 0 {
                (c << 1) ^ 0x42F0_E1EB_A9EA_3693
            } else {
                c << 1
            };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

static CRC64_MIRRORED_TABLE: [u64; 256] = {
    let mut t = [0u64; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u64;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                (c >> 1) ^ 0x95AC_9329_AC4B_C9B5
            } else {
                c >> 1
            };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_match_spec() {
        // First/last rows as printed in §2.14.1, §2.14.2 and §5.12.
        assert_eq!(
            &CRC16_TABLE[..8],
            &[
                0x0000, 0xC0C1, 0xC181, 0x0140, 0xC301, 0x03C0, 0x0280, 0xC241
            ]
        );
        assert_eq!(
            &CRC16_TABLE[248..],
            &[
                0x8201, 0x42C0, 0x4380, 0x8341, 0x4100, 0x81C1, 0x8081, 0x4040
            ]
        );
        assert_eq!(
            &CRC32_TABLE[..4],
            &[0x00000000, 0x77073096, 0xee0e612c, 0x990951ba]
        );
        assert_eq!(
            &CRC32_TABLE[252..],
            &[0xb40bbe37, 0xc30c8ea1, 0x5a05df1b, 0x2d02ef8d]
        );
        assert_eq!(
            &CRC64_NORMAL_TABLE[..4],
            &[
                0x0000000000000000,
                0x42f0e1eba9ea3693,
                0x85e1c3d753d46d26,
                0xc711223cfa3e5bb5
            ]
        );
        assert_eq!(
            &CRC64_NORMAL_TABLE[254..],
            &[0xd80c07cd676f8394, 0x9afce626ce85b507]
        );
        assert_eq!(
            &CRC64_MIRRORED_TABLE[..4],
            &[
                0x0000000000000000,
                0x7ad870c830358979,
                0xf5b0e190606b12f2,
                0x8f689158505e9b8b
            ]
        );
        assert_eq!(
            &CRC64_MIRRORED_TABLE[252..],
            &[
                0xa6df411fbfb21ca3,
                0xdc0731d78f8795da,
                0x536fa08fdfd90e51,
                0x29b7d047efec8728
            ]
        );
    }

    #[test]
    fn standard_check_values() {
        assert_eq!(crc8(0, b"123456789"), 0xBB3D); // CRC-16/ARC check value
        assert_eq!(crc32(0, b"123456789"), 0xCBF4_3926);
        // Chaining.
        assert_eq!(crc32(crc32(0, b"1234"), b"56789"), 0xCBF4_3926);
        assert_eq!(crc8(crc8(0, b"12345"), b"6789"), 0xBB3D);
    }

    #[test]
    fn crc64_block_order() {
        // For ≤ 2 bytes the order is natural, so compare with a plain fold.
        let plain = |seed: u64, d: &[u8]| {
            d.iter().fold(seed, |c, &b| {
                CRC64_MIRRORED_TABLE[((c ^ b as u64) & 0xFF) as usize] ^ (c >> 8)
            })
        };
        assert_eq!(crc64_mirrored(7, b"ab"), plain(7, b"ab"));
        // 4 bytes: [2..4] then [0..2].
        assert_eq!(crc64_mirrored(7, b"abcd"), plain(7, b"cdab"));
        // 8 bytes: [6,7,4,5,2,3,0,1].
        assert_eq!(crc64_mirrored(7, b"01234567"), plain(7, b"67452301"));
        // 7 bytes: 4[0] then 3[4] → [2,3,0,1,4,5,6].
        assert_eq!(crc64_mirrored(7, b"0123456"), plain(7, b"2301456"));
        // Normal CRC: same order, inverted result.
        assert_ne!(crc64_normal(0, b"x"), crc64_normal(0, b"y"));
    }
}
