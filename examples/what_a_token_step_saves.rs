//! What reading a raw search by the step each token makes on its automaton
//! saves, measured over real files.
//!
//! Usage: `what_a_token_step_saves <file>... [--rounds N] [--close-rounds M]`
//!
//! A [`trex::steps::Stepper`] holds a raw search with its search automaton,
//! the pattern's position automaton started afresh at every byte. A token's
//! idle step is what its text does to that automaton from a place where no
//! match is under way, so it is made once for a text. A run over an input's
//! tokens looks each token's step up, reads by its bytes only a token met
//! with a match under way, and hands the search itself only the regions in
//! which a step says a match ends.
//!
//! For each file the example reads two cuts, the lexer's tokens and those
//! tokens cut into their token slices, and makes searches from the file's own
//! words: a common word as bytes and as a whole word, in capitals under
//! `(?ia)` and under `(?i)`, one of three words, the common word twice with a
//! word between, a word the file does not hold as bytes and as a whole word,
//! a number with a unit, letters then digits, and eight or more hex digits.
//! A search whose pattern has no stepper is named with the reason and timed
//! by the raw search alone. For every other search each arm's spans are held
//! to the raw search's first, and the arms are timed in rounds whose order
//! turns each round: `N` rounds, 3 unless `--rounds` says, and `M` rounds, 11
//! unless `--close-rounds` says, where two arms read within 10 percent of
//! each other after the first `N`.
//!
//! Rows, tab-separated, the first cell naming the row:
//!
//! - `texts`: for each cut, its tokens, its distinct texts, and the bytes the
//!   texts' numbers keep for each byte of input.
//! - `build`: what the names of the texts cost a kept input: the lex alone;
//!   the lex and the text numbers; the lex and the column; the lex, the token
//!   slices and their text numbers; and the lex alone again as the copy.
//! - `refused`: a search with no stepper, and why.
//! - `steps`: for each search and cut, the distinct texts, the milliseconds
//!   to make their idle steps, how many leave a match under way and in how
//!   many a match ends.
//! - `regions`: for each search and way of running it, the regions the
//!   search itself read, their share of the input's bytes, and the tokens met
//!   with a match under way.
//! - `time`: for each search and arm, the rounds run, the median milliseconds
//!   and the median of the per-round ratio to the first arm, the raw search;
//!   the last arm is the raw search again, as the copy.

use std::collections::HashMap;
use std::time::Instant;

use trex::byte_search::{RawMatches, RawRegex};
use trex::split::{Column, Split, sliced};
use trex::steps::{Found, Step, Stepper, Texts};
use trex::token::{Token, TokenKind};

/// How close two arms' medians are for a search to be timed for more rounds.
const CLOSE: f64 = 1.10;

/// An arm of a timing: its name and what it runs, which gives a count the
/// round checks.
type Arm<'a> = (String, Box<dyn FnMut() -> usize + 'a>);

/// How many rounds a timing runs, and how many where two arms read close.
#[derive(Clone, Copy)]
struct Rounds {
    few: usize,
    close: usize,
}

fn main() {
    let mut rounds = Rounds { few: 3, close: 11 };
    let mut files = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let count = |args: &mut dyn Iterator<Item = String>| match args.next().map(|count| count.parse::<usize>()) {
            Some(Ok(count)) if count > 0 => count,
            Some(Ok(_none)) => stop(&format!("{arg} takes a count of 1 or more")),
            Some(Err(why)) => stop(&format!("{arg} takes a count: {why}")),
            None => stop(&format!("{arg} takes a count")),
        };
        match arg.as_str() {
            "--rounds" => rounds.few = count(&mut args),
            "--close-rounds" => rounds.close = count(&mut args),
            _a_file => files.push(arg),
        }
    }
    if files.is_empty() {
        stop("usage: what_a_token_step_saves <file>... [--rounds N] [--close-rounds M]");
    }
    for path in &files {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(why) => stop(&format!("{path}: {why}")),
        };
        measure(path, &bytes, rounds);
    }
}

