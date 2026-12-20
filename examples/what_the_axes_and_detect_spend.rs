//! Where the twelve axis commands and detect spend their time, how much each
//! reading they make would weigh if a lattice kept it, and how far adding a
//! sum by chunks moves the sums they print.
//!
//! Usage: `what_the_axes_and_detect_spend <file>... [--rounds N] [--sums]`
//!
//! Each reading of each file is timed in this process. The order of the
//! readings turns each round, and each reading is timed over as many passes as
//! [`INNER_TARGET_MS`] needs, the first discarded. The report gives the median
//! of the rounds in milliseconds, then how many bytes the reading holds.
//!
//! Then the sums. Three readings the commands print are sums of floating-point
//! numbers: the total energy `trex magnitude` prints, the mean entropy `trex
//! spectral` prints, and the entropy and novelty of each region of its texture
//! timeline. A lattice that keeps a sum for each 2 KB chunk joins the chunks'
//! sums in pairs, which adds the same numbers in another order. Each sum is
//! printed as the command prints it, added in order as `f32`, added as `f32` by
//! chunks joined in pairs, held exactly ([`ExactSum`]), and held in fixed point
//! ([`FixedSum`]), with what each costs a value. The exact sum is checked
//! against a double sum with the error of each addition carried. `--sums`
//! prints the sums alone.

use std::hint::black_box;
use std::time::Instant;

use trex::exact::{ExactSum, FixedSum};
use trex::lattice::CHUNK;
use trex::token::Token;

/// How long one reading is timed for, in milliseconds.
const INNER_TARGET_MS: f64 = 50.0;

/// The readings timed, by the names the report gives them.
const READINGS: [&str; 16] = [
    "lex",
    "lex-parallel",
    "byte-cuts",
    "spectral",
    "observation",
    "seam",
    "magnitude",
    "stress",
    "flow",
    "shape",
    "echo",
    "relation",
    "gravity",
    "context",
    "orbit",
    "detect",
];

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
    if n % 2 == 1 { values[n / 2] } else { f64::midpoint(values[n / 2 - 1], values[n / 2]) }
}

/// Reading `k` of `bytes`, whose lex is `all` and whose significant tokens are
/// `sig`, as the command that prints it reads it, and a number from it so the
/// work is not dropped.
fn read(k: usize, bytes: &[u8], all: &[Token], sig: &[Token]) -> usize {
    match k {
        0 => trex::lexer::lex(bytes).len(),
        1 => trex::parallel_lex::lex_parallel(bytes).len(),
        2 => trex::lattice::ByteCuts::of(bytes).size(),
        3 => trex::spectral::analyze(bytes).frames.len(),
        4 => trex::observation::analyze(bytes).contested.len(),
        5 => trex::seam::analyze(bytes).cuts.len(),
        6 => trex::magnitude::analyze(sig, bytes).jumps.len(),
        7 => trex::stress::analyze(sig, bytes).peaks.len(),
        8 => trex::flow::analyze(sig, bytes, trex::flow::Signal::Magnitude).reversals.len(),
        9 => trex::shape::analyze(sig, bytes).boundaries.len(),
        10 => trex::echo::analyze(all, bytes).distinct,
        11 => trex::relation::analyze(all, bytes).chords.len(),
        12 => trex::gravity::Readings::read(trex::ast::Grain::Token, bytes, all).len(),
        13 => trex::context::Contexts::read(all, bytes, &trex::context::ContextConfig::default()).live_periods.len(),
        14 => trex::orbit::tokenize_tokens(all, bytes, trex::orbit::OrbitGroup::Shape).len(),
        _ => trex::detect::detect(bytes).types.len(),
    }
}

