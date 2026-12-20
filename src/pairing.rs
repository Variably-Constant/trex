//! Two sequences of units paired by content: equal units of the two, in the
//! same order in both and as many as possible, each unit compared by a 64-bit
//! key.
//!
//! [`runs`] gives the pairs as runs of units that are consecutive in both
//! sequences. The pairs are a longest common subsequence: no other way to pair
//! equal keys in order has more pairs. Where several have as many, the two
//! sequences alone decide which one is given.
//!
//! The equal keys at the two ends are paired first, and a unit whose key is in
//! only one of the sequences is left out, since it has no pair. The rest is
//! read by Myers' difference in linear space (1986), whose steps grow with the
//! units times the units that differ, until it has taken as many steps as the
//! bit-parallel reading of the same units takes words. From there the units are
//! split at the middle of the shorter sequence, as in Hirschberg's method
//! (1975), by two bit-parallel readings of the longest common subsequence
//! (Hyyrö 2004), one from each end. The memory grows with the sum of the two
//! lengths.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::ops::Range;

/// A run of units that pair: the `len` units from `first` of the first
/// sequence, each with the unit as far from `other` of the other sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    /// The run's first unit in the first sequence.
    pub first: usize,
    /// Its first unit in the other sequence.
    pub other: usize,
    /// How many units it has in each.
    pub len: usize,
}

/// How much work a pairing took, the same on every run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Work {
    /// The steps of Myers' difference: the diagonals visited and the equal units
    /// followed along them.
    pub steps: u64,
    /// The words of the bit-parallel readings, and the positions they read one
    /// by one.
    pub words: u64,
}

/// The runs that pair the units of `first` with those of `other`, each unit
/// its key, in order. Runs that touch in both sequences are one run.
#[must_use]
pub fn runs(first: &[u64], other: &[u64]) -> Vec<Run> {
    runs_and_work(first, other).0
}

/// [`runs`], and the work they took.
#[must_use]
pub fn runs_and_work(first: &[u64], other: &[u64]) -> (Vec<Run>, Work) {
    pair_with(first, other, |n, m| words_of(n, m) + 8 * (n + m) as u64 + 4096)
}

/// The runs that pair the units of `first` with those of `other` within
/// `pieces`: each piece a stretch of `first`'s units and one of `other`'s, the
/// pieces in order in both and together every unit of each. The units of a
/// piece are paired among themselves by [`runs`], so no pair crosses from one
/// piece into another, and many pieces are paired across the cores.
///
/// # Panics
///
/// Panics where a piece reaches past either sequence.
#[must_use]
pub fn runs_within(first: &[u64], other: &[u64], pieces: &[(Range<usize>, Range<usize>)]) -> Vec<Run> {
    let piece = |(x, y): &(Range<usize>, Range<usize>)| -> Vec<Run> {
        runs(&first[x.clone()], &other[y.clone()]).into_iter().map(|run| Run { first: x.start + run.first, other: y.start + run.other, len: run.len }).collect()
    };
    let words: u64 = pieces.iter().map(|(x, y)| words_of(x.len(), y.len()) + (x.len() + y.len()) as u64).sum();
    let mut found: Vec<Vec<Run>> = vec![Vec::new(); pieces.len()];
    if pieces.len() < 2 || words < ACROSS_FROM {
        for (slot, of) in found.iter_mut().zip(pieces) {
            *slot = piece(of);
        }
    } else {
        let each = words / pieces.len() as u64;
        let ns = each.saturating_mul(WORD_NS).min(u64::from(u32::MAX)) as u32;
        let count = u32::try_from(pieces.len()).expect("fewer pieces than 2^32");
        let plan = flynnel::JobPlan::set_profile(0, count, flynnel::DispatchProfile::Streaming).with_cost_ns_per_elem(ns);
        flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut found, 1, |base, slots| {
            for (k, slot) in slots.iter_mut().enumerate() {
                *slot = piece(&pieces[base + k]);
            }
        });
    }
    let mut out = Vec::new();
    for run in found.into_iter().flatten() {
        push(&mut out, run);
    }
    out
}