/// Say `why` on the standard error and end with exit status 2.
fn stop(why: &str) -> ! {
    eprintln!("what_a_token_step_saves: {why}");
    std::process::exit(2);
}

/// The milliseconds since `clock` started.
fn ms(clock: Instant) -> f64 {
    clock.elapsed().as_secs_f64() * 1e3
}

/// The median of `values`, the upper of the two middle ones for an even count.
fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted[sorted.len() / 2]
}

/// Whether two of the arms `times` holds, the last one left out as the copy
/// of the first, have medians within [`CLOSE`] of each other.
fn close(times: &[Vec<f64>]) -> bool {
    let medians: Vec<f64> = times[..times.len() - 1].iter().map(|own| median(own)).collect();
    medians.iter().enumerate().any(|(at, &one)| medians[at + 1..].iter().any(|&other| one.max(other) <= CLOSE * one.min(other)))
}

/// Time `arms`, each once a round in an order that turns each round, each
/// run's count held to `expected` where it names one: `rounds.few` rounds,
/// and `rounds.close` in all where two arms read close after those. Print a
/// row named `row` for each arm under `labels`: the rounds run, its median
/// milliseconds and the median of its per-round ratio to the first arm.
fn time_arms(row: &str, labels: &str, arms: &mut [Arm<'_>], rounds: Rounds, expected: Option<usize>) {
    let mut times: Vec<Vec<f64>> = vec![Vec::new(); arms.len()];
    let mut round = 0;
    let mut wanted = rounds.few;
    loop {
        if round == wanted {
            if wanted == rounds.few && rounds.close > rounds.few && close(&times) {
                wanted = rounds.close;
            } else {
                break;
            }
        }
        for k in 0..arms.len() {
            let at = (round + k) % arms.len();
            let clock = Instant::now();
            let found = std::hint::black_box((arms[at].1)());
            times[at].push(ms(clock));
            if let Some(expected) = expected {
                assert_eq!(found, expected, "{labels}: {}", arms[at].0);
            }
        }
        round += 1;
    }
    for (at, (label, _arm)) in arms.iter().enumerate() {
        let ratios: Vec<f64> = times[at].iter().zip(&times[0]).map(|(time, base)| time / base).collect();
        println!("{row}\t{labels}\t{label}\t{round} rounds\t{:.3} ms\t{:.3}", median(&times[at]), median(&ratios));
    }
}

/// A cut of a file into tokens, with its name and the numbers of its texts.
struct Cut {
    name: &'static str,
    tokens: Vec<Token>,
    texts: Texts,
}

impl Cut {
    fn of(name: &'static str, bytes: &[u8], tokens: Vec<Token>) -> Cut {
        let texts = numbers(bytes, &tokens);
        Cut { name, tokens, texts }
    }
}

/// The numbers of the texts of `tokens`, which are `bytes`'s. An input of
/// more tokens than a number holds has none, and the example stops there.
fn numbers(bytes: &[u8], tokens: &[Token]) -> Texts {
    match Texts::of(bytes, tokens) {
        Ok(texts) => texts,
        Err(why) => stop(why),
    }
}

/// The spans a run found, as pairs.
fn spans_of(found: &Found) -> Vec<(usize, usize)> {
    found.spans.iter().map(|span| (span.start(), span.end())).collect()
}

/// The `regions` row of what a run by `how` read for `search` over the file
/// `name` of `len` bytes.
fn regions_row(name: &str, search: &str, how: &str, found: &Found, len: f64) {
    println!(
        "regions\t{name}\t{search}\t{how}\t{} regions read\t{:.3}% of the bytes\t{} tokens met with a match under way",
        found.regions,
        100.0 * found.region_bytes as f64 / len,
        found.carried
    );
}

/// The rows for the file at `path`, whose bytes are `bytes`.
fn measure(path: &str, bytes: &[u8], rounds: Rounds) {
    let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |name| name.to_string_lossy().into_owned());
    let len = bytes.len().max(1) as f64;
    let tokens = trex::lexer::lex(bytes);
    let slices = sliced(bytes, &tokens, |_place, _token| true);
    let planned = searches(bytes, &tokens);
    let kept = Column::with_slices(bytes, &tokens);
    let cuts = [Cut::of("the lexer's tokens", bytes, tokens), Cut::of("the token slices", bytes, slices)];
    for cut in &cuts {
        println!(
            "texts\t{name}\t{}\t{} tokens\t{} distinct texts\t{:.3} bytes a byte for their numbers",
            cut.name,
            cut.tokens.len(),
            cut.texts.distinct(),
            cut.texts.bytes() as f64 / len
        );
    }
    let mut build: [Arm<'_>; 5] = [
        ("the lex alone".to_string(), Box::new(|| trex::lexer::lex(bytes).len())),
        ("the lex, then the text numbers".to_string(), Box::new(|| numbers(bytes, &trex::lexer::lex(bytes)).distinct())),
        ("the lex, then the column".to_string(), Box::new(|| Column::of(bytes, &trex::lexer::lex(bytes)).bytes())),
        (
            "the lex, the token slices, then their text numbers".to_string(),
            Box::new(|| {
                let tokens = trex::lexer::lex(bytes);
                numbers(bytes, &sliced(bytes, &tokens, |_place, _token| true)).distinct()
            }),
        ),
        ("the lex alone again".to_string(), Box::new(|| trex::lexer::lex(bytes).len())),
    ];
    time_arms("build", &name, &mut build, rounds, None);
    for (search, source) in planned {
        let pattern = match trex::bytepat::parse_raw(source.as_bytes()) {
            Ok(pattern) => pattern,
            Err(why) => stop(&format!("{search}: {why}")),
        };
        let raw = RawRegex::compile(&pattern);
        let labels = format!("{name}\t{search}");
        let stepper = match Stepper::of(&pattern) {
            Ok(stepper) => stepper,
            Err(why) => {
                println!("refused\t{name}\t{search}\t{why}");
                let mut alone = [raw_arm(&raw, bytes, ""), raw_arm(&raw, bytes, " again")];
                time_arms("time", &labels, &mut alone, rounds, None);
                continue;
            }
        };
        let stepper = &stepper;
        let by_bytes: Vec<(usize, usize)> = RawMatches::new(&raw, bytes, 0, None).map(|hit| (hit.start, hit.end)).collect();
        let every_byte = stepper.spans_by_bytes(bytes);
        assert_eq!(spans_of(&every_byte), by_bytes, "{search} over {name}: the automaton over every byte");
        regions_row(&name, &search, "the automaton over every byte", &every_byte, len);
        let chunks = stepper.spans_by_chunks(bytes);
        assert_eq!(spans_of(&chunks), by_bytes, "{search} over {name}: the relations of chunks");
        regions_row(&name, &search, "the relations of chunks", &chunks, len);
        let mut made: Vec<Vec<Step>> = Vec::new();
        for cut in &cuts {
            let clock = Instant::now();
            let steps = stepper.idle_steps(bytes, &cut.tokens, &cut.texts);
            let steps_ms = ms(clock);
            let found = stepper.spans(bytes, &cut.tokens, &cut.texts, &steps);
            assert_eq!(spans_of(&found), by_bytes, "{search} over {name}: the steps over {}", cut.name);
            regions_row(&name, &search, &format!("the steps over {}", cut.name), &found, len);
            println!(
                "steps\t{name}\t{search}\t{}\t{} texts\t{steps_ms:.3} ms to make their steps\t{} leave a match under way\t{} end a match",
                cut.name,
                steps.len(),
                steps.iter().filter(|step| step.alive != 0).count(),
                steps.iter().filter(|step| step.ends).count()
            );
            made.push(steps);
        }
        // A search the split reads as one word is timed by the split's column
        // too, which keeps the token slices beside the lexer's tokens.
        let split = Split::of(&pattern);
        let mut arms: Vec<Arm<'_>> = vec![raw_arm(&raw, bytes, ""), ("the automaton over every byte".to_string(), Box::new(move || stepper.spans_by_bytes(bytes).spans.len()))];
        for (cut, steps) in cuts.iter().zip(&made) {
            arms.push((format!("the steps over {}", cut.name), Box::new(move || stepper.spans(bytes, &cut.tokens, &cut.texts, steps).spans.len())));
        }
        arms.push(("the relations of chunks, made on the cores".to_string(), Box::new(move || stepper.spans_by_chunks(bytes).spans.len())));
        if let Some(split) = &split
            && let Some(spans) = split.spans_by_column(bytes, &cuts[0].tokens, &kept)
        {
            assert_eq!(spans.len(), by_bytes.len(), "{search} over {name}: the split's column");
            let (tokens, kept) = (&cuts[0].tokens, &kept);
            arms.push((
                "the split's column with its token slices".to_string(),
                Box::new(move || split.spans_by_column(bytes, tokens, kept).map_or(0, |spans| spans.len())),
            ));
        }
        arms.push(raw_arm(&raw, bytes, " again"));
        time_arms("time", &labels, &mut arms, rounds, Some(by_bytes.len()));
    }
}

