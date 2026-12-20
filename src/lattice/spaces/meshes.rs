//! A mesh's faces glued along shared vertices, measured.
//!
//! A mesh is its vertices and its faces, each face three vertex indices. A
//! part of a mesh is a set of its faces, and two parts glue along the
//! vertices and edges they share. A reading keeps the mesh's law when the
//! reading of two parts glued is the join of their readings, so a part's
//! reading carries what the gluing needs: the vertices and edges it shares
//! with faces outside it.
//!
//! The readings here:
//! - [`OpenEdges`]: the edges an odd number of a part's faces use, joined by
//!   symmetric difference, so the whole mesh's reading is the edges of its
//!   holes. Each edge counts modulo two, so the join is a group's.
//! - [`Pieces`]: the part's faces split into pieces joined through shared
//!   vertices, with the vertices each piece shares with faces outside the
//!   part; a join merges the pieces that meet at a vertex both parts use.
//! - [`Euler`]: vertices, edges and faces, each counted at the face that
//!   uses it first, so the counts of parts add, and the whole mesh's give its
//!   Euler characteristic. One pass over the faces reads which use is first.
//!
//! The parts timed are runs of [`RUN`] faces in the file's order, kept in a
//! [`Pyramid`]; a part's reading is as large as its boundary, which the
//! faces' order sets. Both orders are kept, the file's and the Morton order
//! of the faces' centroids, and a [`Route`] sends each part to the kept
//! readings or to its faces, whichever the costs measured on the mesh say
//! is faster.

use std::collections::HashMap;

use crate::lattice::{Monoid, Pyramid};

/// The faces a run of the pyramid holds.
const RUN: usize = 1024;

/// An edge as a key: its two vertices, the lower first, in one number.
fn edge(a: u32, b: u32) -> u64 {
    (u64::from(a.min(b)) << 32) | u64::from(a.max(b))
}

/// The edges an odd number of a part's faces use, as keys, ascending.
#[derive(Clone, Debug, PartialEq, Eq)]
struct OpenEdges(Vec<u64>);

impl OpenEdges {
    /// The open edges of `faces`.
    fn of(faces: &[[u32; 3]]) -> OpenEdges {
        let mut keys: Vec<u64> = faces.iter().flat_map(|&[a, b, c]| [edge(a, b), edge(b, c), edge(c, a)]).collect();
        keys.sort_unstable();
        let mut open = Vec::new();
        let mut at = 0;
        while at < keys.len() {
            let run = keys[at..].iter().take_while(|&&key| key == keys[at]).count();
            if !run.is_multiple_of(2) {
                open.push(keys[at]);
            }
            at += run;
        }
        OpenEdges(open)
    }
}

impl Monoid for OpenEdges {
    fn identity() -> Self {
        OpenEdges(Vec::new())
    }

    fn join(&self, later: &Self) -> Self {
        let (mut mine, mut theirs) = (self.0.iter().peekable(), later.0.iter().peekable());
        let mut out = Vec::with_capacity(self.0.len() + later.0.len());
        loop {
            match (mine.peek().copied(), theirs.peek().copied()) {
                (Some(a), Some(b)) if a == b => {
                    mine.next();
                    theirs.next();
                }
                (Some(a), Some(b)) if a < b => {
                    out.push(*a);
                    mine.next();
                }
                (Some(_a), Some(b)) => {
                    out.push(*b);
                    theirs.next();
                }
                (Some(a), None) => {
                    out.push(*a);
                    mine.next();
                }
                (None, Some(b)) => {
                    out.push(*b);
                    theirs.next();
                }
                (None, None) => break,
            }
        }
        OpenEdges(out)
    }
}

/// A vertex a run of faces shares with faces outside it: the vertex, the
/// piece of the run it is in, named by that piece's least such vertex, and
/// the first and the last face of the mesh that use it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shared {
    vertex: u32,
    piece: u32,
    first: u32,
    last: u32,
}

/// A run of faces as its pieces: the faces it holds, from `from` up to `to`;
/// how many of its pieces use no vertex any face outside the run uses; and
/// each vertex it shares with faces outside it, ascending.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Pieces {
    from: u32,
    to: u32,
    closed: u64,
    shared: Vec<Shared>,
}

/// The root of `label` among the labels `parent` joins, each label on the
/// way to it pointed at it.
fn root(parent: &mut HashMap<u32, u32>, label: u32) -> u32 {
    let mut top = label;
    while let Some(&up) = parent.get(&top)
        && up != top
    {
        top = up;
    }
    let mut at = label;
    while at != top {
        let up = parent[&at];
        parent.insert(at, top);
        at = up;
    }
    top
}

impl Pieces {
    /// Whether the run holds no face.
    fn is_empty(&self) -> bool {
        self.from > self.to
    }

