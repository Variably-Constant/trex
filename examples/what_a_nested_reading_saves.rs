//! What reading a quoted string's inside as tokens saves a whole-word search,
//! measured over real files.
//!
//! Usage: `what_a_nested_reading_saves <file>... [--rounds N] [--close-rounds M] [--cuts-only | --build-only | --no-list | --list-only] [--slices]`
//!
//! A whole-word search through [`trex::split::Split`] hands the byte engine
//! every stretch of tokens that holds a token able to hide a word, and a
//! quoted string is one. [`trex::split::nested`] cuts each quoted string into
//! the tokens of its inside, as `trex grep -t` lexes it, and
//! [`trex::split::sliced`] cuts a token into its token slices, its runs of
//! word characters and of other bytes. The split reads each of these finer
//! cuts as it reads the lexer's tokens, and so does a column of the cut's
//! tokens. A [`trex::split::Column`] made by `Column::with_slices` keeps the
//! lexer's tokens as they are and, beside them, the slices of each token it
//! marks 0.
//!
//! For each file the example makes five cuts: the lexer's tokens; the nested
//! reading; the nested reading with its versions and numbers sliced; the
//! nested reading with every token sliced; and the lexer's tokens with every
//! token sliced, which lexes no string's inside again. Then,
//! for a common word among those inside quoted strings, that word in capitals
//! under `(?i)`, a word the file does not hold, and one of 1,000 of the
//! file's words from every part of the list by count, it holds the spans of
//! the walk and of the column over each cut, and of the column that keeps
//! the slices, to the raw search's, and times them in rounds whose order
//! turns each round. A search is timed for `N`
//! rounds, 3 unless `--rounds` says, and for `M` rounds, 11 unless
//! `--close-rounds` says, where two of its arms read within 10 percent of
//! each other after the first `N`. The list is timed by the columns alone:
//! its raw search runs once, for its spans, and its copy is the column that
//! keeps the slices again. With `--cuts-only` nothing is searched or timed,
//! with `--build-only` the readings' costs are timed and nothing is
//! searched, with `--no-list` the list is left out, and with `--list-only`
//! the list alone is searched. With `--slices` a search is read and timed by
//! the raw search, the column of the lexer's tokens alone, the column that
//! keeps their slices and the column of the slice cut, and by no other cut.
//!
//! Rows, tab-separated, the first cell naming the row:
//!
//! - `kept`: the lexer's tokens, the slices the column keeps beside them, the
//!   bytes the column keeps for each byte of input and how many of those the
//!   slices are, and the units every search reads whole.
//! - `cut`: for each cut, its tokens; the bytes it and its column keep for
//!   each byte of input; the tokens every search reads whole, as a count, a
//!   share of the tokens and a share of the input's bytes; and the kinds
//!   those tokens are, by their share of the input's bytes.
//! - `inner`: the tokens the nested reading holds inside quoted strings, and
//!   the bytes they and their column keep for each byte of input.
//! - `build`: what each reading costs a kept input: the lex alone; the lex
//!   and the plain column, a mark for each token alone; the lex and the
//!   column with its token slices; the lex and the nested reading; the lex,
//!   the nested reading and its column; the lex, every token sliced and that
//!   cut's column; the lex, the plain column and the slices of only the
//!   tokens it reads whole, which is the same cut; the lex, the nested
//!   reading, every token sliced and that cut's column; and the lex alone
//!   again as the copy.
//! - `reads`: for each search and column, the units it reads, those among
//!   them by a fingerprint, and of those the ones that are none of its words.
//! - `time`: for each search and arm, the rounds run, the median milliseconds
//!   and the median of the per-round ratio to the first arm; the last arm is
//!   another arm again, as the copy.

use std::collections::HashMap;
use std::time::Instant;

use trex::byte_search::{RawMatches, RawRegex};
use trex::split::{Column, Split, nested, sliced};
use trex::token::{Token, TokenKind};

/// How many of a file's words the list search names.
const LISTED: usize = 1_000;

/// How close two arms' medians are for a search to be timed for more rounds.
const CLOSE: f64 = 1.10;

/// An arm of a timing: its name and what it runs, which gives a count the
/// round checks.
type Arm<'a> = (String, Box<dyn Fn() -> usize + 'a>);

/// How many rounds a timing runs, and how many where two arms read close.
#[derive(Clone, Copy)]
struct Rounds {
    few: usize,
    close: usize,
}

