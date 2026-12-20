//! A vector filled in runs across the cores.
//!
//! `vec![frame; n]` writes the whole vector on one core before any run starts,
//! so that one core takes every page fault, and each run then writes its part
//! a second time. Here each run writes straight into the vector's spare
//! capacity, so the core that fills a run is the first to touch its memory and
//! nothing is written twice.

// The `unsafe` here sets a vector's length once every slot is written: each run
// writes through a `Slots` that checks its bounds and is asserted full when the
// run ends, the runs are checked to cover every slot, and a run that panics
// leaves the length as it was, so what was written is never dropped on that path.
// A `Slots` reads back only a slot it has written.
#![allow(unsafe_code)]

use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicUsize, Ordering};

use flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf;
use flynnel::{DispatchProfile, JobPlan};

/// Where a run of [`filled`] writes its items, in order.
pub(crate) struct Slots<'v, T> {
    slots: &'v mut [MaybeUninit<T>],
    written: usize,
}

impl<T> Slots<'_, T> {
    /// Write the run's next item.
    ///
    /// # Panics
    ///
    /// The run is full.
    pub(crate) fn push(&mut self, item: T) {
        self.slots[self.written].write(item);
        self.written += 1;
    }

    /// How many items the run holds when full.
    pub(crate) fn len(&self) -> usize {
        self.slots.len()
    }

    /// How many items the run has written.
    pub(crate) fn written(&self) -> usize {
        self.written
    }

    /// The item the run wrote `index` places after its first.
    ///
    /// # Panics
    ///
    /// No item is written there yet.
    pub(crate) fn at(&self, index: usize) -> T
    where
        T: Copy,
    {
        assert!(index < self.written, "an item is read after it is written");
        // SAFETY: `push` writes the slots in order, so the first `written` of them
        // hold an item each.
        unsafe { self.slots[index].assume_init() }
    }
}

/// A plan for `items` items, of a time not known.
fn plan(items: usize) -> JobPlan {
    // A plan counts its items in a u32, and past that the count only sizes how
    // the work is shared, so it stops there.
    JobPlan::set_profile(0, items.min(u32::MAX as usize) as u32, DispatchProfile::Streaming)
}

/// A plan for `items` items that take about `ns` nanoseconds each. Without a time
/// the scheduler runs one item ahead of the rest to find it, so a dispatch of a
/// few long items is given theirs.
pub(crate) fn plan_taking(items: usize, ns: usize) -> JobPlan {
    plan(items).with_cost_ns_per_elem(ns.min(u32::MAX as usize) as u32)
}