/// The words a bit-parallel reading of `n` units by `m` takes.
fn words_of(n: usize, m: usize) -> u64 {
    (n as u64).saturating_mul(m as u64) / 64
}

/// [`runs_and_work`] with the steps Myers' difference may take over two runs
/// of `n` and `m` units given by `budget`.
fn pair_with(first: &[u64], other: &[u64], budget: fn(usize, usize) -> u64) -> (Vec<Run>, Work) {
    let head = equal_from_start(first, other);
    let (a, b) = (&first[head..], &other[head..]);
    let tail = equal_to_end(a, b);
    let (a, b) = (&a[..a.len() - tail], &b[..b.len() - tail]);
    let mut out = Vec::new();
    push(&mut out, Run { first: 0, other: 0, len: head });
    let mut work = Work::default();
    if !a.is_empty() && !b.is_empty() {
        let (a, b) = shared(a, b, head);
        let mut pairer = Pairer { a: &a, b: &b, budget, forward: Vec::new(), backward: Vec::new(), out: &mut out, work: &mut work };
        pairer.pair(0..a.ids.len(), 0..b.ids.len());
    }
    push(&mut out, Run { first: first.len() - tail, other: other.len() - tail, len: tail });
    (out, work)
}

/// How many units are equal from the start of both.
fn equal_from_start<T: PartialEq>(a: &[T], b: &[T]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

/// How many units are equal to the end of both.
fn equal_to_end<T: PartialEq>(a: &[T], b: &[T]) -> usize {
    a.iter().rev().zip(b.iter().rev()).take_while(|(x, y)| x == y).count()
}

/// Adds `run` to `out`, as part of its last run where the two touch.
fn push(out: &mut Vec<Run>, run: Run) {
    if run.len == 0 {
        return;
    }
    match out.last_mut() {
        Some(last) if last.first + last.len == run.first && last.other + last.len == run.other => last.len += run.len,
        Some(_) | None => out.push(run),
    }
}

/// A sequence's units whose keys are in the other sequence too.
struct Shared {
    /// Each unit's key as a number, the same number for the same key in both.
    ids: Vec<u32>,
    /// Each unit's position in its sequence.
    at: Vec<usize>,
}

/// The units of `a` and of `b` whose keys are in both, the position of each
/// `from` more than its index in the slice.
fn shared(a: &[u64], b: &[u64], from: usize) -> (Shared, Shared) {
    let mut ids: HashMap<u64, u32, Mix> = HashMap::default();
    for &key in a {
        let next = u32::try_from(ids.len()).expect("a sequence has fewer keys than 2^32");
        ids.entry(key).or_insert(next);
    }
    let mut in_b = vec![false; ids.len()];
    let (mut of_a, mut of_b) = (Shared { ids: Vec::new(), at: Vec::new() }, Shared { ids: Vec::new(), at: Vec::new() });
    for (j, key) in b.iter().enumerate() {
        if let Some(&id) = ids.get(key) {
            in_b[id as usize] = true;
            of_b.ids.push(id);
            of_b.at.push(from + j);
        }
    }
    for (i, key) in a.iter().enumerate() {
        let id = ids[key];
        if in_b[id as usize] {
            of_a.ids.push(id);
            of_a.at.push(from + i);
        }
    }
    (of_a, of_b)
}

/// A hasher of one integer: its product with an odd constant, the high half
/// folded onto the low one, which a hash table indexes by.
#[derive(Default)]
struct MixHasher(u64);

impl Hasher for MixHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.write_u64(u64::from(byte) ^ self.0.rotate_left(8));
        }
    }

    fn write_u32(&mut self, key: u32) {
        self.write_u64(u64::from(key));
    }

    fn write_u64(&mut self, key: u64) {
        let product = key.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 = product ^ (product >> 32);
    }
}

type Mix = BuildHasherDefault<MixHasher>;

/// The middle of a shortest edit of one run of units into another.
enum Middle {
    /// After this many units of each.
    At(usize, usize),
    /// None: the two have no equal units.
    Nowhere,
    /// Not found within the steps allowed.
    Costly,
}

