//! Adler-32-like page checksums (§4.2 and §5.4.1).

const MOD: u32 = 0xFFF1;
/// Largest run of bytes that cannot overflow the 32-bit sums before reduction.
const CHUNK: usize = 0x15B0;

/// §4.2: R2004-family section page checksum. With `seed == 1` this is exactly Adler-32.
pub fn page_checksum(seed: u32, data: &[u8]) -> u32 {
    let mut sum1 = seed & 0xFFFF;
    let mut sum2 = seed >> 16;
    for chunk in data.chunks(CHUNK) {
        for &b in chunk {
            sum1 += b as u32;
            sum2 += sum1;
        }
        sum1 %= MOD;
        sum2 %= MOD;
    }
    (sum2 << 16) | (sum1 & 0xFFFF)
}

/// §5.4.1: R2007 data page checksum. The seed is scrambled with the length, and
/// bytes are visited in a shuffled order within each 8-byte group.
pub fn page_checksum_r21(seed: u64, data: &[u8]) -> u32 {
    let seed = seed
        .wrapping_add(data.len() as u64)
        .wrapping_mul(0x343FD)
        .wrapping_add(0x269EC3);
    let mut sum1 = (seed & 0xFFFF) as u32;
    let mut sum2 = ((seed >> 16) & 0xFFFF) as u32;
    let add = |b: u8, s1: &mut u32, s2: &mut u32| {
        *s1 += b as u32;
        *s2 += *s1;
    };
    for big in data.chunks(CHUNK) {
        let mut groups = big.chunks_exact(8);
        for g in &mut groups {
            for i in [6, 7, 4, 5, 2, 3, 0, 1] {
                add(g[i], &mut sum1, &mut sum2);
            }
        }
        let r = groups.remainder();
        let order: &[usize] = match r.len() {
            0 => &[],
            1 => &[0],
            2 => &[0, 1],
            3 => &[0, 1, 2],
            4 => &[2, 3, 0, 1],
            5 => &[2, 3, 0, 1, 4],
            6 => &[2, 3, 0, 1, 4, 5],
            _ => &[2, 3, 0, 1, 4, 5, 6],
        };
        for &i in order {
            add(r[i], &mut sum1, &mut sum2);
        }
        sum1 %= MOD;
        sum2 %= MOD;
    }
    (sum2 << 16) | (sum1 & 0xFFFF)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_checksum_is_adler32_with_seed_1() {
        assert_eq!(page_checksum(1, b"Wikipedia"), 0x11E6_0398);
        // Long input exercises the chunked reduction.
        let data: Vec<u8> = (0..100_000u32).map(|i| (i * 7) as u8).collect();
        let (mut a, mut b) = (1u64, 0u64);
        for &x in &data {
            a = (a + x as u64) % 65521;
            b = (b + a) % 65521;
        }
        assert_eq!(page_checksum(1, &data) as u64, (b << 16) | a);
        // Chaining with the previous result as seed equals one pass.
        let (x, y) = data.split_at(CHUNK * 3);
        assert_eq!(
            page_checksum(page_checksum(1, x), y),
            page_checksum(1, &data)
        );
    }

    #[test]
    fn r21_checksum_is_permuted_adler() {
        // Reference: plain Adler-style sums over the bytes in the spec's visiting order,
        // starting from the length-scrambled seed.
        let reference = |seed: u64, permuted: &[u8], len: usize| {
            let s = seed
                .wrapping_add(len as u64)
                .wrapping_mul(0x343FD)
                .wrapping_add(0x269EC3);
            page_checksum(((s >> 16 & 0xFFFF) << 16 | (s & 0xFFFF)) as u32, permuted)
        };
        assert_eq!(
            page_checksum_r21(9, b"0123456789abcdef"),
            reference(9, b"67452301efcdab89", 16)
        );
        assert_eq!(
            page_checksum_r21(9, b"01234567abcde"),
            reference(9, b"67452301cdabe", 13)
        );
        assert_eq!(page_checksum_r21(9, b"abc"), reference(9, b"abc", 3));
    }
}
