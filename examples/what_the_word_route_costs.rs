//! What the word-literal route costs, for the prices `engine.rs` holds it to.
//!
//! For each file named and each literal of a list that runs from dense words
//! to an absent one: what the route did over the whole input
//! (`trex::prefilter::WordRouteCounts`: the occurrences its search found, those
//! its probe read, those a lex of their run read, and the bytes and strings its
//! reader's quote scan read), the route's time in one pass,
//! and from `trex::prefilter::CUT_ROUTE_THRESHOLD` bytes up its time cut across
//! the cores, with the time of the single-pass engine's walk of the kept lex and
//! that lex's significant tokens beside them. The rows fit the route's prices
//! (`WORD_ROUTE_PRICES`) by least squares with no constant, and show the walk's
//! price (`KEPT_WALK_PS_PER_TOKEN`) on the same files. From the same threshold,
//! the route as a scan with a kept way runs it where its price says go on
//! (`trex::prefilter::byte_route_word_literals_priced`) is timed beside the cut
//! route three times in turn, the order turning each time, for what the pricing
//! costs a scan that goes on, read in one process.
//!
//! Every way's spans are held to `trex::scan`'s before any clock is read; a
//! literal whose occurrences the bytes cannot settle in a file reads `n/a`.
//!
//! Usage: `what_the_word_route_costs <file>... [--floor MS]`
//!
//! A time is the mean over as many passes as fill the floor, 20 ms unless
//! `--floor` gives another, the first pass left out, or the first pass's own
//! time where it fills the floor alone. One tab-separated line a row: the file,
//! its bytes, the literal, the matches, the found, probed, lexed, quoted and
//! strings counts, the one-pass ms, the cut ms (`n/a` under the threshold), the
//! walk's ms, the kept lex's significant tokens, the pieces the cut form reads
//! with the bytes of the widest, and the middle of the three turns' times of the
//! cut route and of the priced route (`n/a` under the threshold).

use std::hint::black_box;
use std::time::Instant;

use trex::lattice::Input;

/// The literals, from words common in most text to one that no file contains.
const LITERALS: [&str; 24] = [
    "the", "of", "and", "a", "to", "in", "is", "that", "it", "for", "which", "time", "return", "self", "if", "let", "fn", "ERROR",
    "INFO", "GET", "whale", "Ahab", "Bulkington", "xyzzy",
];

fn stop(why: &str) -> ! {
    eprintln!("what_the_word_route_costs: {why}");
    std::process::exit(2);
}

fn parse(source: &str) -> trex::ast::Pattern {
    match trex::parse(source) {
        Ok(pattern) => pattern,
        Err(why) => stop(&format!("{source}: {}", why.msg)),
    }
}

/// Milliseconds one pass of `run` takes: the mean over as many passes as fill
/// `floor_ms`, the first pass left out, or the first pass's own time where it
/// fills the floor alone.
fn timed_ms(run: &mut dyn FnMut() -> usize, floor_ms: f64) -> f64 {
    let clock = Instant::now();
    black_box(run());
    let first = clock.elapsed().as_secs_f64() * 1000.0;
    if first >= floor_ms {
        return first;
    }
    let mut passes: u32 = 0;
    let clock = Instant::now();
    loop {
        black_box(run());
        passes += 1;
        let ms = clock.elapsed().as_secs_f64() * 1000.0;
        if ms >= floor_ms {
            return ms / f64::from(passes);
        }
    }
}