    /// The pieces of faces `from` up to `to` of `faces`, where `uses` gives
    /// each vertex's first and last face.
    fn of(faces: &[[u32; 3]], uses: &[(u32, u32)], from: usize, to: usize) -> Pieces {
        let mut vertices: Vec<u32> = faces[from..to].iter().flatten().copied().collect();
        vertices.sort_unstable();
        vertices.dedup();
        let place = |vertex: u32| vertices.binary_search(&vertex).expect("a run's vertex is among its vertices");
        let mut parent: Vec<usize> = (0..vertices.len()).collect();
        let find = |parent: &mut Vec<usize>, mut at: usize| {
            while parent[at] != at {
                parent[at] = parent[parent[at]];
                at = parent[at];
            }
            at
        };
        for &[a, b, c] in &faces[from..to] {
            let (a, b, c) = (find(&mut parent, place(a)), find(&mut parent, place(b)), find(&mut parent, place(c)));
            parent[b] = a;
            let c = find(&mut parent, c);
            parent[c] = a;
        }
        let (mut named, mut shared, mut roots) = (HashMap::new(), Vec::new(), 0u64);
        for (at, &vertex) in vertices.iter().enumerate() {
            let top = find(&mut parent, at);
            if top == at {
                roots += 1;
            }
            let (first, last) = uses[vertex as usize];
            if (first as usize) < from || last as usize >= to {
                let piece = *named.entry(top).or_insert(vertex);
                shared.push(Shared { vertex, piece, first, last });
            }
        }
        Pieces { from: from as u32, to: to as u32, closed: roots - named.len() as u64, shared }
    }

    /// How many pieces the run's faces make as a mesh of their own.
    fn count(&self) -> u64 {
        let mut pieces: Vec<u32> = self.shared.iter().map(|shared| shared.piece).collect();
        pieces.sort_unstable();
        pieces.dedup();
        self.closed + pieces.len() as u64
    }

    /// The bytes the reading holds.
    fn size(&self) -> usize {
        size_of::<Pieces>() + self.shared.capacity() * size_of::<Shared>()
    }
}

impl Monoid for Pieces {
    fn identity() -> Self {
        Pieces { from: u32::MAX, to: 0, closed: 0, shared: Vec::new() }
    }

    fn join(&self, later: &Self) -> Self {
        if self.is_empty() {
            return later.clone();
        }
        if later.is_empty() {
            return self.clone();
        }
        assert_eq!(self.to, later.from, "runs join where one ends and the next starts");
        let (from, to) = (self.from, later.to);
        let mut parent: HashMap<u32, u32> = HashMap::new();
        for shared in self.shared.iter().chain(&later.shared) {
            parent.entry(shared.piece).or_insert(shared.piece);
        }
        // Every vertex either run shares, once, ascending; one both share
        // joins the two pieces it is in.
        let mut both: Vec<Shared> = Vec::with_capacity(self.shared.len() + later.shared.len());
        let (mut i, mut j) = (0, 0);
        while i < self.shared.len() || j < later.shared.len() {
            match (self.shared.get(i), later.shared.get(j)) {
                (Some(a), Some(b)) if a.vertex == b.vertex => {
                    let (ra, rb) = (root(&mut parent, a.piece), root(&mut parent, b.piece));
                    parent.insert(rb, ra);
                    both.push(*a);
                    i += 1;
                    j += 1;
                }
                (Some(a), Some(b)) if a.vertex < b.vertex => {
                    both.push(*a);
                    i += 1;
                }
                (Some(_a), Some(b)) => {
                    both.push(*b);
                    j += 1;
                }
                (Some(a), None) => {
                    both.push(*a);
                    i += 1;
                }
                (None, Some(b)) => {
                    both.push(*b);
                    j += 1;
                }
                (None, None) => break,
            }
        }
        let mut named: HashMap<u32, u32> = HashMap::new();
        let mut shared = Vec::new();
        for entry in both {
            if entry.first < from || entry.last >= to {
                let top = root(&mut parent, entry.piece);
                let piece = *named.entry(top).or_insert(entry.vertex);
                shared.push(Shared { piece, ..entry });
            }
        }
        let labels: Vec<u32> = parent.keys().copied().collect();
        let mut tops: Vec<u32> = labels.into_iter().map(|label| root(&mut parent, label)).collect();
        tops.sort_unstable();
        tops.dedup();
        let closed_now = tops.iter().filter(|top| !named.contains_key(top)).count() as u64;
        Pieces { from, to, closed: self.closed + later.closed + closed_now, shared }
    }
}

/// Vertices, edges and faces, each counted at the face that uses it first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Euler {
    vertices: u64,
    edges: u64,
    faces: u64,
}

impl Euler {
    /// The Euler characteristic of what the counts cover.
    fn characteristic(&self) -> i64 {
        self.vertices as i64 - self.edges as i64 + self.faces as i64
    }
}

impl Monoid for Euler {
    fn identity() -> Self {
        Euler { vertices: 0, edges: 0, faces: 0 }
    }

