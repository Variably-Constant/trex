//! What each form of an input's whole default lex costs to make, to hold and
//! to read: every token and the significant tokens made by a second lex and
//! from the significant parts a scan keeps, the bytes each form holds, and the
//! single-pass engine's time over the parts and over every token.
//!
//! Usage: `what_each_form_of_the_lex_costs [--rounds N] <file>...`
//!
//! For each file the arms below run in rounds, 11 unless `--rounds` says, the
//! arm a round starts with moving on by one each round. An arm's time in a
//! round is the mean of as many calls as fill 40 ms, after one call not timed:
//!
//!   every token, lexed                     a second lex, as an axis after a scan makes one
//!   every token, from the parts            [`trex::lattice::forms::tokens_of_parts`], a leaf a part
//!   every token, from one part             the same over the parts joined into one, one walk
//!   significant tokens, lexed              a second lex, its significant tokens taken
//!   significant tokens, from every token   every token lexed, then the significant ones
//!                                          counted and copied out, as a lattice reads them
//!                                          from the tokens it keeps
//!   significant tokens, from parts         [`trex::lattice::forms::significant_of_parts`], a leaf a part
//!   significant tokens, from one part      the same over the parts joined into one, one walk
//!   a scan over the parts: P               the single-pass engine over the kept parts
//!   a scan over every token: P             the same engine over every token
//!
//! First every form made is held equal to the lex's, and each scan over every
//! token to the scan over the parts; a form or a scan that differs ends the
//! run with the status 1, and no clock is read. Then the rows:
//! `bytes<TAB>file<TAB>form<TAB>bytes<TAB>times the text` for each form, and
//! `time<TAB>file<TAB>arm<TAB>round<TAB>ms` for each arm and round, and last
//! `median<TAB>file<TAB>arm<TAB>ms<TAB>ratio`: each form made from the parts
//! over the arm a reading takes without them, every token lexed for every
//! token and every token lexed and read for the significant tokens, each lex
//! over itself, and each scan over every token over the scan over the parts.

use std::hint::black_box;
use std::time::Instant;

use trex::ast::Pattern;
use trex::lattice::forms::{significant_of_parts, tokens_of_parts};
use trex::lattice::{significant_lex, whole_lex};
use trex::lexer::Significant;
use trex::token::Token;

/// The patterns the scan arms read, each one the single-pass engine takes.
const PATTERNS: [&str; 3] = [r"\W \N", r#""the" \W"#, r"\W+ \N"];

/// Say why on the error stream and end with the status 2.
fn stop(why: &str) -> ! {
    eprintln!("what_each_form_of_the_lex_costs: {why}");
    std::process::exit(2);
}

/// The mean milliseconds of a call of `call` over as many calls as fill 40 ms,
/// after one call not timed.
fn per_call(call: &dyn Fn()) -> f64 {
    call();
    let clock = Instant::now();
    let mut calls = 0u32;
    loop {
        call();
        calls += 1;
        let ms = clock.elapsed().as_secs_f64() * 1e3;
        if ms >= 40.0 {
            return ms / f64::from(calls);
        }
    }
}

/// How many bytes `parts` hold, as a lattice counts them.
fn parts_bytes(parts: &[Significant]) -> usize {
    std::mem::size_of_val(parts) + parts.iter().map(|part| (part.kinds.capacity() << 2) + (part.spans.capacity() << 3)).sum::<usize>()
}

/// How many bytes `tokens` hold, as a lattice counts them.
fn tokens_bytes(tokens: &Vec<Token>) -> usize {
    tokens.capacity() * std::mem::size_of::<Token>()
}

/// The significant tokens of `tokens` as a lattice reads them from the tokens
/// it keeps: counted when kept, then counted again and copied out into a
/// vector of their count exactly.
fn significant_of_every(tokens: &[Token]) -> Vec<Token> {
    black_box(tokens.iter().filter(|token| token.is_significant()).count());
    let mut out = Vec::with_capacity(tokens.iter().filter(|token| token.is_significant()).count());
    out.extend(tokens.iter().copied().filter(Token::is_significant));
    out
}

/// `parts` joined into one part, which the forms walk once.
fn joined(parts: &[Significant]) -> Vec<Significant> {
    let count = parts.iter().map(|part| part.kinds.len()).sum();
    let mut one = Significant::with_base(0, count);
    for part in parts {
        one.kinds.extend_from_slice(&part.kinds);
        one.spans.extend_from_slice(&part.spans);
    }
    vec![one]
}

/// The median of `values`, which hold one or more.
fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    let half = values.len() >> 1;
    if values.len() & 1 == 1 { values[half] } else { (values[half - 1] + values[half]) / 2.0 }
}

