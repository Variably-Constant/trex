//! What reading an input through its lattice saves a scan.
//!
//! Usage: `what_a_kept_lex_saves <file>... [-- <pattern>...] [--rounds N]`
//!
//! Each pattern over each file is scanned two ways. `trex::scan` over the bytes
//! lexes the input every time, unless a route answers first.
//! `trex::scan_in(&p, &input)` over an [`trex::lattice::Input`] reads the lex
//! its lattice kept. Each file is scanned once by `\W` before any pattern, so
//! its lattice holds the lex a first scan keeps.
//!
//! The scan of the input runs twice, as "input" and "again". Those two show
//! how far apart two timings of the same code fall. `trex::scan_in(&p, bytes)`,
//! as "bytes-in", shows what the call through the trait costs a caller with
//! bytes alone. "kept-engine" runs the single-pass engine straight over the
//! kept lex and takes no route. Set beside "input", it shows whether a route
//! that answers before the kept lex is read, such as the windows around a
//! literal, beats reading the kept lex. It reads n/a for a pattern that engine
//! does not take. "engine-auto" scans the bytes as `trex scan` does, through
//! `trex::scan_engine` with the automatic backend, which may split a pattern of
//! kinds across the cores and the device by what was measured on the host.
//! "held-today" scans as `trex scan` does a file a resident holds: through the
//! windows the file's held token reading leaves, where they answer, else as
//! "engine-auto" does. Each row says whether those windows answered.
//!
//! Each file's line also gives how many bytes its lattice holds once the first
//! scan has kept its lex, and the file's last line how many it holds once every
//! pattern has run, beside the bytes of the token reading a resident holds.
//!
//! Every arm runs in this process. Each is timed alone, over as many passes as
//! [`INNER_TARGET_MS`] needs, and the order of the arms turns each round. Each
//! arm's matches are checked against the bytes' scan first. An arm that finds
//! other matches voids the row, and the row says so. The report gives the
//! median time of the bytes' scan in milliseconds. For each arm it gives the
//! median, over the rounds, of the arm's time divided by the bytes' time in
//! the same round. Under 1 is faster than lexing again. Each row ends with the
//! route a scan through the input took.

use std::hint::black_box;
use std::time::Instant;

use trex::ast::Pattern;
use trex::lattice::tokens::TokenPresence;
use trex::lattice::{Input, Pyramid};

/// How long one arm is timed for, in milliseconds.
const INNER_TARGET_MS: f64 = 50.0;

/// The patterns read where none are given. The kind route reads the first
/// five. A route reads each of the next two from the bytes around its literal.
/// The single-pass engine reads `\W+ \N`. The set engine reads the last two.
/// One is an edit-distance group. The other has four captures and reads one
/// back.
const PATTERNS: [&str; 10] = [
    r"\W \N",
    r"\W \W \N",
    r"\N",
    r"\W{2}",
    r"\W{2,4}",
    "(?orbit:case \"AHAB\") \\W",
    "\"whale\" \\W",
    r"\W+ \N",
    r"(\W \N \W)~1",
    r"\W:a \W:b \W:c \W:d =a",
];

/// The arms, by the names the report gives them.
const ARMS: [&str; 7] = ["bytes", "input", "again", "bytes-in", "kept-engine", "engine-auto", "held-today"];

/// The engine `trex scan` routes a plain scan through: the automatic backend,
/// one grain, no chunk size.
const AUTO: trex::Engine = trex::Engine { backend: trex::Backend::Auto, dual_grain: false, chunk_size: None };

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

/// The matches arm `arm` finds of `pattern`, or `None` where the arm does not
/// apply: the single-pass engine over the kept lex needs a kept lex and a
/// pattern that engine takes. `held` is the token reading a resident holds of
/// the file.
fn run_arm(arm: usize, pattern: &Pattern, bytes: &[u8], input: &Input<'_>, held: &Pyramid<TokenPresence>) -> Option<Vec<trex::Span>> {
    match arm {
        0 => Some(trex::scan(pattern, bytes)),
        1 | 2 => Some(trex::scan_in(pattern, input)),
        3 => Some(trex::scan_in(pattern, bytes)),
        4 => input.read().kept_parts().and_then(|parts| trex::nfa::scan_nfa_parts(pattern, bytes, parts)),
        5 => Some(trex::scan_engine(pattern, bytes, &AUTO).0),
        _ => Some(held_windows(pattern, bytes, held).unwrap_or_else(|| trex::scan_engine(pattern, bytes, &AUTO).0)),
    }
}

/// The matches of `pattern` in the windows the held token reading leaves, as
/// `trex scan` reads a held file, or `None` where those windows do not answer:
/// the pattern holds library kinds or requires no token a reading can rule out,
/// or the reading's route declines it.
fn held_windows(pattern: &Pattern, bytes: &[u8], held: &Pyramid<TokenPresence>) -> Option<Vec<trex::Span>> {
    if !pattern.library_kinds().is_empty() || trex::lattice::tokens::RequiredTokens::of(pattern).is_empty() {
        return None;
    }
    trex::prefilter::reading_window_spans(pattern, bytes, held, false)
}

