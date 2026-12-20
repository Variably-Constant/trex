//! What reading a run of one kind as one entry saves, for the patterns that open
//! with an open run of one kind, `\W+ \N` and its like, by arms in one binary in
//! three groups, each arm's matches checked equal to the serial sweep's, one
//! thread carrying every attempt at once, before anything is timed.
//!
//! Over a held file's kept lex: "every anchor" is the single-pass engine with an
//! attempt at every anchor, as it fills its table for any other pattern; "run
//! starts" is the engine as a scan runs it, attempting each run's first token
//! once for the whole run where the pattern allows; "route" walks the kept runs
//! of the kind stream; "route by tokens" walks the kept lex's kinds a token at
//! a time, with no runs; "scan_in" is a scan through the held input, which picks
//! its route by its prices.
//!
//! Over the bytes, lexed again each time, for the patterns the route takes:
//! "bytes every anchor" lexes and runs the engine with an attempt at every
//! anchor; "bytes engine" is `trex::nfa::scan_nfa`, the engine as a scan runs
//! it; "bytes scan" is `trex::scan`, which takes the route and makes the runs;
//! "bytes by tokens" lexes and walks the kinds a token at a time.
//!
//! Over each line alone, as `trex grep -t` scans a line it prints, for the
//! patterns the route takes: "lines engine" is `trex::nfa::scan_nfa` and "lines
//! scan" is `trex::scan`, each line by itself.
//!
//! Each round times each arm once, the order turning each round. A row gives each
//! arm's median in milliseconds and, in brackets, the median over the rounds of
//! its time divided by its group's first arm's in the same round. How long making
//! the runs takes, once a file, is printed beside.
//!
//! Usage: `what_an_open_run_route_saves <rounds> <file>... [-- <pattern>...]`

use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

use trex::lattice::{Input, Lattice};

/// The patterns read where none are given: the open runs the route takes, then
/// shapes only the engine takes.
const PATTERNS: [&str; 10] = [
    r"\W+ \N",
    r"\W+",
    r"\W{2,} \N",
    r"\N+ \W",
    r"\W+ \P \W",
    r"\W+? \N",
    r"\W* \N",
    r"\W+ \W \N",
    r"\W+ (\N | \P)",
    r"\W+? \W",
];

/// One arm: its name, the group it is timed against the first arm of, and the
/// scan it times, which gives back the matches.
type Arm<'a> = (&'static str, usize, Box<dyn Fn() -> Vec<trex::Span> + 'a>);

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

/// How many tokens a run of the kind `code` holds on average in the stream
/// `parts` holds, a run crossing from one part into the next counted once.
fn mean_run(parts: &[trex::lexer::Significant], code: u32) -> f64 {
    let (mut tokens, mut runs, mut before) = (0usize, 0usize, None::<u32>);
    for &kind in parts.iter().flat_map(|part| part.kinds.iter()) {
        if kind == code {
            tokens += 1;
            if before != Some(code) {
                runs += 1;
            }
        }
        before = Some(kind);
    }
    tokens as f64 / runs.max(1) as f64
}

/// The matches of `scan` over each line of `bytes` alone, offset to the line's
/// place in `bytes`.
fn line_by_line(bytes: &[u8], scan: impl Fn(&[u8]) -> Vec<trex::Span>) -> Vec<trex::Span> {
    let mut out = Vec::new();
    let mut at = 0usize;
    for line in bytes.split_inclusive(|&b| b == b'\n') {
        let base = u32::try_from(at).expect("a file within the stored width");
        out.extend(scan(line).into_iter().map(|span| trex::Span { start: span.start + base, end: span.end + base }));
        at += line.len();
    }
    out
}