fn main() {
    let mut rounds = 11usize;
    let mut files = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--rounds" {
            rounds = match args.next().map(|count| count.parse::<usize>()) {
                Some(Ok(count)) if count > 0 => count,
                Some(Ok(_)) | None => stop("--rounds takes a count of one or more"),
                Some(Err(why)) => stop(&format!("--rounds: {why}")),
            };
        } else {
            files.push(arg);
        }
    }
    if files.is_empty() {
        stop("usage: what_each_form_of_the_lex_costs [--rounds N] <file>...");
    }
    let patterns: Vec<(&str, Pattern)> = PATTERNS
        .iter()
        .map(|source| match trex::parse(source) {
            Ok(pattern) => (*source, pattern),
            Err(why) => stop(&format!("{source} does not parse: {}", why.msg)),
        })
        .collect();
    let mut differ = 0usize;
    for file in &files {
        let bytes = match std::fs::read(file) {
            Ok(bytes) => bytes,
            Err(why) => stop(&format!("{file}: {why}")),
        };
        let name = std::path::Path::new(file).file_name().map_or_else(|| file.clone(), |n| n.to_string_lossy().into_owned());
        let parts = trex::parallel_lex::lex_significant_parts_owned(&bytes).take();
        let one = joined(&parts);
        let every = whole_lex(&bytes);
        let significant = significant_lex(&bytes);
        let made = [
            ("every token from the parts", tokens_of_parts(&parts, &bytes) == every),
            ("every token from one part", tokens_of_parts(&one, &bytes) == every),
            ("the significant tokens from every token", significant_of_every(&every) == significant),
            ("the significant tokens from the parts", significant_of_parts(&parts, &bytes) == significant),
            ("the significant tokens from one part", significant_of_parts(&one, &bytes) == significant),
        ];
        for (form, same) in made {
            if !same {
                println!("differ\t{name}\t{form}");
                differ += 1;
            }
        }
        for (source, pattern) in &patterns {
            let over_parts = trex::nfa::scan_nfa_parts(pattern, &bytes, &parts);
            let over_tokens = trex::nfa::scan_nfa_over(pattern, &bytes, &every);
            if over_parts.is_none() || over_parts != over_tokens {
                println!("differ\t{name}\ta scan over the parts and over every token: {source}");
                differ += 1;
            }
        }
        let len = bytes.len().max(1) as f64;
        println!("parts\t{name}\t{}", parts.len());
        for (form, held) in [("the significant parts", parts_bytes(&parts)), ("every token", tokens_bytes(&every)), ("the significant tokens", tokens_bytes(&significant_of_every(&every)))] {
            println!("bytes\t{name}\t{form}\t{held}\t{:.3}", held as f64 / len);
        }
        if differ > 0 {
            continue;
        }
        type Arm<'a> = (String, usize, Box<dyn Fn() + 'a>);
        // Each arm's label, the arm its median is read over, and its call.
        let mut arms: Vec<Arm<'_>> = vec![
            ("every token, lexed".into(), 0, Box::new(|| drop(black_box(whole_lex(&bytes))))),
            ("every token, from the parts".into(), 0, Box::new(|| drop(black_box(tokens_of_parts(&parts, &bytes))))),
            ("every token, from one part".into(), 0, Box::new(|| drop(black_box(tokens_of_parts(&one, &bytes))))),
            ("significant tokens, lexed".into(), 3, Box::new(|| drop(black_box(significant_lex(&bytes))))),
            ("significant tokens, from every token".into(), 4, Box::new(|| drop(black_box(significant_of_every(&whole_lex(&bytes)))))),
            ("significant tokens, from parts".into(), 4, Box::new(|| drop(black_box(significant_of_parts(&parts, &bytes))))),
            ("significant tokens, from one part".into(), 4, Box::new(|| drop(black_box(significant_of_parts(&one, &bytes))))),
        ];
        for (source, pattern) in &patterns {
            let over = arms.len();
            arms.push((format!("a scan over the parts: {source}"), over, Box::new(|| drop(black_box(trex::nfa::scan_nfa_parts(pattern, &bytes, &parts))))));
            arms.push((format!("a scan over every token: {source}"), over, Box::new(|| drop(black_box(trex::nfa::scan_nfa_over(pattern, &bytes, &every))))));
        }
        let mut times: Vec<Vec<f64>> = vec![Vec::new(); arms.len()];
        for round in 0..rounds {
            for k in 0..arms.len() {
                let which = (round + k) % arms.len();
                let ms = per_call(&*arms[which].2);
                println!("time\t{name}\t{}\t{round}\t{ms:.6}", arms[which].0);
                times[which].push(ms);
            }
        }
        let medians: Vec<f64> = times.into_iter().map(median).collect();
        for (k, (label, over, _call)) in arms.iter().enumerate() {
            println!("median\t{name}\t{label}\t{:.6}\t{:.3}", medians[k], medians[k] / medians[*over]);
        }
    }
    if differ > 0 {
        std::process::exit(1);
    }
}