/// How many bytes reading `k` holds once made, where a lattice would keep it
/// whole; `None` for a reading this does not weigh.
fn weight(k: usize, bytes: &[u8], all: &[Token], sig: &[Token]) -> Option<usize> {
    use std::mem::size_of;
    match k {
        0 | 1 => Some(std::mem::size_of_val(all)),
        2 => Some(trex::lattice::ByteCuts::of(bytes).size()),
        3 => {
            let f = trex::spectral::analyze(bytes);
            Some(f.frames.len() * size_of::<trex::spectral::SpectralFrame>() + f.boundaries.len() * size_of::<usize>())
        }
        4 => {
            let f = trex::observation::analyze(bytes);
            Some(f.frames.len() * size_of::<trex::observation::ObservationFrame>() + f.contested.len() * size_of::<usize>())
        }
        5 => {
            let f = trex::seam::analyze(bytes);
            Some((f.fwd_entropy.len() + f.bwd_entropy.len() + f.boundary.len()) * size_of::<f32>() + f.cuts.len() * size_of::<usize>())
        }
        6 => {
            let f = trex::magnitude::analyze(sig, bytes);
            Some(f.frames.len() * (size_of::<trex::magnitude::MagnitudeFrame>() + size_of::<(usize, usize)>()))
        }
        7 => {
            let f = trex::stress::analyze(sig, bytes);
            Some(f.frames.len() * (size_of::<trex::stress::StressFrame>() + size_of::<(usize, usize)>()))
        }
        8 => {
            let f = trex::flow::analyze(sig, bytes, trex::flow::Signal::Magnitude);
            Some(f.frames.len() * (size_of::<trex::flow::FlowFrame>() + size_of::<(usize, usize)>()))
        }
        9 => {
            let f = trex::shape::analyze(sig, bytes);
            Some(f.frames.len() * (size_of::<trex::shape::ShapeFrame>() + size_of::<(usize, usize)>()))
        }
        10 => Some(trex::echo::analyze(all, bytes).frames.len() * size_of::<trex::echo::EchoFrame>()),
        _ => None,
    }
}

/// The sum of `values` in double precision with the error of each addition
/// carried and added back at the end.
fn carried(values: impl Iterator<Item = f64>) -> f64 {
    let (mut sum, mut lost) = (0.0f64, 0.0f64);
    for v in values {
        let t = sum + v;
        lost += if sum.abs() >= v.abs() { (sum - t) + v } else { (v - t) + sum };
        sum = t;
    }
    sum + lost
}

/// The binary places the fixed-point arm holds magnitude's energies at. The
/// largest sum of them over the corpora is 1.24e8, under 2^27, so 63 places of
/// whole number hold it 2^36 times over; a value moves at most 2^-65 in
/// rounding, so a 16 MB file's five million values move the sum at most
/// 1.4e-13. The library holds them in an [`ExactSum`], since an energy has no
/// bound.
const ENERGY_PLACES: u32 = 64;

/// The binary places the spectral entropies and novelties are held at, as the
/// library holds them. Each value is between 0 and 1, and an input has a frame
/// for each 16 bytes, so 31 places of whole number hold the sum of every frame
/// of an input up to 32 GiB. Every `f32` from 2^-73 to 1 is held exactly at 96
/// places, and the smallest entropy or novelty a frame takes above zero is
/// about 2^-12.
const FRAME_PLACES: u32 = trex::profile::UNIT_PLACES;

/// Milliseconds a sum takes each way, per value, and what it reads.
struct SumCosts {
    /// Added in order as an `f32`.
    in_order: f64,
    /// Added into one [`ExactSum`].
    one_exact: f64,
    /// Added into one [`ExactSum`] per chunk, then joined in pairs.
    exact_by_chunks: f64,
    /// Added into one [`FixedSum`].
    one_fixed: f64,
    /// Added into one [`FixedSum`] per chunk, then joined in pairs.
    fixed_by_chunks: f64,
    /// The exact sum, as an `f32`.
    exact_value: f32,
    /// The fixed-point sum.
    fixed_value: f64,
}