/// `n` items written across the cores, in leaves of at least `leaf` the
/// scheduler cuts. `fill` takes the index of a leaf's first item and its slots,
/// and writes every one of them.
///
/// # Panics
///
/// A leaf leaves a slot empty, or `fill` panics.
#[track_caller]
pub(crate) fn filled<T, F>(n: usize, leaf: usize, fill: F) -> Vec<T>
where
    T: Send,
    F: Fn(usize, &mut Slots<'_, T>) + Sync,
{
    filled_under(|| plan(n), n, leaf, fill)
}

/// [`filled`], an item taking about `ns` nanoseconds.
#[track_caller]
pub(crate) fn filled_taking<T, F>(n: usize, leaf: usize, ns: usize, fill: F) -> Vec<T>
where
    T: Send,
    F: Fn(usize, &mut Slots<'_, T>) + Sync,
{
    filled_under(|| plan_taking(n, ns), n, leaf, fill)
}

/// `n` items made across the cores, each what `make` returns for its index, an item
/// taking about `ns` nanoseconds.
#[track_caller]
pub(crate) fn made_taking<T, F>(n: usize, ns: usize, make: F) -> Vec<T>
where
    T: Send,
    F: Fn(usize) -> T + Sync,
{
    filled_taking(n, 1, ns, |first, slots| {
        for k in first..first + slots.len() {
            slots.push(make(k));
        }
    })
}

/// [`filled`] under the plan `plan` makes, made only where the leaves are shared
/// across the cores. The scheduler keeps what it learns of a dispatch by the
/// line that called for it, so the line is the caller's through each of these.
#[track_caller]
fn filled_under<T, F>(plan: impl FnOnce() -> JobPlan, n: usize, leaf: usize, fill: F) -> Vec<T>
where
    T: Send,
    F: Fn(usize, &mut Slots<'_, T>) + Sync,
{
    let mut items: Vec<T> = Vec::with_capacity(n);
    let written = AtomicUsize::new(0);
    let fill_leaf = |from: usize, part: &mut [MaybeUninit<T>]| {
        let mut slots = Slots { slots: part, written: 0 };
        fill(from, &mut slots);
        assert_eq!(slots.written, slots.slots.len(), "a run fills every slot it holds");
        written.fetch_add(slots.written, Ordering::Relaxed);
    };
    let slots = &mut items.spare_capacity_mut()[..n];
    if n <= leaf {
        // One leaf or none is filled by the caller with no plan made, so no
        // pool starts and the CPU is not detected.
        if n > 0 {
            fill_leaf(0, slots);
        }
    } else {
        for_each_chunk_indexed_min_leaf(&plan(), slots, leaf, fill_leaf);
    }
    assert_eq!(written.into_inner(), n, "the leaves cover every slot");
    // SAFETY: the leaves hold disjoint parts of the first `n` slots of the spare
    // capacity, each was asserted to write every slot it holds, and what they
    // wrote comes to `n`, so they wrote all of them.
    unsafe { items.set_len(n) };
    items
}

/// A run's slots and what the run gave back.
struct Run<'v, T, R> {
    slots: &'v mut [MaybeUninit<T>],
    gave: Option<R>,
}

/// `n` items written in runs of exactly `run_len` across the cores, the last
/// run what is left, and what each run gave back, the runs in order. `fill`
/// takes the index of a run's first item and its slots, and writes every one of
/// them.
///
/// # Panics
///
/// A run leaves a slot empty, or `fill` panics.
#[track_caller]
pub(crate) fn filled_in_runs<T, R, F>(n: usize, run_len: usize, fill: F) -> (Vec<T>, Vec<R>)
where
    T: Send,
    R: Send,
    F: Fn(usize, &mut Slots<'_, T>) -> R + Sync,
{
    filled_in_runs_under(|| plan(n.div_ceil(run_len)), n, run_len, fill)
}

/// [`filled_in_runs`], an item taking about `ns` nanoseconds.
#[track_caller]
pub(crate) fn filled_in_runs_taking<T, R, F>(n: usize, run_len: usize, ns: usize, fill: F) -> (Vec<T>, Vec<R>)
where
    T: Send,
    R: Send,
    F: Fn(usize, &mut Slots<'_, T>) -> R + Sync,
{
    filled_in_runs_under(|| plan_taking(n.div_ceil(run_len), run_len.saturating_mul(ns)), n, run_len, fill)
}

/// [`filled_in_runs`] under the plan `plan` makes, made only where the runs are
/// shared across the cores.
#[track_caller]
fn filled_in_runs_under<T, R, F>(plan: impl FnOnce() -> JobPlan, n: usize, run_len: usize, fill: F) -> (Vec<T>, Vec<R>)
where
    T: Send,
    R: Send,
    F: Fn(usize, &mut Slots<'_, T>) -> R + Sync,
{
    let mut items: Vec<T> = Vec::with_capacity(n);
    let gave = extended_in_runs_under(plan, &mut items, n, run_len, fill);
    (items, gave)
}

/// `n` items written after the ones `items` has, in its spare capacity, as
/// [`filled_in_runs_taking`] writes them, the indices `fill` takes counted from
/// the first of the `n`: what each run gave back, the runs in order.
///
/// # Panics
///
/// A run leaves a slot empty, or `fill` panics.
#[track_caller]
pub(crate) fn extended_in_runs_taking<T, R, F>(items: &mut Vec<T>, n: usize, run_len: usize, ns: usize, fill: F) -> Vec<R>
where
    T: Send,
    R: Send,
    F: Fn(usize, &mut Slots<'_, T>) -> R + Sync,
{
    extended_in_runs_under(|| plan_taking(n.div_ceil(run_len), run_len.saturating_mul(ns)), items, n, run_len, fill)
}

/// [`extended_in_runs_taking`] under the plan `plan` makes, made only where the
/// runs are shared across the cores.
#[track_caller]
fn extended_in_runs_under<T, R, F>(plan: impl FnOnce() -> JobPlan, items: &mut Vec<T>, n: usize, run_len: usize, fill: F) -> Vec<R>
where
    T: Send,
    R: Send,
    F: Fn(usize, &mut Slots<'_, T>) -> R + Sync,
{
    items.reserve(n);
    let had = items.len();
    let mut runs: Vec<Run<'_, T, R>> = items.spare_capacity_mut()[..n].chunks_mut(run_len).map(|slots| Run { slots, gave: None }).collect();
    let fill_run = |r: usize, run: &mut Run<'_, T, R>| {
        let mut slots = Slots { slots: &mut *run.slots, written: 0 };
        let gave = fill(r * run_len, &mut slots);
        assert_eq!(slots.written, slots.slots.len(), "a run fills every slot it holds");
        run.gave = Some(gave);
    };
    match runs.len() {
        0 => {}
        // One run is filled by the caller with no plan made, so no pool starts
        // and the CPU is not detected.
        1 => fill_run(0, &mut runs[0]),
        _ => for_each_chunk_indexed_min_leaf(&plan(), &mut runs, 1, |first, part| {
            for (k, run) in part.iter_mut().enumerate() {
                fill_run(first + k, run);
            }
        }),
    }
    let gave: Vec<R> = runs.into_iter().map(|run| run.gave.expect("every run ran")).collect();
    // SAFETY: the runs cover the first `n` slots of the spare capacity past the
    // `had` items end to end, every run ran, and each was asserted to write
    // every slot it holds.
    unsafe { items.set_len(had + n) };
    gave
}

/// As many items as `lengths` sum to, written across the cores in runs of those
/// lengths, one after another, a run taking about `ns` nanoseconds. `fill` takes
/// a run's number and its slots, and writes every one of them.
///
/// # Panics
///
/// A run leaves a slot empty, or `fill` panics.
#[track_caller]
pub(crate) fn filled_by_lengths<T, F>(lengths: &[usize], ns: usize, fill: F) -> Vec<T>
where
    T: Send,
    F: Fn(usize, &mut Slots<'_, T>) + Sync,
{
    let n: usize = lengths.iter().sum();
    let mut items: Vec<T> = Vec::with_capacity(n);
    let mut runs: Vec<&mut [MaybeUninit<T>]> = Vec::with_capacity(lengths.len());
    let mut rest = &mut items.spare_capacity_mut()[..n];
    for &length in lengths {
        let (run, after) = rest.split_at_mut(length);
        runs.push(run);
        rest = after;
    }
    let written = AtomicUsize::new(0);
    let fill_run = |r: usize, run: &mut [MaybeUninit<T>]| {
        let mut slots = Slots { slots: run, written: 0 };
        fill(r, &mut slots);
        assert_eq!(slots.written, slots.slots.len(), "a run fills every slot it holds");
        written.fetch_add(slots.written, Ordering::Relaxed);
    };
    if let [run] = runs.as_mut_slice() {
        // One run is filled by the caller, and no pool starts for it.
        fill_run(0, run);
    } else {
        for_each_chunk_indexed_min_leaf(&plan_taking(runs.len(), ns), &mut runs, 1, |first, part| {
            for (k, run) in part.iter_mut().enumerate() {
                fill_run(first + k, run);
            }
        });
    }
    assert_eq!(written.into_inner(), n, "the runs cover every slot");
    // SAFETY: the runs cover the first `n` slots of the spare capacity end to
    // end, each that ran was asserted to write every slot it holds, and what
    // they wrote comes to `n`, so they wrote all of them.
    unsafe { items.set_len(n) };
    items
}

/// A run's slots of two vectors.
type SlotsOfTwo<'v, T, U> = (&'v mut [MaybeUninit<T>], &'v mut [MaybeUninit<U>]);

/// Two vectors with nothing in them and room for what `lengths` sum to, filled
/// across the cores in runs of those lengths, one after another, a run's items of
/// both at once, a run taking about `ns` nanoseconds. `fill` takes a run's number
/// and its slots of each vector, and writes every one of them.
///
/// # Panics
///
/// A vector has an item in it or has no such room, a run leaves a slot empty, or
/// `fill` panics.
#[track_caller]
pub(crate) fn fill_by_lengths<T, U, F>(left: &mut Vec<T>, right: &mut Vec<U>, lengths: &[(usize, usize)], ns: usize, fill: F)
where
    T: Send,
    U: Send,
    F: Fn(usize, &mut Slots<'_, T>, &mut Slots<'_, U>) + Sync,
{
    assert!(left.is_empty() && right.is_empty(), "the vectors are filled from their starts");
    let (n, m) = lengths.iter().fold((0, 0), |(n, m), &(a, b)| (n + a, m + b));
    let mut runs: Vec<SlotsOfTwo<'_, T, U>> = Vec::with_capacity(lengths.len());
    let (mut of_left, mut of_right) = (&mut left.spare_capacity_mut()[..n], &mut right.spare_capacity_mut()[..m]);
    for &(a, b) in lengths {
        let (run_left, rest) = of_left.split_at_mut(a);
        of_left = rest;
        let (run_right, rest) = of_right.split_at_mut(b);
        of_right = rest;
        runs.push((run_left, run_right));
    }
    let written = AtomicUsize::new(0);
    let fill_run = |r: usize, run: &mut SlotsOfTwo<'_, T, U>| {
        let mut slots = Slots { slots: &mut *run.0, written: 0 };
        let mut beside = Slots { slots: &mut *run.1, written: 0 };
        fill(r, &mut slots, &mut beside);
        assert!(slots.written == slots.slots.len() && beside.written == beside.slots.len(), "a run fills every slot it holds");
        written.fetch_add(slots.written + beside.written, Ordering::Relaxed);
    };
    if let [run] = runs.as_mut_slice() {
        // One run is filled by the caller, and no pool starts for it.
        fill_run(0, run);
    } else {
        for_each_chunk_indexed_min_leaf(&plan_taking(runs.len(), ns), &mut runs, 1, |first, part| {
            for (k, run) in part.iter_mut().enumerate() {
                fill_run(first + k, run);
            }
        });
    }
    assert_eq!(written.into_inner(), n + m, "the runs cover every slot");
    // SAFETY: the runs hold disjoint parts of the first `n` and `m` slots of the two
    // vectors' spare capacity, each that ran was asserted to write every slot it
    // holds, and what they wrote comes to `n + m`, so they wrote all of them.
    unsafe {
        left.set_len(n);
        right.set_len(m);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The items land in order at any run length, and each run gives back what
    /// it was given to give.
    #[test]
    fn the_runs_write_the_items_in_order() {
        for n in [0usize, 1, 2, 7, 4096, 100_003] {
            for run_len in [1usize, 2, 3, 64, 5000, 1 << 20] {
                if n > 4096 && run_len < 64 {
                    continue;
                }
                let (items, gave) = filled_in_runs(n, run_len, |from, slots| {
                    for k in 0..slots.len() {
                        slots.push((from + k) as u64 * 3);
                    }
                    from
                });
                assert_eq!(items, (0..n as u64).map(|i| i * 3).collect::<Vec<u64>>(), "{n} items in runs of {run_len}");
                assert_eq!(gave, (0..n).step_by(run_len).collect::<Vec<usize>>(), "{n} items in runs of {run_len}");
                let items = filled(n, run_len, |from, slots| {
                    for k in 0..slots.len() {
                        slots.push((from + k) as u64 * 5);
                    }
                });
                assert_eq!(items, (0..n as u64).map(|i| i * 5).collect::<Vec<u64>>(), "{n} items in leaves of {run_len}");
                let items = made_taking(n, run_len, |i| i as u64 * 9);
                assert_eq!(items, (0..n as u64).map(|i| i * 9).collect::<Vec<u64>>(), "{n} items of {run_len} ns");
                let mut items = vec![7u64; 3];
                let gave = extended_in_runs_taking(&mut items, n, run_len, n % 2 * 1_000_000, |from, slots| {
                    for k in 0..slots.len() {
                        slots.push((from + k) as u64);
                    }
                    from
                });
                assert_eq!(items, [7, 7, 7].into_iter().chain(0..n as u64).collect::<Vec<u64>>(), "{n} items after 3 in runs of {run_len}");
                assert_eq!(gave, (0..n).step_by(run_len).collect::<Vec<usize>>(), "{n} items after 3 in runs of {run_len}");
            }
        }
    }

    /// What a process's first dispatch takes beside the same items made on the calling
    /// thread, and what the dispatches after it take: `TREX_COLD_ITEMS` items that each
    /// spin `TREX_COLD_NS` nanoseconds, said to take long so that the pool takes them.
    /// The arms are, in order, the items on the calling thread, the same again as the
    /// copy, the first dispatch, the second, and one after fifty milliseconds of
    /// nothing. A process has one first dispatch, so a runner starts one a round, which
    /// `TREX_ROUND` numbers.
    ///
    /// With `TREX_WALK_MARKS` set each is between two marks, each a line written and a
    /// line waited for, so a runner that has the process reads what every thread of it
    /// has used at each: `mark`, then `begin`, or `end` with the round, the arm's place
    /// in it, its name, what it makes and its milliseconds.
    #[test]
    #[ignore = "a measurement of a process's first dispatch, of the items TREX_COLD_ITEMS and TREX_COLD_NS say"]
    fn what_a_processs_first_dispatch_takes() {
        let count = |name: &str| -> usize {
            match std::env::var(name) {
                Ok(value) => value.parse().unwrap_or_else(|why| panic!("{name} is {value:?}, which is no count: {why}")),
                Err(why) => panic!("{name} says no count: {why}"),
            }
        };
        let (items, ns, round) = (count("TREX_COLD_ITEMS"), count("TREX_COLD_NS"), count("TREX_ROUND"));
        let marked = std::env::var_os("TREX_WALK_MARKS").is_some();
        let mark = |what: std::fmt::Arguments<'_>| {
            if marked {
                println!("mark\t{what}");
                let mut back = String::new();
                std::io::stdin().read_line(&mut back).expect("a line is read back");
                assert!(!back.is_empty(), "the runner writes a line back at each mark");
            }
        };
        let spin = |k: usize| {
            let began = std::time::Instant::now();
            while began.elapsed().as_nanos() < ns as u128 {
                std::hint::spin_loop();
            }
            k
        };
        assert!(!flynnel::sched::arena::global_local_arena_started(), "no dispatch came before the first here");
        for (place, (arm, dispatched)) in [("here", false), ("copy", false), ("first", true), ("second", true), ("rested", true)].into_iter().enumerate() {
            if arm == "rested" {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            mark(format_args!("begin"));
            let began = std::time::Instant::now();
            let made: Vec<usize> = if dispatched { made_taking(items, 1_000_000, spin) } else { (0..items).map(spin).collect() };
            let ms = began.elapsed().as_secs_f64() * 1e3;
            mark(format_args!("end\t{round}\t{place}\t{arm}\t{items} items of {ns} ns\t{ms:.4}"));
            assert_eq!(made, (0..items).collect::<Vec<usize>>(), "{arm}");
            println!("cold\t{arm}\t{items}\t{ns}\t{ms:.4}");
        }
    }

    /// Runs of given lengths, empty ones among them, write the items in order.
    #[test]
    fn runs_of_given_lengths_write_the_items_in_order() {
        for lengths in [vec![], vec![0], vec![5], vec![0, 3, 0, 0, 7, 1, 0], (0..2000usize).map(|r| r % 13).collect::<Vec<usize>>()] {
            let starts: Vec<usize> = lengths
                .iter()
                .scan(0, |next, &length| {
                    let start = *next;
                    *next += length;
                    Some(start)
                })
                .collect();
            let n: usize = lengths.iter().sum();
            // A run given no time and one given a long one.
            for ns in [0, 1_000_000] {
                let items = filled_by_lengths(&lengths, ns, |r, slots| {
                    for k in 0..slots.len() {
                        slots.push((starts[r] + k) as u64 * 7);
                    }
                });
                assert_eq!(items, (0..n as u64).map(|i| i * 7).collect::<Vec<u64>>(), "{} runs", lengths.len());
            }
        }
    }

    /// Two vectors' items land in order at any lengths, a run of none among them,
    /// and each run reads back what it wrote, whether the runs are given no time or
    /// a long one.
    #[test]
    fn two_vectors_are_filled_by_their_lengths() {
        let many: Vec<(usize, usize)> = (0..300).map(|k| (k % 7, k % 3)).collect();
        for lengths in [vec![], vec![(3, 0)], vec![(0, 0), (5, 2), (0, 9), (1, 0)], many] {
            let starts: Vec<(usize, usize)> = lengths
                .iter()
                .scan((0, 0), |at, &(a, b)| {
                    let start = *at;
                    *at = (at.0 + a, at.1 + b);
                    Some(start)
                })
                .collect();
            let (n, m) = lengths.iter().fold((0, 0), |(n, m), &(a, b)| (n + a, m + b));
            for ns in [0, 1_000_000] {
                let (mut left, mut right): (Vec<u64>, Vec<String>) = (Vec::with_capacity(n), Vec::with_capacity(m));
                fill_by_lengths(&mut left, &mut right, &lengths, ns, |r, slots, beside| {
                    for k in 0..slots.len() {
                        slots.push((starts[r].0 + k) as u64 * 3);
                        assert_eq!((slots.written(), slots.at(0)), (k + 1, starts[r].0 as u64 * 3));
                    }
                    for k in 0..beside.len() {
                        beside.push((starts[r].1 + k).to_string());
                    }
                });
                assert_eq!(left, (0..n as u64).map(|i| i * 3).collect::<Vec<u64>>(), "{} runs", lengths.len());
                assert_eq!(right, (0..m).map(|i| i.to_string()).collect::<Vec<String>>(), "{} runs", lengths.len());
            }
        }
    }

    #[test]
    #[should_panic(expected = "a run fills every slot")]
    fn a_run_of_a_given_length_left_empty_panics() {
        filled_by_lengths::<u32, _>(&[3, 2], 1_000_000, |r, slots| {
            for _ in r..slots.len() {
                slots.push(1);
            }
        });
    }

    #[test]
    #[should_panic(expected = "a run fills every slot")]
    fn a_run_of_two_lengths_left_empty_panics() {
        let (mut left, mut right): (Vec<u8>, Vec<u8>) = (Vec::with_capacity(4), Vec::with_capacity(4));
        fill_by_lengths(&mut left, &mut right, &[(4, 4)], 1, |_, slots, _| {
            for _ in 0..4 {
                slots.push(1);
            }
        });
    }

    #[test]
    #[should_panic(expected = "an item is read after it is written")]
    fn a_slot_not_written_is_not_read() {
        filled::<u32, _>(4, 4, |_, slots| {
            slots.push(1);
            let next = slots.at(1);
            slots.push(next);
        });
    }

    #[test]
    #[should_panic(expected = "a run fills every slot")]
    fn a_run_that_leaves_a_slot_empty_panics() {
        filled_in_runs::<u32, (), _>(10, 4, |from, slots| {
            if from != 4 {
                for _ in 0..slots.len() {
                    slots.push(1);
                }
            }
        });
    }

    #[test]
    #[should_panic(expected = "a run fills every slot")]
    fn a_leaf_that_leaves_a_slot_empty_panics() {
        filled::<u32, _>(10, 4, |_, slots| {
            for _ in 1..slots.len() {
                slots.push(1);
            }
        });
    }

    #[test]
    #[should_panic(expected = "out of bounds")]
    fn a_run_that_writes_past_its_end_panics() {
        filled_in_runs::<u32, (), _>(4, 4, |_, slots| {
            for _ in 0..5 {
                slots.push(1);
            }
        });
    }
}