    fn join(&self, later: &Self) -> Self {
        Euler { vertices: self.vertices + later.vertices, edges: self.edges + later.edges, faces: self.faces + later.faces }
    }
}

/// Each vertex's first and last face, `(u32::MAX, 0)` for one no face uses.
fn uses_of(faces: &[[u32; 3]], vertices: usize) -> Vec<(u32, u32)> {
    let mut uses = vec![(u32::MAX, 0); vertices];
    for (at, face) in faces.iter().enumerate() {
        for &vertex in face {
            let held = &mut uses[vertex as usize];
            held.0 = held.0.min(at as u32);
            held.1 = held.1.max(at as u32);
        }
    }
    uses
}

/// For each face, which of its vertices (the low three bits) and of its
/// edges (the next three) it is the first face to use.
fn firsts_of(faces: &[[u32; 3]], uses: &[(u32, u32)]) -> Vec<u8> {
    let mut firsts: Vec<u8> = faces
        .iter()
        .enumerate()
        .map(|(at, face)| face.iter().enumerate().filter(|&(_slot, &vertex)| uses[vertex as usize].0 as usize == at).fold(0u8, |bits, (slot, _vertex)| bits | (1 << slot)))
        .collect();
    let mut keys: Vec<(u64, u32, u8)> = faces.iter().enumerate().flat_map(|(at, &[a, b, c])| [(edge(a, b), at as u32, 0u8), (edge(b, c), at as u32, 1), (edge(c, a), at as u32, 2)]).collect();
    keys.sort_unstable();
    for (k, &(key, face, slot)) in keys.iter().enumerate() {
        if k == 0 || keys[k - 1].0 != key {
            firsts[face as usize] |= 1 << (3 + slot);
        }
    }
    firsts
}

/// The counts of faces `from` up to `to`, by `firsts`.
fn euler_of(firsts: &[u8], from: usize, to: usize) -> Euler {
    firsts[from..to].iter().fold(Euler::identity(), |counts, &bits| Euler {
        vertices: counts.vertices + u64::from((bits & 7).count_ones()),
        edges: counts.edges + u64::from((bits >> 3).count_ones()),
        faces: counts.faces + 1,
    })
}

/// The pieces of a whole mesh's faces, read in one pass: faces joined
/// through shared vertices.
fn pieces_whole(faces: &[[u32; 3]], vertices: usize) -> u64 {
    let mut parent: Vec<u32> = (0..vertices as u32).collect();
    let find = |parent: &mut Vec<u32>, mut at: u32| {
        while parent[at as usize] != at {
            parent[at as usize] = parent[parent[at as usize] as usize];
            at = parent[at as usize];
        }
        at
    };
    let mut used = vec![false; vertices];
    for &[a, b, c] in faces {
        let (a, b, c) = (find(&mut parent, a), find(&mut parent, b), find(&mut parent, c));
        parent[b as usize] = a;
        let c = find(&mut parent, c);
        parent[c as usize] = a;
    }
    for &vertex in faces.iter().flatten() {
        used[vertex as usize] = true;
    }
    (0..vertices as u32).filter(|&vertex| used[vertex as usize] && find(&mut parent, vertex) == vertex).count() as u64
}

/// Spreads the low 21 bits of `value` three bits apart, for a Morton code.
fn spread(value: u64) -> u64 {
    let mut v = value & 0x1f_ffff;
    v = (v | (v << 32)) & 0x001f_0000_0000_ffff;
    v = (v | (v << 16)) & 0x001f_0000_ff00_00ff;
    v = (v | (v << 8)) & 0x100f_00f0_0f00_f00f;
    v = (v | (v << 4)) & 0x10c3_0c30_c30c_30c3;
    v = (v | (v << 2)) & 0x1249_2492_4924_9249;
    v
}

/// The faces of `faces` in the order their centroids take along a Morton
/// curve over the box that holds the mesh, 21 bits an axis, so faces near
/// each other in space are near each other in the order; faces whose
/// centroids share a code keep the order they had.
fn morton_order(faces: &[[u32; 3]], positions: &[[f32; 3]]) -> Vec<[u32; 3]> {
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for position in positions {
        for (axis, &value) in position.iter().enumerate() {
            lo[axis] = lo[axis].min(f64::from(value));
            hi[axis] = hi[axis].max(f64::from(value));
        }
    }
    let top = f64::from((1u32 << 21) - 1);
    let mut keyed: Vec<(u64, u32)> = faces
        .iter()
        .enumerate()
        .map(|(at, face)| {
            let code = (0..3).fold(0u64, |code, axis| {
                let centroid = face.iter().map(|&vertex| f64::from(positions[vertex as usize][axis])).sum::<f64>() / 3.0;
                let width = (hi[axis] - lo[axis]).max(f64::MIN_POSITIVE);
                code | (spread(((centroid - lo[axis]) / width * top) as u64) << axis)
            });
            (code, at as u32)
        })
        .collect();
    keyed.sort_unstable();
    keyed.into_iter().map(|(_code, at)| faces[at as usize]).collect()
}

