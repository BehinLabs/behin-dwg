//! The surface triangles a shaded build collects, before they are made into a
//! [`WorldScene`](super::WorldScene).
//!
//! Triangles are kept small ([`WorldTri`]): corners in `f32` relative to an
//! origin, no handles. What they lack is kept alongside, once per run of
//! triangles rather than once per triangle:
//! - [`TriRun`]: the handles of the triangles' entity and source object, and
//!   the origin their corners are relative to;
//! - [`EntityKey`]: per top-level entity, the count and the sum of the rounded
//!   corners (in `f64`, as captured), which tell a copy left on top of another.

use rayon::prelude::*;

use super::WorldTri;

/// `count` triangles in a row made from one object (`source`) of one
/// top-level entity (`top`), with corners relative to `origin`: how a capture
/// names and places its triangles, which carry neither handles nor an origin
/// of their own (12.5M of them are gigabytes, moved whole when the scene is
/// sorted).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct TriRun {
    pub top: u64,
    pub source: u64,
    pub origin: [f64; 3],
    pub count: usize,
}

/// Adds `count` triangles of `(top, source)`, relative to `origin`, after
/// those of `runs`.
pub(super) fn push_run(
    runs: &mut Vec<TriRun>,
    top: u64,
    source: u64,
    origin: [f64; 3],
    count: usize,
) {
    if count == 0 {
        return;
    }
    match runs.last_mut() {
        Some(r) if r.top == top && r.source == source && r.origin == origin => r.count += count,
        _ => runs.push(TriRun {
            top,
            source,
            origin,
            count,
        }),
    }
}

/// A top-level entity's triangles, as the copy check sees them: how many,
/// and the (wrapping) sum of their corners rounded to 1e-4.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct EntityKey {
    pub count: usize,
    pub sum: [i64; 3],
}

impl EntityKey {
    const EMPTY: EntityKey = EntityKey {
        count: 0,
        sum: [0; 3],
    };

    fn add(&mut self, o: EntityKey) {
        self.count += o.count;
        for k in 0..3 {
            self.sum[k] = self.sum[k].wrapping_add(o.sum[k]);
        }
    }
}

/// Adds `key` to entity `top`'s, after the keys of `keys` (one entry per
/// stretch of the entity's triangles, in the order they come).
fn push_key(keys: &mut Vec<(u64, EntityKey)>, top: u64, key: EntityKey) {
    match keys.last_mut() {
        Some((t, k)) if *t == top => k.add(key),
        _ => keys.push((top, key)),
    }
}

/// The keys of `keys` summed per entity, with the entities in the order their
/// first triangles come.
pub(super) fn keys_by_entity(
    keys: &[(u64, EntityKey)],
) -> (Vec<u64>, std::collections::HashMap<u64, EntityKey>) {
    let mut by = std::collections::HashMap::new();
    let mut order = Vec::new();
    for &(top, k) in keys {
        by.entry(top)
            .or_insert_with(|| {
                order.push(top);
                EntityKey::EMPTY
            })
            .add(k);
    }
    (order, by)
}

/// The triangles captured so far, and what names and places them.
pub(super) struct Capture {
    /// The triangles, in order, in chunks: a part's are taken whole, not
    /// copied (they are copied once, into the scene: see [`join_runs`]).
    chunks: Vec<Vec<WorldTri>>,
    /// Whether the last chunk is this capture's own, which it adds to (a
    /// part's could be large: growing it would copy it).
    own_last: bool,
    /// How many triangles the chunks hold.
    n: usize,
    /// Count every triangle, in order.
    pub runs: Vec<TriRun>,
    /// Per stretch of one top-level entity's triangles, in order.
    pub keys: Vec<(u64, EntityKey)>,
    /// What this capture's own triangles are relative to: the origin every
    /// part shares (see [`Capture::sharing`]), else the first finite corner
    /// it was given (a part's triangles keep their part's).
    origin: Option<[f64; 3]>,
    /// Whether `origin` was set up front for every part of the walk.
    shared: bool,
    /// The box of every corner given (drawing coordinates).
    pub lo: [f64; 3],
    pub hi: [f64; 3],
}

