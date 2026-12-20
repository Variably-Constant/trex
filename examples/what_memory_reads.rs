//! What the memory readings make of real files, and what each costs, before
//! any is built into the lattice.
//!
//! For each file named, over its bytes and over its significant tokens' kinds:
//! - the mutual information I(d), in bits, between the unit at a place and the
//!   unit d places on, at d = 1, 2, 4, ... up to the largest power of two at
//!   most a quarter of the units, read from the pair counts as the plug-in
//!   estimate plus Miller and Madow's correction for the bins a finite count
//!   fills, beside the same of the units shuffled, which is the memory chance
//!   alone leaves after the correction;
//! - the decay of I(d) from the reach gravity reads, 64 bytes or 32 tokens: the
//!   fit of log2 I against d, an exponential decay, and against log2 d, a power
//!   law, each line's slope and the share of log2 I's spread it explains;
//! - the Hurst exponent by detrended fluctuation, of the byte values and of the
//!   tokens' magnitudes: at each window of 2^k units from 4 to a quarter of the
//!   units, the root mean square of what a line fitted in each window leaves of
//!   the running sum, and the slope of its log2 against the window's;
//! - the milliseconds each took.
//!
//! Tab-separated lines under a header line, the first field naming the row:
//! `mi` rows (file, unit, units, d, I, I of the shuffle), `decay` rows (file,
//! unit, units, fit, slope, share explained, gaps fitted) and `hurst` rows
//! (file, signal, units, H, share explained, windows, milliseconds). Each
//! file's end is noted on standard error.
//!
//!     cargo run --release --example what_memory_reads -- <file>...

use std::time::Instant;

/// The mutual information between the unit at each place of `units` and the
/// unit `d` places on, in bits: the plug-in estimate plus Miller and Madow's
/// correction, `symbols` being one more than the largest unit.
fn mutual_information(units: &[u32], symbols: usize, d: usize) -> f64 {
    let pairs = units.len() - d;
    let mut joint = vec![0u32; symbols * symbols];
    let (mut left, mut right) = (vec![0u32; symbols], vec![0u32; symbols]);
    for (&a, &b) in units.iter().zip(&units[d..]) {
        joint[a as usize * symbols + b as usize] += 1;
        left[a as usize] += 1;
        right[b as usize] += 1;
    }
    let n = pairs as f64;
    let entropy = |counts: &[u32]| -> (f64, usize) {
        let mut h = 0.0;
        let mut filled = 0;
        for &c in counts.iter().filter(|&&c| c > 0) {
            let p = f64::from(c) / n;
            h -= p * p.log2();
            filled += 1;
        }
        (h, filled)
    };
    let ((ha, ka), (hb, kb), (hab, kab)) = (entropy(&left), entropy(&right), entropy(&joint));
    let plug_in = ha + hb - hab;
    let correction = (ka as f64 - 1.0 + kb as f64 - 1.0 - (kab as f64 - 1.0)) / (2.0 * n * std::f64::consts::LN_2);
    plug_in + correction
}

/// `units` in an order drawn by splitmix64 from `seed`.
fn shuffled(units: &[u32], seed: u64) -> Vec<u32> {
    let mut out = units.to_vec();
    let mut state = seed;
    for i in (1..out.len()).rev() {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        out.swap(i, ((z ^ (z >> 31)) % (i as u64 + 1)) as usize);
    }
    out
}

/// The least-squares line through `points`: its slope and the share of the
/// second coordinate's spread it explains.
fn line(points: &[(f64, f64)]) -> (f64, f64) {
    let n = points.len() as f64;
    let (mx, my) = (points.iter().map(|p| p.0).sum::<f64>() / n, points.iter().map(|p| p.1).sum::<f64>() / n);
    let sxy: f64 = points.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    let sxx: f64 = points.iter().map(|p| (p.0 - mx) * (p.0 - mx)).sum();
    let syy: f64 = points.iter().map(|p| (p.1 - my) * (p.1 - my)).sum();
    let slope = sxy / sxx;
    (slope, if syy > 0.0 { slope * sxy / syy } else { 1.0 })
}