/// The arm that runs the raw search over `bytes`, named with `again` after it.
fn raw_arm<'a>(raw: &'a RawRegex, bytes: &'a [u8], again: &str) -> Arm<'a> {
    (format!("the raw search{again}"), Box::new(move || RawMatches::new(raw, bytes, 0, None).count()))
}

/// The words of three ASCII letters or more among `tokens`, most common
/// first.
fn words_by_count<'a>(bytes: &'a [u8], tokens: &[Token]) -> Vec<(&'a [u8], usize)> {
    let mut counts: HashMap<&[u8], usize> = HashMap::new();
    for token in tokens.iter().filter(|token| token.kind == TokenKind::Word) {
        let text = &bytes[token.start()..token.end()];
        if text.len() >= 3 && text.iter().all(u8::is_ascii_alphabetic) {
            *counts.entry(text).or_insert(0) += 1;
        }
    }
    let mut by_count: Vec<(&[u8], usize)> = counts.into_iter().collect();
    by_count.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    by_count
}

/// The searches over a file, each named: a word the file does not hold, as
/// bytes and as a whole word; the file's most common word as bytes, as a
/// whole word, in capitals under `(?ia)` and under `(?i)`, and twice with a
/// word between; one of three of its words, the most common, one from the
/// middle of the list by count and one seen once; a number with a unit;
/// letters then digits; and eight or more hex digits.
fn searches(bytes: &[u8], tokens: &[Token]) -> Vec<(String, String)> {
    let by_count = words_by_count(bytes, tokens);
    let word = |text: &[u8]| String::from_utf8_lossy(text).into_owned();
    let mut searches = vec![("an absent word, as bytes".to_string(), "zqxjkvwyzq".to_string()), ("an absent whole word".to_string(), r"\bzqxjkvwyzq\b".to_string())];
    if let Some(&(text, _count)) = by_count.first() {
        let common = word(text);
        let upper = common.to_ascii_uppercase();
        searches.push((format!("a common word as bytes, {common}"), common.clone()));
        searches.push((format!("a common whole word, {common}"), format!(r"\b{common}\b")));
        searches.push((format!("(?ia) a common whole word, {upper}"), format!(r"(?ia)\b{upper}\b")));
        searches.push((format!("(?i) a common whole word, {upper}"), format!(r"(?i)\b{upper}\b")));
        searches.push((format!("a common word twice with a word between, {common}"), format!(r"\b{common}\s+[a-z]+\s+{common}\b")));
        let middle = by_count.get(by_count.len() / 2).map(|&(text, _count)| word(text));
        let once = by_count.iter().find(|(_text, count)| *count == 1).map(|&(text, _count)| word(text));
        let mut three = vec![common];
        three.extend(middle);
        three.extend(once);
        three.dedup();
        searches.push((format!("one of {} whole words", three.len()), format!(r"\b(?:{})\b", three.join("|"))));
    }
    searches.push(("a number with a unit".to_string(), r"\d+(?:ms|MB|KB|GB)".to_string()));
    searches.push(("letters then digits".to_string(), "[A-Za-z_]+[0-9]+".to_string()));
    searches.push(("eight or more hex digits".to_string(), "[0-9a-f]{8,}".to_string()));
    searches
}