impl Default for Capture {
    fn default() -> Self {
        Capture {
            chunks: Vec::new(),
            own_last: false,
            n: 0,
            runs: Vec::new(),
            keys: Vec::new(),
            origin: None,
            shared: false,
            lo: [f64::INFINITY; 3],
            hi: [f64::NEG_INFINITY; 3],
        }
    }
}

/// A model whose corners are farther than this many times its size from a
/// shared origin loses precision to the origin rather than to its own size.
const FAR_FROM_ORIGIN: f64 = 64.0;

impl Capture {
    /// A capture whose every part keeps corners relative to `origin`: the
    /// same point gives the same `f32` corner in every part, so coincident
    /// faces of different parts stay coincident.
    pub fn sharing(origin: [f64; 3]) -> Capture {
        Capture {
            origin: Some(origin),
            shared: true,
            ..Default::default()
        }
    }

    /// An empty capture for a part of the same walk.
    pub fn fork(&self) -> Capture {
        match (self.shared, self.origin) {
            (true, Some(o)) => Capture::sharing(o),
            _ => Capture::default(),
        }
    }

    /// Whether a corner has been given (else the first one sets the origin).
    pub fn has_origin(&self) -> bool {
        self.origin.is_some()
    }

    /// An empty capture for the triangles that come next in this one, made
    /// apart: its corners are relative to this one's origin, as if pushed
    /// here (a part of a capture with no origin yet takes its own).
    pub fn part(&self) -> Capture {
        Capture {
            origin: self.origin,
            shared: self.shared,
            ..Default::default()
        }
    }

    /// Whether the corners are too far from a shared origin for `f32` to
    /// keep the model's detail (an origin from stale saved extents).
    pub fn far_from_origin(&self) -> bool {
        let Some(o) = self.origin.filter(|_| self.shared) else {
            return false;
        };
        if self.n == 0 {
            return false;
        }
        let size = (0..3)
            .map(|k| (self.hi[k] - self.lo[k]).powi(2))
            .sum::<f64>()
            .sqrt();
        let far = (0..3)
            .map(|k| (self.lo[k] - o[k]).abs().max((self.hi[k] - o[k]).abs()))
            .fold(0.0, f64::max);
        // Not finite (NaN included) counts as far.
        far.partial_cmp(&(FAR_FROM_ORIGIN * size.max(f64::MIN_POSITIVE)))
            .is_none_or(|o| o == std::cmp::Ordering::Greater)
    }

    /// What the scene's corners are made relative to: the shared origin
    /// (nothing to move), else the middle of the box.
    pub fn scene_origin(&self) -> [f64; 3] {
        match (self.shared, self.origin) {
            (true, Some(o)) => o,
            _ => self.centre(),
        }
    }

    pub fn len(&self) -> usize {
        self.n
    }

    /// The chunk this capture adds its triangles to.
    fn own_chunk(&mut self) -> &mut Vec<WorldTri> {
        if !self.own_last || self.chunks.is_empty() {
            self.chunks.push(Vec::new());
            self.own_last = true;
        }
        let last = self.chunks.len() - 1;
        &mut self.chunks[last]
    }

    /// The triangles, chunk by chunk, in order (taken: the capture keeps its
    /// runs and keys).
    pub fn take_chunks(&mut self) -> Vec<Vec<WorldTri>> {
        self.n = 0;
        self.own_last = false;
        std::mem::take(&mut self.chunks)
    }

    /// The triangles, in order.
    #[cfg(test)]
    pub fn tris(&self) -> Vec<WorldTri> {
        self.chunks.concat()
    }

