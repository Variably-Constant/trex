//! What reading a field of the entropy alone in runs across the cores saves
//! against one walk over the input. Each file given is read at sizes from
//! 1 KiB to 32 MB, its first bytes where it holds that many and itself
//! repeated where it does not, and each size by three arms in turn, a
//! different arm first each round: the walk
//! (`spectral::analyze_needing_walked`), the runs (`spectral::analyze_needing`
//! asking for the entropy alone), and the walk again, the copy arm: what two
//! runs of one reading differ by. Below 1 MB an arm reads its input as many
//! times as make 1 MB and its time is the time of one read. Before any clock
//! the runs' field is held against the walk's, frame for frame.
//!
//! Each row gives the file, the bytes, the median over the rounds of each
//! arm's milliseconds, the runs over the walk as the median of each round's
//! ratio, and the lowest and highest of the walk again over the walk in one
//! round.
//!
//! Usage: `what_the_entropy_pass_across_the_cores_saves <rounds> <file>...`

use std::time::Instant;

use trex::spectral::{Needs, SpectralConfig, SpectralField, analyze_needing, analyze_needing_walked};

/// The sizes each file is read at.
const SIZES: [usize; 9] = [1 << 10, 4 << 10, 16 << 10, 64 << 10, 256 << 10, 1 << 20, 4 << 20, 16 << 20, 32 << 20];

fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted[sorted.len() / 2]
}

/// `len` bytes: the first of `bytes`, and `bytes` again from its start where
/// it holds fewer.
fn sized(bytes: &[u8], len: usize) -> Vec<u8> {
    bytes.iter().copied().cycle().take(len).collect()
}

/// The milliseconds one read of `input` takes by `read`, over `reps` reads in
/// a row, each field dropped after the clock stops.
fn timed(input: &[u8], reps: usize, read: impl Fn(&[u8]) -> SpectralField) -> f64 {
    let mut ms = 0.0;
    for _ in 0..reps {
        let clock = Instant::now();
        let field = read(input);
        ms += clock.elapsed().as_secs_f64() * 1e3;
        drop(std::hint::black_box(field));
    }
    ms / reps as f64
}

fn main() {
    let usage = "usage: what_the_entropy_pass_across_the_cores_saves <rounds> <file>...";
    let mut args = std::env::args().skip(1);
    let given = args.next().expect(usage);
    let rounds: usize = match given.parse() {
        Ok(rounds) => rounds,
        Err(why) => panic!("rounds is a count, not {given:?}: {why}"),
    };
    let files: Vec<String> = args.collect();
    assert!(!files.is_empty() && rounds > 0, "{usage}");
    let cfg = SpectralConfig::default();
    let alone = Needs { entropy: true, ..Needs::none() };
    let walk = |input: &[u8]| analyze_needing_walked(input, &cfg, alone);
    let runs = |input: &[u8]| analyze_needing(input, &cfg, alone);
    for file in &files {
        let bytes = match std::fs::read(file) {
            Ok(bytes) => bytes,
            Err(why) => panic!("cannot read {file}: {why}"),
        };
        assert!(!bytes.is_empty(), "{file} is empty");
        for len in SIZES {
            let input = sized(&bytes, len);
            let (walked, read_in_runs) = (walk(&input), runs(&input));
            assert!(
                read_in_runs.len == walked.len && read_in_runs.frames == walked.frames,
                "{file} at {len} bytes: the runs read the walk's field"
            );
            drop((walked, read_in_runs));
            let reps = ((1 << 20) / len).max(1);
            let mut times: [Vec<f64>; 3] =
                [Vec::with_capacity(rounds), Vec::with_capacity(rounds), Vec::with_capacity(rounds)];
            for round in 0..rounds {
                for k in 0..3 {
                    let arm = (round + k) % 3;
                    let ms = if arm == 1 { timed(&input, reps, runs) } else { timed(&input, reps, walk) };
                    times[arm].push(ms);
                }
            }
            let ratio: Vec<f64> = times[1].iter().zip(&times[0]).map(|(r, w)| r / w).collect();
            let copy: Vec<f64> = times[2].iter().zip(&times[0]).map(|(a, w)| a / w).collect();
            let (low, high) = copy.iter().fold((f64::INFINITY, 0.0f64), |(low, high), &c| (low.min(c), high.max(c)));
            println!(
                "{file}\t{len} B\twalk {:.4} ms\truns {:.4} ms\twalk again {:.4} ms\truns/walk {:.3}\tcopy {low:.3}-{high:.3}",
                median(&times[0]),
                median(&times[1]),
                median(&times[2]),
                median(&ratio)
            );
        }
    }
}
