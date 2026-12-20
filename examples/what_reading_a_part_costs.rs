//! How long the memory reading of a part of a file takes when the part's pairs
//! are counted from its bytes each time it is asked for, against reading it
//! from counts stored for each megabyte.
//!
//! For each file named, over its first 1 MB, 4 MB and 8 MB, a line gives:
//! - the bytes in the part and how many distances the reading counts;
//! - the milliseconds counting every distance's pairs over the part takes on
//!   one core, and on every core, one distance a core;
//! - the bytes stored counts take: a table of 256 x 256 counts, 8 bytes a
//!   count, for each distance and each run of `RUN` bytes;
//! - the milliseconds the part's reading out of those counts takes on one core:
//!   the runs' counts joined in order at each distance, and the information
//!   read from them;
//! - how many supertokens the part has, and the milliseconds reading every
//!   supertoken's own span takes on one core, each span's pairs counted from
//!   its bytes at every distance up to a quarter of its length.
//!
//! Tab-separated lines under a header line.
//!
//!     cargo run --release --example what_reading_a_part_costs -- <file>...

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use trex::dependence::{Pairs, information_at};
use trex::token::Token;

/// The bytes of input each stored count covers.
const RUN: usize = 1 << 20;

/// The bytes a table of all 256 x 256 counts takes, 8 bytes a count.
const TABLE: usize = 256 * 256 * 8;

/// The bytes of each part read, from the file's start.
const SIZES: [usize; 3] = [1 << 20, 4 << 20, 8 << 20];

/// The distances the memory reading counts over `units` units: 1, 2, 4, ...
/// up to a quarter of them.
fn distances(units: usize) -> Vec<usize> {
    std::iter::successors(Some(1usize), |&d| d.checked_mul(2)).take_while(|&d| d.saturating_mul(4) <= units).collect()
}

/// The pairs of a short span counted into tables that are cleared only where
/// the span reached.
struct Counter {
    counts: Vec<u32>,
    first: [u32; 256],
    second: [u32; 256],
    touched: Vec<usize>,
}

impl Counter {
    fn new() -> Counter {
        Counter { counts: vec![0; 1 << 16], first: [0; 256], second: [0; 256], touched: Vec::new() }
    }

    /// I(d) of `units` at `distance`: [`information_at`]'s reading, the terms
    /// added in the same order.
    fn information(&mut self, units: &[u8], distance: usize) -> Option<f64> {
        if distance == 0 || units.len() <= distance {
            return None;
        }
        for (&a, &b) in units.iter().zip(&units[distance..]) {
            let place = usize::from(a) * 256 + usize::from(b);
            if self.counts[place] == 0 {
                self.touched.push(place);
            }
            self.counts[place] += 1;
            self.first[usize::from(a)] += 1;
            self.second[usize::from(b)] += 1;
        }
        let n = (units.len() - distance) as f64;
        let entropy = |counts: &[u32]| -> (f64, f64) {
            counts.iter().filter(|&&count| count > 0).fold((0.0, 0.0), |(h, filled), &count| {
                let p = f64::from(count) / n;
                (h - p * p.log2(), filled + 1.0)
            })
        };
        let ((h_first, k_first), (h_second, k_second)) = (entropy(&self.first), entropy(&self.second));
        self.touched.sort_unstable();
        let (mut h_both, mut k_both) = (0.0, 0.0);
        for &place in &self.touched {
            let p = f64::from(self.counts[place]) / n;
            h_both -= p * p.log2();
            k_both += 1.0;
            self.counts[place] = 0;
        }
        self.touched.clear();
        self.first = [0; 256];
        self.second = [0; 256];
        let correction = ((k_first - 1.0) + (k_second - 1.0) - (k_both - 1.0)) / (2.0 * n * std::f64::consts::LN_2);
        Some(h_first + h_second - h_both + correction)
    }
}

/// The milliseconds `work` takes.
fn ms(work: impl FnOnce()) -> f64 {
    let clock = Instant::now();
    work();
    clock.elapsed().as_secs_f64() * 1e3
}

/// The milliseconds counting the pairs of `units` at each of `all` takes on
/// one core.
fn one_core(units: &[u8], all: &[usize]) -> f64 {
    ms(|| {
        for &d in all {
            std::hint::black_box(information_at(units, d));
        }
    })
}

/// The milliseconds counting the pairs of `units` at each of `all` takes, one
/// distance a core, on every core.
fn every_core(units: &[u8], all: &[usize]) -> f64 {
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    let next = AtomicUsize::new(0);
    ms(|| {
        std::thread::scope(|scope| {
            for _ in 0..cores.min(all.len()) {
                scope.spawn(|| {
                    while let Some(&d) = all.get(next.fetch_add(1, Ordering::Relaxed)) {
                        std::hint::black_box(information_at(units, d));
                    }
                });
            }
        });
    })
}

/// The milliseconds reading `units` from stored counts takes on one core: the
/// counts of its runs, which are made outside the clock, joined in order at
/// each distance and the information read.
fn joined(units: &[u8], all: &[usize]) -> f64 {
    let mut total = 0.0;
    for &d in all {
        let stored: Vec<Pairs> = units.chunks(RUN).map(|run| Pairs::of(d, run)).collect();
        total += ms(|| {
            let whole = stored.iter().fold(Pairs::empty(d), |run, next| run.join(next));
            std::hint::black_box(whole.information());
        });
    }
    total
}

fn main() {
    let files: Vec<String> = std::env::args().skip(1).collect();
    assert!(!files.is_empty(), "usage: what_reading_a_part_costs <file>...");
    println!("file\tbytes\tdistances\tone_core_ms\tevery_core_ms\tstored_bytes\tstored_per_byte\tjoined_ms\tsupertokens\tsupertokens_ms\tsupertokens_us_each");
    for path in &files {
        let whole = std::fs::read(path).unwrap_or_else(|err| panic!("{path}: {err}"));
        let name = std::path::Path::new(path).file_name().map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
        for size in SIZES.into_iter().filter(|&size| size <= whole.len()) {
            let bytes = &whole[..size];
            let all = distances(bytes.len());
            let toks: Vec<Token> = trex::lexer::lex(bytes);
            let supertokens = trex::supertoken::supertokens_from(&toks, bytes);
            let tiles: Vec<(usize, usize)> = trex::supertoken::tile_spans(&supertokens, bytes.len()).collect();
            let (one, every, join) = (one_core(bytes, &all), every_core(bytes, &all), joined(bytes, &all));
            let mut counter = Counter::new();
            let tiles_ms = ms(|| {
                for &(from, to) in &tiles {
                    for d in distances(to - from) {
                        std::hint::black_box(counter.information(&bytes[from..to], d));
                    }
                }
            });
            let runs = bytes.len().div_ceil(RUN);
            println!(
                "{name}\t{size}\t{}\t{one:.2}\t{every:.2}\t{}\t{:.2}\t{join:.2}\t{}\t{tiles_ms:.2}\t{:.3}",
                all.len(),
                runs * all.len() * TABLE,
                (runs * all.len() * TABLE) as f64 / size as f64,
                tiles.len(),
                tiles_ms * 1e3 / tiles.len().max(1) as f64,
            );
        }
        eprintln!("{name}: done");
    }
}
