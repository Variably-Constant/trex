//! The copies of an input read across the cores: its suffix array, for each
//! suffix the nearest in the array on either side that starts before it, and
//! the bytes each shares with them. Every part is read in pieces a core takes on
//! its own, and the lengths and the sources are the ones
//! [`super::copies_in_one_walk`] reads.

use std::sync::atomic::{AtomicU32, Ordering};

use flynnel::sched::par_iter::{collect_indexed, for_each_chunk_indexed_min_leaf};

use super::{EMPTY, sa_is};
use crate::filled::plan_taking;

/// How the work is cut. The copies are the same however it is.
#[derive(Clone, Copy, Debug)]
pub(super) struct Parts {
    /// The suffixes one part of a sort takes, about.
    pub(super) sorted: usize,
    /// The suffixes a group has for its sort to go across the cores.
    pub(super) heavy: usize,
    /// The entries of the array one block of the search for neighbors takes.
    pub(super) block: usize,
    /// The bytes one run of the counts and of the lengths takes at the least.
    pub(super) run: usize,
}

/// How [`super::copies`] cuts the work.
pub(super) const PARTS: Parts = Parts { sorted: 1 << 15, heavy: 1 << 18, block: 1 << 14, run: 1 << 15 };

/// The buckets a suffix's first two bytes pick, the end of the input below
/// every byte.
const BUCKETS: usize = 256 * 257;

/// The bits a byte of a key takes: a byte or the end of the input.
const SYMBOL_BITS: u32 = 9;

/// How many cores the work is shared among.
fn cores() -> usize {
    crate::cores::count()
}

/// `n` values that threads write each in its own place, `value` in each.
fn atoms(n: usize, value: u32) -> Vec<AtomicU32> {
    let values = crate::filled::filled(n, 1 << 16, |_, slots| {
        for _ in 0..slots.len() {
            slots.push(value);
        }
    });
    values.into_iter().map(AtomicU32::new).collect()
}

/// The values of `atoms` once no thread writes them.
fn values(atoms: Vec<AtomicU32>) -> Vec<u32> {
    atoms.into_iter().map(AtomicU32::into_inner).collect()
}

/// The copies of `bytes`, which is not empty: each byte's longest earlier copy
/// and the byte it starts at.
pub(super) fn copies(bytes: &[u8], parts: Parts) -> (Vec<u32>, Vec<u32>) {
    let sa = suffixes(bytes, parts);
    let searching = crate::trace::phase("the copies: the nearest earlier suffixes, across the cores");
    let (mut lengths, mut sources) = neighbors(&sa, parts.block);
    drop((sa, searching));
    let _reading = crate::trace::phase("the copies: their lengths, across the cores");
    // A run's first suffixes are compared from their start, whatever they
    // share, so a core takes one run.
    let run = bytes.len().div_ceil(cores()).max(parts.run);
    lengths_of(bytes, &mut lengths, &mut sources, run);
    (lengths, sources)
}

