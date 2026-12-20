//! What a scan through an input would save by taking the route measured fastest
//! for its file and pattern, against the route its fixed prices pick.
//!
//! Usage: `what_the_route_table_saves <file>... [-- <pattern>...] [--rounds N]
//! [--state first|readings|kept]`
//!
//! Each pattern over each file is scanned through a [`trex::lattice::Input`] in
//! one of three states of its lattice, as `what_the_chunk_route_saves` sets
//! them: `first`, nothing kept, each pass a new input; `readings`, the byte
//! cuts, the restart points and the scan's token reading kept and no lex; and
//! `kept`, all of those and the whole lex.
//!
//! The arms. "gated" is `trex::scan_in`, which picks its route by fixed prices.
//! "again" runs it a second time, so the two show how much two timings of the same
//! code differ on this host. Each other arm takes one route whatever the prices
//! say: "windows", the windows around the pattern's opening literal
//! (`trex::prefilter::scan_by_literal_windows`); "chunks", the regions around the
//! chunks the readings keep, read out of the kept lex in the `kept` state and
//! lexed from restart points otherwise; "walk", the single-pass engine over the
//! kept lex, in the `kept` state only; "held-windows", the windows a resident's
//! held token reading of the file leaves, as `trex scan` reads a held file, outside
//! the `first` state; "bytes", `trex::scan` over the bytes; and "engine-auto", the
//! bytes through the automatic backend, as `trex scan` reads a file with no resident
//! to ask. A route arm reads n/a where the route does not take the pattern.
//!
//! Every arm runs in this process, each timed alone over as many passes as
//! [`INNER_TARGET_MS`] needs, the order of the arms turning each round. Each
//! arm's matches are checked against a scan of the bytes first, and an arm that
//! finds other matches voids the row. A row gives "gated"'s median time in
//! milliseconds and, for each other arm, the median over the rounds of its time
//! divided by "gated"'s in the same round, then the route arm with the least
//! median, and the route "gated" took. The last lines add up "gated"'s median times
//! over the rows against the fastest route arm's in each row, which is the most a
//! table that times every route could save; count the rows where that arm took
//! under 0.9 of "gated"'s time, beside the rows where "again" did, which is what
//! the host alone can move a row by; and say how often each arm was the fastest.

use std::collections::BTreeMap;
use std::hint::black_box;
use std::time::Instant;

use trex::ast::Pattern;
use trex::lattice::chunks::TokensFrom;
use trex::lattice::tokens::TokenPresence;
use trex::lattice::{Input, Pyramid};

/// How long one arm is timed for, in milliseconds.
const INNER_TARGET_MS: f64 = 40.0;

/// The patterns read where none are given: those of `what_the_chunk_route_saves`
/// and `what_a_kept_lex_saves`, each once, and four literals of the window
/// gate's timing from very common to rare.
const PATTERNS: [&str; 26] = [
    r"\E",
    r"\E \W",
    r"\W \E",
    r"\U",
    r"\I",
    r"(\E)|(\U)",
    "(?orbit:case \"AHAB\") \\W",
    "(?orbit:case \"error\") \\W",
    "\"whale\" \\W",
    "\"return\" \\W",
    r"\N{2,3}",
    "\\E ~>3(\\W)",
    r"\E:a \W:b \W:c \W:d =b",
    "\"which\" (\\W \\W \\W)~1",
    r"\W \N",
    r"\W \W \N",
    r"\N",
    r"\W{2}",
    r"\W{2,4}",
    r"\W+ \N",
    r"(\W \N \W)~1",
    r"\W:a \W:b \W:c \W:d =a",
    "\"the\" \\W",
    "\"of\" \\W",
    "\"if\" \\W",
    "\"ERROR\" \\W",
];

/// The engine `trex scan` routes a plain scan through: the automatic backend,
/// one grain, no chunk size.
const AUTO: trex::Engine = trex::Engine { backend: trex::Backend::Auto, dual_grain: false, chunk_size: None };

/// The middle of `values`, the mean of the two middle ones where they number
/// even.
fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let n = values.len();
    if n % 2 == 1 { values[n / 2] } else { f64::midpoint(values[n / 2 - 1], values[n / 2]) }
}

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

/// A lattice state to time in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    First,
    Readings,
    Kept,
}

