//! Scheduler engagement probe: does the parallel scan's `JobPlan`
//! (K_outer = 0, LeafShape::PortCompute, the batch size the scan uses)
//! actually run leaves on more than one worker thread, or does it collapse
//! to inline serial execution? Counts the distinct worker thread ids that
//! run a leaf, and reports wall vs summed-busy time as a second check.
//!
//!   cargo run --release --example sched_probe

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use flynnel::JobPlan;
use flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf;

fn main() {
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);

    for &m in &[2048usize, 65_536, 2_000_000] {
        let mut v = vec![0u64; m];
        // Each leaf sends the id of the thread it ran on, gathered after the
        // dispatch, and adds the time it was busy.
        let (ran_on, leaves) = std::sync::mpsc::channel::<String>();
        let busy_ns = AtomicU64::new(0);

        // The exact plan shape the scan uses.
        let min_leaf = m.div_ceil(cores * 4).max(64);
        let plan = JobPlan::new(0, m as u32)
            .with_leaf_shape(flynnel::LeafShape::PortCompute)
            .with_estimated_per_item_ns(256);

        let wall = Instant::now();
        for_each_chunk_indexed_min_leaf(&plan, &mut v, min_leaf, |start, slots| {
            let t = Instant::now();
            let id = format!("{:?}", std::thread::current().id());
            // Real per-leaf work so a leaf is not instant (mirrors the
            // per-anchor match cost order of magnitude).
            for (i, s) in slots.iter_mut().enumerate() {
                let mut x = (start + i) as u64;
                for _ in 0..200 {
                    x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                }
                *s = x;
            }
            ran_on.send(id).expect("the leaves' thread ids are gathered after the dispatch");
            busy_ns.fetch_add(u64::try_from(t.elapsed().as_nanos()).expect("a leaf's nanoseconds fit in a u64"), Ordering::Relaxed);
        });
        let wall_ns = wall.elapsed().as_nanos();
        let busy = u128::from(busy_ns.load(Ordering::Relaxed));
        let n = leaves.try_iter().collect::<HashSet<String>>().len();

        println!(
            "m={m:>8}  min_leaf={min_leaf:>6}  distinct worker threads={n:>2}  busy/wall={:.2}x  {}",
            busy as f64 / wall_ns as f64,
            if n > 1 { "POOL ENGAGED" } else { "INLINE (serial) - pool NOT engaged" }
        );
    }
    println!("cores={cores}");
}