/// The suffix array of `bytes`, which is not empty.
///
/// The suffixes are put in buckets by their first two bytes and each bucket is
/// sorted by its next few; the suffixes still tied are then sorted by the rank
/// of the suffix as many bytes on as they are known to share, which doubles what
/// they are sorted by, until none are tied. An input whose suffixes share so much
/// that few are told apart is sorted by [`sa_is`] instead, whose time does not
/// grow with what they share: where the first sort tells under one in 1024
/// apart, and where more than half are tied once two sorts in a row have told
/// under one in 64 of those they took apart, or 512 bytes have been read.
pub(super) fn suffixes(bytes: &[u8], parts: Parts) -> Vec<u32> {
    let n = bytes.len();
    let bits = (usize::BITS - (n - 1).leading_zeros()).max(1);
    // How many bytes past the first two a key has room for beside a suffix.
    let more = ((u64::BITS - bits) / SYMBOL_BITS) as usize;
    let counting = crate::trace::phase("the copies: the suffixes by their first two bytes, across the cores");
    let (mut sa, buckets) = by_two(bytes, parts.run);
    drop(counting);
    let sorting = crate::trace::phase("the copies: the suffixes sorted, across the cores");
    let rank = atoms(n, 0);
    let symbols = |suffix: u32| {
        let at = suffix as usize + 2;
        match bytes.get(at..at + more) {
            Some(whole) => whole.iter().fold(0u64, |key, &b| (key << SYMBOL_BITS) | (u64::from(b) + 1)),
            None => (at..at + more).fold(0u64, |key, k| (key << SYMBOL_BITS) | bytes.get(k).map_or(0, |&b| u64::from(b) + 1)),
        }
    };
    let mut tied = refined(&mut sa, &rank, &buckets, bits, &symbols, false, parts);
    drop(sorting);
    let _doubling = crate::trace::phase("the copies: the tied suffixes sorted by their ranks, across the cores");
    // The bytes a tied run's suffixes are known to share.
    let mut known = 2 + more;
    // How many suffixes are tied, and how many sorts in a row have told few of
    // them apart.
    let count = |tied: &[(u32, u32)]| tied.iter().map(|&(_, len)| len as usize).sum::<usize>();
    let (mut left, mut stuck) = (count(&tied), 0);
    if n - left + tied.len() < n / 1024 {
        drop((sa, rank, tied));
        return sa_is(bytes, u32::from(u8::MAX));
    }
    while !tied.is_empty() {
        if left > n / 2 && (known >= 512 || stuck == 2) {
            drop((sa, rank, tied));
            return sa_is(bytes, u32::from(u8::MAX));
        }
        let on = |suffix: u32| rank.get(suffix as usize + known).map_or(0, |rank| u64::from(rank.load(Ordering::Relaxed)));
        tied = refined(&mut sa, &rank, &tied, u32::BITS, &on, true, parts);
        known *= 2;
        let now = count(&tied);
        stuck = if now > left - left / 64 { stuck + 1 } else { 0 };
        left = now;
    }
    sa
}

/// The bucket of the suffix of `bytes` at `at`.
#[inline]
fn bucket(bytes: &[u8], at: usize) -> usize {
    usize::from(bytes[at]) * 257 + bytes.get(at + 1).map_or(0, |&b| usize::from(b) + 1)
}

/// The suffixes of `bytes` bucket by bucket, those of a bucket in the order they
/// start, and each bucket with a suffix: the place it starts at and its count.
fn by_two(bytes: &[u8], run: usize) -> (Vec<u32>, Vec<(u32, u32)>) {
    let n = bytes.len();
    let run = n.div_ceil(cores()).max(run);
    let runs = n.div_ceil(run);
    let span = |r: usize| r * run..((r + 1) * run).min(n);
    let mut next: Vec<Vec<u32>> = collect_indexed(&plan_taking(runs, run.saturating_mul(2)), runs, 1, |r| {
        let mut counts = vec![0u32; BUCKETS];
        for at in span(r) {
            counts[bucket(bytes, at)] += 1;
        }
        counts
    });
    // Where each run's suffixes of each bucket go: after the buckets before it,
    // and after the runs before it in its own.
    let mut buckets = Vec::new();
    let mut at = 0u32;
    for b in 0..BUCKETS {
        let first = at;
        for counts in &mut next {
            at += std::mem::replace(&mut counts[b], at);
        }
        if at > first {
            buckets.push((first, at - first));
        }
    }
    let sa = atoms(n, 0);
    let mut work: Vec<(usize, Vec<u32>)> = next.into_iter().enumerate().collect();
    for_each_chunk_indexed_min_leaf(&plan_taking(runs, run.saturating_mul(4)), &mut work, 1, |_, part| {
        for (r, next) in part {
            for at in span(*r) {
                let place = &mut next[bucket(bytes, at)];
                sa[*place as usize].store(at as u32, Ordering::Relaxed);
                *place += 1;
            }
        }
    });
    (values(sa), buckets)
}