/// What summing `values` takes each way, the fixed-point sums at `PLACES`.
fn sum_costs<const PLACES: u32>(values: &[f32], chunk_of: impl Fn(usize) -> usize, chunks: usize) -> SumCosts {
    let per = |ms: f64| ms * 1e6 / values.len().max(1) as f64;
    let in_order = timed_ms(&mut || values.iter().fold(0.0f32, |sum, v| sum + v).to_bits() as usize);
    let mut exact_value = 0.0f32;
    let one_exact = timed_ms(&mut || {
        let mut sum = ExactSum::default();
        for &v in values {
            sum.add(v);
        }
        exact_value = sum.value() as f32;
        exact_value.to_bits() as usize
    });
    let exact_by_chunks = timed_ms(&mut || {
        let mut sums = vec![ExactSum::default(); chunks + 1];
        for (k, &v) in values.iter().enumerate() {
            sums[chunk_of(k).min(chunks)].add(v);
        }
        while sums.len() > 1 {
            sums = sums.chunks(2).map(|pair| pair[1..].iter().fold(pair[0], |sum, next| sum.join(next))).collect();
        }
        sums[0].value().to_bits() as usize
    });
    let mut fixed_value = 0.0f64;
    let one_fixed = timed_ms(&mut || {
        let mut sum = FixedSum::<PLACES>::default();
        for &v in values {
            sum.add(v);
        }
        fixed_value = sum.value();
        fixed_value.to_bits() as usize
    });
    let fixed_by_chunks = timed_ms(&mut || {
        let mut sums = vec![FixedSum::<PLACES>::default(); chunks + 1];
        for (k, &v) in values.iter().enumerate() {
            sums[chunk_of(k).min(chunks)].add(v);
        }
        while sums.len() > 1 {
            sums = sums.chunks(2).map(|pair| pair[1..].iter().fold(pair[0], |sum, next| sum.join(next))).collect();
        }
        sums[0].value().to_bits() as usize
    });
    SumCosts {
        in_order: per(in_order),
        one_exact: per(one_exact),
        exact_by_chunks: per(exact_by_chunks),
        one_fixed: per(one_fixed),
        fixed_by_chunks: per(fixed_by_chunks),
        exact_value,
        fixed_value,
    }
}

/// One line of what summing a reading's values takes each way.
fn cost_line(file: &str, what: &str, n: usize, costs: &SumCosts) -> String {
    format!(
        "{file}  summing {n} {what}: f32 in order {:.2} ns each, one exact sum {:.2} ns, an exact sum a chunk joined in pairs {:.2} ns, one fixed-point sum {:.2} ns, a fixed-point sum a chunk joined in pairs {:.2} ns",
        costs.in_order, costs.one_exact, costs.exact_by_chunks, costs.one_fixed, costs.fixed_by_chunks
    )
}

/// The levels a pyramid of per-chunk sums keeps: the chunks' own sums, then
/// each pair of the level below joined, the last alone where they number odd.
fn levels(first: Vec<f32>) -> Vec<Vec<f32>> {
    let mut out = vec![first];
    while out[out.len() - 1].len() > 1 {
        let above: Vec<f32> = out[out.len() - 1].chunks(2).map(|pair| pair[1..].iter().fold(pair[0], |sum, next| sum + next)).collect();
        out.push(above);
    }
    out
}

/// The sum the levels give of chunks `lo..hi`, joined as a pyramid's span
/// joins them: a reading taken on the left at each level where the run starts
/// odd, one on the right where it ends odd.
fn span_sum(levels: &[Vec<f32>], mut lo: usize, mut hi: usize) -> f32 {
    let (mut left, mut right) = (0.0f32, 0.0f32);
    for level in levels {
        if lo >= hi {
            break;
        }
        if lo & 1 == 1 {
            left += level[lo];
            lo += 1;
        }
        if hi & 1 == 1 {
            hi -= 1;
            right += level[hi];
        }
        lo >>= 1;
        hi >>= 1;
    }
    left + right
}

/// Per-chunk sums of `values`, each value in the chunk `chunk_of` names, and
/// the values past the last whole chunk in order.
fn by_chunks(values: &[f32], chunk_of: impl Fn(usize) -> usize, chunks: usize) -> (Vec<f32>, f32) {
    let mut sums = vec![0.0f32; chunks];
    let mut tail = 0.0f32;
    for (k, &v) in values.iter().enumerate() {
        match sums.get_mut(chunk_of(k)) {
            Some(sum) => *sum += v,
            None => tail += v,
        }
    }
    (sums, tail)
}

/// How many of `values` are not zero and too small for `PLACES` binary places
/// to hold exactly, an `f32` whose last bit is under `2^-PLACES`.
fn held_inexactly<const PLACES: u32>(values: &[f32]) -> usize {
    values.iter().filter(|&&v| v != 0.0 && FixedSum::<PLACES>::of(v).value() != f64::from(v)).count()
}

/// The fixed-point sum of `values`.
fn fixed_sum<const PLACES: u32>(values: &[f32]) -> f64 {
    values
        .iter()
        .fold(FixedSum::<PLACES>::default(), |mut sum, &v| {
            sum.add(v);
            sum
        })
        .value()
}