/// Pairs the shared units of two sequences, their runs going to `out`.
struct Pairer<'a> {
    a: &'a Shared,
    b: &'a Shared,
    /// The steps Myers' difference may take over two runs of `n` and `m` units.
    budget: fn(usize, usize) -> u64,
    /// The furthest unit of `a` the search from the start has reached on each
    /// diagonal, and the search from the end, -1 where it has reached none.
    forward: Vec<isize>,
    backward: Vec<isize>,
    out: &'a mut Vec<Run>,
    work: &'a mut Work,
}

impl Pairer<'_> {
    /// Pairs the units of `a` in `x` with the units of `b` in `y`: the equal
    /// ones at the two ends, and between them the two halves on either side of
    /// the middle of a shortest edit of one into the other.
    fn pair(&mut self, x: Range<usize>, y: Range<usize>) {
        let head = equal_from_start(&self.a.ids[x.clone()], &self.b.ids[y.clone()]);
        self.found(x.start, y.start, head);
        let (x, y) = (x.start + head..x.end, y.start + head..y.end);
        let tail = equal_to_end(&self.a.ids[x.clone()], &self.b.ids[y.clone()]);
        let (x, y) = (x.start..x.end - tail, y.start..y.end - tail);
        match (x.len(), y.len()) {
            (0, _) | (_, 0) => {}
            (1, _) => {
                if let Some(j) = self.b.ids[y.clone()].iter().position(|&id| id == self.a.ids[x.start]) {
                    self.found(x.start, y.start + j, 1);
                }
            }
            (_, 1) => {
                if let Some(i) = self.a.ids[x.clone()].iter().position(|&id| id == self.b.ids[y.start]) {
                    self.found(x.start + i, y.start, 1);
                }
            }
            (_, _) => {
                let at = match self.bisect(x.clone(), y.clone()) {
                    Middle::At(i, j) => Some((i, j)),
                    Middle::Nowhere => None,
                    Middle::Costly => Some(self.halve(x.clone(), y.clone())),
                };
                if let Some((i, j)) = at {
                    let left = (x.start..x.start + i, y.start..y.start + j);
                    let right = (x.start + i..x.end, y.start + j..y.end);
                    if words_of(x.len(), y.len()) >= ACROSS_FROM {
                        self.pair_both(left, right);
                    } else {
                        self.pair(left.0, left.1);
                        self.pair(right.0, right.1);
                    }
                }
            }
        }
        self.found(x.end, y.end, tail);
    }

    /// Pairs the units in `left`, a range of `a` and one of `b`, and then those in
    /// `right`, on two cores.
    fn pair_both(&mut self, left: (Range<usize>, Range<usize>), right: (Range<usize>, Range<usize>)) {
        let (a, b, budget) = (self.a, self.b, self.budget);
        let words = words_of(left.0.len(), left.1.len()).max(words_of(right.0.len(), right.1.len()));
        let mut halves = [left, right].map(|of| (of, Vec::new(), Work::default()));
        on_two_cores(&mut halves, words, |((x, y), out, work)| {
            Pairer { a, b, budget, forward: Vec::new(), backward: Vec::new(), out, work }.pair(x.clone(), y.clone());
        });
        for (_of, out, work) in halves {
            for run in out {
                push(self.out, run);
            }
            self.work.steps += work.steps;
            self.work.words += work.words;
        }
    }

    /// Pairs the `len` units from `i` of `a` with those from `j` of `b`.
    fn found(&mut self, i: usize, j: usize, len: usize) {
        for k in 0..len {
            push(self.out, Run { first: self.a.at[i + k], other: self.b.at[j + k], len: 1 });
        }
    }

    /// The middle of a shortest edit of the units of `a` in `x` into those of
    /// `b` in `y`, neither empty and their first and last units not equal: the
    /// end of the run of equal units on the diagonal where the search from the
    /// start and the search from the end meet. A search that reaches the end of
    /// a sequence skips the diagonals past it.
    fn bisect(&mut self, x: Range<usize>, y: Range<usize>) -> Middle {
        let (a, b) = (&self.a.ids[x], &self.b.ids[y]);
        let allowed = (self.budget)(a.len(), b.len());
        let mut steps = 0u64;
        let (n, m) = (a.len() as isize, b.len() as isize);
        let most = (n + m + 1) / 2;
        let width = 2 * most + 2;
        for row in [&mut self.forward, &mut self.backward] {
            row.clear();
            row.resize(width as usize, -1);
            row[(most + 1) as usize] = 0;
        }
        let delta = n - m;
        let odd = delta % 2 != 0;
        let (mut low1, mut high1, mut low2, mut high2) = (0, 0, 0, 0);
        for d in 0..most {
            let mut k = -d + low1;
            while k <= d - high1 {
                let at = (most + k) as usize;
                let mut i = if k == -d || (k != d && self.forward[at - 1] < self.forward[at + 1]) { self.forward[at + 1] } else { self.forward[at - 1] + 1 };
                let mut j = i - k;
                let from = i;
                while i < n && j < m && a[i as usize] == b[j as usize] {
                    i += 1;
                    j += 1;
                }
                steps += 1 + (i - from) as u64;
                self.forward[at] = i;
                if i > n {
                    high1 += 2;
                } else if j > m {
                    low1 += 2;
                } else if odd {
                    let other = most + delta - k;
                    if (0..width).contains(&other) && self.backward[other as usize] != -1 && i >= n - self.backward[other as usize] {
                        self.work.steps += steps;
                        return Middle::At(i as usize, j as usize);
                    }
                }
                k += 2;
            }
            let mut k = -d + low2;
            while k <= d - high2 {
                let at = (most + k) as usize;
                let mut i = if k == -d || (k != d && self.backward[at - 1] < self.backward[at + 1]) { self.backward[at + 1] } else { self.backward[at - 1] + 1 };
                let mut j = i - k;
                let from = i;
                while i < n && j < m && a[(n - i - 1) as usize] == b[(m - j - 1) as usize] {
                    i += 1;
                    j += 1;
                }
                steps += 1 + (i - from) as u64;
                self.backward[at] = i;
                if i > n {
                    high2 += 2;
                } else if j > m {
                    low2 += 2;
                } else if !odd {
                    let other = most + delta - k;
                    if (0..width).contains(&other) && self.forward[other as usize] != -1 {
                        let i1 = self.forward[other as usize];
                        let j1 = most + i1 - other;
                        if i1 >= n - i {
                            self.work.steps += steps;
                            return Middle::At(i1 as usize, j1 as usize);
                        }
                    }
                }
                k += 2;
            }
            if steps > allowed {
                self.work.steps += steps;
                return Middle::Costly;
            }
        }
        self.work.steps += steps;
        Middle::Nowhere
    }

    /// Where to split the units of `a` in `x` and those of `b` in `y`, the
    /// shorter run at its middle, so that the longest common subsequences of the
    /// two halves are together as long as the whole's: the first position of the
    /// longer run where the length from the start and the length to the end add
    /// up to the most.
    fn halve(&mut self, x: Range<usize>, y: Range<usize>) -> (usize, usize) {
        let (a, b) = (&self.a.ids[x], &self.b.ids[y]);
        let (rows, bits) = if a.len() <= b.len() { (a, b) } else { (b, a) };
        let middle = rows.len() / 2;
        let mut sides = [(false, None), (true, None)];
        let read = |from_end: bool| -> (Lengths, u64) {
            let positions = Positions::of(bits, from_end);
            let mut lengths = Lengths::of(bits.len());
            let mut words = 0;
            if from_end {
                for &id in rows[middle..].iter().rev() {
                    words += lengths.read(positions.of_id(id));
                }
            } else {
                for &id in &rows[..middle] {
                    words += lengths.read(positions.of_id(id));
                }
            }
            (lengths, words)
        };
        let words = words_of(rows.len(), bits.len());
        if words >= ACROSS_FROM {
            on_two_cores(&mut sides, words / 2, |(from_end, side)| *side = Some(read(*from_end)));
        } else {
            for (from_end, side) in &mut sides {
                *side = Some(read(*from_end));
            }
        }
        let [(_, forward), (_, backward)] = sides;
        let ((forward, words1), (backward, words2)) = (forward.expect("the read from the start"), backward.expect("the read from the end"));
        self.work.words += words1 + words2;
        let m = bits.len();
        let (mut from_start, mut to_end) = (0, backward.total());
        let (mut best, mut split) = (to_end, 0);
        for j in 1..=m {
            from_start += forward.grows_at(j - 1);
            to_end -= backward.grows_at(m - j);
            if from_start + to_end > best {
                (best, split) = (from_start + to_end, j);
            }
        }
        if a.len() <= b.len() { (middle, split) } else { (split, middle) }
    }
}