/// One part of a sort: consecutive groups and the array's places from the
/// first's start to the last's end.
struct Part<'a> {
    groups: &'a [(u32, u32)],
    /// The place `slots` starts at.
    first: usize,
    slots: &'a mut [u32],
    /// A key for each of the groups' suffixes, where they are read before the
    /// part is sorted.
    keys: Vec<u64>,
    /// The groups of the part still tied.
    tied: Vec<(u32, u32)>,
}

impl Part<'_> {
    /// Whether the part is one group sorted across the cores.
    fn heavy(&self, parts: Parts) -> bool {
        self.groups.len() == 1 && self.slots.len() >= parts.heavy
    }
}

/// Sorts each of `groups`, runs of places in `sa` whose suffixes are tied so
/// far, by `key`, which is under 2^(64 - `shift`) and tells them apart past what
/// they share, and gives each suffix the rank of its place among them, one more
/// than the place its tied run starts at. Where the keys read the ranks, each is
/// read before any rank is written; where they do not, a part's keys are read as
/// it is sorted, and no more of them are kept. The groups still tied, in order.
fn refined(sa: &mut [u32], rank: &[AtomicU32], groups: &[(u32, u32)], shift: u32, key: &(impl Fn(u32) -> u64 + Sync), reads_ranks: bool, parts: Parts) -> Vec<(u32, u32)> {
    let mut cuts: Vec<std::ops::Range<usize>> = Vec::new();
    let (mut from, mut taken) = (0, 0usize);
    for (k, &(_, len)) in groups.iter().enumerate() {
        if k > from && taken + len as usize > parts.sorted {
            cuts.push(from..k);
            (from, taken) = (k, 0);
        }
        taken += len as usize;
    }
    cuts.push(from..groups.len());
    // The suffixes a part has, on average.
    let each = groups.iter().map(|&(_, len)| len as usize).sum::<usize>() / cuts.len();

    let (mut heavy, mut light): (Vec<Part<'_>>, Vec<Part<'_>>) = (Vec::new(), Vec::new());
    let (mut after, mut at) = (sa, 0usize);
    for cut in cuts {
        let groups = &groups[cut];
        let (Some(&(first, _)), Some(&(last, len))) = (groups.first(), groups.last()) else {
            continue;
        };
        let (first, end) = (first as usize, last as usize + len as usize);
        let (_, rest) = std::mem::take(&mut after).split_at_mut(first - at);
        let (slots, rest) = rest.split_at_mut(end - first);
        (after, at) = (rest, end);
        let part = Part { groups, first, slots, keys: Vec::new(), tied: Vec::new() };
        if part.heavy(parts) { heavy.push(part) } else { light.push(part) }
    }

    let keyed = |suffix: u32| (key(suffix) << shift) | u64::from(suffix);
    // A part's keys, in `keys`.
    let read = |part: &Part<'_>, keys: &mut Vec<u64>| {
        keys.clear();
        for &(start, len) in part.groups {
            let start = start as usize - part.first;
            keys.extend(part.slots[start..start + len as usize].iter().map(|&suffix| keyed(suffix)));
        }
    };
    // The keys of a part that is one heavy group, read across the cores.
    let read_across = |part: &Part<'_>| {
        crate::filled::filled(part.slots.len(), 1 << 14, |from, slots| {
            for &suffix in &part.slots[from..from + slots.len()] {
                slots.push(keyed(suffix));
            }
        })
    };
    if reads_ranks {
        for part in &mut heavy {
            part.keys = read_across(part);
        }
        for_each_chunk_indexed_min_leaf(&plan_taking(light.len(), each.saturating_mul(10)), &mut light, 1, |_, taken| {
            for part in taken {
                let mut keys = Vec::with_capacity(part.groups.iter().map(|&(_, len)| len as usize).sum());
                read(part, &mut keys);
                part.keys = keys;
            }
        });
    }
    for part in &mut heavy {
        let mut keys = if reads_ranks { std::mem::take(&mut part.keys) } else { read_across(part) };
        sort_across_cores(&mut keys);
        part.tied = ranked_across(rank, &keys, shift, part.first, part.slots, parts.sorted);
    }
    for_each_chunk_indexed_min_leaf(&plan_taking(light.len(), each.saturating_mul(50)), &mut light, 1, |_, taken| {
        let mut keys = Vec::new();
        for part in taken {
            if reads_ranks {
                keys = std::mem::take(&mut part.keys);
            } else {
                read(part, &mut keys);
            }
            let mut rest = &mut keys[..];
            for &(start, len) in part.groups {
                let (group, after) = rest.split_at_mut(len as usize);
                group.sort_unstable();
                let at = start as usize - part.first;
                ranked(rank, group, shift, start as usize, &mut part.slots[at..at + len as usize], &mut part.tied);
                rest = after;
            }
        }
    });
    heavy.append(&mut light);
    heavy.sort_unstable_by_key(|part| part.first);
    heavy.into_iter().flat_map(|part| part.tied).collect()
}