/// A signature whose every sum is an `f32` added in frame order, to set beside
/// `SpectralField::signature`, read from the frames `lo..=hi`.
fn signature_in_f32(field: &trex::spectral::SpectralField, lo: usize, hi: usize) -> u32 {
    let frames = (hi - lo + 1) as f32;
    let mut bands = [0.0f32; trex::spectral::N_BANDS];
    let (mut entropy, mut novelty, mut strongest) = (0.0f32, 0.0f32, -1.0f32);
    for f in &field.frames[lo..=hi] {
        for (sum, band) in bands.iter_mut().zip(f.bands.iter()) {
            *sum += *band;
        }
        entropy += f.entropy;
        novelty += f.novelty;
        strongest = strongest.max(f.period_strength);
    }
    bands.iter().fold((entropy / frames).to_bits() ^ (novelty / frames).to_bits() ^ strongest.to_bits(), |all, band| all ^ (band / frames).to_bits())
}

/// What a signature over a whole field and one over each token take in
/// milliseconds, with the arms taking turns: every sum an `f32`, and the library's
/// signature, with its entropy and novelty in fixed point.
fn signature_costs(file: &str, field: &trex::spectral::SpectralField, sig: &[Token], rounds: usize) {
    const ARMS: usize = 4;
    let mut ms: [Vec<f64>; ARMS] = std::array::from_fn(|_| Vec::with_capacity(rounds));
    let hop = field.hop.max(1);
    let last = field.frames.len().saturating_sub(1);
    for round in 0..rounds {
        for k in 0..ARMS {
            let arm = (k + round) % ARMS;
            ms[arm].push(timed_ms(&mut || match arm {
                0 => signature_in_f32(field, 0, last) as usize,
                1 => field.signature(0, field.len).entropy.to_bits() as usize,
                2 => sig.iter().fold(0u32, |all, t| all ^ signature_in_f32(field, (t.start() / hop).min(last), ((t.end() - 1) / hop).min(last))) as usize,
                _ => sig.iter().fold(0u32, |all, t| all ^ field.signature(t.start(), t.end()).entropy.to_bits()) as usize,
            }));
        }
    }
    let frames = field.frames.len();
    let tokens = sig.len().max(1) as f64;
    println!(
        "{file}  a signature over {frames} frames: every sum f32 {:.3} ms, the library's {:.3} ms; one over each of {} tokens: every sum f32 {:.1} ns a token, the library's {:.1} ns",
        median(&mut ms[0]),
        median(&mut ms[1]),
        sig.len(),
        median(&mut ms[2]) * 1e6 / tokens,
        median(&mut ms[3]) * 1e6 / tokens
    );
}

