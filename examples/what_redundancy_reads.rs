//! What the two redundancy readings make of real files, and what each costs.
//!
//! For each file named:
//! - the bits a byte takes under the file's own model of each order from 0 to
//!   3, its context the bytes before it, as many as the order or as many as
//!   there are, read three ways: static, from the whole file's counts with the
//!   byte counted in its own; leave-one-out, from those counts less the byte;
//!   and adaptive, from the counts of the bytes before it, the code length a
//!   coder of the model writes;
//! - the longest earlier copy at each byte, as `trex::redundancy::copies` reads
//!   it: its mean, median, 90th centile and largest, and the greedy parse over
//!   it, as the share of bytes its copies cover, the phrases it makes, and the
//!   mean of log2 of a copy's distance;
//! - the milliseconds each took.
//!
//! One tab-separated line a file, under a header line. Each file's end is
//! noted on standard error.
//!
//!     cargo run --release --example what_redundancy_reads -- <file>...

use std::collections::HashMap;
use std::time::Instant;

/// The bits each byte of `bytes` takes under a model of order `order` built
/// from the counts of `bytes`, read three ways, each estimate adding a half to
/// every one of the 256 counts of a context:
/// - static: the counts of the whole input, each byte included in the counts
///   that predict it;
/// - leave-one-out: the counts of the whole input less the byte being read;
/// - adaptive: the counts of the bytes before it, read in one pass, which is
///   the code length a coder of that model writes.
fn model_bits(bytes: &[u8], order: usize) -> (f64, f64, f64) {
    let context = |at: usize| -> u64 {
        let from = at.saturating_sub(order);
        bytes[from..at].iter().fold((at - from) as u64, |key, &b| (key << 8) | u64::from(b))
    };
    let mut with_byte: HashMap<u64, u32> = HashMap::new();
    let mut alone: HashMap<u64, u32> = HashMap::new();
    let mut adaptive = 0.0;
    for (at, &byte) in bytes.iter().enumerate() {
        let key = context(at);
        let both = with_byte.entry((key << 8) | u64::from(byte)).or_insert(0);
        let before = f64::from(*both);
        *both += 1;
        let total = alone.entry(key).or_insert(0);
        adaptive -= ((before + 0.5) / (f64::from(*total) + 128.0)).log2();
        *total += 1;
    }
    let (mut whole, mut left_out) = (0.0, 0.0);
    for (at, &byte) in bytes.iter().enumerate() {
        let key = context(at);
        let both = f64::from(with_byte[&((key << 8) | u64::from(byte))]);
        let total = f64::from(alone[&key]);
        whole -= (both / total).log2();
        left_out -= ((both - 1.0 + 0.5) / (total - 1.0 + 128.0)).log2();
    }
    (whole, left_out, adaptive)
}

fn main() {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    assert!(!paths.is_empty(), "usage: what_redundancy_reads <file>...");
    println!(
        "file\tbytes\tstatic0\tstatic1\tstatic2\tstatic3\tleft0\tleft1\tleft2\tleft3\tadapt0\tadapt1\tadapt2\tadapt3\tmodel_ms\tcopy_mean\tcopy_median\tcopy_p90\tcopy_most\tcovered\tphrases\tlog2_distance\tcopy_ms"
    );
    for (k, path) in paths.iter().enumerate() {
        let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
        assert!(!bytes.is_empty(), "{path} is empty");
        let name = std::path::Path::new(path).file_name().and_then(std::ffi::OsStr::to_str).expect("a file name");
        let n = bytes.len() as f64;
        let clock = Instant::now();
        let bits: Vec<(f64, f64, f64)> = (0..=3).map(|order| model_bits(&bytes, order)).collect();
        let column = |way: usize| -> String {
            bits.iter().map(|&(whole, left_out, adaptive)| format!("{:.3}", [whole, left_out, adaptive][way] / n)).collect::<Vec<_>>().join("\t")
        };
        let model_ms = clock.elapsed().as_secs_f64() * 1e3;
        let clock = Instant::now();
        let field = trex::redundancy::copies(&bytes).expect("a file under 4 GiB");
        let copy_ms = clock.elapsed().as_secs_f64() * 1e3;
        let whole = field.profile(0, bytes.len());
        let mut lengths = field.lengths.clone();
        let mean = lengths.iter().map(|&l| f64::from(l)).sum::<f64>() / n;
        lengths.sort_unstable();
        let centile = |c: usize| lengths[lengths.len() * c / 100];
        let copies: Vec<usize> =
            field.phrases.iter().map(|&at| at as usize).filter(|&at| field.lengths[at] >= trex::redundancy::COPY_FROM).collect();
        let distance: f64 = copies.iter().map(|&at| ((at - field.sources[at] as usize) as f64).log2()).sum();
        let mean_distance = if copies.is_empty() { 0.0 } else { distance / copies.len() as f64 };
        println!(
            "{name}\t{}\t{}\t{}\t{}\t{model_ms:.1}\t{mean:.2}\t{}\t{}\t{}\t{:.4}\t{}\t{mean_distance:.2}\t{copy_ms:.1}",
            bytes.len(),
            column(0),
            column(1),
            column(2),
            centile(50),
            centile(90),
            whole.longest,
            whole.copied as f64 / n,
            whole.phrases,
        );
        eprintln!("{name} read, {} of {}", k + 1, paths.len());
    }
}