/// The words of a bit-parallel reading from which its two halves are read, and the
/// units on either side of a middle are paired, on two cores.
const ACROSS_FROM: u64 = 1 << 20;

/// About how many nanoseconds a word takes to read, which only says that two long
/// works are worth two cores.
const WORD_NS: u64 = 4;

/// `work` on both of `sides`, each of about `words` words, on two cores. Given a
/// time, the scheduler starts both at once, where it would run one ahead of the
/// other to find it.
fn on_two_cores<T: Send>(sides: &mut [T; 2], words: u64, work: impl Fn(&mut T) + Sync) {
    let ns = words.saturating_mul(WORD_NS).min(u64::from(u32::MAX)) as u32;
    let plan = flynnel::JobPlan::set_profile(0, 2, flynnel::DispatchProfile::Streaming).with_cost_ns_per_elem(ns);
    flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, sides, 1, |_, part| {
        for side in part {
            work(side);
        }
    });
}

/// The positions of each id in a run of units, counted from its start or its
/// end.
struct Positions {
    /// Every position, those of one id together and in order.
    at: Vec<u32>,
    /// The range of each id's positions in `at`, and where its mask starts in
    /// `masks` where it has as many positions as the run has words.
    of: HashMap<u32, (Range<usize>, Option<usize>), Mix>,
    /// The masks of the ids that have one, a bit a position, each as many words
    /// as the run.
    masks: Vec<u64>,
    /// The run's words.
    words: usize,
}

