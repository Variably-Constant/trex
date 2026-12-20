//! What a column of token fingerprints saves a whole-word search, measured
//! over real files.
//!
//! Usage: `what_a_text_column_saves <file>... [--rounds N] [--no-list-raw]`
//!
//! A one-word search through [`trex::split::Split`] walks every token of its
//! input. A [`trex::split::Column`] keeps a mark of two bytes for each token:
//! 0 where the split has to read the token, 1 for a token with no word
//! character, and for a whole word a fingerprint of its text under simple
//! case folding. Read by the column, the search reads only the tokens whose
//! mark is 0 or one of its words' fingerprints, and confirms each on the
//! bytes, so a fingerprint two texts share costs a read and never a wrong
//! answer.
//!
//! For each file the example lexes it and makes its column in a pass over
//! the tokens. Then for a common word, a word seen once, a word the file does
//! not hold, the common word in capitals under `(?i)`, and one of 1,000 of
//! the file's words from every part of the list by count, it holds the spans
//! of the walk and of the column to the raw search's before any timing. Each
//! round then times every arm once, in an order that turns each round: the
//! raw search, the walk, the column, and the raw search again as the copy,
//! whose ratio to the first is what two runs of one search differ by. `N`
//! rounds, 5 unless `--rounds` says. With `--no-list-raw` the list's raw
//! search runs once, for its spans, and is not timed: the list's arms are the
//! walk, the column, and the walk again as the copy, each ratio over the
//! walk.
//!
//! Rows, tab-separated, the first cell naming the row:
//!
//! - `column`: the file, its bytes and tokens, the kept tokens' bytes, the
//!   column's bytes, and the tokens every search reads whole.
//! - `build`: what the column costs a kept input, in rounds turned as the
//!   searches' are: the lex alone, the lex and then the column, and the lex
//!   alone again as the copy, each with its median milliseconds and the
//!   median of the per-round ratio to the lex alone.
//! - `reads`: for each search, the tokens the column read, those whose mark
//!   was one of the search's fingerprints, and of those the ones whose text
//!   was none of its words.
//! - `time`: for each search and arm, the median milliseconds over the rounds
//!   and the median of the per-round ratio to the first arm.

use std::collections::HashMap;
use std::time::Instant;

use trex::byte_search::{RawMatches, RawRegex};
use trex::split::{Column, Split};
use trex::token::{Token, TokenKind};

/// How many of a file's words the list search names.
const LISTED: usize = 1_000;

/// An arm of a timing: its name and what it runs, which gives a count the
/// round checks.
type Arm<'a> = (String, Box<dyn Fn() -> usize + 'a>);

fn main() {
    let mut rounds = 5;
    let mut list_raw = true;
    let mut files = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--no-list-raw" {
            list_raw = false;
            continue;
        }
        if arg != "--rounds" {
            files.push(arg);
            continue;
        }
        rounds = match args.next() {
            Some(count) => match count.parse::<usize>() {
                Ok(count) if count > 0 => count,
                Ok(_none) => stop("--rounds takes a count of 1 or more"),
                Err(why) => stop(&format!("--rounds takes a count: {why}")),
            },
            None => stop("--rounds takes a count"),
        };
    }
    if files.is_empty() {
        stop("usage: what_a_text_column_saves <file>... [--rounds N] [--no-list-raw]");
    }
    for path in &files {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(why) => stop(&format!("{path}: {why}")),
        };
        measure(path, &bytes, rounds, list_raw);
    }
}

/// Say `why` on the standard error and end with exit status 2.
fn stop(why: &str) -> ! {
    eprintln!("what_a_text_column_saves: {why}");
    std::process::exit(2);
}

/// The milliseconds since `clock` started.
fn ms(clock: Instant) -> f64 {
    clock.elapsed().as_secs_f64() * 1e3
}

/// The median of `values`, the upper of the two middle ones for an even count.
fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

