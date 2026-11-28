//! §5.11 CRC random encoding (R2007): a pseudo-random table used to hide seed
//! values in 64-bit words and to fill padding.

/// Generator of the R2007 CRC random-encoding table and padding words (§5.11).
pub struct RandomEncoder {
    table: [u32; 0x270],
    padding: [u32; 0x80],
    index: usize,
    padding_at: usize,
}

impl RandomEncoder {
    /// Builds the table from a 64-bit seed (low word seeds `table[0]`, high word `table[1]`) and precomputes the 0x80 padding words.
    pub fn new(seed: u64) -> Self {
        let mut table = [0u32; 0x270];
        table[0] = (seed as u32).wrapping_mul(0x343FD).wrapping_add(0x269EC3);
        table[1] = ((seed >> 32) as u32)
            .wrapping_mul(0x343FD)
            .wrapping_add(0x269EC3);
        let mut value = table[1];
        for (i, t) in table.iter_mut().enumerate().skip(2) {
            value = ((value >> 0x1E) ^ value)
                .wrapping_mul(0x6C07_8965)
                .wrapping_add(i as u32);
            *t = value;
        }
        let mut e = RandomEncoder {
            table,
            padding: [0; 0x80],
            index: 0,
            padding_at: 0,
        };
        for i in 0..0x80 {
            e.wrap();
            e.padding[i] = e.table[e.index];
            e.index += 1;
        }
        e
    }

    fn wrap(&mut self) {
        if self.index >= 0x270 {
            self.index = 0;
        }
    }

    /// Next 64-bit word of the sequence: two consecutive table words, low word first.
    pub fn next_u64(&mut self) -> u64 {
        self.index += 2;
        self.wrap();
        let lo = self.table[self.index] as u64;
        let hi = self.table[(self.index + 1) % 0x270] as u64;
        lo | (hi << 32)
    }

    /// Hide the low 10 bits of `value` in a random 64-bit word.
    pub fn encode(&mut self, value: u32) -> u64 {
        let random = self.next_u64();
        let mut lo = (random as u32) & 0xDF7D_F7DF;
        let mut hi = ((random >> 32) as u32) & 0xF7DF_7DF7;
        for (bit, set) in [
            (0x200, 0x20),
            (0x100, 0x800),
            (0x80, 0x20000),
            (0x40, 0x80_0000),
            (0x20, 0x2000_0000),
        ] {
            if value & bit != 0 {
                lo |= set;
            }
        }
        for (bit, set) in [
            (0x10, 0x08),
            (0x8, 0x200),
            (0x4, 0x8000),
            (0x2, 0x20_0000),
            (0x1, 0x800_0000),
        ] {
            if value & bit != 0 {
                hi |= set;
            }
        }
        lo as u64 | ((hi as u64) << 32)
    }

    /// Recover the 10 bits hidden by [`RandomEncoder::encode`].
    pub fn decode(value: u64) -> u32 {
        let hi = (value >> 32) as u32;
        let lo = value as u32;
        let mut r = 0;
        for (mask, bit) in [
            (0x800_0000, 0x01),
            (0x20_0000, 0x02),
            (0x8000, 0x04),
            (0x200, 0x08),
            (0x8, 0x10),
        ] {
            if hi & mask != 0 {
                r |= bit;
            }
        }
        for (mask, bit) in [
            (0x2000_0000, 0x20),
            (0x80_0000, 0x40),
            (0x2_0000, 0x80),
            (0x800, 0x100),
            (0x20, 0x200),
        ] {
            if lo & mask != 0 {
                r |= bit;
            }
        }
        r
    }

    /// `n` padding bytes from the padding table (little-endian words, cycling).
    pub fn padding(&mut self, n: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(n);
        while out.len() < n {
            let word = self.padding[(self.padding_at / 4) % 0x80].to_le_bytes();
            out.push(word[self.padding_at % 4]);
            self.padding_at += 1;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_decode() {
        let mut e = RandomEncoder::new(0x24CC_9552_ADDD_CBDB);
        for v in [0u32, 1, 0x155, 0x3FF] {
            assert_eq!(RandomEncoder::decode(e.encode(v)), v);
        }
    }
}