    /// A triangle with corners `q` (drawing coordinates) of object `source`
    /// of top-level entity `top`. `tri` gives the rest; its corners are set
    /// here.
    pub fn push(&mut self, q: [[f64; 3]; 3], top: u64, source: u64, mut tri: WorldTri) {
        let o = *self.origin.get_or_insert_with(|| {
            q.iter()
                .copied()
                .find(|c| c.iter().all(|v| v.is_finite()))
                .unwrap_or([0.0; 3])
        });
        let mut key = EntityKey {
            count: 1,
            sum: [0; 3],
        };
        for c in &q {
            for k in 0..3 {
                key.sum[k] = key.sum[k].wrapping_add((c[k] * 1e4).round() as i64);
                self.lo[k] = self.lo[k].min(c[k]);
                self.hi[k] = self.hi[k].max(c[k]);
            }
        }
        tri.p = q.map(|c| std::array::from_fn(|k| (c[k] - o[k]) as f32));
        push_run(&mut self.runs, top, source, o, 1);
        push_key(&mut self.keys, top, key);
        self.own_chunk().push(tri);
        self.n += 1;
    }

    /// Takes `part`'s triangles after these (each keeps its own origin).
    pub fn append(&mut self, part: &mut Capture) {
        let n = std::mem::take(&mut part.n);
        if n < SMALL_PART {
            // A few triangles: copied, so the chunks stay few.
            let own = self.own_chunk();
            for c in &mut part.chunks {
                own.append(c);
            }
        } else {
            self.chunks
                .extend(part.chunks.drain(..).filter(|c| !c.is_empty()));
            self.own_last = false;
        }
        part.chunks.clear();
        part.own_last = false;
        self.n += n;
        for r in part.runs.drain(..) {
            push_run(&mut self.runs, r.top, r.source, r.origin, r.count);
        }
        for (top, k) in part.keys.drain(..) {
            push_key(&mut self.keys, top, k);
        }
        for k in 0..3 {
            self.lo[k] = self.lo[k].min(part.lo[k]);
            self.hi[k] = self.hi[k].max(part.hi[k]);
        }
    }

    /// Keeps the triangles `keep` says to, and the runs' counts in step. The
    /// entities' keys are left as captured: a copy's tiny triangles are left
    /// out like the original's.
    pub fn retain(&mut self, keep: impl Fn(&WorldTri) -> bool) {
        let runs = &self.runs;
        let mut kept = vec![0usize; runs.len()];
        let (mut r, mut left) = (0usize, runs.first().map_or(0, |x| x.count));
        // `retain` visits the items in order, once each; the chunks in order.
        let mut each = |t: &WorldTri| {
            while left == 0 && r + 1 < runs.len() {
                r += 1;
                left = runs[r].count;
            }
            left = left.saturating_sub(1);
            let k = keep(t);
            if k && let Some(n) = kept.get_mut(r) {
                *n += 1;
            }
            k
        };
        for c in &mut self.chunks {
            c.retain(&mut each);
        }
        self.chunks.retain(|c| !c.is_empty());
        self.own_last = false;
        self.n = self.chunks.iter().map(Vec::len).sum();
        let mut out = Vec::with_capacity(runs.len());
        for (run, n) in runs.iter().zip(kept) {
            push_run(&mut out, run.top, run.source, run.origin, n);
        }
        self.runs = out;
    }

    /// The middle of the box of every corner given (the origin of none).
    pub fn centre(&self) -> [f64; 3] {
        let c: [f64; 3] = std::array::from_fn(|k| (self.lo[k] + self.hi[k]) / 2.0);
        if c.iter().all(|v| v.is_finite()) {
            c
        } else {
            [0.0; 3]
        }
    }
}

/// A part with fewer triangles than this is copied into the capture it is
/// appended to, not kept as chunks of its own.
const SMALL_PART: usize = 4096;