/// The steps one scan of `pattern` through `input` took, as the trace names
/// them, the innermost first, and the time each phase the trace names took in
/// that scan. The trace is off again before this returns, so its cost is in no
/// timing.
fn route(pattern: &Pattern, input: &Input<'_>) -> (String, String) {
    let recording = trex::trace::Recording::start();
    trex::trace::clear();
    black_box(trex::scan_in(pattern, input));
    let rungs = trex::trace::take_recorded();
    let phases = trex::trace::take_phases();
    drop(recording);
    let steps: Vec<&str> = rungs.iter().filter(|r| r.ladder == "scan").map(|r| r.rung.as_str()).collect();
    let times: Vec<String> =
        phases.iter().map(|(name, calls, took)| format!("{name} = {:.3} ms in {calls}", took.as_secs_f64() * 1000.0)).collect();
    (steps.join(" / "), times.join("; "))
}

fn main() {
    let mut files = Vec::new();
    let mut patterns = Vec::new();
    let mut rounds: usize = 9;
    let mut args = std::env::args().skip(1);
    let mut after_dashes = false;
    while let Some(arg) = args.next() {
        if arg == "--rounds" {
            let given = args.next().expect("--rounds takes a count");
            rounds = given.parse().unwrap_or_else(|why| panic!("--rounds takes a count, not {given:?}: {why}"));
        } else if arg == "--" {
            after_dashes = true;
        } else if after_dashes {
            patterns.push(arg);
        } else {
            files.push(arg);
        }
    }
    assert!(!files.is_empty(), "usage: what_a_kept_lex_saves <file>... [-- <pattern>...] [--rounds N]");
    if patterns.is_empty() {
        patterns = PATTERNS.iter().map(|p| (*p).to_string()).collect();
    }
    let first = trex::parse(r"\W").unwrap_or_else(|why| panic!("\\W does not parse: {why:?}"));
    println!("{rounds} rounds a row; each arm's median ratio to the bytes' scan, round by round");
    for file in &files {
        let bytes = std::fs::read(file).unwrap_or_else(|why| panic!("cannot read {file}: {why}"));
        let input = Input::new(&bytes);
        black_box(trex::scan_in(&first, &input));
        let held = trex::lattice::tokens::scan_reading(&bytes);
        let kept: usize = input.read().kept_parts().map_or(0, |parts| parts.iter().map(|part| part.kinds.len()).sum());
        println!(
            "{file}  {} bytes, {kept} significant tokens in the kept lex, the lattice {} bytes",
            bytes.len(),
            input.lattice().size()
        );
        for source in &patterns {
            let pattern = trex::parse(source).unwrap_or_else(|why| panic!("{source:?} does not parse: {why:?}"));
            let want = trex::scan(&pattern, &bytes);
            let mut applies = [true; ARMS.len()];
            let mut disagreeing = Vec::new();
            for arm in 1..ARMS.len() {
                match run_arm(arm, &pattern, &bytes, &input, &held) {
                    Some(found) if found != want => disagreeing.push(ARMS[arm]),
                    Some(_same) => {}
                    None => applies[arm] = false,
                }
            }
            if !disagreeing.is_empty() {
                println!("{file}  {source:<28}  VOID: {} found other matches than the bytes' scan", disagreeing.join(", "));
                continue;
            }
            let (took, phases) = route(&pattern, &input);
            let mut ms: Vec<Vec<f64>> = vec![Vec::with_capacity(rounds); ARMS.len()];
            for round in 0..rounds {
                for k in 0..ARMS.len() {
                    let arm = (k + round) % ARMS.len();
                    if applies[arm] {
                        ms[arm].push(timed_ms(&mut || run_arm(arm, &pattern, &bytes, &input, &held).map_or(0, |found| found.len())));
                    }
                }
            }
            let bytes_ms = median(&mut ms[0].clone());
            let mut row = format!("{file}  {source:<28}  {} matches  bytes {bytes_ms:9.3} ms", want.len());
            for arm in 1..ARMS.len() {
                if applies[arm] {
                    let mut ratios: Vec<f64> = ms[arm].iter().zip(&ms[0]).map(|(a, b)| a / b).collect();
                    row.push_str(&format!("  {} {:.3}", ARMS[arm], median(&mut ratios)));
                } else {
                    row.push_str(&format!("  {} n/a", ARMS[arm]));
                }
            }
            let windows = if held_windows(&pattern, &bytes, &held).is_some() { "answer" } else { "decline" };
            row.push_str(&format!("  held windows {windows}  route: {took}"));
            println!("{row}");
            if !phases.is_empty() {
                println!("    phases: {phases}");
            }
        }
        println!(
            "{file}  after every pattern the lattice holds {} bytes; the held token reading {} bytes",
            input.lattice().size(),
            held.size()
        );
    }
}