/// One id's positions: as a mask, or one by one in order.
enum At<'a> {
    Mask(&'a [u64]),
    Each(&'a [u32]),
}

impl Positions {
    fn of(bits: &[u32], from_end: bool) -> Positions {
        let m = u32::try_from(bits.len()).expect("a run has fewer units than 2^32");
        let mut pairs: Vec<(u32, u32)> =
            bits.iter().zip(0..m).map(|(&id, at)| (id, if from_end { m - 1 - at } else { at })).collect();
        pairs.sort_unstable();
        let words = bits.len().div_ceil(64);
        let at: Vec<u32> = pairs.iter().map(|&(_, at)| at).collect();
        let (mut of, mut masks) = (HashMap::default(), Vec::new());
        let mut from = 0;
        while from < pairs.len() {
            let id = pairs[from].0;
            let to = from + pairs[from..].iter().take_while(|&&(other, _)| other == id).count();
            let mask = (to - from >= words).then(|| {
                let mask = masks.len();
                masks.resize(mask + words, 0u64);
                for &position in &at[from..to] {
                    masks[mask + position as usize / 64] |= 1 << (position % 64);
                }
                mask
            });
            of.insert(id, (from..to, mask));
            from = to;
        }
        Positions { at, of, masks, words }
    }

    /// The positions of `id`, an empty list where the run does not have it.
    fn of_id(&self, id: u32) -> At<'_> {
        match self.of.get(&id) {
            Some((_, Some(mask))) => At::Mask(&self.masks[*mask..*mask + self.words]),
            Some((range, None)) => At::Each(&self.at[range.clone()]),
            None => At::Each(&[]),
        }
    }
}

/// The length of the longest common subsequence of the units read so far with
/// each prefix of a run: a bit a unit of the run, 0 where the prefix through it
/// is one longer than the prefix before it.
struct Lengths {
    bits: Vec<u64>,
    /// The last bit that is 0.
    top: Option<usize>,
}