/// A join is copied in this many batches of chunks: while one is copied,
/// it and the joined list are held, so a smaller batch holds less more.
const JOIN_BATCHES: usize = 32;

/// What one thread's stretch of a join gathered: handed to the join's list
/// when the stretch is done.
struct Stretch<'s, A> {
    acc: Option<A>,
    /// The chunk of the batch and the run (of all runs) last copied from.
    chunk: usize,
    run: usize,
    sink: &'s std::sync::Mutex<Vec<A>>,
}

impl<A> Drop for Stretch<'_, A> {
    fn drop(&mut self) {
        if let Some(a) = self.acc.take() {
            self.sink
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(a);
        }
    }
}

/// Joins `chunks` (in order; `runs` count their triangles) into one list.
/// Each triangle is given to `each` as it is copied, with the index of its
/// run, to change it and fold what is wanted of it into an `A` (one per
/// stretch a thread copies, from `init`; `merge` joins them in any order).
///
/// Copying is limited by the memory's speed, not the processor's: making
/// every triangle's changes as it is copied saves a pass over all of them.
/// Every thread copies, a batch of chunks at a time, and a batch is let go
/// once copied: the chunks and the joined list are not all held at once.
pub(super) fn join_runs<A: Send>(
    chunks: Vec<Vec<WorldTri>>,
    runs: &[TriRun],
    init: impl Fn() -> A + Sync + Send,
    each: impl Fn(&mut A, usize, &mut WorldTri) + Sync + Send,
    merge: impl Fn(A, A) -> A,
) -> (Vec<WorldTri>, A) {
    let total: usize = chunks.iter().map(Vec::len).sum();
    // Where each run ends, counted from the first triangle.
    let run_ends: Vec<usize> = runs
        .iter()
        .scan(0usize, |at, r| {
            *at += r.count;
            Some(*at)
        })
        .collect();
    assert!(
        run_ends.last().copied().unwrap_or(0) >= total,
        "the runs must count every triangle"
    );
    let sink = std::sync::Mutex::new(Vec::new());
    let mut out = Vec::with_capacity(total);
    let batch = total.div_ceil(JOIN_BATCHES).max(1);
    let mut chunks = chunks.into_iter().peekable();
    while chunks.peek().is_some() {
        let base = out.len();
        let (mut group, mut starts) = (Vec::new(), vec![0usize]);
        let mut n = 0;
        while n < batch
            && let Some(c) = chunks.next()
        {
            n += c.len();
            starts.push(n);
            group.push(c);
        }
        // A thread copies a stretch of indices in order: the chunk and the
        // run of an index are found once per stretch, then followed.
        out.par_extend((0..n).into_par_iter().map_init(
            || Stretch {
                acc: Some(init()),
                chunk: 0,
                run: 0,
                sink: &sink,
            },
            |s, i| {
                if i < starts[s.chunk] {
                    s.chunk = starts.partition_point(|&e| e <= i) - 1;
                }
                while starts[s.chunk + 1] <= i {
                    s.chunk += 1;
                }
                let at = base + i;
                if s.run > 0 && at < run_ends[s.run - 1] {
                    s.run = run_ends.partition_point(|&e| e <= at);
                }
                while run_ends[s.run] <= at {
                    s.run += 1;
                }
                let mut t = group[s.chunk][i - starts[s.chunk]].clone();
                if let Some(a) = s.acc.as_mut() {
                    each(a, s.run, &mut t);
                }
                t
            },
        ));
    }
    let acc = sink
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .into_iter()
        .fold(init(), &merge);
    (out, acc)
}

