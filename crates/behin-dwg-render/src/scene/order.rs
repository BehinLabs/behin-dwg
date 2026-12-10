//! Puts a scene's items in key order in place.
//!
//! The triangles of a large model take gigabytes, so a gathered copy would
//! double the memory at its peak. They are sorted in place instead, by
//! `(key, index)`, the order a stable sort by key gives. One serial pass
//! deals them into buckets by the top bits of their keys (American flag
//! sort: each pass writes to a few hundred places that move forward, not to
//! random ones). The buckets are then sorted in parallel, by the next bits
//! the same way, down to slices small enough to sort whole.

use rayon::prelude::*;

/// Bits of the key each pass deals by.
const DIGIT: u32 = 8;

/// Buckets of a pass.
const BUCKETS: usize = 1 << DIGIT;

/// Items below which a slice is sorted whole and not dealt again (a few
/// hundred kilobytes of triangles: they stay in cache).
const LEAF: usize = 1 << 13;

/// Sorts `v` by `keys` (`keys[i]` is `v[i]`'s), ties in their order in `v`:
/// the order of a stable sort by key, in place. Uses 8 bytes per item for
/// the keys and their indices.
pub(super) fn sort_by_key<T: Send>(v: &mut [T], keys: &[u32]) {
    assert_eq!(v.len(), keys.len(), "one key per item");
    assert!(
        u32::try_from(v.len()).is_ok(),
        "{} items: an index must fit 32 bits",
        v.len()
    );
    let mut ord: Vec<(u32, u32)> = keys
        .par_iter()
        .enumerate()
        .map(|(i, &k)| (k, i as u32))
        .collect();
    sort_in_place(v, &mut ord, 32 - DIGIT);
}

/// Sorts `v` (with `ord`, its keys and first indices) by `ord`, dealing by
/// the bits of the key from `shift` up.
fn sort_in_place<T: Send>(v: &mut [T], ord: &mut [(u32, u32)], shift: u32) {
    if v.len() <= LEAF {
        sort_leaf(v, ord);
        return;
    }
    let digit = |k: u32| ((k >> shift) as usize) & (BUCKETS - 1);
    let mut ends = [0usize; BUCKETS];
    for &(k, _) in ord.iter() {
        ends[digit(k)] += 1;
    }
    let mut next = [0usize; BUCKETS];
    let mut at = 0;
    for b in 0..BUCKETS {
        next[b] = at;
        at += ends[b];
        ends[b] = at;
    }
    let starts = next;
    // Each swap puts the item at `i` in the next free place of its bucket.
    for b in 0..BUCKETS {
        while next[b] < ends[b] {
            let i = next[b];
            let d = digit(ord[i].0);
            if d != b {
                let j = next[d];
                v.swap(i, j);
                ord.swap(i, j);
            }
            next[d] += 1;
        }
    }
    let mut parts = Vec::with_capacity(BUCKETS);
    let (mut v, mut ord) = (v, ord);
    for b in 0..BUCKETS {
        let len = ends[b] - starts[b];
        let (vb, vr) = v.split_at_mut(len);
        let (ob, or) = ord.split_at_mut(len);
        if len > 0 {
            parts.push((vb, ob));
        }
        (v, ord) = (vr, or);
    }
    parts.into_par_iter().for_each(|(vb, ob)| {
        // Every key of a bucket has the same bits from `shift` up.
        match shift.checked_sub(DIGIT) {
            Some(lower) => sort_in_place(vb, ob, lower),
            None => sort_leaf(vb, ob),
        }
    });
}

/// Sorts a small slice whole: its `(key, index)` pairs, then the items to
/// match.
fn sort_leaf<T>(v: &mut [T], ord: &mut [(u32, u32)]) {
    let mut by: Vec<(u32, u32, u32)> = ord
        .iter()
        .enumerate()
        .map(|(at, &(k, i))| (k, i, at as u32))
        .collect();
    by.sort_unstable();
    let order: Vec<(u32, u32)> = by.iter().map(|&(_, _, at)| (0, at)).collect();
    permute(v, &order);
    for (o, &(k, i, _)) in ord.iter_mut().zip(&by) {
        *o = (k, i);
    }
}

