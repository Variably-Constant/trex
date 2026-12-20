//! Where a raw search under `(?i)` and each width of the case group read two
//! characters as the same letter differently.
//!
//! Usage: `where_case_folding_differs`
//!
//! A raw search under `(?i)` matches a character against every character with
//! its simple case folding. A literal under the case group matches a token
//! whose text folds to what the literal's does, at the group's width: the
//! ASCII letters alone under `case/ascii`, simple folding under `case`, full
//! folding under `case/full`, and the text lowercased whole under
//! `case/lower`. For a word written in characters on which `(?i)` and a width
//! agree, `(?i)\bW\b` and a literal `"W"` under that width can only differ
//! where the lexer differs; for any other word they can differ on case alone.
//!
//! Every character with a case mapping is placed on a line of its own, and each
//! one's `(?i)` search is run over all those lines, which gives the characters it
//! folds with. A width's reading of a pair is whether the two characters'
//! representatives under it are equal. For each width the pairs the two read
//! differently are counted, and printed where the width is not `case/ascii`,
//! under which every letter past ASCII differs. Lowercasing a whole text can
//! depend on the letters around a character, as a Greek capital sigma does at a
//! word's end, so the last lines read each word of [`CONTEXT_WORDS`] in upper
//! case under `(?i)` and under each width too.

use std::collections::{BTreeMap, BTreeSet};

use trex::CaseFold;

/// Words whose lowercase depends on where a letter is in them, or whose full
/// folding is longer than they are, each read in upper case against the word
/// as written.
const CONTEXT_WORDS: [&str; 5] = ["\u{3c3}\u{3bf}\u{3c6}\u{3cc}\u{3c2}", "\u{3bf}\u{3b4}\u{3cc}\u{3c2}", "\u{3c3}\u{3c3}", "istanbul", "stra\u{df}e"];

/// The widths of the case group, each with the name a pattern gives it.
const WIDTHS: [(&str, CaseFold); 4] =
    [("case/ascii", CaseFold::Ascii), ("case", CaseFold::Simple), ("case/full", CaseFold::Full), ("case/lower", CaseFold::Lower)];

/// Whether `c` has a case mapping that changes it.
fn cased(c: char) -> bool {
    c.to_lowercase().ne(std::iter::once(c)) || c.to_uppercase().ne(std::iter::once(c))
}

/// The raw search for `c` under `(?i)`, written as its code point.
fn folded_search(c: char) -> trex::ast::Pattern {
    let source = format!("(?i)\\x{{{:X}}}", u32::from(c));
    match trex::parse_bytes(&source) {
        Ok(pattern) => pattern,
        Err(why) => panic!("{source}: {}", why.msg),
    }
}

fn main() {
    println!("trex {}", trex::version());
    let mut chars: BTreeSet<char> = BTreeSet::new();
    for c in (0..=0x10FFFF_u32).filter_map(char::from_u32).filter(|&c| cased(c)) {
        chars.insert(c);
        chars.extend(c.to_lowercase().filter(|&d| d != c));
        chars.extend(c.to_uppercase().filter(|&d| d != c));
    }
    let mut lines = String::new();
    let mut at_line: BTreeMap<usize, char> = BTreeMap::new();
    for &c in &chars {
        at_line.insert(lines.len(), c);
        lines.push(c);
        lines.push('\n');
    }
    let bytes = lines.as_bytes();
    let found: BTreeMap<char, BTreeSet<char>> = chars
        .iter()
        .map(|&c| {
            let with: BTreeSet<char> = trex::scan(&folded_search(c), bytes)
                .iter()
                .map(|span| match at_line.get(&span.start()) {
                    Some(&d) => d,
                    None => panic!("a match of {c:?} at {} is not at a line's start", span.start()),
                })
                .collect();
            (c, with)
        })
        .collect();
    println!("{} cased characters", chars.len());
    for (name, fold) in WIDTHS {
        let group = trex::OrbitGroup::Case(fold);
        let folded: BTreeMap<char, String> = chars.iter().map(|&c| (c, trex::canonical(c.to_string().as_bytes(), group))).collect();
        let (mut raw_only, mut width_only) = (0usize, 0usize);
        for &c in &chars {
            for &d in chars.range(c..).skip(1) {
                let by_raw = found[&c].contains(&d);
                let by_width = folded[&c] == folded[&d];
                if by_raw == by_width {
                    continue;
                }
                if by_raw {
                    raw_only += 1;
                } else {
                    width_only += 1;
                }
                if fold != CaseFold::Ascii {
                    let say = if by_raw { "(?i) only" } else { "the width only" };
                    println!("{name}\t{say}\tU+{:04X} {c}\tU+{:04X} {d}", u32::from(c), u32::from(d));
                }
            }
        }
        println!("{name}: pairs only (?i) reads as one letter: {raw_only}; pairs only {name} does: {width_only}");
    }
    for word in CONTEXT_WORDS {
        let upper = word.to_uppercase();
        let raw = format!("(?i){word}");
        let by_raw = match trex::parse_bytes(&raw) {
            Ok(pattern) => !trex::scan(&pattern, upper.as_bytes()).is_empty(),
            Err(why) => panic!("{raw}: {}", why.msg),
        };
        let by_width: Vec<String> = WIDTHS
            .iter()
            .map(|&(name, fold)| {
                let group = trex::OrbitGroup::Case(fold);
                format!("{name} {}", trex::canonical(upper.as_bytes(), group) == trex::canonical(word.as_bytes(), group))
            })
            .collect();
        println!("{word} against {upper}: (?i) {by_raw}, {}", by_width.join(", "));
    }
}