fn main() {
    let mut rounds = Rounds { few: 3, close: 11 };
    let mut reach = Reach::Searches;
    let mut slices = false;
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
            "--cuts-only" => reach = Reach::Cuts,
            "--build-only" => reach = Reach::Build,
            "--no-list" => reach = Reach::Words,
            "--list-only" => reach = Reach::List,
            "--slices" => slices = true,
            "--rounds" => rounds.few = count(&mut args),
            "--close-rounds" => rounds.close = count(&mut args),
            _a_file => files.push(arg),
        }
    }
    if files.is_empty() {
        stop("usage: what_a_nested_reading_saves <file>... [--rounds N] [--close-rounds M] [--cuts-only | --build-only | --no-list | --list-only] [--slices]");
    }
    for path in &files {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(why) => stop(&format!("{path}: {why}")),
        };
        measure(path, &bytes, rounds, reach, slices);
    }
}

/// Say `why` on the standard error and end with exit status 2.
fn stop(why: &str) -> ! {
    eprintln!("what_a_nested_reading_saves: {why}");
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
fn time_arms(row: &str, labels: &str, arms: &[Arm<'_>], rounds: Rounds, expected: Option<usize>) {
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

/// A cut of a file into tokens, with its name and its column.
struct Cut {
    name: &'static str,
    tokens: Vec<Token>,
    column: Column,
}

impl Cut {
    fn of(name: &'static str, bytes: &[u8], tokens: Vec<Token>) -> Cut {
        let column = Column::of(bytes, &tokens);
        Cut { name, tokens, column }
    }

    /// The `cut` row of this cut of `bytes`, the file named `file`.
    fn row(&self, file: &str, bytes: &[u8]) {
        let len = bytes.len().max(1) as f64;
        let mut by_kind: HashMap<String, usize> = HashMap::new();
        let (mut whole, mut whole_bytes) = (0, 0);
        for (at, token) in self.tokens.iter().enumerate() {
            if self.column.reads_whole(at) {
                whole += 1;
                whole_bytes += token.end() - token.start();
                *by_kind.entry(format!("{:?}", token.kind)).or_insert(0) += token.end() - token.start();
            }
        }
        let mut kinds: Vec<(String, usize)> = by_kind.into_iter().collect();
        kinds.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let kinds: Vec<String> = kinds.iter().take(6).map(|(kind, held)| format!("{kind} {:.2}%", 100.0 * *held as f64 / len)).collect();
        println!(
            "cut\t{file}\t{}\t{} tokens\t{:.3} bytes a byte\tcolumn {:.3} bytes a byte\tread whole: {whole} tokens, {:.2}% of tokens, {:.2}% of bytes\t{}",
            self.name,
            self.tokens.len(),
            (self.tokens.len() * std::mem::size_of::<Token>()) as f64 / len,
            self.column.bytes() as f64 / len,
            100.0 * whole as f64 / self.tokens.len().max(1) as f64,
            100.0 * whole_bytes as f64 / len,
            kinds.join(", ")
        );
    }
}

/// The tokens of `nested` that are inside a quoted string of `tokens`, which
/// `nested` was made from: those inside a token the nested reading cut.
fn inner_tokens(tokens: &[Token], nested: &[Token]) -> Vec<Token> {
    let mut inner = Vec::new();
    let mut at = 0;
    for token in tokens.iter().filter(|token| trex::lexer::quoted_inside(token).is_some()) {
        while at < nested.len() && nested[at].start() < token.start() {
            at += 1;
        }
        while at < nested.len() && nested[at].end() <= token.end() {
            inner.push(nested[at]);
            at += 1;
        }
    }
    inner
}

/// What a run measures past the cuts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reach {
    /// The cuts alone.
    Cuts,
    /// The cuts and what each reading costs to make.
    Build,
    /// Those and the searches of one word.
    Words,
    /// The cuts, the readings' costs and the list of words alone.
    List,
    /// The cuts, the readings' costs, the searches of one word and the list
    /// of words.
    Searches,
}

/// The rows for the file at `path`, whose bytes are `bytes`, as far as
/// `reach` says. With `slices`, a search is read and timed by the raw
/// search, the column of the lexer's tokens alone, the column that keeps
/// their token slices and the column of the slice cut, and by no other cut.
fn measure(path: &str, bytes: &[u8], rounds: Rounds, reach: Reach, slices: bool) {
    let (cuts_only, build_only) = (reach == Reach::Cuts, reach == Reach::Build);
    let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |name| name.to_string_lossy().into_owned());
    let len = bytes.len().max(1) as f64;
    let tokens = trex::lexer::lex(bytes);
    let inside = nested(bytes, &tokens);
    let inner = inner_tokens(&tokens, &inside);
    let numbered = sliced(bytes, &inside, |_place, token| matches!(token.kind, TokenKind::Version | TokenKind::Number));
    let every = sliced(bytes, &inside, |_place, _token| true);
    let plain_slices = sliced(bytes, &tokens, |_place, _token| true);
    // Only a token the column marks 0 has more than one slice, so the column
    // that keeps those tokens' slices beside the tokens reads the slice cut.
    let kept = Column::with_slices(bytes, &tokens);
    assert_eq!(sliced(bytes, &tokens, |place, _token| kept.reads_whole(place)), plain_slices, "{name}: slicing the tokens read whole gives every token sliced");
    let alone = Column::of(bytes, &tokens);
    println!(
        "kept\t{name}\t{} tokens\t{} slices kept beside them\tcolumn {:.3} bytes a byte, {:.3} of them the slices\tread whole: {} units",
        tokens.len(),
        kept.slices(),
        kept.bytes() as f64 / len,
        (kept.bytes() - alone.bytes()) as f64 / len,
        kept.read_whole()
    );
    assert_eq!(kept.read_whole(), Column::of(bytes, &plain_slices).read_whole(), "{name}: the units read whole are the slice cut's");
    println!(
        "inner\t{name}\t{} tokens inside quoted strings\t{:.3} bytes a byte\tcolumn {:.3} bytes a byte",
        inner.len(),
        (inner.len() * std::mem::size_of::<Token>()) as f64 / len,
        (inner.len() * std::mem::size_of::<u16>()) as f64 / len
    );
    let cuts = [
        Cut::of("the lexer's tokens", bytes, tokens),
        Cut::of("nested", bytes, inside),
        Cut::of("nested, versions and numbers sliced", bytes, numbered),
        Cut::of("nested, every token sliced", bytes, every),
        Cut::of("the lexer's tokens, every token sliced", bytes, plain_slices),
    ];
    for cut in &cuts {
        cut.row(&name, bytes);
    }
    if cuts_only {
        return;
    }
    let build: [Arm<'_>; 9] = [
        ("the lex alone".to_string(), Box::new(|| trex::lexer::lex(bytes).len())),
        ("the lex, then the plain column".to_string(), Box::new(|| Column::of(bytes, &trex::lexer::lex(bytes)).bytes())),
        ("the lex, then the column with its token slices".to_string(), Box::new(|| Column::with_slices(bytes, &trex::lexer::lex(bytes)).bytes())),
        ("the lex, then the nested reading".to_string(), Box::new(|| nested(bytes, &trex::lexer::lex(bytes)).len())),
        ("the lex, the nested reading, then its column".to_string(), Box::new(|| Column::of(bytes, &nested(bytes, &trex::lexer::lex(bytes))).bytes())),
        (
            "the lex, every token sliced, then that column".to_string(),
            Box::new(|| {
                let slices = sliced(bytes, &trex::lexer::lex(bytes), |_place, _token| true);
                Column::of(bytes, &slices).bytes()
            }),
        ),
        (
            "the lex, the plain column, then the slices of the tokens it reads whole".to_string(),
            Box::new(|| {
                let tokens = trex::lexer::lex(bytes);
                let column = Column::of(bytes, &tokens);
                sliced(bytes, &tokens, |place, _token| column.reads_whole(place)).len()
            }),
        ),
        (
            "the lex, the nested reading, every token sliced, then that column".to_string(),
            Box::new(|| {
                let slices = sliced(bytes, &nested(bytes, &trex::lexer::lex(bytes)), |_place, _token| true);
                Column::of(bytes, &slices).bytes()
            }),
        ),
        ("the lex alone again".to_string(), Box::new(|| trex::lexer::lex(bytes).len())),
    ];
    time_arms("build", &name, &build, rounds, None);
    if build_only {
        return;
    }
    for (search, source) in searches(bytes, &cuts[0].tokens, &inner) {
        let listed = search.starts_with("one of");
        if (reach == Reach::Words && listed) || (reach == Reach::List && !listed) {
            continue;
        }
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
        // With the slices alone asked for, the cuts read are the lexer's
        // tokens and the slice cut.
        for cut in cuts.iter().enumerate().filter(|(at, _cut)| !slices || [0, 4].contains(at)).map(|(_at, cut)| cut) {
            assert_eq!(read(split.spans(bytes, &cut.tokens)), by_bytes, "{search} over {name}: the walk over {}", cut.name);
            let Some(spans) = split.spans_by_column(bytes, &cut.tokens, &cut.column) else {
                stop(&format!("{search}: the column names no tokens for it"));
            };
            assert_eq!(read(spans), by_bytes, "{search} over {name}: the column over {}", cut.name);
            if let Some((reads, printed, none_of_them)) = split.column_hits(bytes, &cut.tokens, &cut.column) {
                println!("reads\t{name}\t{search}\t{}\t{reads} tokens read\t{printed} by fingerprint\t{none_of_them} of them none of its words", cut.name);
            }
        }
        let Some(spans) = split.spans_by_column(bytes, &cuts[0].tokens, &kept) else {
            stop(&format!("{search}: the column with its token slices names no units for it"));
        };
        assert_eq!(read(spans), by_bytes, "{search} over {name}: the column with its token slices");
        if let Some((reads, printed, none_of_them)) = split.column_hits(bytes, &cuts[0].tokens, &kept) {
            println!("reads\t{name}\t{search}\tthe column with its token slices\t{reads} units read\t{printed} by fingerprint\t{none_of_them} of them none of its words");
        }
        // A walk asks each word token whether it is one of the search's
        // words, one by one, so a list is timed by the columns alone.
        let mut arms: Vec<Arm<'_>> = Vec::new();
        if !listed {
            arms.push(raw_arm(&raw, bytes, ""));
        }
        arms.push(column_arm(&split, bytes, &cuts[0]));
        arms.push(kept_arm(&split, bytes, &cuts[0].tokens, &kept, ""));
        if slices {
            arms.push(column_arm(&split, bytes, &cuts[4]));
        } else {
            if !listed {
                arms.extend([walk_arm(&split, bytes, &cuts[0]), walk_arm(&split, bytes, &cuts[1])]);
            }
            arms.extend(cuts[1..].iter().map(|cut| column_arm(&split, bytes, cut)));
        }
        if listed {
            arms.push(kept_arm(&split, bytes, &cuts[0].tokens, &kept, ", again"));
        } else {
            arms.push(raw_arm(&raw, bytes, " again"));
        }
        time_arms("time", &format!("{name}\t{search}"), &arms, rounds, Some(by_bytes.len()));
    }
}

/// The arm that reads the lexer's tokens by the column that keeps the slices
/// of the tokens it marks 0, named with `again` after it.
fn kept_arm<'a>(split: &'a Split, bytes: &'a [u8], tokens: &'a [Token], kept: &'a Column, again: &str) -> Arm<'a> {
    (format!("the column with its token slices{again}"), Box::new(move || split.spans_by_column(bytes, tokens, kept).map_or(0, |spans| spans.len())))
}

/// The arm that runs the raw search over `bytes`, named with `again` after it.
fn raw_arm<'a>(raw: &'a RawRegex, bytes: &'a [u8], again: &str) -> Arm<'a> {
    (format!("the raw search{again}"), Box::new(move || RawMatches::new(raw, bytes, 0, None).count()))
}

/// The arm that walks every token of `cut`.
fn walk_arm<'a>(split: &'a Split, bytes: &'a [u8], cut: &'a Cut) -> Arm<'a> {
    (format!("the walk, {}", cut.name), Box::new(move || split.spans(bytes, &cut.tokens).len()))
}