/// Puts `v[order[k].1]` at `k`, in place, following each cycle of the
/// permutation.
pub(super) fn permute<T>(v: &mut [T], order: &[(u32, u32)]) {
    let mut done = vec![false; v.len()];
    for start in 0..v.len() {
        let mut j = start;
        while !done[j] {
            done[j] = true;
            let s = order[j].1 as usize;
            if s == start {
                break;
            }
            v.swap(j, s);
            j = s;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A shuffled `0..n` (xorshift: the same every run).
    fn shuffled(n: usize, mut seed: u64) -> Vec<u32> {
        let mut v: Vec<u32> = (0..n as u32).collect();
        for i in (1..n).rev() {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            v.swap(i, (seed % (i as u64 + 1)) as usize);
        }
        v
    }

    /// What `permute` must give: the gathered copy.
    fn gathered(v: &[u64], order: &[(u32, u32)]) -> Vec<u64> {
        order.iter().map(|&(_, s)| v[s as usize]).collect()
    }

    /// What `sort_by_key` must give: a stable sort's order.
    fn stably_sorted(v: &[u64], keys: &[u32]) -> Vec<u64> {
        let mut order: Vec<(u32, u32)> = keys
            .iter()
            .enumerate()
            .map(|(i, &k)| (k, i as u32))
            .collect();
        order.sort_unstable();
        gathered(v, &order)
    }

    /// Keys with long runs of ties, as the triangles of one small part have,
    /// and some at `u32::MAX` (the dropped triangles' key).
    fn morton_like(n: usize) -> Vec<u32> {
        (0..n)
            .map(|i| match i % 1013 {
                0..=5 => u32::MAX,
                _ => (((i / 97) as u32).wrapping_mul(2_654_435_761)) >> 2,
            })
            .collect()
    }

    #[test]
    fn permuting_gives_the_gathered_order() {
        for n in [0, 1, 2, 7, 1000, 100_003] {
            let src = shuffled(n, 0x9e37_79b9_7f4a_7c15 ^ n as u64);
            let order: Vec<(u32, u32)> = src
                .iter()
                .enumerate()
                .map(|(k, &s)| (k as u32, s))
                .collect();
            let v: Vec<u64> = (0..n as u64).map(|i| i * 31 + 7).collect();
            let mut w = v.clone();
            permute(&mut w, &order);
            assert_eq!(w, gathered(&v, &order), "n {n}");
        }
    }

    #[test]
    fn identity_and_reversal_are_put_in_place() {
        let n = 50_000usize;
        let v: Vec<u64> = (0..n as u64).collect();
        let same: Vec<(u32, u32)> = (0..n as u32).map(|i| (i, i)).collect();
        let back: Vec<(u32, u32)> = (0..n as u32).map(|i| (i, n as u32 - 1 - i)).collect();
        let mut w = v.clone();
        permute(&mut w, &same);
        assert_eq!(w, v);
        permute(&mut w, &back);
        assert_eq!(w, gathered(&v, &back));
    }

    #[test]
    fn sorting_by_key_is_a_stable_sort() {
        for n in [0, 1, 2, 7, LEAF, LEAF + 1, 100_003, 400_000] {
            let keys = morton_like(n);
            let v: Vec<u64> = (0..n as u64).map(|i| i * 31 + 7).collect();
            let mut w = v.clone();
            sort_by_key(&mut w, &keys);
            assert_eq!(w, stably_sorted(&v, &keys), "n {n}");
            let gone = keys.iter().filter(|&&k| k == u32::MAX).count();
            assert!(
                w[n - gone..]
                    .iter()
                    .all(|&x| keys[((x - 7) / 31) as usize] == u32::MAX)
            );
        }
    }

    #[test]
    fn keys_all_alike_keep_their_order() {
        // Every pass deals them into one bucket, down to the last bits.
        let n = 3 * LEAF + 5;
        let keys = vec![0x1234_5678; n];
        let v: Vec<u64> = (0..n as u64).collect();
        let mut w = v.clone();
        sort_by_key(&mut w, &keys);
        assert_eq!(w, v);
    }

    #[test]
    fn random_keys_of_every_width_sort_stably() {
        // Few distinct keys (many ties across buckets), and keys over all 32 bits.
        for (n, mask) in [
            (70_000usize, 0xFu32),
            (70_000, 0xFFFF_FFFF),
            (250_000, 0x3FFF_FFFF),
        ] {
            let mut seed = 0x2545_f491_4f6c_dd1du64 ^ n as u64 ^ u64::from(mask);
            let keys: Vec<u32> = (0..n)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    (seed >> 16) as u32 & mask
                })
                .collect();
            let v: Vec<u64> = (0..n as u64).map(|i| i ^ 0xABCD).collect();
            let mut w = v.clone();
            sort_by_key(&mut w, &keys);
            assert_eq!(w, stably_sorted(&v, &keys), "n {n} mask {mask:#x}");
        }
    }
}