/// Writes `sorted`, the keys of the suffixes of the places from `place` on:
/// each suffix in its own of `slots` and its rank in `rank`, one more than the
/// place its run of one key starts at. Each run of more than one suffix is added
/// to `tied`.
fn ranked(rank: &[AtomicU32], sorted: &[u64], shift: u32, place: usize, slots: &mut [u32], tied: &mut Vec<(u32, u32)>) {
    let mask = (1u64 << shift) - 1;
    let mut at = 0;
    for run in sorted.chunk_by(|a, b| a >> shift == b >> shift) {
        let own = u32::try_from(place + at + 1).expect("a place within the array's width");
        for (slot, &packed) in slots[at..].iter_mut().zip(run) {
            let suffix = (packed & mask) as u32;
            *slot = suffix;
            rank[suffix as usize].store(own, Ordering::Relaxed);
        }
        if run.len() > 1 {
            tied.push((own - 1, run.len() as u32));
        }
        at += run.len();
    }
}

/// [`ranked`] across the cores, in pieces of about `piece` keys cut where the
/// key changes. The runs of more than one suffix, in order.
fn ranked_across(rank: &[AtomicU32], sorted: &[u64], shift: u32, place: usize, slots: &mut [u32], piece: usize) -> Vec<(u32, u32)> {
    /// The place a piece starts at, what it writes and reads, and its runs.
    struct Piece<'a> {
        place: usize,
        slots: &'a mut [u32],
        sorted: &'a [u64],
        tied: Vec<(u32, u32)>,
    }
    let mut pieces: Vec<Piece<'_>> = Vec::new();
    let (mut slots, mut sorted, mut place) = (slots, sorted, place);
    while !sorted.is_empty() {
        let about = piece.clamp(1, sorted.len());
        let tie = sorted[about - 1] >> shift;
        let len = about + sorted[about..].partition_point(|&key| key >> shift == tie);
        let (mine, rest) = std::mem::take(&mut slots).split_at_mut(len);
        let (keys, after) = sorted.split_at(len);
        pieces.push(Piece { place, slots: mine, sorted: keys, tied: Vec::new() });
        (slots, sorted, place) = (rest, after, place + len);
    }
    for_each_chunk_indexed_min_leaf(&plan_taking(pieces.len(), piece.saturating_mul(10)), &mut pieces, 1, |_, taken| {
        for piece in taken {
            ranked(rank, piece.sorted, shift, piece.place, piece.slots, &mut piece.tied);
        }
    });
    pieces.into_iter().flat_map(|piece| piece.tied).collect()
}

