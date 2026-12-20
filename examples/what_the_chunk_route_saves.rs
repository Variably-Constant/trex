//! What lexing only the chunks a match can be in saves a scan through an input.
//!
//! Usage: `what_the_chunk_route_saves <file>... [-- <pattern>...] [--rounds N]
//! [--state first|readings|kept] [--most N] [--arms again,gated,...]`
//!
//! Each pattern over each file is scanned through a [`trex::lattice::Input`] in
//! one of three states of its lattice, and timed several ways in that state.
//!
//! - `first`: nothing kept. Each pass makes a new input, so it times a first
//!   scan, and the readings the route needs are made inside the time.
//! - `readings`: the byte cuts, the restart points and the scan's token reading
//!   are kept, and the lex is not, because the memory limit is set to the
//!   input's length, which holds the readings and not a lex.
//! - `kept`: all of those, and the whole lex as the single-pass engine and the
//!   set engine read it.
//!
//! The arms. "today" is the scan through the input with neither the chunk
//! route nor its readings' proof of no match
//! (`trex::engine::scan_in_without_chunks`). "again" runs it a second time, so
//! the two show how far apart two timings of the same code fall. "gated" is
//! `trex::scan_in(&p, &input)`, which takes the chunk route where its prices say.
//! "chunks" is the route alone that lexes the regions around the chunks the
//! readings keep, from restart points, whatever its prices say. "kept-chunks"
//! reads those regions out of the kept lex and lexes nothing, in the `kept`
//! state only. A route arm reads n/a where the route does not take the pattern.
//!
//! Each file's first lines give what each reading costs to make, and how many
//! significant tokens a whole lex of it holds.
//!
//! Every arm runs in this process, each timed alone over as many passes as
//! [`INNER_TARGET_MS`] needs, the order of the arms turning each round. Each
//! arm's matches are checked against a scan of the bytes first, and an arm that
//! finds other matches voids the row. The report gives the median time of
//! "today" in milliseconds and, for each other arm, the median over the rounds
//! of its time divided by "today"'s in the same round: under 1 is faster. Each
//! row says how many of the input's chunks the readings keep, and the route the
//! scan of the input took.

use std::hint::black_box;
use std::time::Instant;

use trex::ast::Pattern;
use trex::lattice::Input;
use trex::lattice::chunks::TokensFrom;

/// How long one arm is timed for, in milliseconds.
const INNER_TARGET_MS: f64 = 40.0;

/// The patterns read where none are given: kinds with a byte every token of
/// the kind holds, kinds without one, case-folded literals, plain literals, a
/// run, an alternation, a lookahead over a window, captures read back, and an
/// edit-distance group beside a literal.
const PATTERNS: [&str; 14] = [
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
];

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
    fn arms(self) -> &'static [&'static str] {
        match self {
            State::First | State::Readings => &["today", "again", "gated", "chunks"],
            State::Kept => &["today", "again", "gated", "chunks", "kept-chunks"],
        }
    }
}