impl Lengths {
    /// No unit read yet, over a run of `m`.
    fn of(m: usize) -> Lengths {
        Lengths { bits: vec![u64::MAX; m.div_ceil(64)], top: None }
    }

    /// Reads one more unit, equal to the run's units at `positions`, and gives
    /// how many words and positions it read.
    fn read(&mut self, positions: At<'_>) -> u64 {
        match positions {
            At::Mask(mask) => self.read_mask(mask),
            At::Each(positions) => self.read_each(positions),
        }
    }

    /// In each stretch of bits that ends with a 0, the 0 moves down to the
    /// stretch's first position in the mask, and the stretch after the last 0
    /// gets a 0 at its first position in the mask. The carries of one addition
    /// do this for every stretch.
    fn read_mask(&mut self, mask: &[u64]) -> u64 {
        let mut carry = false;
        for (bits, &mask) in self.bits.iter_mut().zip(mask) {
            let (sum, over) = bits.overflowing_add(*bits & mask);
            let (sum, carried) = sum.overflowing_add(u64::from(carry));
            *bits = sum | (*bits & !mask);
            carry = over | carried;
        }
        self.top = self.bits.iter().rposition(|&bits| bits != u64::MAX).map(|word| word * 64 + 63 - (!self.bits[word]).leading_zeros() as usize);
        self.bits.len() as u64
    }

    /// [`Self::read_mask`] over a list of positions in order: only the first in
    /// each stretch counts, and the rest of the stretch is skipped.
    fn read_each(&mut self, positions: &[u32]) -> u64 {
        let mut read = 0;
        // The positions before this are in a stretch read already.
        let mut through = 0;
        for &position in positions {
            let position = position as usize;
            read += 1;
            if position < through {
                continue;
            }
            match self.top {
                Some(top) if position <= top => {
                    let mut word = position / 64;
                    let mut zeros = !self.bits[word] & (u64::MAX << (position % 64));
                    while zeros == 0 {
                        word += 1;
                        read += 1;
                        zeros = !self.bits[word];
                    }
                    let end = word * 64 + zeros.trailing_zeros() as usize;
                    if end != position {
                        self.bits[end / 64] |= 1 << (end % 64);
                        self.bits[position / 64] &= !(1 << (position % 64));
                        if end == top {
                            self.top = Some(position);
                        }
                    }
                    through = end + 1;
                }
                Some(_) | None => {
                    self.bits[position / 64] &= !(1 << (position % 64));
                    self.top = Some(position);
                    // Every later position is in this last stretch.
                    return read;
                }
            }
        }
        read
    }

    /// 1 where the prefix through the run's unit `at` is one longer than the
    /// prefix before it, else 0.
    fn grows_at(&self, at: usize) -> usize {
        usize::from((self.bits[at / 64] >> (at % 64)) & 1 == 0)
    }