impl State {
    /// The arms timed in the state, "gated" first and "again" second: every other
    /// arm is read against the first, and the second takes no part in what is
    /// fastest.
    fn arms(self) -> &'static [&'static str] {
        match self {
            State::First => &["gated", "again", "windows", "chunks", "bytes", "engine-auto"],
            State::Readings => &["gated", "again", "windows", "chunks", "held-windows", "bytes", "engine-auto"],
            State::Kept => &["gated", "again", "windows", "chunks", "walk", "held-windows", "bytes", "engine-auto"],
        }
    }
}

/// The matches of `pattern` in the windows the held token reading leaves, as
/// `trex scan` reads a held file, or `None` where those windows do not answer.
fn held_windows(pattern: &Pattern, bytes: &[u8], held: &Pyramid<TokenPresence>) -> Option<Vec<trex::Span>> {
    if !pattern.library_kinds().is_empty() || trex::lattice::tokens::RequiredTokens::of(pattern).is_empty() {
        return None;
    }
    trex::prefilter::reading_window_spans(pattern, bytes, held, false)
}

/// The matches arm `arm` finds of `pattern`, or `None` where its route does not
/// take the pattern. In the `first` state each run makes its own input.
fn run_arm(state: State, arm: &str, pattern: &Pattern, bytes: &[u8], kept: &Input<'_>, held: &Pyramid<TokenPresence>) -> Option<Vec<trex::Span>> {
    let fresh;
    let input = if state == State::First {
        fresh = Input::new(bytes);
        &fresh
    } else {
        kept
    };
    match arm {
        "gated" | "again" => Some(trex::scan_in(pattern, input)),
        "windows" => trex::prefilter::scan_by_literal_windows(pattern, bytes),
        "chunks" => {
            let from = if state == State::Kept { TokensFrom::Kept } else { TokensFrom::Lexed };
            trex::lattice::chunks::scan_chunks(pattern, input, from, 1000)
        }
        "walk" => input.read().kept_parts().and_then(|parts| trex::nfa::scan_nfa_parts(pattern, bytes, parts)),
        "held-windows" => held_windows(pattern, bytes, held),
        "bytes" => Some(trex::scan(pattern, bytes)),
        _ => Some(trex::scan_engine(pattern, bytes, &AUTO).0),
    }
}

/// The steps one scan of `pattern` through `input` took, as the trace names
/// them. The trace is off again before this returns.
fn route(pattern: &Pattern, input: &Input<'_>) -> String {
    let recording = trex::trace::Recording::start();
    trex::trace::clear();
    black_box(trex::scan_in(pattern, input));
    let rungs = trex::trace::take_recorded();
    drop(recording);
    let steps: Vec<&str> = rungs.iter().filter(|r| r.ladder == "scan").map(|r| r.rung.as_str()).collect();
    steps.join(" / ")
}

/// Make the readings the `readings` and `kept` states keep, and in the `kept`
/// state the lex both engines read.
fn prepare(state: State, input: &Input<'_>) {
    if state == State::First {
        return;
    }
    let read = input.read();
    black_box(read.present());
    black_box(read.restarts());
    black_box(read.scan_tokens());
    drop(read);
    if state == State::Kept {
        for source in [r"\W", r"\W:a \W:b \W:c \W:d =a"] {
            let pattern = trex::parse(source).unwrap_or_else(|why| panic!("{source:?} does not parse: {why:?}"));
            black_box(trex::scan_in(&pattern, input));
        }
    }
}