/// `keys`, each of them different, sorted across the cores: runs of them sorted
/// on their own, then cut at the same values and merged part by part.
pub(super) fn sort_across_cores(keys: &mut [u64]) {
    /// The keys each run has at the least.
    const RUN: usize = 1 << 13;
    /// The keys of a run that pick where the runs are cut.
    const SAMPLES: usize = 32;
    let parts = cores().min(keys.len() / RUN);
    if parts < 2 {
        keys.sort_unstable();
        return;
    }
    let run = keys.len().div_ceil(parts);
    let mut runs: Vec<&mut [u64]> = keys.chunks_mut(run).collect();
    for_each_chunk_indexed_min_leaf(&plan_taking(runs.len(), run.saturating_mul(40)), &mut runs, 1, |_, taken| {
        for run in taken {
            run.sort_unstable();
        }
    });
    let runs: Vec<&[u64]> = keys.chunks(run).collect();
    let mut sample: Vec<u64> = runs.iter().flat_map(|run| (0..SAMPLES).map(|k| run[k * run.len() / SAMPLES])).collect();
    sample.sort_unstable();
    let cuts: Vec<u64> = (1..parts).map(|p| sample[p * sample.len() / parts]).collect();
    let bounds: Vec<Vec<usize>> = runs
        .iter()
        .map(|run| std::iter::once(0).chain(cuts.iter().map(|&cut| run.partition_point(|&key| key < cut))).chain([run.len()]).collect())
        .collect();
    let mut merged = vec![0u64; keys.len()];
    let mut work: Vec<(usize, &mut [u64])> = Vec::with_capacity(parts);
    let mut rest = &mut merged[..];
    for p in 0..parts {
        let (mine, after) = std::mem::take(&mut rest).split_at_mut(bounds.iter().map(|of_run| of_run[p + 1] - of_run[p]).sum());
        rest = after;
        work.push((p, mine));
    }
    for_each_chunk_indexed_min_leaf(&plan_taking(parts, run.saturating_mul(10)), &mut work, 1, |_, taken| {
        for (p, mine) in taken {
            let mut at = 0;
            for (run, of_run) in runs.iter().zip(&bounds) {
                let piece = &run[of_run[*p]..of_run[*p + 1]];
                mine[at..at + piece.len()].copy_from_slice(piece);
                at += piece.len();
            }
            // The pieces are sorted, and the stable sort merges sorted runs.
            mine.sort();
        }
    });
    keys.copy_from_slice(&merged);
}

/// One block of the array, for the search for neighbors.
struct Block {
    /// The suffix of the block that starts first.
    least: u32,
    /// The suffixes that start before every one before them in the block, in
    /// order.
    opening: Vec<u32>,
    /// The suffixes that start before every one after them in the block, in
    /// order.
    closing: Vec<u32>,
}