/// The middle of `times`.
fn middle(times: &mut [f64]) -> f64 {
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

fn main() {
    let mut floor_ms = 20.0;
    let mut files: Vec<String> = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--floor" {
            let Some(value) = args.next() else { stop("--floor takes a number of ms") };
            floor_ms = match value.parse() {
                Ok(ms) => ms,
                Err(why) => stop(&format!("--floor {value}: {why}")),
            };
        } else {
            files.push(arg);
        }
    }
    if files.is_empty() {
        stop("name one file or more");
    }
    // The pool of workers runs from the start, so the route cuts from
    // `CUT_ROUTE_THRESHOLD` up whatever order the files come in, as it does in
    // a process that has already worked across the cores.
    flynnel::sched::arena::global_local_arena();
    println!("file\tbytes\tliteral\tmatches\tfound\tprobed\tlexed\tquoted\tstrings\tone_pass_ms\tcut_ms\twalk_ms\tkept_tokens\tpieces\twidest\tcut_turns_ms\tpriced_turns_ms");
    for file in &files {
        let bytes = match std::fs::read(file) {
            Ok(bytes) => bytes,
            Err(why) => stop(&format!("{file}: {why}")),
        };
        let kept = Input::new(&bytes);
        // The lex each engine reads, kept as a scan through the input keeps it.
        for source in [r"\W", r"\W:a \W:b \W:c \W:d =a"] {
            black_box(trex::scan_in(&parse(source), &kept));
        }
        let read = kept.read();
        let Some(parts) = read.kept_parts() else { stop(&format!("{file}: no lex was kept")) };
        let tokens: usize = parts.iter().map(|part| part.kinds.len()).sum();
        // The pieces the route cuts the input into across the cores.
        let bounds = trex::parallel_lex::newline_boundaries(&bytes, trex::cores::count() * 4);
        let widest = bounds.windows(2).map(|piece| piece[1] - piece[0]).max().expect("an input has one piece at least");
        for lit in LITERALS {
            let pattern = parse(&format!("\"{lit}\""));
            let expected = trex::scan(&pattern, &bytes);
            let Some((spans, counts)) = trex::prefilter::byte_route_word_literals_counted(&[lit], &bytes) else {
                println!("{file}\t{}\t{lit}\tn/a", bytes.len());
                continue;
            };
            if spans != expected {
                stop(&format!("{file} {lit}: the counted route found {} matches where the scan found {}", spans.len(), expected.len()));
            }
            let shipped = trex::prefilter::byte_route_word_literals(&[lit], &bytes);
            if shipped.as_ref() != Some(&expected) {
                stop(&format!("{file} {lit}: the route as it ships did not find the scan's matches"));
            }
            match trex::nfa::scan_nfa_parts(&pattern, &bytes, parts) {
                Some(walked) if walked == expected => {}
                Some(walked) => stop(&format!("{file} {lit}: the walk found {} matches where the scan found {}", walked.len(), expected.len())),
                None => stop(&format!("{file} {lit}: the walk of the kept lex does not take the pattern")),
            }
            let one_pass = timed_ms(&mut || trex::prefilter::byte_route_word_literals_counted(&[lit], &bytes).map_or(0, |(spans, _)| spans.len()), floor_ms);
            let cut = if bytes.len() >= trex::prefilter::CUT_ROUTE_THRESHOLD {
                format!("{:.4}", timed_ms(&mut || trex::prefilter::byte_route_word_literals(&[lit], &bytes).map_or(0, |spans| spans.len()), floor_ms))
            } else {
                "n/a".to_string()
            };
            let walk = timed_ms(&mut || trex::nfa::scan_nfa_parts(&pattern, &bytes, parts).map_or(0, |spans| spans.len()), floor_ms);
            let (cut_turns, priced_turns) = if bytes.len() >= trex::prefilter::CUT_ROUTE_THRESHOLD {
                if trex::prefilter::byte_route_word_literals_priced(&[lit], &bytes).as_ref() != Some(&expected) {
                    stop(&format!("{file} {lit}: the priced route did not find the scan's matches"));
                }
                let mut cut_times = Vec::with_capacity(3);
                let mut priced_times = Vec::with_capacity(3);
                for turn in 0..3 {
                    let mut cut_arm = || trex::prefilter::byte_route_word_literals(&[lit], &bytes).map_or(0, |spans| spans.len());
                    let mut priced_arm = || trex::prefilter::byte_route_word_literals_priced(&[lit], &bytes).map_or(0, |spans| spans.len());
                    if turn % 2 == 0 {
                        cut_times.push(timed_ms(&mut cut_arm, floor_ms));
                        priced_times.push(timed_ms(&mut priced_arm, floor_ms));
                    } else {
                        priced_times.push(timed_ms(&mut priced_arm, floor_ms));
                        cut_times.push(timed_ms(&mut cut_arm, floor_ms));
                    }
                }
                (format!("{:.4}", middle(&mut cut_times)), format!("{:.4}", middle(&mut priced_times)))
            } else {
                ("n/a".to_string(), "n/a".to_string())
            };
            println!(
                "{file}\t{}\t{lit}\t{}\t{}\t{}\t{}\t{}\t{}\t{one_pass:.4}\t{cut}\t{walk:.4}\t{tokens}\t{}\t{widest}\t{cut_turns}\t{priced_turns}",
                bytes.len(),
                expected.len(),
                counts.found,
                counts.probed,
                counts.lexed,
                counts.quoted,
                counts.strings,
                bounds.len() - 1,
            );
        }
    }
}