    /// The length with the whole run.
    fn total(&self) -> usize {
        self.bits.iter().map(|bits| bits.count_zeros() as usize).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The length of a longest common subsequence, from the table of the
    /// lengths over every pair of prefixes.
    fn longest(a: &[u64], b: &[u64]) -> usize {
        let mut row = vec![0usize; b.len() + 1];
        for x in a {
            let mut corner = 0;
            for (j, y) in b.iter().enumerate() {
                let above = row[j + 1];
                row[j + 1] = if x == y { corner + 1 } else { above.max(row[j]) };
                corner = above;
            }
        }
        row[b.len()]
    }

    /// Checks that `runs` pair equal units in order, touching runs joined, and
    /// as many of them as a longest common subsequence has.
    fn check(a: &[u64], b: &[u64], runs: &[Run], how: &str) {
        let (mut i, mut j, mut paired) = (0, 0, 0);
        for (k, run) in runs.iter().enumerate() {
            assert!(run.len > 0 && run.first >= i && run.other >= j, "{how}: run {k} of {runs:?}");
            assert!(k == 0 || (run.first, run.other) != (i, j), "{how}: runs {k} and the one before it touch, {runs:?}");
            assert_eq!(a[run.first..run.first + run.len], b[run.other..run.other + run.len], "{how}: run {k} of {runs:?}");
            (i, j) = (run.first + run.len, run.other + run.len);
            paired += run.len;
        }
        assert!(i <= a.len() && j <= b.len(), "{how}: {runs:?}");
        assert_eq!(paired, longest(a, b), "{how}: {a:?} against {b:?}");
    }

    /// Checks `a` against `b` as [`runs`] reads them, by Myers' difference
    /// alone, and by the bit-parallel halves alone.
    fn check_each_way(a: &[u64], b: &[u64]) {
        check(a, b, &runs(a, b), "both");
        let (by_steps, work) = pair_with(a, b, |_, _| u64::MAX);
        check(a, b, &by_steps, "Myers' difference");
        assert_eq!(work.words, 0);
        check(a, b, &pair_with(a, b, |_, _| 0).0, "the bit-parallel halves");
    }

    /// A sequence of numbers fixed by `seed`.
    struct Random(u64);

    impl Random {
        fn under(&mut self, most: usize) -> usize {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            let mixed = (self.0 ^ (self.0 >> 33)).wrapping_mul(0xFF51_AFD7_ED55_8CCD);
            usize::try_from((mixed ^ (mixed >> 33)) % most as u64).expect("under a count of units")
        }

        fn sequence(&mut self, len: usize, keys: usize) -> Vec<u64> {
            (0..len).map(|_| self.under(keys) as u64).collect()
        }

        /// `units` with about one in ten taken out, changed, or one of `keys`
        /// keys put before it.
        fn edited(&mut self, units: &[u64], keys: usize) -> Vec<u64> {
            let mut out = Vec::new();
            for &unit in units {
                match self.under(30) {
                    0 => {}
                    1 => out.push(unit + 1),
                    2 => out.extend([self.under(keys) as u64, unit]),
                    _ => out.push(unit),
                }
            }
            out
        }
    }

    /// The runs within pieces are the runs of each piece read alone, joined in
    /// order, on one core and across the cores; one piece over both sequences
    /// gives [`runs`].
    #[test]
    fn pieces_pair_each_among_themselves() {
        let mut random = Random(17);
        let a = random.sequence(200_000, 40);
        let b = random.edited(&a, 40);
        let alone = |pieces: &[(Range<usize>, Range<usize>)]| {
            let mut out = Vec::new();
            for (x, y) in pieces {
                for run in runs(&a[x.clone()], &b[y.clone()]) {
                    push(&mut out, Run { first: x.start + run.first, other: y.start + run.other, len: run.len });
                }
            }
            out
        };
        let short = (&a[..3000], &b[..3000]);
        assert_eq!(runs_within(short.0, short.1, &[(0..3000, 0..3000)]), runs(short.0, short.1));
        for count in [2, 40] {
            let pieces: Vec<(Range<usize>, Range<usize>)> =
                (0..count).map(|k| (k * a.len() / count..(k + 1) * a.len() / count, k * b.len() / count..(k + 1) * b.len() / count)).collect();
            let within = runs_within(&a, &b, &pieces);
            assert_eq!(within, alone(&pieces), "{count} pieces");
            assert!(within.iter().all(|run| pieces.iter().any(|(x, y)| x.contains(&run.first) && y.contains(&run.other))), "{count} pieces");
        }
    }

    #[test]
    fn small_sequences_pair_as_the_table_says() {
        check_each_way(&[], &[]);
        check_each_way(&[1, 2, 3], &[]);
        check_each_way(&[], &[1]);
        check_each_way(&[1, 2, 3], &[1, 2, 3]);
        check_each_way(&[1, 2, 3], &[4, 5, 6]);
        check_each_way(&[1, 2, 3, 4], &[2, 4]);
        check_each_way(&[2, 4], &[1, 2, 3, 4]);
        check_each_way(&[1, 2, 3], &[3, 2, 1]);
        assert_eq!(runs(&[1, 2, 3], &[1, 2, 3]), [Run { first: 0, other: 0, len: 3 }]);
        assert_eq!(runs(&[7, 1, 2, 9], &[1, 2, 8, 9]), [Run { first: 1, other: 0, len: 2 }, Run { first: 3, other: 3, len: 1 }]);
        assert_eq!(runs(&[1, 5, 2], &[1, 2]), [Run { first: 0, other: 0, len: 1 }, Run { first: 2, other: 1, len: 1 }]);
        // Every sequence of up to four units of two keys against every other.
        let every: Vec<Vec<u64>> =
            (0..=4usize).flat_map(|len| (0..1usize << len).map(move |bits| (0..len).map(|k| u64::from((bits >> k) & 1 == 1)).collect())).collect();
        for a in &every {
            for b in &every {
                check_each_way(a, b);
            }
        }
    }

    #[test]
    fn random_sequences_pair_as_the_table_says() {
        let mut random = Random(546);
        for round in 0..400 {
            let keys = [1, 2, 3, 8, 40, 400][round % 6];
            let (n, m) = (random.under(260), random.under(260));
            let (a, b) = (random.sequence(n, keys), random.sequence(m, keys));
            check_each_way(&a, &b);
            let edited = random.edited(&a, keys * 2);
            check_each_way(&a, &edited);
        }
    }

    /// Sequences over the words a bit vector is kept in, where a carry runs
    /// from word to word: one key alone, two keys in turn, a key met once in
    /// each word, and a long run between equal ends.
    #[test]
    fn sequences_of_many_words_pair_as_the_table_says() {
        let mut random = Random(7);
        for (n, m) in [(63, 64), (64, 65), (128, 129), (200, 640), (640, 200), (700, 700)] {
            check_each_way(&vec![5; n], &vec![5; m]);
            let turns = |len: usize| (0..len).map(|k| (k % 2) as u64).collect::<Vec<u64>>();
            check_each_way(&turns(n), &turns(m));
            let sparse = |len: usize, shift: usize| (0..len).map(|k| if (k + shift).is_multiple_of(64) { 1 } else { 100 + k as u64 }).collect::<Vec<u64>>();
            check_each_way(&sparse(n, 0), &sparse(m, 13));
            let (mut a, mut b) = (random.sequence(n, 3), random.sequence(m, 90));
            a.insert(0, 1000);
            b.insert(0, 1000);
            a.push(1001);
            b.push(1001);
            check_each_way(&a, &b);
        }
    }

    /// Sequences long enough for two cores pair as the table says, by each way, and
    /// the same on every run.
    #[test]
    fn long_sequences_pair_as_the_table_says() {
        let mut random = Random(29);
        for keys in [5, 60] {
            let a = random.sequence(9_000, keys);
            let other = random.sequence(8_500, keys);
            let edited = random.edited(&a, keys);
            assert!(words_of(a.len(), other.len()) >= ACROSS_FROM);
            for b in [&other, &edited] {
                let (found, work) = runs_and_work(&a, b);
                check(&a, b, &found, "both");
                assert_eq!(runs_and_work(&a, b), (found, work));
                check(&a, b, &pair_with(&a, b, |_, _| 0).0, "the bit-parallel halves");
            }
        }
    }

    /// Two sequences with little in common take no more work than the
    /// bit-parallel reading of them does by a small multiple, and two that are
    /// nearly the same take steps that grow with their length alone.
    #[test]
    fn the_work_is_bounded_either_way() {
        let mut random = Random(11);
        let (a, b) = (random.sequence(20_000, 4), random.sequence(20_000, 4));
        let (found, work) = runs_and_work(&a, &b);
        assert!(found.iter().map(|run| run.len).sum::<usize>() > 10_000, "four keys pair most units");
        let words = words_of(a.len(), b.len());
        assert!(work.words <= 4 * words && work.steps <= 8 * words, "{work:?} where one reading takes {words} words");
        let near = [&a[..3_000], &a[3_001..15_000], &[9][..], &a[15_000..]].concat();
        let (found, work) = runs_and_work(&a, &near);
        assert_eq!(found.iter().map(|run| run.len).sum::<usize>(), 19_999);
        assert_eq!(work.words, 0);
        assert!(work.steps < 200_000, "{work:?}");
    }
}
