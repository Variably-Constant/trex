//! A vector sorted across the cores.
//!
//! Runs of it are sorted on their own, and then merged two at a time until one is
//! left. A merge is cut into pieces that are merged on their own, so the last one,
//! of the whole vector, is read across the cores as the first are.

use std::cmp::Ordering;
use std::ops::Range;

use flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf;

use crate::filled::{filled_by_lengths, plan_taking};

/// About how many nanoseconds a sort takes one core from which it is made across
/// the cores.
const ACROSS_NS: usize = 4_000_000;

/// How many items of a merge's first run one of its pieces has.
const PIECE: usize = 1 << 12;

/// `items` in the order `by` gives, a comparison taking about `ns` nanoseconds,
/// which only says how the work is shared. Items that compare equal are in no
/// order of their own.
pub(crate) fn sorted_by<T, F>(mut items: Vec<T>, ns: usize, by: F) -> Vec<T>
where
    T: Copy + Send + Sync,
    F: Fn(&T, &T) -> Ordering + Sync,
{
    // How many times an item of a sort this long is compared.
    let rounds = usize::BITS as usize - items.len().leading_zeros() as usize;
    if items.len().saturating_mul(rounds * ns) < ACROSS_NS {
        items.sort_unstable_by(&by);
        return items;
    }
    let cores = crate::cores::count();
    let run = items.len().div_ceil(cores.next_power_of_two());
    in_runs(items, run, PIECE, ns, &by)
}

/// [`sorted_by`] from runs of `run` items, its merges cut into pieces of `piece`.
fn in_runs<T, F>(mut items: Vec<T>, run: usize, piece: usize, ns: usize, by: &F) -> Vec<T>
where
    T: Copy + Send + Sync,
    F: Fn(&T, &T) -> Ordering + Sync,
{
    let rounds = usize::BITS as usize - run.leading_zeros() as usize;
    let mut runs: Vec<&mut [T]> = items.chunks_mut(run).collect();
    let plan = plan_taking(runs.len(), run.saturating_mul(rounds * ns));
    for_each_chunk_indexed_min_leaf(&plan, &mut runs, 1, |_, part| {
        for run in part.iter_mut() {
            run.sort_unstable_by(by);
        }
    });
    let mut width = run;
    while width < items.len() {
        items = merged(&items, width, piece, ns, by);
        width = width.saturating_mul(2);
    }
    items
}

/// `items`, sorted in runs of `width`, with each two runs next to each other merged
/// into one.
fn merged<T, F>(items: &[T], width: usize, piece: usize, ns: usize, by: &F) -> Vec<T>
where
    T: Copy + Send + Sync,
    F: Fn(&T, &T) -> Ordering + Sync,
{
    let n = items.len();
    // The pieces of the merges: what each takes of its first run and of its second.
    let mut pieces: Vec<(Range<usize>, Range<usize>)> = Vec::new();
    for start in (0..n).step_by(width.saturating_mul(2)) {
        let middle = start.saturating_add(width).min(n);
        let end = middle.saturating_add(width).min(n);
        let (mut a, mut b) = (start, middle);
        while a < middle {
            let a_to = (a + piece).min(middle);
            // The second run's items that come before the next piece's first.
            let b_to = if a_to == middle { end } else { b + items[b..end].partition_point(|item| by(item, &items[a_to]).is_lt()) };
            pieces.push((a..a_to, b..b_to));
            (a, b) = (a_to, b_to);
        }
    }
    let lengths: Vec<usize> = pieces.iter().map(|(a, b)| a.len() + b.len()).collect();
    filled_by_lengths(&lengths, (2 * piece).saturating_mul(ns), |p, slots| {
        let (mut a, mut b) = (&items[pieces[p].0.clone()], &items[pieces[p].1.clone()]);
        while let (Some(first), Some(second)) = (a.first(), b.first()) {
            if by(second, first).is_lt() {
                slots.push(*second);
                b = &b[1..];
            } else {
                slots.push(*first);
                a = &a[1..];
            }
        }
        for item in a.iter().chain(b) {
            slots.push(*item);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The items are in order at any length, in runs and pieces of any length, with
    /// items that compare equal among them, and the same ones.
    #[test]
    fn a_sort_in_runs_is_the_sort() {
        let mut state = 7u64;
        let mut next = || {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            state >> 33
        };
        for n in [0usize, 1, 2, 3, 8, 100, 1000, 5000] {
            for below in [3u64, 50, 1 << 30] {
                let items: Vec<(u64, usize)> = (0..n).map(|k| (next() % below, k)).collect();
                let mut want = items.clone();
                want.sort_unstable();
                for (run, piece) in [(1, 1), (2, 1), (3, 2), (7, 4), (64, 5), (1000, 100)] {
                    assert_eq!(in_runs(items.clone(), run, piece, 1, &|a, b| a.cmp(b)), want, "{n} items under {below} in runs of {run}");
                    let keys: Vec<u64> = in_runs(items.clone(), run, piece, 1, &|a, b| a.0.cmp(&b.0)).iter().map(|item| item.0).collect();
                    assert_eq!(keys, want.iter().map(|item| item.0).collect::<Vec<u64>>(), "{n} keys under {below} in runs of {run}");
                }
                assert_eq!(sorted_by(items.clone(), 1, |a, b| a.cmp(b)), want, "{n} items under {below}");
                assert_eq!(sorted_by(items, 1_000_000, |a, b| a.cmp(b)), want, "{n} items under {below} across the cores");
            }
        }
    }
}
