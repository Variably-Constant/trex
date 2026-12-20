//! What the plain-slice cache costs and saves a scan of plain bytes, under each
//! choice of when a plain call keeps its lex, by arms in one binary, each arm's
//! matches checked equal to the scan with the cache off before it is timed.
//!
//! - "off": `trex::scan` with the cache off, as a scan of bytes ran before it.
//! - "first keeps": the first call over a buffer, where the first call that
//!   lexes the whole input keeps its lex and makes the key.
//! - "first notes": the first call over a buffer, where it only notes the
//!   buffer's address and length.
//! - "second keeps": the second call at the same address and length, where the
//!   first only noted it: it makes the key and keeps the lex it makes.
//! - "repeat": a call over a buffer whose lex is kept, which makes the key and
//!   reads the kept lex.
//!
//! What an arm needs before its call (forgetting every buffer, a call before
//! it) runs off the clock. Each round times each arm once, the order turning
//! each round. A row gives each arm's median in milliseconds and, in brackets,
//! the median over the rounds of its time divided by "off"'s in the same round.
//!
//! Usage: `what_a_plain_cache_saves <rounds> <file>... [-- <pattern>...]`

use std::hint::black_box;
use std::time::Instant;

use trex::lattice::plain::{Keep, forget_all, set_keep};

/// The patterns read where none are given: shapes the engine or the kind route
/// reads over a whole lex, then routes that may lex no whole input.
const PATTERNS: [&str; 6] = [r"\W+ \N", r"\W \W \N", r"\N{2,3}", r"\E:a \W:b \W:c \W:d =b", r#""the" \W"#, r"\U"];

/// One arm: its name, what it needs off the clock, and the call it times.
struct Arm<'a> {
    name: &'static str,
    before: Box<dyn Fn() + 'a>,
    call: Box<dyn Fn() -> Vec<trex::Span> + 'a>,
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

fn main() {
    let usage = "usage: what_a_plain_cache_saves <rounds> <file>... [-- <pattern>...]";
    let mut args = std::env::args().skip(1);
    let given = args.next().expect(usage);
    let rounds: usize = given.parse().unwrap_or_else(|why| panic!("rounds is a count, not {given:?}: {why}"));
    let rest: Vec<String> = args.collect();
    let (files, sources): (Vec<String>, Vec<String>) = match rest.iter().position(|arg| arg == "--") {
        Some(at) => (rest[..at].to_vec(), rest[at + 1..].to_vec()),
        None => (rest, PATTERNS.iter().map(|source| (*source).to_string()).collect()),
    };
    assert!(!files.is_empty() && !sources.is_empty() && rounds > 0, "{usage}");
    for file in &files {
        let bytes = std::fs::read(file).unwrap_or_else(|why| panic!("cannot read {file}: {why}"));
        println!("# {file}: {} bytes", bytes.len());
        for source in &sources {
            let pattern = trex::parse(source).unwrap_or_else(|why| panic!("{source:?} does not parse: {why:?}"));
            let bytes = &bytes[..];
            let pattern = &pattern;
            set_keep(Keep::Off);
            let want = trex::scan(pattern, bytes);
            let fresh = |keep: Keep| {
                move || {
                    set_keep(keep);
                    forget_all();
                }
            };
            let called_once = |keep: Keep| {
                move || {
                    set_keep(keep);
                    forget_all();
                    black_box(trex::scan(pattern, bytes));
                }
            };
            let arms: Vec<Arm<'_>> = vec![
                Arm { name: "off", before: Box::new(|| set_keep(Keep::Off)), call: Box::new(|| trex::scan(pattern, bytes)) },
                Arm { name: "first keeps", before: Box::new(fresh(Keep::First)), call: Box::new(|| trex::scan(pattern, bytes)) },
                Arm { name: "first notes", before: Box::new(fresh(Keep::Second)), call: Box::new(|| trex::scan(pattern, bytes)) },
                Arm { name: "second keeps", before: Box::new(called_once(Keep::Second)), call: Box::new(|| trex::scan(pattern, bytes)) },
                Arm { name: "repeat", before: Box::new(called_once(Keep::First)), call: Box::new(|| trex::scan(pattern, bytes)) },
            ];
            for arm in &arms {
                (arm.before)();
                assert_eq!((arm.call)(), want, "{file} {source}: {} finds what the scan with the cache off finds", arm.name);
            }
            let mut times = vec![Vec::new(); arms.len()];
            let mut ratios = vec![Vec::new(); arms.len()];
            for round in 0..rounds {
                let mut this_round = vec![0f64; arms.len()];
                for turn in 0..arms.len() {
                    let k = (turn + round) % arms.len();
                    (arms[k].before)();
                    let clock = Instant::now();
                    black_box((arms[k].call)());
                    this_round[k] = clock.elapsed().as_secs_f64() * 1e3;
                }
                for (k, &ms) in this_round.iter().enumerate() {
                    times[k].push(ms);
                    ratios[k].push(ms / this_round[0]);
                }
            }
            let row: Vec<String> = arms
                .iter()
                .enumerate()
                .map(|(k, arm)| format!("{} {:.3} ms ({:.3})", arm.name, median(times[k].clone()), median(ratios[k].clone())))
                .collect();
            println!("{source}\t{} matches\t{}", want.len(), row.join("\t"));
        }
    }
    forget_all();
    set_keep(Keep::Second);
}