fn main() {
    let usage = "usage: what_an_open_run_route_saves <rounds> <file>... [-- <pattern>...]";
    let mut args = std::env::args().skip(1);
    let given = args.next().expect(usage);
    let rounds: usize = given.parse().unwrap_or_else(|why| panic!("rounds is a count, not {given:?}: {why}"));
    let rest: Vec<String> = args.collect();
    let (files, patterns): (Vec<String>, Vec<String>) = match rest.iter().position(|arg| arg == "--") {
        Some(at) => (rest[..at].to_vec(), rest[at + 1..].to_vec()),
        None => (rest, PATTERNS.iter().map(|source| (*source).to_string()).collect()),
    };
    assert!(!files.is_empty() && !patterns.is_empty() && rounds > 0, "{usage}");
    for file in &files {
        let bytes = std::fs::read(file).unwrap_or_else(|why| panic!("cannot read {file}: {why}"));
        let tokens = trex::lexer::lex(&bytes);
        let held = Input::with(&bytes, Arc::new(Lattice::new()));
        black_box(trex::scan_in(&trex::parse(r"\W+ \N").expect("the pattern parses"), &held));
        let read = held.read();
        let parts = read.kept_parts().expect("a scan through the input keeps its lex");
        let clock = Instant::now();
        let made = trex::kind_route::KindRuns::of(parts);
        let making = clock.elapsed().as_secs_f64() * 1e3;
        let kept = read.kind_runs(parts);
        if let Some(kept) = kept {
            assert_eq!(*kept, made, "{file}: the kept runs are the runs of the kept lex");
        }
        // The route arm walks the runs whether or not the input keeps them, so
        // the two walks are timed against each other on every file.
        let runs = &made;
        let significant: usize = parts.iter().map(|part| part.kinds.len()).sum();
        println!(
            "# {file}: {} bytes, {significant} significant tokens in {} runs, the runs made in {making:.3} ms and {}; tokens a run of words {:.3}, of numbers {:.3}",
            bytes.len(),
            runs.len(),
            if kept.is_some() { "kept" } else { "not kept, being too short" },
            mean_run(parts, trex::token::TokenKind::Word.code()),
            mean_run(parts, trex::token::TokenKind::Number.code()),
        );
        for source in &patterns {
            let pattern = trex::parse(source).unwrap_or_else(|why| panic!("{source} parses: {why:?}"));
            let want = trex::nfa::scan_nfa_over_serial(&pattern, &bytes, &tokens)
                .expect("the single-pass engine takes the pattern");
            let engine = |input: &[u8]| trex::nfa::scan_nfa(&pattern, input).expect("the engine takes it");
            let mut arms: Vec<Arm<'_>> = vec![
                (
                    "every anchor",
                    0,
                    Box::new(|| {
                        trex::nfa::scan_nfa_parts_every_anchor(&pattern, &bytes, parts).expect("the engine takes it")
                    }),
                ),
                (
                    "run starts",
                    0,
                    Box::new(|| trex::nfa::scan_nfa_parts(&pattern, &bytes, parts).expect("the engine takes it")),
                ),
            ];
            let open = trex::kind_route::open_run(&pattern);
            if let Some(open) = open.clone() {
                let by_tokens = open.clone();
                arms.push(("route", 0, Box::new(move || trex::kind_route::scan_open_run(&open, runs, parts))));
                arms.push((
                    "route by tokens",
                    0,
                    Box::new(move || trex::kind_route::scan_open_run_tokens(&by_tokens, parts)),
                ));
            }
            arms.push(("scan_in", 0, Box::new(|| trex::scan_in(&pattern, &held))));
            if let Some(open) = open {
                arms.push((
                    "bytes every anchor",
                    1,
                    Box::new(|| {
                        let lexed = trex::parallel_lex::lex_significant_parts_owned(&bytes);
                        trex::nfa::scan_nfa_parts_every_anchor(&pattern, &bytes, lexed.parts())
                            .expect("the engine takes it")
                    }),
                ));
                arms.push(("bytes engine", 1, Box::new(|| engine(&bytes))));
                arms.push(("bytes scan", 1, Box::new(|| trex::scan(&pattern, &bytes))));
                let text: &[u8] = &bytes;
                arms.push((
                    "bytes by tokens",
                    1,
                    Box::new(move || {
                        let lexed = trex::parallel_lex::lex_significant_parts_owned(text);
                        trex::kind_route::scan_open_run_tokens(&open, lexed.parts())
                    }),
                ));
                arms.push(("lines engine", 2, Box::new(|| line_by_line(&bytes, engine))));
                arms.push(("lines scan", 2, Box::new(|| line_by_line(&bytes, |line| trex::scan(&pattern, line)))));
            }
            for (name, group, arm) in &arms {
                // Each line is lexed alone, so a match per line is the serial sweep
                // over that line, and the lines' matches are checked against the
                // sweep over each line rather than over the whole file.
                let expected = if *group == 2 {
                    line_by_line(&bytes, |line| {
                        trex::nfa::scan_nfa_over_serial(&pattern, line, &trex::lexer::lex(line))
                            .expect("the single-pass engine takes the pattern")
                    })
                } else {
                    want.clone()
                };
                assert_eq!(arm(), expected, "{file} {source}: {name} finds what the serial sweep finds");
            }
            let firsts: Vec<usize> =
                (0..3).map(|group| arms.iter().position(|arm| arm.1 == group).unwrap_or(0)).collect();
            let mut times = vec![Vec::with_capacity(rounds); arms.len()];
            let mut ratios = vec![Vec::with_capacity(rounds); arms.len()];
            for round in 0..rounds {
                let mut this = vec![0.0; arms.len()];
                for k in 0..arms.len() {
                    let at = (k + round) % arms.len();
                    let clock = Instant::now();
                    black_box((arms[at].2)());
                    this[at] = clock.elapsed().as_secs_f64() * 1e3;
                }
                for (at, ms) in this.iter().enumerate() {
                    times[at].push(*ms);
                    ratios[at].push(ms / this[firsts[arms[at].1]]);
                }
            }
            let row: Vec<String> = arms
                .iter()
                .zip(times.into_iter().zip(ratios))
                .map(|((name, _, _), (times, ratios))| {
                    format!("{name} {:.3} ms ({:.3})", median(times), median(ratios))
                })
                .collect();
            println!("{source}\t{} matches\t{}", want.len(), row.join("\t"));
        }
    }
}