/// The Hurst exponent of `x` by detrended fluctuation of order one, the share
/// of the log fluctuation's spread its line explains, and the windows read.
fn hurst(x: &[f64]) -> (f64, f64, usize) {
    let mut running = Vec::with_capacity(x.len());
    let mut sum = 0.0;
    for &v in x {
        sum += v;
        running.push(sum);
    }
    let mut points = Vec::new();
    let mut s = 4;
    while s <= running.len() / 4 {
        // The line fitted over t = 0..s to each window's running sum, from the
        // window's sums of y and of t y; t's own sums are closed forms.
        let sf = s as f64;
        let (st, stt) = (sf * (sf - 1.0) / 2.0, (sf - 1.0) * sf * (2.0 * sf - 1.0) / 6.0);
        let det = sf * stt - st * st;
        let mut left_over = 0.0;
        let windows = running.len() / s;
        for window in running.chunks_exact(s) {
            let (mut sy, mut sty, mut syy) = (0.0, 0.0, 0.0);
            for (t, &y) in window.iter().enumerate() {
                sy += y;
                sty += t as f64 * y;
                syy += y * y;
            }
            let b = (sf * sty - st * sy) / det;
            let a = (sy - b * st) / sf;
            left_over += syy - a * sy - b * sty;
        }
        let fluctuation = (left_over.max(0.0) / (windows * s) as f64).sqrt();
        if fluctuation > 0.0 {
            points.push((sf.log2(), fluctuation.log2()));
        }
        s *= 2;
    }
    if points.len() < 2 {
        return (f64::NAN, f64::NAN, points.len());
    }
    let (h, share) = line(&points);
    (h, share, points.len())
}

/// The `mi` and `decay` rows of one kind of unit of one file.
fn memory_rows(name: &str, unit: &str, units: &[u32], reach: usize) {
    let symbols = units.iter().copied().max().map_or(1, |m| m as usize + 1);
    let control = shuffled(units, 0x5eed);
    let clock = Instant::now();
    let mut decay = Vec::new();
    let mut d = 1;
    while d <= units.len() / 4 {
        let mi = mutual_information(units, symbols, d);
        let chance = mutual_information(&control, symbols, d);
        println!("mi\t{name}\t{unit}\t{}\t{d}\t{mi:.6}\t{chance:.6}", units.len());
        if d >= reach && mi > 0.0 {
            decay.push((d as f64, mi.log2()));
        }
        d *= 2;
    }
    let ms = clock.elapsed().as_secs_f64() * 1e3;
    if decay.len() >= 2 {
        let (exp_slope, exp_share) = line(&decay);
        let power: Vec<(f64, f64)> = decay.iter().map(|&(d, y)| (d.log2(), y)).collect();
        let (pow_slope, pow_share) = line(&power);
        println!("decay\t{name}\t{unit}\t{}\texponential\t{exp_slope:.6}\t{exp_share:.4}\t{}\t{ms:.1}", units.len(), decay.len());
        println!("decay\t{name}\t{unit}\t{}\tpower\t{pow_slope:.6}\t{pow_share:.4}\t{}\t{ms:.1}", units.len(), decay.len());
    }
}

fn main() {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    assert!(!paths.is_empty(), "usage: what_memory_reads <file>...");
    println!("row\tfile\tunit\tunits\tkey\ta\tb\tc\td");
    for (k, path) in paths.iter().enumerate() {
        let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let name = std::path::Path::new(path).file_name().and_then(std::ffi::OsStr::to_str).expect("a file name");
        let byte_units: Vec<u32> = bytes.iter().map(|&b| u32::from(b)).collect();
        memory_rows(name, "byte", &byte_units, 64);
        let toks: Vec<trex::token::Token> = trex::lexer::lex(&bytes).into_iter().filter(trex::token::Token::is_significant).collect();
        // The kinds' codes, made dense so a joint count holds only the kinds
        // the file writes.
        let mut dense = std::collections::HashMap::new();
        let kinds: Vec<u32> = toks
            .iter()
            .map(|t| {
                let next = dense.len() as u32;
                *dense.entry(t.kind.code()).or_insert(next)
            })
            .collect();
        memory_rows(name, "token", &kinds, 32);
        for (signal, values) in [
            ("byte", bytes.iter().map(|&b| f64::from(b)).collect::<Vec<f64>>()),
            ("magnitude", toks.iter().map(|t| f64::from(trex::magnitude::token_magnitude(t.kind, &bytes[t.start()..t.end()]))).collect()),
        ] {
            let clock = Instant::now();
            let (h, share, windows) = hurst(&values);
            let ms = clock.elapsed().as_secs_f64() * 1e3;
            println!("hurst\t{name}\t{signal}\t{}\tH\t{h:.4}\t{share:.4}\t{windows}\t{ms:.1}", values.len());
        }
        eprintln!("{name} read, {} of {}", k + 1, paths.len());
    }
}