/// Time `arms` over `rounds` rounds, each arm once a round in an order that
/// turns each round, each run's count held to `expected` where it names one,
/// and print a row named `row` for each arm under `labels`: its median
/// milliseconds and the median of its per-round ratio to the first arm.
fn time_arms(row: &str, labels: &str, arms: &[Arm<'_>], rounds: usize, expected: Option<usize>) {
    let mut times: Vec<Vec<f64>> = vec![Vec::with_capacity(rounds); arms.len()];
    for round in 0..rounds {
        for k in 0..arms.len() {
            let at = (round + k) % arms.len();
            let clock = Instant::now();
            let found = std::hint::black_box((arms[at].1)());
            times[at].push(ms(clock));
            if let Some(expected) = expected {
                assert_eq!(found, expected, "{labels}: {}", arms[at].0);
            }
        }
    }
    for (at, (label, _arm)) in arms.iter().enumerate() {
        let mut ratios: Vec<f64> = times[at].iter().zip(&times[0]).map(|(time, base)| time / base).collect();
        let mut own = times[at].clone();
        println!("{row}\t{labels}\t{label}\t{:.3} ms\t{:.3}", median(&mut own), median(&mut ratios));
    }
}

/// The rows for the file at `path`, whose bytes are `bytes`, the list's raw
/// search timed where `list_raw` says.
fn measure(path: &str, bytes: &[u8], rounds: usize, list_raw: bool) {
    let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |name| name.to_string_lossy().into_owned());
    let tokens = trex::lexer::lex(bytes);
    let column = Column::of(bytes, &tokens);
    let whole = column.read_whole();
    println!(
        "column\t{name}\t{} bytes\t{} tokens\t{} bytes kept as tokens\t{} bytes kept as the column\tread whole: {whole} tokens, {:.1}%",
        bytes.len(),
        tokens.len(),
        tokens.len() * std::mem::size_of::<Token>(),
        column.bytes(),
        100.0 * whole as f64 / tokens.len().max(1) as f64
    );
    let build: [Arm<'_>; 3] = [
        ("the lex alone".to_string(), Box::new(|| trex::lexer::lex(bytes).len())),
        ("the lex, then the column".to_string(), Box::new(|| Column::of(bytes, &trex::lexer::lex(bytes)).bytes())),
        ("the lex alone again".to_string(), Box::new(|| trex::lexer::lex(bytes).len())),
    ];
    time_arms("build", &name, &build, rounds, None);
    for (search, source) in searches(bytes, &tokens) {
        let pattern = match trex::bytepat::parse_raw(source.as_bytes()) {
            Ok(pattern) => pattern,
            Err(why) => stop(&format!("{search}: {why}")),
        };
        let Some(split) = Split::of(&pattern) else {
            stop(&format!("{search} is none of the shapes the split reads"));
        };
        let raw = RawRegex::compile(&pattern);
        let by_bytes: Vec<(usize, usize)> = RawMatches::new(&raw, bytes, 0, None).map(|hit| (hit.start, hit.end)).collect();
        let read = |spans: Vec<trex::engine::Span>| spans.iter().map(|span| (span.start(), span.end())).collect::<Vec<_>>();
        assert_eq!(read(split.spans(bytes, &tokens)), by_bytes, "{search} over {name}: the walk");
        let Some(spans) = split.spans_by_column(bytes, &tokens, &column) else {
            stop(&format!("{search}: the column names no tokens for it"));
        };
        assert_eq!(read(spans), by_bytes, "{search} over {name}: the column");
        if let Some((reads, printed, none_of_them)) = split.column_hits(bytes, &tokens, &column) {
            println!("reads\t{name}\t{search}\t{reads} tokens read\t{printed} by fingerprint\t{none_of_them} of them none of its words");
        }
        let raw_timed = list_raw || !search.starts_with("one of");
        let mut arms: Vec<Arm<'_>> = Vec::new();
        if raw_timed {
            arms.push(("the raw search".to_string(), Box::new(|| RawMatches::new(&raw, bytes, 0, None).count())));
        }
        arms.push(("the walk".to_string(), Box::new(|| split.spans(bytes, &tokens).len())));
        arms.push(("the column".to_string(), Box::new(|| split.spans_by_column(bytes, &tokens, &column).map_or(0, |spans| spans.len()))));
        if raw_timed {
            arms.push(("the raw search again".to_string(), Box::new(|| RawMatches::new(&raw, bytes, 0, None).count())));
        } else {
            arms.push(("the walk again".to_string(), Box::new(|| split.spans(bytes, &tokens).len())));
        }
        time_arms("time", &format!("{name}\t{search}"), &arms, rounds, Some(by_bytes.len()));
    }
}

/// The searches over a file, each named: a common word; a word seen once, or
/// the least common where none is; a word the file does not hold; the common
/// word in capitals under `(?i)`; and one of `LISTED` of the file's words,
/// taken at even steps through the list by count. Each word is of three
/// ASCII letters or more.
fn searches(bytes: &[u8], tokens: &[Token]) -> Vec<(String, String)> {
    let mut counts: HashMap<&[u8], usize> = HashMap::new();
    for token in tokens.iter().filter(|token| token.kind == TokenKind::Word) {
        let text = &bytes[token.start()..token.end()];
        if text.len() >= 3 && text.iter().all(u8::is_ascii_alphabetic) {
            *counts.entry(text).or_insert(0) += 1;
        }
    }
    let mut by_count: Vec<(&[u8], usize)> = counts.into_iter().collect();
    by_count.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let word = |text: &[u8]| String::from_utf8_lossy(text).into_owned();
    let mut searches = vec![("an absent word".to_string(), r"\bzqxjkvwyzq\b".to_string())];
    let (Some(&(common, _count)), Some(&(rare, _rare_count))) = (by_count.first(), by_count.iter().find(|(_text, count)| *count == 1).or(by_count.last())) else {
        return searches;
    };
    let (common, rare) = (word(common), word(rare));
    let step = by_count.len().div_ceil(LISTED).max(1);
    let listed: Vec<String> = by_count.iter().step_by(step).take(LISTED).map(|(text, _count)| word(text)).collect();
    searches.push((format!("a common word, {common}"), format!(r"\b{common}\b")));
    searches.push((format!("a word seen once, {rare}"), format!(r"\b{rare}\b")));
    searches.push((format!("(?i) common word, {}", common.to_ascii_uppercase()), format!(r"(?i)\b{}\b", common.to_ascii_uppercase())));
    searches.push((format!("one of {} words", listed.len()), format!(r"\b(?:{})\b", listed.join("|"))));
    searches
}