/// The readings of every run of [`RUN`] faces, read across the cores, in
/// pyramids: the open edges, the pieces and the counts.
struct Glued {
    open: Pyramid<OpenEdges>,
    pieces: Pyramid<Pieces>,
    counts: Pyramid<Euler>,
}

impl Glued {
    /// The pyramids of `faces`.
    fn of(faces: &[[u32; 3]], uses: &[(u32, u32)], firsts: &[u8]) -> Glued {
        Glued::over(Glued::runs(faces, uses, firsts))
    }

    /// The readings of each run of `faces`, read across the cores.
    fn runs(faces: &[[u32; 3]], uses: &[(u32, u32)], firsts: &[u8]) -> Vec<(OpenEdges, Pieces, Euler)> {
        let runs = faces.len().div_ceil(RUN);
        let mut first: Vec<(OpenEdges, Pieces, Euler)> = vec![(OpenEdges::identity(), Pieces::identity(), Euler::identity()); runs];
        // A plan counts its items in a u32, and past that the count only sizes how
        // the work is shared, so it stops there.
        let batch = first.len().min(u32::MAX as usize) as u32;
        let plan = flynnel::JobPlan::set_profile(0, batch, flynnel::DispatchProfile::Streaming);
        flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut first, 1, |base, readings| {
            for (k, reading) in readings.iter_mut().enumerate() {
                let from = (base + k) * RUN;
                let to = (from + RUN).min(faces.len());
                *reading = (OpenEdges::of(&faces[from..to]), Pieces::of(faces, uses, from, to), euler_of(firsts, from, to));
            }
        });
        first
    }

    /// The pyramids over `first`, the readings of each run.
    fn over(first: Vec<(OpenEdges, Pieces, Euler)>) -> Glued {
        let runs = first.len();
        let (mut open, mut pieces, mut counts) = (Vec::with_capacity(runs), Vec::with_capacity(runs), Vec::with_capacity(runs));
        for (edges, run, euler) in first {
            open.push(edges);
            pieces.push(run);
            counts.push(euler);
        }
        Glued { open: Pyramid::over(open), pieces: Pyramid::over(pieces), counts: Pyramid::over(counts) }
    }

    /// The readings of faces `from` up to `to`: whole runs from the
    /// pyramids, and the faces of the runs the part cuts read again.
    fn part(&self, faces: &[[u32; 3]], uses: &[(u32, u32)], firsts: &[u8], from: usize, to: usize) -> (OpenEdges, Pieces, Euler) {
        let (lo, hi) = (from.div_ceil(RUN), to / RUN);
        if lo >= hi {
            return (OpenEdges::of(&faces[from..to]), Pieces::of(faces, uses, from, to), euler_of(firsts, from, to));
        }
        let (head, tail) = (lo * RUN, hi * RUN);
        (
            OpenEdges::of(&faces[from..head]).join(&self.open.run(lo, hi)).join(&OpenEdges::of(&faces[tail..to])),
            Pieces::of(faces, uses, from, head).join(&self.pieces.run(lo, hi)).join(&Pieces::of(faces, uses, tail, to)),
            euler_of(firsts, from, head).join(&self.counts.run(lo, hi)).join(&euler_of(firsts, tail, to)),
        )
    }

    /// The bytes the open edges' and the pieces' pyramids hold, and the
    /// longest reading of each.
    fn sizes(&self) -> (usize, usize, usize, usize) {
        let open = self.open.levels.iter().flatten().map(|edges| size_of::<OpenEdges>() + edges.0.capacity() * size_of::<u64>()).sum();
        let pieces = self.pieces.levels.iter().flatten().map(Pieces::size).sum();
        let longest_open = self.open.levels.iter().flatten().map(|edges| edges.0.len()).fold(0, usize::max);
        let longest_shared = self.pieces.levels.iter().flatten().map(|run| run.shared.len()).fold(0, usize::max);
        (open, pieces, longest_open, longest_shared)
    }
}

/// How many boundary entries kept readings hold, open edges and shared
/// vertices: a count that adds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entries(u64);

impl Monoid for Entries {
    fn identity() -> Self {
        Entries(0)
    }

    fn join(&self, later: &Self) -> Self {
        Entries(self.0 + later.0)
    }
}

/// The router of a mesh's part questions in one order: each part read from
/// the kept pyramids where that is predicted faster than reading its faces.
/// A prediction prices the entries the part's joins read, from the entries
/// each node of the pyramids holds, and the faces it reads, at rates measured
/// on the mesh. A face read is priced at first from runs read from their
/// faces; the first part that spans a whole run is read from the pyramids,
/// which measures an entry read by a join; and each part either way answers
/// then joins its time to that way's rate.
#[derive(Clone)]
struct Route {
    entries: Pyramid<Entries>,
    face: f64,
    entry: f64,
    /// The milliseconds the parts read from the pyramids took past the price
    /// of the faces they cut, and the entries their joins read.
    from_kept: (f64, f64),
    /// The milliseconds the parts read from their faces took, and the faces.
    from_faces: (f64, f64),
    /// How many parts were read from the pyramids.
    kept_parts: usize,
}