/// The matches arm `arm` finds of `pattern`, or `None` where the route does
/// not take it. In the `first` state each run makes its own input.
fn run_arm(state: State, arm: &str, pattern: &Pattern, bytes: &[u8], held: &Input<'_>, most: usize) -> Option<Vec<trex::Span>> {
    let fresh;
    let input = if state == State::First {
        fresh = Input::new(bytes);
        &fresh
    } else {
        held
    };
    match arm {
        "today" | "again" => Some(trex::engine::scan_in_without_chunks(pattern, input)),
        "gated" => Some(trex::scan_in(pattern, input)),
        "chunks" => trex::lattice::chunks::scan_chunks(pattern, input, TokensFrom::Lexed, most),
        _ => trex::lattice::chunks::scan_chunks(pattern, input, TokensFrom::Kept, most),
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
    let mut rounds: usize = 7;
    let mut state = State::Kept;
    let mut most: usize = 1000;
    let mut only: Option<Vec<String>> = None;
    let mut args = std::env::args().skip(1);
    let mut after_dashes = false;
    while let Some(arg) = args.next() {
        if arg == "--rounds" {
            let given = args.next().expect("--rounds takes a count");
            rounds = given.parse().unwrap_or_else(|why| panic!("--rounds takes a count, not {given:?}: {why}"));
        } else if arg == "--most" {
            let given = args.next().expect("--most takes a share per mille");
            most = given.parse().unwrap_or_else(|why| panic!("--most takes a share per mille, not {given:?}: {why}"));
        } else if arg == "--arms" {
            let given = args.next().expect("--arms takes a list of arms");
            only = Some(given.split(',').map(str::to_string).collect());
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
    assert!(!files.is_empty(), "usage: what_the_chunk_route_saves <file>... [-- <pattern>...] [--rounds N] [--state first|readings|kept] [--most N]");
    if patterns.is_empty() {
        patterns = PATTERNS.iter().map(|p| (*p).to_string()).collect();
    }
    // "today" stays first: every other arm is read against it.
    let arms: Vec<&str> = state.arms().iter().copied().filter(|arm| *arm == "today" || only.as_ref().is_none_or(|only| only.iter().any(|name| name == arm))).collect();
    println!("{rounds} rounds a row; each arm's median ratio to today's scan, round by round; most {most} per mille");
    for file in &files {
        let bytes = std::fs::read(file).unwrap_or_else(|why| panic!("cannot read {file}: {why}"));
        // What each reading the route reads costs to make, against a first scan
        // that lexes the whole input and keeps the lex, each the median of
        // `rounds` passes over a new input, the four turning each round.
        let word = trex::parse(r"\W").unwrap_or_else(|why| panic!("\\W does not parse: {why:?}"));
        trex::lattice::set_memory(trex::lattice::Memory::Share(16));
        let lexed = Input::new(&bytes);
        black_box(trex::scan_in(&word, &lexed));
        let lexed_read = lexed.read();
        let parts = lexed_read.kept_parts().expect("a scan of \\W keeps its lex");
        let significant: usize = parts.iter().map(|part| part.kinds.len()).sum();
        println!("{file}  {significant} significant tokens in a whole lex");
        let mut made: [Vec<f64>; 5] = Default::default();
        for round in 0..rounds {
            for k in 0..5 {
                let which = (k + round) % 5;
                made[which].push(timed_ms(&mut || {
                    let input = Input::new(&bytes);
                    let read = input.read();
                    match which {
                        0 => read.present().chunks(),
                        1 => read.restarts().chunks(),
                        2 => read.scan_tokens().chunks(),
                        3 => trex::lattice::tokens::scan_reading_of_parts(&bytes, parts).chunks(),
                        _ => {
                            drop(read);
                            trex::scan_in(&word, &input).len()
                        }
                    }
                }));
            }
        }
        drop(lexed_read);
        let [present, restarts, scan_tokens, of_parts, whole] = made.map(|mut ms| median(&mut ms));
        println!(
            "{file}  to make: the byte values {present:.3} ms, the restart points {restarts:.3} ms, the scan's token reading {scan_tokens:.3} ms, or {of_parts:.3} ms from a kept lex; a first scan of \\W, lexing the whole input and keeping the lex, {whole:.3} ms"
        );
        let limit = match state {
            State::Readings => trex::lattice::Memory::Bytes(bytes.len() as u64),
            State::First | State::Kept => trex::lattice::Memory::Share(16),
        };
        trex::lattice::set_memory(limit);
        let held = Input::new(&bytes);
        prepare(state, &held);
        let lex = held.read().kept_parts().is_some();
        println!("{file}  {} bytes, the lex {}kept", bytes.len(), if lex { "" } else { "not " });
        for source in &patterns {
            let pattern = trex::parse(source).unwrap_or_else(|why| panic!("{source:?} does not parse: {why:?}"));
            let want = trex::scan(&pattern, &bytes);
            let mut applies = vec![true; arms.len()];
            let mut disagreeing = Vec::new();
            for (k, arm) in arms.iter().enumerate() {
                match run_arm(state, arm, &pattern, &bytes, &held, most) {
                    Some(found) if found != want => disagreeing.push(*arm),
                    Some(_same) => {}
                    None => applies[k] = false,
                }
            }
            if !disagreeing.is_empty() {
                println!("{file}  {source:<30}  VOID: {} found other matches than a scan of the bytes", disagreeing.join(", "));
                continue;
            }
            let covered = {
                let probe = Input::new(&bytes);
                prepare(if state == State::First { State::First } else { State::Readings }, &probe);
                trex::lattice::chunks::chunks_kept(&pattern, &probe)
            };
            let took = route(&pattern, &held);
            let mut ms: Vec<Vec<f64>> = vec![Vec::with_capacity(rounds); arms.len()];
            for round in 0..rounds {
                for k in 0..arms.len() {
                    let arm = (k + round) % arms.len();
                    if applies[arm] {
                        ms[arm].push(timed_ms(&mut || run_arm(state, arms[arm], &pattern, &bytes, &held, most).map_or(0, |found| found.len())));
                    }
                }
            }
            let today = median(&mut ms[0].clone());
            let mut row = format!("{file}  {source:<30}  {:>7} matches  today {today:9.3} ms", want.len());
            for k in 1..arms.len() {
                if applies[k] {
                    let mut ratios: Vec<f64> = ms[k].iter().zip(&ms[0]).map(|(a, b)| a / b).collect();
                    row.push_str(&format!("  {} {:.3}", arms[k], median(&mut ratios)));
                } else {
                    row.push_str(&format!("  {} n/a", arms[k]));
                }
            }
            match covered {
                Some((kept, chunks)) => row.push_str(&format!("  chunks {kept}/{chunks}")),
                None => row.push_str("  chunks n/a"),
            }
            row.push_str(&format!("  route: {took}"));
            println!("{row}");
        }
    }
}