fn main() {
    let mut files = Vec::new();
    let mut patterns = Vec::new();
    let mut rounds: usize = 5;
    let mut state = State::Kept;
    let mut args = std::env::args().skip(1);
    let mut after_dashes = false;
    while let Some(arg) = args.next() {
        if arg == "--rounds" {
            let given = args.next().expect("--rounds takes a count");
            rounds = given.parse().unwrap_or_else(|why| panic!("--rounds takes a count, not {given:?}: {why}"));
        } else if arg == "--state" {
            state = match args.next().as_deref() {
                Some("first") => State::First,
                Some("readings") => State::Readings,
                Some("kept") => State::Kept,
                other => panic!("--state takes first, readings or kept, not {other:?}"),
            };
        } else if arg == "--" {
            after_dashes = true;
        } else if after_dashes {
            patterns.push(arg);
        } else {
            files.push(arg);
        }
    }
    assert!(!files.is_empty(), "usage: what_the_route_table_saves <file>... [-- <pattern>...] [--rounds N] [--state first|readings|kept]");
    if patterns.is_empty() {
        patterns = PATTERNS.iter().map(|p| (*p).to_string()).collect();
    }
    let arms = state.arms();
    println!("{rounds} rounds a row; each arm's median ratio to the gated scan's, round by round");
    let mut gated_total = 0.0;
    let mut fastest_total = 0.0;
    let mut rows = 0_usize;
    let mut won = 0_usize;
    let mut again_won = 0_usize;
    let mut least_share = (1.0_f64, String::new());
    let mut fastest_count: BTreeMap<&str, usize> = BTreeMap::new();
    for file in &files {
        let bytes = std::fs::read(file).unwrap_or_else(|why| panic!("cannot read {file}: {why}"));
        let limit = match state {
            State::Readings => trex::lattice::Memory::Bytes(bytes.len() as u64),
            State::First | State::Kept => trex::lattice::Memory::Share(16),
        };
        trex::lattice::set_memory(limit);
        let kept = Input::new(&bytes);
        prepare(state, &kept);
        let held = trex::lattice::tokens::scan_reading(&bytes);
        let lex = kept.read().kept_parts().is_some();
        println!("{file}  {} bytes, the lex {}kept", bytes.len(), if lex { "" } else { "not " });
        for source in &patterns {
            let pattern = trex::parse(source).unwrap_or_else(|why| panic!("{source:?} does not parse: {why:?}"));
            let want = trex::scan(&pattern, &bytes);
            let mut applies = vec![true; arms.len()];
            let mut disagreeing = Vec::new();
            for (k, arm) in arms.iter().enumerate() {
                match run_arm(state, arm, &pattern, &bytes, &kept, &held) {
                    Some(found) if found != want => disagreeing.push(*arm),
                    Some(_same) => {}
                    None => applies[k] = false,
                }
            }
            if !disagreeing.is_empty() {
                println!("{file}  {source:<30}  VOID: {} found other matches than a scan of the bytes", disagreeing.join(", "));
                continue;
            }
            let took = if state == State::First { route(&pattern, &Input::new(&bytes)) } else { route(&pattern, &kept) };
            let mut ms: Vec<Vec<f64>> = vec![Vec::with_capacity(rounds); arms.len()];
            for round in 0..rounds {
                for k in 0..arms.len() {
                    let arm = (k + round) % arms.len();
                    if applies[arm] {
                        ms[arm].push(timed_ms(&mut || run_arm(state, arms[arm], &pattern, &bytes, &kept, &held).map_or(0, |found| found.len())));
                    }
                }
            }
            let gated = median(&mut ms[0].clone());
            let again = median(&mut ms[1].clone());
            let mut row = format!("{file}  {source:<30}  {:>7} matches  gated {gated:9.3} ms", want.len());
            let mut fastest = ("gated", gated);
            for k in 1..arms.len() {
                if applies[k] {
                    let mut ratios: Vec<f64> = ms[k].iter().zip(&ms[0]).map(|(a, b)| a / b).collect();
                    row.push_str(&format!("  {} {:.3}", arms[k], median(&mut ratios)));
                    let own = median(&mut ms[k].clone());
                    if k > 1 && own < fastest.1 {
                        fastest = (arms[k], own);
                    }
                } else {
                    row.push_str(&format!("  {} n/a", arms[k]));
                }
            }
            row.push_str(&format!("  fastest {}  route: {took}", fastest.0));
            println!("{row}");
            rows += 1;
            gated_total += gated;
            fastest_total += fastest.1;
            if fastest.1 < 0.9 * gated {
                won += 1;
            }
            if again < 0.9 * gated {
                again_won += 1;
            }
            if fastest.1 / gated < least_share.0 {
                least_share = (fastest.1 / gated, format!("{file} {source} by {}", fastest.0));
            }
            *fastest_count.entry(fastest.0).or_default() += 1;
        }
    }
    println!("over {rows} rows: gated {gated_total:.3} ms in all, the fastest route of each row {fastest_total:.3} ms in all");
    println!("rows where the fastest route took under 0.9 of gated's time: {won}; where gated run again did: {again_won}");
    println!("the least share of gated's time a route took: {:.3}, {}", least_share.0, least_share.1);
    let counts: Vec<String> = fastest_count.iter().map(|(arm, n)| format!("{arm} {n}")).collect();
    println!("the fastest route by rows: {}", counts.join(", "));
}