/// The sums of the readings the commands print, each five ways: what the
/// command prints, added in order as `f32`, added as `f32` by chunks joined in
/// pairs, the exact sum, and the fixed-point sum.
fn sums(file: &str, bytes: &[u8], sig: &[Token]) {
    let chunks = bytes.len() / CHUNK;
    // `trex magnitude`'s total energy: each significant token's magnitude
    // squared.
    let energies: Vec<f32> = sig
        .iter()
        .map(|t| {
            let m = trex::magnitude::token_magnitude(t.kind, &bytes[t.span()]);
            m * m
        })
        .collect();
    let printed = trex::magnitude::analyze(sig, bytes).total_energy;
    let in_order = energies.iter().fold(0.0f32, |sum, e| sum + e);
    let (chunk_sums, tail) = by_chunks(&energies, |k| sig[k].start() / CHUNK, chunks);
    let paired = levels(chunk_sums).last().and_then(|top| top.first().copied()).unwrap_or(0.0) + tail;
    let exact = carried(energies.iter().map(|&e| f64::from(e)));
    let costs = sum_costs::<ENERGY_PLACES>(&energies, |k| sig[k].start() / CHUNK, chunks);
    let fixed_total = costs.fixed_value as f32;
    println!(
        "{file}  magnitude total energy  printed {printed:.1}  f32 in order {in_order:.1}  f32 by chunks {paired:.1}  exact {:.1}  fixed point {fixed_total:.1}  ({}; {}; largest value {:.1}; {} values not held exactly at {ENERGY_PLACES} places)",
        costs.exact_value,
        if printed == costs.exact_value { "the command prints the exact sum" } else { "THE COMMAND PRINTS ANOTHER" },
        if format!("{fixed_total:.1}") == format!("{:.1}", costs.exact_value) { "fixed point prints the exact sum" } else { "FIXED POINT PRINTS ANOTHER" },
        energies.iter().copied().fold(0.0f32, f32::max),
        held_inexactly::<ENERGY_PLACES>(&energies)
    );
    println!("{}", cost_line(file, "energies", energies.len(), &costs));
    if costs.exact_value != exact as f32 {
        println!("{file}  NOTE: the exact sum is not the carried double's own rounding");
    }

    // `trex spectral`'s mean entropy over the frames.
    let field = trex::spectral::analyze(bytes);
    let per_chunk = CHUNK / field.hop.max(1);
    let entropies: Vec<f32> = field.frames.iter().map(|f| f.entropy).collect();
    let n = entropies.len().max(1) as f32;
    let printed = (fixed_sum::<FRAME_PLACES>(&entropies) / f64::from(n)) as f32;
    let in_order = entropies.iter().fold(0.0f32, |sum, e| sum + e) / n;
    let (chunk_sums, tail) = by_chunks(&entropies, |j| j / per_chunk, chunks);
    let paired = (levels(chunk_sums).last().and_then(|top| top.first().copied()).unwrap_or(0.0) + tail) / n;
    let exact = carried(entropies.iter().map(|&e| f64::from(e))) / f64::from(n);
    let costs = sum_costs::<FRAME_PLACES>(&entropies, |j| j / per_chunk, chunks);
    let fixed_mean = costs.fixed_value / f64::from(n);
    println!(
        "{file}  spectral mean entropy  printed {printed:.2}  f32 in order {in_order:.2}  f32 by chunks {paired:.2}  exact {exact:.2}  fixed point {fixed_mean:.2}  (unrounded: {printed:.9} {in_order:.9} {paired:.9} {exact:.9} {fixed_mean:.9})"
    );
    println!("{}", cost_line(file, "entropies", entropies.len(), &costs));

    // The texture timeline: each region's entropy and novelty, the means of
    // its frames, as `SpectralField::signature` reads them.
    let novelties: Vec<f32> = field.frames.iter().map(|f| f.novelty).collect();
    let whole = (field.frames.len() / per_chunk.max(1)).min(chunks);
    let entropy_levels = levels(by_chunks(&entropies, |j| j / per_chunk, whole).0);
    let novelty_levels = levels(by_chunks(&novelties, |j| j / per_chunk, whole).0);
    let frame_of = |byte: usize| (byte / field.hop.max(1)).min(field.frames.len().saturating_sub(1));
    let (mut regions, mut in_order_moved, mut by_chunks_moved, mut printed_moved, mut fixed_moved) = (0usize, 0usize, 0usize, 0usize, 0usize);
    for (s, e, _texture) in trex::spectral::regions(&field) {
        if e <= s || field.frames.is_empty() {
            continue;
        }
        regions += 1;
        let read = field.signature(s, e);
        let (lo, hi) = (frame_of(s), frame_of(e - 1));
        let count = (hi - lo + 1) as f32;
        let joined = |values: &[f32], levels: &[Vec<f32>]| -> f32 {
            let (first, past) = (lo.div_ceil(per_chunk), ((hi + 1) / per_chunk).min(whole));
            if first >= past {
                return values[lo..=hi].iter().fold(0.0f32, |sum, v| sum + v);
            }
            let head = values[lo..first * per_chunk].iter().fold(0.0f32, |sum, v| sum + v);
            let tail = values[past * per_chunk..=hi].iter().fold(0.0f32, |sum, v| sum + v);
            head + span_sum(levels, first, past) + tail
        };
        // Each mean is printed as the `f32` the command holds it in.
        let shown = |h: f32, nov: f32| format!("H={h:.2} nov={nov:.2}");
        let exact = shown(
            (carried(entropies[lo..=hi].iter().map(|&v| f64::from(v))) / f64::from(count)) as f32,
            (carried(novelties[lo..=hi].iter().map(|&v| f64::from(v))) / f64::from(count)) as f32,
        );
        let in_order = shown(
            entropies[lo..=hi].iter().fold(0.0f32, |sum, v| sum + v) / count,
            novelties[lo..=hi].iter().fold(0.0f32, |sum, v| sum + v) / count,
        );
        let chunked = shown(joined(&entropies, &entropy_levels) / count, joined(&novelties, &novelty_levels) / count);
        let fixed = shown(
            (fixed_sum::<FRAME_PLACES>(&entropies[lo..=hi]) / f64::from(count)) as f32,
            (fixed_sum::<FRAME_PLACES>(&novelties[lo..=hi]) / f64::from(count)) as f32,
        );
        in_order_moved += usize::from(in_order != exact);
        by_chunks_moved += usize::from(chunked != exact);
        printed_moved += usize::from(shown(read.entropy, read.novelty) != exact);
        fixed_moved += usize::from(fixed != exact);
    }
    println!(
        "{file}  texture timeline  {regions} regions printing another H or nov than the exact sum: {printed_moved} as the command prints them, {in_order_moved} added in order as f32, {by_chunks_moved} added as f32 by chunks, {fixed_moved} in fixed point"
    );
    println!(
        "{file}  frames not held exactly at {FRAME_PLACES} places: {} entropies, {} novelties",
        held_inexactly::<FRAME_PLACES>(&entropies),
        held_inexactly::<FRAME_PLACES>(&novelties)
    );
    signature_costs(file, &field, sig, 5);
}