/// For the suffix at each byte, the nearest before it in the array `sa` that
/// starts before it, and the nearest after it, [`EMPTY`] where there is none;
/// the array read in blocks of `block` entries across the cores.
///
/// A block's own entries give both where they can: an entry popped by a later
/// one that starts before it has that one after it, and the entry below an entry
/// on the stack is the nearest before it. What is left has its neighbor in
/// another block, the nearest one with an entry that starts early enough, and the
/// block's entries that start before every one on their side name it.
fn neighbors(sa: &[u32], block: usize) -> (Vec<u32>, Vec<u32>) {
    let n = sa.len();
    let (left, right) = (atoms(n, EMPTY), atoms(n, EMPTY));
    let count = n.div_ceil(block);
    let blocks: Vec<Block> = collect_indexed(&plan_taking(count, block.saturating_mul(10)), count, 1, |b| {
        let mut stack: Vec<u32> = Vec::new();
        let mut opening = Vec::new();
        for &suffix in &sa[b * block..((b + 1) * block).min(n)] {
            while let Some(&top) = stack.last()
                && top > suffix
            {
                stack.pop();
                right[top as usize].store(suffix, Ordering::Relaxed);
            }
            match stack.last() {
                Some(&top) => left[suffix as usize].store(top, Ordering::Relaxed),
                None => opening.push(suffix),
            }
            stack.push(suffix);
        }
        Block { least: stack[0], opening, closing: stack }
    });

    // The nearest block on either side of each whose least is less than its own.
    let nearest = |order: &mut dyn Iterator<Item = usize>| {
        let mut near: Vec<Option<usize>> = vec![None; count];
        let mut stack: Vec<usize> = Vec::new();
        for b in order {
            while let Some(&top) = stack.last()
                && blocks[top].least > blocks[b].least
            {
                stack.pop();
            }
            near[b] = stack.last().copied();
            stack.push(b);
        }
        near
    };
    let before = nearest(&mut (0..count));
    let after = nearest(&mut (0..count).rev());
    let mut each: Vec<usize> = (0..count).collect();
    for_each_chunk_indexed_min_leaf(&plan_taking(count, block), &mut each, 1, |_, taken| {
        for &mut b in taken {
            // The suffixes ask in the order they start later to earlier, so a
            // block passed over for one is passed over for the rest.
            let mut at = b.checked_sub(1);
            for &suffix in &blocks[b].opening {
                while let Some(k) = at
                    && blocks[k].least > suffix
                {
                    at = before[k];
                }
                let Some(k) = at else { break };
                let closing = &blocks[k].closing;
                left[suffix as usize].store(closing[closing.partition_point(|&other| other < suffix) - 1], Ordering::Relaxed);
            }
            let mut at = (b + 1 < count).then_some(b + 1);
            for &suffix in blocks[b].closing.iter().rev() {
                while let Some(k) = at
                    && blocks[k].least > suffix
                {
                    at = after[k];
                }
                let Some(k) = at else { break };
                let opening = &blocks[k].opening;
                right[suffix as usize].store(opening[opening.partition_point(|&other| other > suffix)], Ordering::Relaxed);
            }
        }
    });
    (values(left), values(right))
}

/// The copies' lengths in place of `left` and their sources in place of
/// `right`, the neighbors of each byte's suffix, read in runs of `run` bytes
/// across the cores: the bytes shared with the one that shares most, the one on
/// the left where both share as many.
///
/// A byte's suffix and its neighbor on a side share at least one byte less than
/// those of the byte before it, whose neighbor, a byte on, is one such suffix.
fn lengths_of(bytes: &[u8], left: &mut [u32], right: &mut [u32], run: usize) {
    let mut work: Vec<(usize, &mut [u32], &mut [u32])> =
        left.chunks_mut(run).zip(right.chunks_mut(run)).enumerate().map(|(r, (left, right))| (r * run, left, right)).collect();
    for_each_chunk_indexed_min_leaf(&plan_taking(work.len(), run.saturating_mul(20)), &mut work, 1, |_, taken| {
        for (from, left, right) in taken {
            let (mut on_left, mut on_right) = (0usize, 0usize);
            for (k, (left, right)) in left.iter_mut().zip(right.iter_mut()).enumerate() {
                let at = *from + k;
                let (before, after) = (*left, *right);
                on_left = if before == EMPTY { 0 } else { shared(bytes, before as usize, at, on_left.saturating_sub(1)) };
                on_right = if after == EMPTY { 0 } else { shared(bytes, after as usize, at, on_right.saturating_sub(1)) };
                let (length, source) = match (on_left, on_right) {
                    (0, 0) => (0, at as u32),
                    (l, r) if l >= r => (l as u32, before),
                    (_, r) => (r as u32, after),
                };
                (*left, *right) = (length, source);
            }
        }
    });
}

/// How many bytes the suffixes of `bytes` at `a` and at `b`, the later of the
/// two, share, `known` of them at the least.
#[inline]
fn shared(bytes: &[u8], a: usize, b: usize, known: usize) -> usize {
    let mut len = known;
    while let (Some(x), Some(y)) = (bytes[a + len..].first_chunk::<8>(), bytes[b + len..].first_chunk::<8>()) {
        let apart = u64::from_le_bytes(*x) ^ u64::from_le_bytes(*y);
        if apart != 0 {
            return len + apart.trailing_zeros() as usize / 8;
        }
        len += 8;
    }
    while b + len < bytes.len() && bytes[a + len] == bytes[b + len] {
        len += 1;
    }
    len
}