impl Route {
    /// The router over `glued`, a face read costing `face` until parts have
    /// been read from their faces.
    fn of(glued: &Glued, face: f64) -> Route {
        let open = glued.open.map(|edges| Entries(edges.0.len() as u64));
        let shared = glued.pieces.map(|run| Entries(run.shared.len() as u64));
        let levels = open.levels.iter().zip(&shared.levels).map(|(edges, vertices)| edges.iter().zip(vertices).map(|(a, b)| a.join(b)).collect()).collect();
        Route { entries: Pyramid { levels }, face, entry: 0.0, from_kept: (0.0, 0.0), from_faces: (0.0, 0.0), kept_parts: 0 }
    }

    /// Whether part `from..to` is to be read from the pyramids: where it
    /// spans a whole run, while no part has been read from them, so their
    /// rate is measured, and after that where the entries its joins read and
    /// the faces of the runs it cuts are predicted faster than every face of
    /// the part.
    fn kept_faster(&self, from: usize, to: usize) -> bool {
        let (lo, hi) = (from.div_ceil(RUN), to / RUN);
        if lo >= hi {
            return false;
        }
        if self.kept_parts == 0 {
            return true;
        }
        let cut = (lo * RUN - from) + (to - hi * RUN);
        (self.read(lo, hi) as f64) * self.entry + cut as f64 * self.face < (to - from) as f64 * self.face
    }

    /// The entries the joins of runs `lo..hi` read, each join reading both
    /// its sides as the joins that made the levels did: the run's two sides
    /// grow by a kept reading a level as [`Pyramid::run`] joins them, at most
    /// the sum of what they joined, then join each other, and the part's head
    /// and then its tail join the whole.
    fn read(&self, lo: usize, hi: usize) -> u64 {
        let (mut lo, mut hi) = (lo, hi.min(self.entries.levels[0].len()));
        let (mut left, mut right, mut read) = (0, 0, 0);
        for level in &self.entries.levels {
            if lo >= hi {
                break;
            }
            if lo & 1 == 1 {
                left += level[lo].0;
                read += left;
                lo += 1;
            }
            if hi & 1 == 1 {
                hi -= 1;
                right += level[hi].0;
                read += right;
            }
            lo >>= 1;
            hi >>= 1;
        }
        read + 3 * (left + right)
    }

