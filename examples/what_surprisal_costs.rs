//! What each byte model of the redundancy axis's surprisal costs over real
//! files, model by model, before one is built.
//!
//! For each file named and each order 0 to 3, two models of the bits each
//! byte takes, each estimate adding a half to every one of the 256 counts of a
//! context, as examples/what_redundancy_reads.rs reads them:
//! - leave-one-out: the whole file's counts, then each byte read under them
//!   less itself, two passes;
//! - adaptive: the counts of the bytes before each byte, one pass, the code
//!   length a coder of that model writes.
//!
//! Each is timed alone, the least of three runs in milliseconds, with the
//! contexts and the context-and-byte pairs it counts and its bits a byte.
//!
//! One tab-separated `cost` row a file, order and model, under a header line.
//! Each file's end is noted on standard error.
//!
//!     cargo run --release --example what_surprisal_costs -- <file>...

use std::collections::HashMap;
use std::time::Instant;

/// The key of the context of the byte at `at` under `order`: its bytes and
/// how many there are.
fn context(bytes: &[u8], at: usize, order: usize) -> u64 {
    let from = at.saturating_sub(order);
    bytes[from..at].iter().fold((at - from) as u64, |key, &b| (key << 8) | u64::from(b))
}

/// The leave-one-out model's bits for `bytes` at `order`, with the contexts
/// and the pairs it counts.
fn leave_one_out(bytes: &[u8], order: usize) -> (f64, usize, usize) {
    let mut with_byte: HashMap<u64, u32> = HashMap::new();
    let mut alone: HashMap<u64, u32> = HashMap::new();
    for (at, &byte) in bytes.iter().enumerate() {
        let key = context(bytes, at, order);
        *with_byte.entry((key << 8) | u64::from(byte)).or_insert(0) += 1;
        *alone.entry(key).or_insert(0) += 1;
    }
    let mut bits = 0.0;
    for (at, &byte) in bytes.iter().enumerate() {
        let key = context(bytes, at, order);
        let both = f64::from(with_byte[&((key << 8) | u64::from(byte))]);
        let total = f64::from(alone[&key]);
        bits -= ((both - 1.0 + 0.5) / (total - 1.0 + 128.0)).log2();
    }
    (bits, alone.len(), with_byte.len())
}

/// The adaptive model's bits for `bytes` at `order`, with the contexts and the
/// pairs it counts.
fn adaptive(bytes: &[u8], order: usize) -> (f64, usize, usize) {
    let mut with_byte: HashMap<u64, u32> = HashMap::new();
    let mut alone: HashMap<u64, u32> = HashMap::new();
    let mut bits = 0.0;
    for (at, &byte) in bytes.iter().enumerate() {
        let key = context(bytes, at, order);
        let both = with_byte.entry((key << 8) | u64::from(byte)).or_insert(0);
        let before = f64::from(*both);
        *both += 1;
        let total = alone.entry(key).or_insert(0);
        bits -= ((before + 0.5) / (f64::from(*total) + 128.0)).log2();
        *total += 1;
    }
    (bits, alone.len(), with_byte.len())
}

/// The least of three runs of `read` in milliseconds, with what it read.
fn least_of_three(read: impl Fn() -> (f64, usize, usize)) -> (f64, (f64, usize, usize)) {
    let mut best = f64::INFINITY;
    let mut found = (0.0, 0, 0);
    for _ in 0..3 {
        let clock = Instant::now();
        found = read();
        best = best.min(clock.elapsed().as_secs_f64() * 1e3);
    }
    (best, found)
}

fn main() {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    assert!(!paths.is_empty(), "usage: what_surprisal_costs <file>...");
    println!("row\tfile\tbytes\torder\tmodel\tbits_a_byte\tcontexts\tpairs\tms");
    for (k, path) in paths.iter().enumerate() {
        let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
        assert!(!bytes.is_empty(), "{path} is empty");
        let name = std::path::Path::new(path).file_name().and_then(std::ffi::OsStr::to_str).expect("a file name");
        let n = bytes.len() as f64;
        for order in 0..=3 {
            for (model, read) in [("left", leave_one_out as fn(&[u8], usize) -> (f64, usize, usize)), ("adapt", adaptive)] {
                let (ms, (bits, contexts, pairs)) = least_of_three(|| read(&bytes, order));
                println!("cost\t{name}\t{}\t{order}\t{model}\t{:.3}\t{contexts}\t{pairs}\t{ms:.1}", bytes.len(), bits / n);
            }
        }
        eprintln!("{name} read, {} of {}", k + 1, paths.len());
    }
}