/// The squared length of the longest edge of a triangle of corners relative
/// to one origin.
pub(super) fn max_edge2_rel(p: &[[f32; 3]; 3]) -> f64 {
    (0..3)
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % 3]);
            (0..3)
                .map(|k| (f64::from(a[k]) - f64::from(b[k])).powi(2))
                .sum::<f64>()
        })
        .fold(0.0, f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tri() -> WorldTri {
        WorldTri {
            p: [[0.0; 3]; 3],
            // +Z, packed.
            vn: [[0, 0]; 3],
            argb: 0xFF00_0000,
            layer: 0,
            ent: [0, 0],
        }
    }

    /// Corners of a triangle at `x` (exact in `f32` relative to any corner of
    /// these).
    fn at(x: f64) -> [[f64; 3]; 3] {
        [[x, 0.0, 0.0], [x + 1.0, 0.0, 0.0], [x, 1.0, 0.0]]
    }

    fn run(top: u64, source: u64, origin: f64, count: usize) -> TriRun {
        TriRun {
            top,
            source,
            origin: [origin, 0.0, 0.0],
            count,
        }
    }

    /// The scene sorts and moves every triangle: its record carries no
    /// handles nor `f64` corners (the runs name and place them), and stays
    /// this small.
    #[test]
    fn a_world_triangle_is_64_bytes_one_cache_line() {
        assert_eq!(std::mem::size_of::<WorldTri>(), 64);
    }

    /// A triangle telling where it was captured: part `p`, number `i`.
    fn marked(p: usize, i: usize) -> WorldTri {
        WorldTri {
            p: [[p as f32, i as f32, 0.0]; 3],
            ..tri()
        }
    }

    /// Small parts (copied in) and big ones (taken as chunks), appended in
    /// any mix, keep every triangle in order; so does keeping some after.
    #[test]
    fn parts_small_and_big_append_in_order() {
        let sizes = [3, SMALL_PART + 1, 0, 1, SMALL_PART - 1, 2 * SMALL_PART, 5];
        let mut c = Capture::default();
        c.push(at(0.0), 1, 1, tri());
        let mut want = c.tris();
        assert_eq!(want[0].p[0], [0.0; 3], "the first corner is the origin");
        for (p, &n) in sizes.iter().enumerate() {
            let mut part = Capture::default();
            for i in 0..n {
                // Distinct corners (exact in `f32`), relative to the first.
                part.push(at((p * 100_000 + i + 1) as f64), 2, p as u64, tri());
            }
            want.extend(part.tris());
            c.append(&mut part);
            assert_eq!((part.len(), part.tris().len()), (0, 0));
            // The capture's own triangles go after the part's.
            c.push(at((900_000 + p) as f64), 3, p as u64, tri());
            want.extend(c.tris().last().cloned());
        }
        assert_eq!(c.tris(), want);
        assert_eq!(c.len(), want.len());
        let keep = |t: &WorldTri| t.p[0][0] as usize % 3 != 1;
        assert!(want.iter().any(|t| !keep(t)) && want.iter().any(keep));
        c.retain(keep);
        want.retain(keep);
        assert_eq!(c.tris(), want);
        assert_eq!(c.len(), want.len());
        assert_eq!(c.runs.iter().map(|r| r.count).sum::<usize>(), want.len());
    }

    /// Joined in parallel batches, the triangles come out in order, each
    /// changed with its own run, and what is folded of them is all of them:
    /// chunks of every size (empty ones too), across runs' ends.
    #[test]
    fn a_join_names_each_triangle_after_its_run() {
        for sizes in [
            vec![0usize],
            vec![3, 0, 5],
            vec![70_000, 0, 1, 20_000, 0, 17, 130_005],
            vec![1; 3000],
        ] {
            let chunks: Vec<Vec<WorldTri>> = sizes
                .iter()
                .enumerate()
                .map(|(p, &n)| (0..n).map(|i| marked(p, i)).collect())
                .collect();
            let total: usize = sizes.iter().sum();
            // Runs of 1, 2, 3, ... triangles, the last cut to fit.
            let mut runs = Vec::new();
            let (mut at, mut len) = (0, 1);
            while at < total {
                let n = len.min(total - at);
                runs.push(TriRun {
                    top: runs.len() as u64,
                    source: 0,
                    origin: [0.0; 3],
                    count: n,
                });
                (at, len) = (at + n, len + 1);
            }
            let want: Vec<WorldTri> = chunks
                .concat()
                .into_iter()
                .zip(
                    runs.iter()
                        .enumerate()
                        .flat_map(|(r, x)| std::iter::repeat_n(r, x.count)),
                )
                .map(|(mut t, r)| {
                    t.ent = [r as u32, 7];
                    t
                })
                .collect();
            let (out, (count, sum)) = join_runs(
                chunks,
                &runs,
                || (0usize, 0usize),
                |a, r, t| {
                    t.ent = [r as u32, 7];
                    a.0 += 1;
                    a.1 += r;
                },
                |x, y| (x.0 + y.0, x.1 + y.1),
            );
            assert_eq!(out, want, "{} chunks", sizes.len());
            assert_eq!(count, total);
            assert_eq!(sum, want.iter().map(|t| t.ent[0] as usize).sum::<usize>());
        }
    }

    #[test]
    fn runs_of_the_same_entity_source_and_origin_join_and_empty_ones_are_left_out() {
        let o = [0.0; 3];
        let mut runs = Vec::new();
        push_run(&mut runs, 1, 1, o, 2);
        push_run(&mut runs, 1, 1, o, 1);
        push_run(&mut runs, 1, 2, o, 0);
        push_run(&mut runs, 1, 2, o, 1);
        push_run(&mut runs, 3, 3, o, 4);
        // Another part's origin: a run of its own.
        push_run(&mut runs, 3, 3, [5.0, 0.0, 0.0], 1);
        let want = [
            run(1, 1, 0.0, 3),
            run(1, 2, 0.0, 1),
            run(3, 3, 0.0, 4),
            run(3, 3, 5.0, 1),
        ];
        assert_eq!(runs, want);
    }

    /// Corners are kept relative to the first one given; a part appended
    /// keeps its own origin, so every triangle comes back where it was.
    #[test]
    fn corners_are_relative_to_their_own_part() {
        let mut a = Capture::default();
        a.push(at(1.0e6), 7, 7, tri());
        a.push(at(1.0e6 + 3.0), 7, 7, tri());
        let mut b = Capture::default();
        b.push(at(-2.0), 8, 9, tri());
        a.append(&mut b);
        assert!(b.tris().is_empty() && b.runs.is_empty() && b.keys.is_empty());
        assert_eq!(a.runs, [run(7, 7, 1.0e6, 2), run(8, 9, -2.0, 1)]);
        assert_eq!(a.tris()[1].p[0], [3.0, 0.0, 0.0]);
        assert_eq!(a.tris()[2].p[1], [1.0, 0.0, 0.0]);
        assert_eq!((a.lo, a.hi), ([-2.0, 0.0, 0.0], [1.0e6 + 4.0, 1.0, 0.0]));
        assert_eq!(a.centre(), [(1.0e6 + 2.0) / 2.0, 0.5, 0.0]);
    }

    /// A shared origin is every part's, and the scene's: nothing is moved.
    #[test]
    fn a_shared_origin_is_every_parts() {
        let o = [100.0, 0.0, 0.0];
        let mut a = Capture::sharing(o);
        a.push(at(101.0), 1, 1, tri());
        let mut b = a.fork();
        b.push(at(99.0), 2, 2, tri());
        assert_eq!(b.tris()[0].p[0], [-1.0, 0.0, 0.0]);
        a.append(&mut b);
        assert!(a.runs.iter().all(|r| r.origin == o));
        assert_eq!(a.scene_origin(), o);
        assert!(!a.far_from_origin());
        // A part of a walk without one picks its own.
        let mut c = Capture::default().fork();
        c.push(at(7.0), 1, 1, tri());
        assert_eq!(c.runs[0].origin, [7.0, 0.0, 0.0]);
        assert_eq!(c.scene_origin(), c.centre());
    }

    /// Saved extents far from what is drawn are not kept as the origin.
    #[test]
    fn a_shared_origin_far_from_the_model_is_told() {
        let mut c = Capture::sharing([0.0; 3]);
        c.push(at(5.0e6), 1, 1, tri());
        assert!(c.far_from_origin());
        let mut c = Capture::sharing([5.0e6, 0.0, 0.0]);
        c.push(at(5.0e6 + 10.0), 1, 1, tri());
        assert!(!c.far_from_origin());
        assert!(
            !Capture::sharing([1.0e9; 3]).far_from_origin(),
            "nothing captured"
        );
    }

    /// A first corner that is not finite does not become the origin.
    #[test]
    fn the_origin_is_a_finite_corner() {
        let mut c = Capture::default();
        c.push(
            [[f64::NAN, 0.0, 0.0], [4.0, 5.0, 6.0], [4.0, 6.0, 6.0]],
            1,
            1,
            tri(),
        );
        assert_eq!(c.runs[0].origin, [4.0, 5.0, 6.0]);
        assert_eq!(c.tris()[0].p[2], [0.0, 1.0, 0.0]);
        assert_eq!(Capture::default().centre(), [0.0; 3]);
    }

    /// The copy check's keys are summed per entity from the `f64` corners,
    /// whatever part the triangles came in.
    #[test]
    fn keys_sum_per_entity_across_parts() {
        let mut a = Capture::default();
        a.push(at(0.5), 1, 1, tri());
        let mut b = Capture::default();
        b.push(at(0.5), 1, 2, tri());
        b.push(at(2.0), 2, 2, tri());
        a.append(&mut b);
        a.push(at(0.5), 1, 1, tri());
        assert_eq!(a.keys.len(), 3);
        let (order, by) = keys_by_entity(&a.keys);
        assert_eq!(order, [1, 2]);
        let one = (0.5f64 * 3.0 + 1.0) * 1e4;
        assert_eq!(
            by[&1],
            EntityKey {
                count: 3,
                sum: [3 * one as i64, 3 * 10_000, 0]
            }
        );
        assert_eq!(by[&2].count, 1);
    }

    /// Leaving triangles out (the tiny ones of a big model) keeps each kept
    /// one named as before: runs shrink, empty ones go and their neighbours
    /// join.
    #[test]
    fn leaving_triangles_out_keeps_the_runs_in_step() {
        // (top, source) per triangle; the triangle at x = i.
        let names = [
            (1, 1),
            (1, 1),
            (2, 2),
            (2, 2),
            (1, 1),
            (3, 4),
            (3, 4),
            (3, 5),
        ];
        let mut c = Capture::default();
        for (i, &(top, source)) in names.iter().enumerate() {
            c.push(at(i as f64), top, source, tri());
        }
        let keys = c.keys.clone();
        // Every triangle of entity 2 and the first of 3/4 are left out.
        let gone = [2.0, 3.0, 5.0];
        c.retain(|t| !gone.contains(&f64::from(t.p[0][0])));
        let xs: Vec<f32> = c.tris().iter().map(|t| t.p[0][0]).collect();
        assert_eq!(xs, [0.0, 1.0, 4.0, 6.0, 7.0]);
        assert_eq!(
            c.runs,
            [run(1, 1, 0.0, 3), run(3, 4, 0.0, 1), run(3, 5, 0.0, 1)]
        );
        assert_eq!(c.keys, keys);
        // Nothing kept: no runs.
        c.retain(|_| false);
        assert!(c.tris().is_empty() && c.runs.is_empty());
    }

    #[test]
    fn the_longest_edge_is_measured_in_f64() {
        let p = [[0.0, 0.0, 0.0], [3.0, 4.0, 0.0], [0.0, 1.0, 0.0]];
        assert_eq!(max_edge2_rel(&p), 25.0);
    }
}