    /// The readings of part `from..to`, by the route predicted faster, the
    /// time it took joined to that route's rate.
    fn part(&mut self, glued: &Glued, faces: &[[u32; 3]], uses: &[(u32, u32)], firsts: &[u8], (from, to): (usize, usize)) -> (OpenEdges, Pieces, Euler) {
        let clock = std::time::Instant::now();
        if self.kept_faster(from, to) {
            let (lo, hi) = (from.div_ceil(RUN), to / RUN);
            let cut = (lo * RUN - from) + (to - hi * RUN);
            let read = glued.part(faces, uses, firsts, from, to);
            let ms = clock.elapsed().as_secs_f64() * 1e3;
            self.from_kept.0 += (ms - cut as f64 * self.face).max(0.0);
            self.from_kept.1 += self.read(lo, hi) as f64;
            if self.from_kept.1 > 0.0 {
                self.entry = self.from_kept.0 / self.from_kept.1;
            }
            self.kept_parts += 1;
            read
        } else {
            let read = (OpenEdges::of(&faces[from..to]), Pieces::of(faces, uses, from, to), euler_of(firsts, from, to));
            self.from_faces.0 += clock.elapsed().as_secs_f64() * 1e3;
            self.from_faces.1 += (to - from) as f64;
            self.face = self.from_faces.0 / self.from_faces.1;
            read
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lattice::spaces::best;

    /// A mesh of `pieces` strips of triangles, each `long` quads, some quads
    /// left out to make holes, faces in an order shuffled within windows of
    /// `window` faces, from `seed`.
    fn strips(pieces: usize, long: usize, window: usize, seed: u64) -> (usize, Vec<[u32; 3]>) {
        let mut state = seed;
        let mut next = || {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            state >> 33
        };
        let mut faces = Vec::new();
        for piece in 0..pieces {
            let base = (piece * 2 * (long + 1)) as u32;
            for quad in 0..long as u32 {
                if next().is_multiple_of(9) {
                    continue;
                }
                let (a, b, c, d) = (base + quad, base + quad + 1, base + long as u32 + 1 + quad + 1, base + long as u32 + 1 + quad);
                faces.push([a, b, c]);
                faces.push([a, c, d]);
            }
        }
        for start in (0..faces.len()).step_by(window.max(1)) {
            let end = (start + window).min(faces.len());
            for k in (start + 1..end).rev() {
                let swap = start + (next() as usize) % (k - start + 1);
                faces.swap(k, swap);
            }
        }
        (pieces * 2 * (long + 1), faces)
    }

    /// The readings of every run of the pyramids, and of parts cut anywhere,
    /// are what reading the part's faces at once gives: its open edges, its
    /// pieces as a mesh of its own, and its counts.
    #[test]
    fn a_part_glued_from_runs_reads_as_its_faces_do() {
        for (pieces, long, window, seed) in [(3, 900, 1, 1), (5, 700, 64, 2), (2, 3000, 5000, 3), (40, 30, 7, 4)] {
            let (vertices, faces) = strips(pieces, long, window, seed);
            let uses = uses_of(&faces, vertices);
            let firsts = firsts_of(&faces, &uses);
            let glued = Glued::of(&faces, &uses, &firsts);
            let whole = glued.part(&faces, &uses, &firsts, 0, faces.len());
            assert_eq!(whole.0, OpenEdges::of(&faces));
            assert_eq!(whole.1.count(), pieces_whole(&faces, vertices), "{pieces} strips");
            let used: Vec<u32> = {
                let mut used: Vec<u32> = faces.iter().flatten().copied().collect();
                used.sort_unstable();
                used.dedup();
                used
            };
            let mut keys: Vec<u64> = faces.iter().flat_map(|&[a, b, c]| [edge(a, b), edge(b, c), edge(c, a)]).collect();
            keys.sort_unstable();
            keys.dedup();
            assert_eq!(whole.2, Euler { vertices: used.len() as u64, edges: keys.len() as u64, faces: faces.len() as u64 });
            let mut state = seed;
            for _part in 0..60 {
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                let a = (state >> 33) as usize % (faces.len() + 1);
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                let b = (state >> 33) as usize % (faces.len() + 1);
                let (from, to) = (a.min(b), a.max(b));
                let part = glued.part(&faces, &uses, &firsts, from, to);
                assert_eq!(part.0, OpenEdges::of(&faces[from..to]), "{from}..{to}: open edges");
                assert_eq!(part.1, Pieces::of(&faces, &uses, from, to), "{from}..{to}: pieces");
                assert_eq!(part.2, euler_of(&firsts, from, to), "{from}..{to}: counts");
            }
        }
    }

    /// The open edges join by symmetric difference: the identity on either
    /// side, associativity, and commuting.
    #[test]
    fn open_edges_keep_the_group_laws() {
        let (_vertices, faces) = strips(4, 500, 3, 9);
        let (x, y, z) = (OpenEdges::of(&faces[..300]), OpenEdges::of(&faces[300..2000]), OpenEdges::of(&faces[2000..]));
        assert_eq!(OpenEdges::identity().join(&x), x);
        assert_eq!(x.join(&OpenEdges::identity()), x);
        assert_eq!(x.join(&y).join(&z), x.join(&y.join(&z)));
        assert_eq!(x.join(&y), y.join(&x));
        assert_eq!(x.join(&x), OpenEdges::identity());
        assert_eq!(x.join(&y).join(&z), OpenEdges::of(&faces));
    }

    /// Where each way of reading a mesh's gluing spends its time over the
    /// meshes the list `TREX_T470_MESHES` names, a line each (the path a
    /// mesh's files share, NAME.vertices of f32 x, y, z and NAME.faces of u32
    /// triples): the passes over the faces that read each vertex's uses and
    /// which uses are first; the pyramids of runs, across the cores, and
    /// their sizes; the whole mesh's readings from the pyramids and in one
    /// pass; two hundred parts read from the pyramids, from their faces, and
    /// each by the way a [`Route`] of the mesh's measured costs predicts
    /// faster; the same in the Morton order of the faces' centroids; and the
    /// bytes both orders' pyramids take against those the router keeps. It
    /// prints the whole mesh's counts and a sample of the parts' for the
    /// oracle, and asserts that every way agrees.
    #[test]
    #[ignore = "a timing over the meshes TREX_T470_MESHES lists"]
    fn where_gluing_readings_spend_their_time() {
        let list = std::env::var("TREX_T470_MESHES").expect("TREX_T470_MESHES names the list of meshes");
        let text = std::fs::read_to_string(&list).expect("the list reads");
        for mesh in text.lines().filter(|line| !line.trim().is_empty() && !line.starts_with('#')) {
            let name = std::path::Path::new(mesh).file_name().expect("a mesh has a name").to_string_lossy().to_string();
            let held = std::fs::read(format!("{mesh}.vertices")).expect("the vertices read");
            let (rows, rest) = held.as_chunks::<12>();
            assert!(rest.is_empty(), "{name}: the vertices are whole");
            let positions: Vec<[f32; 3]> =
                rows.iter().map(|vertex| [0, 4, 8].map(|at| f32::from_le_bytes([vertex[at], vertex[at + 1], vertex[at + 2], vertex[at + 3]]))).collect();
            let vertices = positions.len();
            let bytes = std::fs::read(format!("{mesh}.faces")).expect("the faces read");
            let (rows, rest) = bytes.as_chunks::<12>();
            assert!(rest.is_empty(), "{name}: the faces are whole");
            let faces: Vec<[u32; 3]> =
                rows.iter().map(|face| [0, 4, 8].map(|at| u32::from_le_bytes([face[at], face[at + 1], face[at + 2], face[at + 3]]))).collect();
            println!("mesh\t{name}\t{vertices} vertices\t{} faces", faces.len());
            let (uses_ms, uses) = best(|| uses_of(&faces, vertices));
            let (firsts_ms, firsts) = best(|| firsts_of(&faces, &uses));
            let (glued_ms, glued) = best(|| Glued::of(&faces, &uses, &firsts));
            let (whole_ms, whole) = best(|| glued.part(&faces, &uses, &firsts, 0, faces.len()));
            let (open_one_ms, open_one) = best(|| OpenEdges::of(&faces));
            let (pieces_one_ms, pieces_one) = best(|| pieces_whole(&faces, vertices));
            assert_eq!(whole.0, open_one, "{name}: the open edges");
            assert_eq!(whole.1.count(), pieces_one, "{name}: the pieces");
            println!("arm\t{name}|uses\t{uses_ms:.3}");
            println!("arm\t{name}|firsts\t{firsts_ms:.3}");
            println!("arm\t{name}|pyramids\t{glued_ms:.3}");
            println!("arm\t{name}|whole_from_pyramids\t{whole_ms:.3}");
            println!("arm\t{name}|open_edges_one_pass\t{open_one_ms:.3}");
            println!("arm\t{name}|pieces_one_pass\t{pieces_one_ms:.3}");
            let (open_bytes, pieces_bytes, longest_open, longest_shared) = glued.sizes();
            println!("size\t{name}|open_edges_pyramid_bytes\t{open_bytes}\tlongest {longest_open}");
            println!("size\t{name}|pieces_pyramid_bytes\t{pieces_bytes}\tlongest {longest_shared}");
            println!(
                "whole\t{mesh}\t{}\t{}\t{}\t{}\t{}\t{}",
                whole.2.vertices,
                whole.2.edges,
                whole.2.faces,
                whole.2.characteristic(),
                whole.0.0.len(),
                whole.1.count()
            );
            let mut state = faces.len() as u64;
            let parts: Vec<(usize, usize)> = (0..200)
                .map(|_part| {
                    state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                    let from = (state >> 33) as usize % faces.len();
                    state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                    let len = 1 + (state >> 33) as usize % (faces.len() - from).min(200_000);
                    (from, from + len)
                })
                .collect();
            let (by_pyramids_ms, by_pyramids) = best(|| parts.iter().map(|&(from, to)| glued.part(&faces, &uses, &firsts, from, to)).collect::<Vec<_>>());
            let (by_faces_ms, by_faces) = best(|| {
                parts.iter().map(|&(from, to)| (OpenEdges::of(&faces[from..to]), Pieces::of(&faces, &uses, from, to), euler_of(&firsts, from, to))).collect::<Vec<_>>()
            });
            assert_eq!(by_pyramids, by_faces, "{name}: the parts");
            println!("arm\t{name}|parts_by_pyramids\t{by_pyramids_ms:.3}");
            println!("arm\t{name}|parts_by_faces\t{by_faces_ms:.3}");
            let route = route_of(&glued, &faces, &uses, &firsts);
            let (hybrid_ms, (by_hybrid, routed)) = best(|| {
                let mut routing = route.clone();
                let read = parts.iter().map(|&part| routing.part(&glued, &faces, &uses, &firsts, part)).collect::<Vec<_>>();
                (read, routing)
            });
            assert_eq!(by_hybrid, by_faces, "{name}: the parts routed");
            // The parts the rates measured over the run would send to the pyramids: the
            // order's pyramids are kept while there are any.
            let kept = parts.iter().filter(|&&(from, to)| routed.kept_faster(from, to)).count();
            println!("arm\t{name}|parts_hybrid\t{hybrid_ms:.3}");
            println!(
                "route\t{name}|parts_hybrid\t{} of {} parts routed to the pyramids, {kept} at the rates measured over them\tface {:.7} ms then {:.7} ms\tentry {:.7} ms",
                routed.kept_parts,
                parts.len(),
                route.face,
                routed.face,
                routed.entry
            );
            println!("parts\t{name}\t{} parts\t{} faces in them", parts.len(), parts.iter().map(|&(from, to)| to - from).sum::<usize>());
            for (&(from, to), read) in parts.iter().zip(&by_pyramids).step_by(10) {
                println!("part\t{mesh}\t{from}\t{to}\t{}\t{}\t{}", read.0.0.len(), read.1.count(), read.2.characteristic());
            }
            let (order_ms, ordered) = best(|| morton_order(&faces, &positions));
            let ordered_uses = uses_of(&ordered, vertices);
            let ordered_firsts = firsts_of(&ordered, &ordered_uses);
            let (ordered_glued_ms, ordered_glued) = best(|| Glued::of(&ordered, &ordered_uses, &ordered_firsts));
            let ordered_whole = ordered_glued.part(&ordered, &ordered_uses, &ordered_firsts, 0, ordered.len());
            assert_eq!(
                (ordered_whole.0.0.len(), ordered_whole.1.count(), ordered_whole.2.characteristic()),
                (whole.0.0.len(), whole.1.count(), whole.2.characteristic()),
                "{name}: the mesh in Morton order reads as in the file's order"
            );
            println!("arm\t{name}|morton_order\t{order_ms:.3}");
            println!("arm\t{name}|morton_pyramids\t{ordered_glued_ms:.3}");
            let (open_bytes, pieces_bytes, longest_open, longest_shared) = ordered_glued.sizes();
            println!("size\t{name}|morton_open_edges_pyramid_bytes\t{open_bytes}\tlongest {longest_open}");
            println!("size\t{name}|morton_pieces_pyramid_bytes\t{pieces_bytes}\tlongest {longest_shared}");
            let (ordered_pyramids_ms, ordered_by_pyramids) =
                best(|| parts.iter().map(|&(from, to)| ordered_glued.part(&ordered, &ordered_uses, &ordered_firsts, from, to)).collect::<Vec<_>>());
            let (ordered_faces_ms, ordered_by_faces) = best(|| {
                parts
                    .iter()
                    .map(|&(from, to)| (OpenEdges::of(&ordered[from..to]), Pieces::of(&ordered, &ordered_uses, from, to), euler_of(&ordered_firsts, from, to)))
                    .collect::<Vec<_>>()
            });
            assert_eq!(ordered_by_pyramids, ordered_by_faces, "{name}: the parts of the Morton order");
            println!("arm\t{name}|morton_parts_by_pyramids\t{ordered_pyramids_ms:.3}");
            println!("arm\t{name}|morton_parts_by_faces\t{ordered_faces_ms:.3}");
            let ordered_route = route_of(&ordered_glued, &ordered, &ordered_uses, &ordered_firsts);
            let (ordered_hybrid_ms, (ordered_by_hybrid, ordered_routed)) = best(|| {
                let mut routing = ordered_route.clone();
                let read = parts.iter().map(|&part| routing.part(&ordered_glued, &ordered, &ordered_uses, &ordered_firsts, part)).collect::<Vec<_>>();
                (read, routing)
            });
            assert_eq!(ordered_by_hybrid, ordered_by_faces, "{name}: the parts of the Morton order routed");
            let ordered_kept = parts.iter().filter(|&&(from, to)| ordered_routed.kept_faster(from, to)).count();
            println!("arm\t{name}|morton_parts_hybrid\t{ordered_hybrid_ms:.3}");
            println!(
                "route\t{name}|morton_parts_hybrid\t{} of {} parts routed to the pyramids, {ordered_kept} at the rates measured over them\tface {:.7} ms then {:.7} ms\tentry {:.7} ms",
                ordered_routed.kept_parts,
                parts.len(),
                ordered_route.face,
                ordered_routed.face,
                ordered_routed.entry
            );
            // An order's pyramids are kept while the router sends a part to them; the
            // Morton order keeps its faces' order beside them.
            let (file_open, file_pieces, _longest_open, _longest_shared) = glued.sizes();
            let file_bytes = file_open + file_pieces;
            let morton_bytes = open_bytes + pieces_bytes + ordered.len() * size_of::<u32>();
            let file_kept = if kept == 0 { 0 } else { file_bytes };
            let morton_kept = if ordered_kept == 0 { 0 } else { morton_bytes };
            println!("size\t{name}|both_orders_bytes\t{}", file_bytes + morton_bytes);
            println!(
                "size\t{name}|hybrid_kept_bytes\t{}\tthe file order's pyramids {}, the Morton order's {}",
                file_kept + morton_kept,
                if kept == 0 { "dropped" } else { "kept" },
                if ordered_kept == 0 { "dropped" } else { "kept" }
            );
        }
    }

    /// The router of `faces`, kept as `glued`, a face read priced from the
    /// first runs read again on one core.
    fn route_of(glued: &Glued, faces: &[[u32; 3]], uses: &[(u32, u32)], firsts: &[u8]) -> Route {
        let probe = faces.len().min(16 * RUN);
        let (probe_ms, _probe) = best(|| {
            (0..probe.div_ceil(RUN))
                .map(|run| {
                    let (from, to) = (run * RUN, ((run + 1) * RUN).min(probe));
                    (OpenEdges::of(&faces[from..to]), Pieces::of(faces, uses, from, to), euler_of(firsts, from, to))
                })
                .collect::<Vec<_>>()
        });
        Route::of(glued, probe_ms / probe.max(1) as f64)
    }
}