fn main() {
    let mut files = Vec::new();
    let mut rounds: usize = 3;
    let mut sums_only = false;
    let mut detect_parts = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--rounds" => {
                let given = args.next().expect("--rounds takes a count");
                rounds = given.parse().unwrap_or_else(|why| panic!("--rounds takes a count, not {given:?}: {why}"));
            }
            "--sums" => sums_only = true,
            "--detect-parts" => detect_parts = true,
            _ => files.push(arg),
        }
    }
    assert!(!files.is_empty(), "usage: what_the_axes_and_detect_spend <file>... [--rounds N] [--sums]");
    for file in &files {
        let bytes = std::fs::read(file).unwrap_or_else(|why| panic!("cannot read {file}: {why}"));
        let all = trex::lexer::lex(&bytes);
        let sig: Vec<Token> = all.iter().copied().filter(Token::is_significant).collect();
        println!("{file}  {} bytes, {} tokens, {} significant", bytes.len(), all.len(), sig.len());
        sums(file, &bytes, &sig);
        if sums_only {
            continue;
        }
        if detect_parts {
            // The readers detect runs over the whole input, each timed once.
            let once = |name: &str, run: &mut dyn FnMut() -> usize| {
                let t0 = Instant::now();
                black_box(run());
                println!("{file}  detect's {name:<22} {:10.3} ms", t0.elapsed().as_secs_f64() * 1000.0);
            };
            once("spectral field", &mut || trex::spectral::analyze(&bytes).frames.len());
            once("log reading", &mut || trex::measured::text(&bytes).map_or(0, |found| usize::from(found.is_some())));
            once("table reading", &mut || trex::csv::read_table(&bytes).map_or(0, |found| usize::from(found.is_some())));
            once("registry signatures", &mut || trex::pronom::types(&bytes).0.len());
            once("binary measures", &mut || trex::measured::binary(&bytes).len());
            once("lex", &mut || trex::lexer::lex(&bytes).len());
            once("whole detection", &mut || trex::detect::detect(&bytes).types.len());
            continue;
        }
        let mut ms: Vec<Vec<f64>> = vec![Vec::with_capacity(rounds); READINGS.len()];
        for round in 0..rounds {
            for j in 0..READINGS.len() {
                let k = (j + round) % READINGS.len();
                ms[k].push(timed_ms(&mut || read(k, &bytes, &all, &sig)));
            }
        }
        for (k, name) in READINGS.iter().enumerate() {
            let took = median(&mut ms[k]);
            match weight(k, &bytes, &all, &sig) {
                Some(held) => println!(
                    "{file}  {name:<13} {took:10.3} ms  holds {held} bytes, {:.2} a byte of input",
                    held as f64 / bytes.len().max(1) as f64
                ),
                None => println!("{file}  {name:<13} {took:10.3} ms"),
            }
        }
    }
}
