//! What reading an input's numbers costs, in one walk and in runs across the
//! cores, beside the magnitude field the same command reads.
//!
//! Usage: `what_the_numbers_fold_costs <file>... [--rounds N]`
//!
//! Each file is lexed once before any timing, and every arm reads that lex.
//! "walk" folds the number profile of every token in one walk
//! ([`trex::profile::fold_tokens`]); "again" runs the same walk a second time,
//! so set beside "walk" it shows how far apart two timings of one arm fall;
//! "across" reads runs of tokens across the cores and joins their readings
//! ([`trex::numbers::of_tokens`]); "magnitude" reads the magnitude field
//! `trex magnitude` reads over the significant tokens, the work the numbers
//! reading is added to. The profile read across the cores is checked against
//! the walk's first, and a row where it differs says so.
//!
//! Every arm runs in this process, each timed alone over as many passes as
//! [`INNER_TARGET_MS`] needs, and the order of the arms turns each round. The
//! report gives the walk's median time in milliseconds, and for each other
//! arm the median, the least and the most, over the rounds, of its time
//! divided by the walk's in the same round. Under 1 is faster than the walk.

use std::hint::black_box;
use std::time::Instant;

use trex::numbers::NumberProfile;
use trex::profile::{AxisCtx, fold_tokens};

/// How long one arm is timed for, in milliseconds.
const INNER_TARGET_MS: f64 = 100.0;

/// The arms, by the names the report gives them.
const ARMS: [&str; 4] = ["walk", "again", "across", "magnitude"];

/// Milliseconds one pass takes, read from as many passes as
/// [`INNER_TARGET_MS`] needs, with the first discarded.
fn timed_ms(run: &mut dyn FnMut() -> usize) -> f64 {
    black_box(run());
    let mut reps: u32 = 0;
    let t0 = Instant::now();
    let ms = loop {
        black_box(run());
        reps += 1;
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        if ms >= INNER_TARGET_MS {
            break ms;
        }
    };
    ms / f64::from(reps)
}

/// The middle of `values`, the mean of the two middle ones where they number
/// even.
fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let n = values.len();
    if n % 2 == 1 { values[n / 2] } else { (values[n / 2 - 1] + values[n / 2]) / 2.0 }
}

fn main() {
    let mut files = Vec::new();
    let mut rounds: usize = 7;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--rounds" => {
                let given = args.next().expect("--rounds takes a count");
                rounds = given.parse().unwrap_or_else(|why| panic!("--rounds takes a count, not {given:?}: {why}"));
            }
            _ => files.push(arg),
        }
    }
    assert!(!files.is_empty() && rounds > 0, "usage: what_the_numbers_fold_costs <file>... [--rounds N]");
    println!("file\tbytes\ttokens\tnumbers\twalk ms\tarm\tmedian ratio\tleast\tmost");
    for path in &files {
        let bytes = std::fs::read(path).unwrap_or_else(|why| panic!("{path}: {why}"));
        let toks = trex::lexer::lex(&bytes);
        let significant = trex::lattice::significant_lex(&bytes);
        let ctx = AxisCtx::new(&bytes);
        let walked: NumberProfile = fold_tokens(0, &toks, &ctx);
        let same = trex::numbers::of_tokens(&bytes, &toks) == walked;
        let mut times: Vec<[f64; 4]> = Vec::with_capacity(rounds);
        for round in 0..rounds {
            let mut row = [0.0f64; 4];
            for k in 0..ARMS.len() {
                let arm = (k + round) % ARMS.len();
                row[arm] = match arm {
                    0 | 1 => timed_ms(&mut || fold_tokens::<NumberProfile>(0, &toks, &ctx).count as usize),
                    2 => timed_ms(&mut || trex::numbers::of_tokens(&bytes, &toks).count as usize),
                    _ => timed_ms(&mut || trex::magnitude::analyze_across_cores(&significant, &bytes).n_tokens),
                };
            }
            times.push(row);
        }
        let mut walks: Vec<f64> = times.iter().map(|row| row[0]).collect();
        let walk_ms = median(&mut walks);
        for (arm, name) in ARMS.iter().enumerate().skip(1) {
            let mut ratios: Vec<f64> = times.iter().map(|row| row[arm] / row[0]).collect();
            let least = ratios.iter().copied().fold(f64::INFINITY, f64::min);
            let most = ratios.iter().copied().fold(0.0f64, f64::max);
            let middle = median(&mut ratios);
            let note = if arm == 2 && !same { "\tthe profile read across the cores differs from the walk's" } else { "" };
            println!(
                "{path}\t{}\t{}\t{}\t{walk_ms:.3}\t{name}\t{middle:.3}\t{least:.3}\t{most:.3}{note}",
                bytes.len(),
                toks.len(),
                walked.count
            );
        }
    }
}