/// The arm that reads `cut` by its column.
fn column_arm<'a>(split: &'a Split, bytes: &'a [u8], cut: &'a Cut) -> Arm<'a> {
    (format!("the column, {}", cut.name), Box::new(move || split.spans_by_column(bytes, &cut.tokens, &cut.column).map_or(0, |spans| spans.len())))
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

/// The searches over a file, each named: the most common word among those
/// inside quoted strings, or among the file's tokens where no string holds
/// one; that word in capitals under `(?i)`; a word the file does not hold;
/// and one of `LISTED` of the file's words, its own and those inside
/// strings, taken at even steps through the list by count.
fn searches(bytes: &[u8], tokens: &[Token], inner: &[Token]) -> Vec<(String, String)> {
    let word = |text: &[u8]| String::from_utf8_lossy(text).into_owned();
    let mut searches = vec![("an absent word".to_string(), r"\bzqxjkvwyzq\b".to_string())];
    let inside = words_by_count(bytes, inner);
    let mut every = words_by_count(bytes, tokens);
    let (common, place) = match (inside.first(), every.first()) {
        (Some(&(text, _count)), _) => (word(text), "a word inside strings"),
        (None, Some(&(text, _count))) => (word(text), "a common word"),
        (None, None) => return searches,
    };
    searches.push((format!("{place}, {common}"), format!(r"\b{common}\b")));
    searches.push((format!("(?i) {place}, {}", common.to_ascii_uppercase()), format!(r"(?i)\b{}\b", common.to_ascii_uppercase())));
    let outside: std::collections::HashSet<&[u8]> = every.iter().map(|&(text, _count)| text).collect();
    every.extend(inside.iter().filter(|(text, _count)| !outside.contains(text)));
    every.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let step = every.len().div_ceil(LISTED).max(1);
    let listed: Vec<String> = every.iter().step_by(step).take(LISTED).map(|(text, _count)| word(text)).collect();
    searches.push((format!("one of {} words", listed.len()), format!(r"\b(?:{})\b", listed.join("|"))));
    searches
}
