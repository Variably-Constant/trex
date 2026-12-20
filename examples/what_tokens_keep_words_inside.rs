//! What a whole-word search can find that a token pattern cannot, counted over
//! real files: the tokens that keep words inside them, the places two tokens
//! touch inside one word, and each file's vocabulary.
//!
//! Usage: `what_tokens_keep_words_inside <file>... [--words N]`
//!
//! A token pattern matches from one token edge to another. A raw search for a
//! whole word matches a run of word characters that no word character touches.
//! The two agree on a run that is exactly one token. They differ on every other
//! run: one inside a longer token, as each number of `1.0.2` is, and one made of
//! several tokens, as `10M` is. They differ too on a token that is only a part
//! of a run, as `M` is there.
//!
//! Each file is read twice. The `scan` reading is one lex of the whole input,
//! with a word character as a raw search's `\b` reads one: a letter or a number
//! of any script, or `_`. The `lines` reading is `trex grep -t`'s: each line
//! lexed alone and the inside of each quoted string lexed again, with a word
//! character as `trex grep -w` reads one. A quoted string is one token to a
//! scan, so the words in it are inside a token there, and under `lines` they are
//! tokens of their own.
//!
//! The rows, tab-separated, the first cell naming the row:
//!
//! - `shares`: the file's bytes and significant tokens; the tokens holding both
//!   word characters and others, and their bytes; the joints, where two tokens
//!   touch with a word character on both sides; the runs that are one token and
//!   the runs that are not; the 2 KiB chunks, and those with no such token and
//!   no joint, where every whole-word search and its token pattern find the
//!   same; and under `lines` the same two counts of lines.
//! - `kind`: those tokens and their bytes, one row a token kind.
//! - `joint`: the joints, one row a pair of kinds.
//! - `stream`: every token, whitespace among them, and the bytes the lex takes
//!   kept whole for each byte of the input, as tokens and as the significant
//!   tokens' kinds and spans.
//! - `filter`: how many distinct token texts start in a chunk, how many distinct
//!   word token texts with case folded, and how many distinct texts of runs that
//!   are no token and of tokens that are part of a run: for each the mean, the
//!   median, the ninth decile and the most.
//! - `vocabulary`: the significant tokens and the word tokens; the distinct
//!   token texts as written, lowercased as the case orbit compares them, and
//!   folded as a raw search under `(?i)` compares them; the texts the two
//!   foldings group differently; the tokens holding a character the two fold
//!   differently; and the tokens whose lowercase depends on a letter's place in
//!   the text.
//! - `word`: for each of `N` words of each sort a file gives, 8 unless `--words`
//!   says, the chunks where it is a whole token, the chunks where it is a run
//!   that is no token or a token that is part of a run, and under `lines` the
//!   same two counts of lines.
//!
//! The folding of `(?i)` is read from the engine: every character with a case
//! mapping is placed on a line of its own and each one's search is run over
//! those lines.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use trex::lattice::CHUNK;
use trex::token::{Token, TokenKind};

/// How many words of each sort a file gives where `--words` names no count.
const WORDS: usize = 8;

/// Which reading of a file a count is made under.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lex {
    /// One lex of the whole input, beside a raw search's `\b`.
    Scan,
    /// Each line lexed alone and each quoted string's inside again, beside
    /// `trex grep -w`.
    Lines,
}

impl Lex {
    fn name(self) -> &'static str {
        match self {
            Lex::Scan => "scan",
            Lex::Lines => "lines",
        }
    }

    /// Whether `c`, the character at `at` of `text`, is a word character to the
    /// search this reading is counted beside.
    fn word(self, text: &[u8], at: usize, c: char) -> bool {
        if c.is_ascii() {
            return c == '_' || c.is_ascii_alphanumeric();
        }
        match self {
            Lex::Scan => c.is_alphanumeric(),
            Lex::Lines => trex::posix::word_character_at(text, at),
        }
    }
}

/// The character whose UTF-8 form starts at `at` of `bytes`, and how many bytes it
/// takes, where a whole well-formed one starts there.
fn char_at(bytes: &[u8], at: usize) -> Option<(char, usize)> {
    let lead = *bytes.get(at)?;
    let (width, bits) = match lead {
        0x00..=0x7F => return Some((char::from(lead), 1)),
        0xC2..=0xDF => (2, u32::from(lead & 0x1F)),
        0xE0..=0xEF => (3, u32::from(lead & 0x0F)),
        0xF0..=0xF4 => (4, u32::from(lead & 0x07)),
        _not_a_lead_byte => return None,
    };
    let tail = bytes.get(at + 1..at + width)?;
    if !tail.iter().all(|&b| b & 0xC0 == 0x80) {
        return None;
    }
    let point = tail.iter().fold(bits, |point, &b| (point << 6) | u32::from(b & 0x3F));
    char::from_u32(point).filter(|c| c.len_utf8() == width).map(|c| (c, width))
}

/// The maximal runs of word characters in `text`, ascending.
fn word_runs(lex: Lex, text: &[u8]) -> Vec<(usize, usize)> {
    let mut runs = Vec::new();
    let mut open: Option<usize> = None;
    let mut at = 0;
    while at < text.len() {
        let (word, width) = match char_at(text, at) {
            Some((c, width)) => (lex.word(text, at, c), width),
            None => (false, 1),
        };
        match (word, open) {
            (true, None) => open = Some(at),
            (false, Some(start)) => {
                runs.push((start, at));
                open = None;
            }
            (true, Some(_)) | (false, None) => {}
        }
        at += width;
    }
    if let Some(start) = open {
        runs.push((start, text.len()));
    }
    runs
}

/// Whether `text` holds a word character, and whether it holds anything else.
fn holds(lex: Lex, text: &[u8]) -> (bool, bool) {
    let (mut word, mut other) = (false, false);
    let mut at = 0;
    while at < text.len() {
        match char_at(text, at) {
            Some((c, width)) => {
                if lex.word(text, at, c) {
                    word = true;
                } else {
                    other = true;
                }
                at += width;
            }
            None => {
                other = true;
                at += 1;
            }
        }
    }
    (word, other)
}

/// The name a token kind is counted under.
fn kind_name(kind: TokenKind) -> String {
    match kind {
        TokenKind::Number => "Number, with a point or a sign".to_string(),
        other => format!("{other:?}"),
    }
}

/// The distinct texts met in each chunk in turn, counted as the chunks go by.
struct Running<K> {
    chunk: usize,
    texts: HashSet<K>,
    counts: Vec<u32>,
}

impl<K: std::hash::Hash + Eq> Running<K> {
    fn new() -> Running<K> {
        Running { chunk: 0, texts: HashSet::new(), counts: Vec::new() }
    }

    /// Count `text` in `chunk`, which is the chunk given last or one after it.
    fn add(&mut self, chunk: usize, text: K) {
        if chunk != self.chunk {
            self.close(chunk);
        }
        self.texts.insert(text);
    }

    fn close(&mut self, next: usize) {
        let held = u32::try_from(self.texts.len()).expect("a chunk's distinct texts count in 32 bits");
        self.counts.resize(self.chunk, 0);
        self.counts.push(held);
        self.texts.clear();
        self.chunk = next;
    }

    /// The count of each of `chunks` chunks.
    fn finish(mut self, chunks: usize) -> Vec<u32> {
        self.close(chunks);
        self.counts.resize(chunks, 0);
        self.counts
    }
}

/// The mean, the median, the ninth decile and the most of `counts`.
fn spread(mut counts: Vec<u32>) -> String {
    if counts.is_empty() {
        return "0\t0\t0\t0".to_string();
    }
    counts.sort_unstable();
    let total: u64 = counts.iter().map(|&c| u64::from(c)).sum();
    let at = |share: usize| counts[(counts.len() - 1) * share / 10];
    format!("{:.1}\t{}\t{}\t{}", total as f64 / counts.len() as f64, at(5), at(9), counts[counts.len() - 1])
}

/// Where a word is met: the chunks and the units where it is a whole token, and
/// those where it is a run that is no token or a token that is part of a run.
#[derive(Default)]
struct Met {
    token_chunks: HashSet<usize>,
    other_chunks: HashSet<usize>,
    token_units: HashSet<usize>,
    other_units: HashSet<usize>,
}

/// What one reading of a file counts.
struct Tally<'a> {
    lex: Lex,
    folds: &'a Folds,
    /// Every token, whitespace among them.
    every_token: u64,
    tokens: u64,
    word_tokens: u64,
    mixed: BTreeMap<String, (u64, u64)>,
    joints: BTreeMap<String, u64>,
    token_runs: u64,
    other_runs: u64,
    /// The chunks holding a token with a word inside it or a joint.
    marked_chunks: HashSet<usize>,
    /// The units, lines under `lines`, holding one.
    marked_units: HashSet<usize>,
    texts: HashMap<&'a [u8], u64>,
    word_texts: HashSet<&'a [u8]>,
    per_chunk_tokens: Running<&'a [u8]>,
    /// The word tokens' texts with case folded.
    per_chunk_words: Running<Vec<u8>>,
    per_chunk_others: Running<&'a [u8]>,
    met: HashMap<&'a [u8], Met>,
}

impl<'a> Tally<'a> {
    fn new(lex: Lex, words: &[&'a [u8]], folds: &'a Folds) -> Tally<'a> {
        Tally {
            lex,
            folds,
            every_token: 0,
            tokens: 0,
            word_tokens: 0,
            mixed: BTreeMap::new(),
            joints: BTreeMap::new(),
            token_runs: 0,
            other_runs: 0,
            marked_chunks: HashSet::new(),
            marked_units: HashSet::new(),
            texts: HashMap::new(),
            word_texts: HashSet::new(),
            per_chunk_tokens: Running::new(),
            per_chunk_words: Running::new(),
            per_chunk_others: Running::new(),
            met: words.iter().map(|&word| (word, Met::default())).collect(),
        }
    }

    /// Count `text`, lexed alone: the bytes of the file from `base` on. Under
    /// `lines` it is a line or a quoted string's inside, `unit` is its line's
    /// number and `chunk` the chunk its line starts in; under `scan` it is the
    /// whole input and each count goes to the chunk it is met in.
    fn read(&mut self, text: &'a [u8], base: usize, unit: usize, chunk: Option<usize>) {
        let lex = self.lex;
        let tokens = trex::lexer::lex(text);
        let chunk_of = |at: usize| match chunk {
            Some(fixed) => fixed,
            None => (base + at) / CHUNK,
        };
        let unit_of = |at: usize| if lex == Lex::Scan { (base + at) / CHUNK } else { unit };
        let lexed_again = |token: &Token| lex == Lex::Lines && token.kind == TokenKind::Quoted && token.end() - token.start() > 2;
        self.every_token += tokens.len() as u64;
        for token in tokens.iter().filter(|token| token.is_significant()) {
            let own = &text[token.start()..token.end()];
            self.tokens += 1;
            *self.texts.entry(own).or_insert(0) += 1;
            if token.kind == TokenKind::Word {
                self.word_tokens += 1;
                self.word_texts.insert(own);
                // An ASCII letter's capital is the least of its class, so this is
                // `Folds::folded` of an ASCII text.
                let folded = if own.is_ascii() { own.to_ascii_uppercase() } else { self.folds.folded(&String::from_utf8_lossy(own)).into_bytes() };
                self.per_chunk_words.add(chunk_of(token.start()), folded);
            }
            self.per_chunk_tokens.add(chunk_of(token.start()), own);
            if lexed_again(token) {
                self.read(&text[token.start() + 1..token.end() - 1], base + token.start() + 1, unit, chunk);
            } else if holds(lex, own) == (true, true) {
                let counted = self.mixed.entry(kind_name(token.kind)).or_insert((0, 0));
                counted.0 += 1;
                counted.1 += own.len() as u64;
                for marked in chunk_of(token.start())..=chunk_of(token.end() - 1) {
                    self.marked_chunks.insert(marked);
                }
                self.marked_units.insert(unit_of(token.start()));
                if lex == Lex::Scan {
                    self.marked_units.insert(unit_of(token.end() - 1));
                }
            }
        }
        for (start, end) in word_runs(lex, text) {
            let first = tokens.partition_point(|token| token.end() <= start);
            let last = tokens.partition_point(|token| token.start() < end);
            let over = &tokens[first..last];
            let run = &text[start..end];
            match over {
                [one] if one.start() == start && one.end() == end => {
                    self.token_runs += 1;
                    if let Some(met) = self.met.get_mut(run) {
                        met.token_chunks.insert(chunk_of(start));
                        met.token_units.insert(unit_of(start));
                    }
                }
                [one] if lexed_again(one) => {}
                several => {
                    self.other_runs += 1;
                    self.per_chunk_others.add(chunk_of(start), run);
                    if let Some(met) = self.met.get_mut(run) {
                        met.other_chunks.insert(chunk_of(start));
                        met.other_units.insert(unit_of(start));
                    }
                    for pair in several.windows(2) {
                        *self.joints.entry(format!("{:?} + {:?}", pair[0].kind, pair[1].kind)).or_insert(0) += 1;
                    }
                    if several.len() > 1 {
                        for marked in chunk_of(start)..=chunk_of(end - 1) {
                            self.marked_chunks.insert(marked);
                        }
                        self.marked_units.insert(unit_of(start));
                        for part in several.iter().filter(|token| token.start() >= start && token.end() <= end) {
                            let own = &text[part.start()..part.end()];
                            self.per_chunk_others.add(chunk_of(start), own);
                            if let Some(met) = self.met.get_mut(own) {
                                met.other_chunks.insert(chunk_of(part.start()));
                                met.other_units.insert(unit_of(part.start()));
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The characters each character with a case mapping folds with under `(?i)`,
/// itself among them, read from the engine: each one on a line of its own, and
/// each one's search run over those lines.
fn fold_classes() -> HashMap<char, BTreeSet<char>> {
    let cased = |c: char| c.to_lowercase().ne(std::iter::once(c)) || c.to_uppercase().ne(std::iter::once(c));
    let mut chars: BTreeSet<char> = BTreeSet::new();
    for c in (0..=0x10FFFF_u32).filter_map(char::from_u32).filter(|&c| cased(c)) {
        chars.insert(c);
        chars.extend(c.to_lowercase());
        chars.extend(c.to_uppercase());
    }
    let mut lines = String::new();
    let mut at_line: HashMap<usize, char> = HashMap::new();
    for &c in &chars {
        at_line.insert(lines.len(), c);
        lines.push(c);
        lines.push('\n');
    }
    let mut classes = HashMap::new();
    for &c in &chars {
        let source = format!("(?i)\\x{{{:X}}}", u32::from(c));
        let pattern = match trex::parse_bytes(&source) {
            Ok(pattern) => pattern,
            Err(why) => panic!("{source}: {}", why.msg),
        };
        let class: BTreeSet<char> = trex::scan(&pattern, lines.as_bytes())
            .iter()
            .map(|span| match at_line.get(&span.start()) {
                Some(&d) => d,
                None => panic!("a match of {c:?} at {} is not at a line's start", span.start()),
            })
            .collect();
        classes.insert(c, class);
    }
    classes
}

/// How a text reads under each folding.
struct Folds {
    /// The least character of each character's class under `(?i)`.
    least: HashMap<char, char>,
    /// The characters whose own lowercase is not the lowercase of a capital
    /// letter they fold with, as the long s is beside `S`.
    odd: HashSet<char>,
}

impl Folds {
    fn new() -> Folds {
        let lower = |c: char| {
            let mut mapped = c.to_lowercase();
            match (mapped.next(), mapped.next()) {
                (Some(one), None) => one,
                _several => c,
            }
        };
        let classes = fold_classes();
        let mut least = HashMap::new();
        let mut odd = HashSet::new();
        for (&c, class) in &classes {
            if let Some(&first) = class.iter().next() {
                least.insert(c, first);
            }
            if class.iter().any(|&capital| lower(capital) != capital && lower(capital) != lower(c)) {
                odd.insert(c);
            }
        }
        Folds { least, odd }
    }

    /// `text` with each character replaced by the least of its class.
    fn folded(&self, text: &str) -> String {
        text.chars().map(|c| self.least.get(&c).map_or(c, |&least| least)).collect()
    }
}

/// The words to count from `tokens`, the lex of `bytes`: `each` most common
/// texts made of word characters, `each` from the middle of that list, and the
/// first `each` seen once or twice.
fn words_of<'a>(bytes: &'a [u8], tokens: &[Token], each: usize) -> Vec<&'a [u8]> {
    let mut counts: HashMap<&[u8], usize> = HashMap::new();
    let mut order: Vec<&[u8]> = Vec::new();
    for token in tokens.iter().filter(|token| token.is_significant()) {
        let own = &bytes[token.start()..token.end()];
        if holds(Lex::Scan, own) != (true, false) {
            continue;
        }
        let count = counts.entry(own).or_insert(0);
        if *count == 0 {
            order.push(own);
        }
        *count += 1;
    }
    let mut ranked: Vec<(&[u8], usize)> = counts.iter().map(|(&word, &count)| (word, count)).collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let mut words: Vec<&[u8]> = ranked.iter().take(each).map(|&(word, _)| word).collect();
    words.extend(ranked.iter().skip(ranked.len() / 2).take(each).map(|&(word, _)| word));
    words.extend(order.iter().filter(|&&word| counts[word] <= 2).take(each));
    let mut seen = HashSet::new();
    words.retain(|&word| seen.insert(word));
    words
}

/// The sort a word is counted under.
fn sort_of(word: &[u8]) -> &'static str {
    if !word.is_ascii() {
        "past ASCII"
    } else if word.iter().any(u8::is_ascii_digit) {
        "holds a digit"
    } else {
        "ASCII letters"
    }
}

/// Print the rows of one reading of the file `name`.
fn report(name: &str, bytes: &[u8], tally: Tally<'_>, units: usize) {
    let lex = tally.lex.name();
    let folds = tally.folds;
    let chunks = bytes.len().div_ceil(CHUNK);
    let mixed_tokens: u64 = tally.mixed.values().map(|&(tokens, _)| tokens).sum();
    let mixed_bytes: u64 = tally.mixed.values().map(|&(_, held)| held).sum();
    let joints: u64 = tally.joints.values().sum();
    println!(
        "shares\t{name}\t{lex}\t{}\t{}\t{mixed_tokens}\t{mixed_bytes}\t{joints}\t{}\t{}\t{chunks}\t{}\t{units}\t{}",
        bytes.len(),
        tally.tokens,
        tally.token_runs,
        tally.other_runs,
        chunks - tally.marked_chunks.len(),
        units - tally.marked_units.len(),
    );
    for (kind, (tokens, held)) in &tally.mixed {
        println!("kind\t{name}\t{lex}\t{kind}\t{tokens}\t{held}");
    }
    for (pair, count) in &tally.joints {
        println!("joint\t{name}\t{lex}\t{pair}\t{count}");
    }
    // A kept token is a `Token`; a kept significant token is its kind and its
    // span, three 32-bit numbers.
    let as_tokens = tally.every_token * std::mem::size_of::<Token>() as u64;
    let as_parts = tally.tokens * 12;
    println!(
        "stream\t{name}\t{lex}\t{}\t{}\t{:.3}\t{:.3}",
        tally.every_token,
        std::mem::size_of::<Token>(),
        as_tokens as f64 / bytes.len().max(1) as f64,
        as_parts as f64 / bytes.len().max(1) as f64,
    );
    println!(
        "filter\t{name}\t{lex}\t{}\t{}\t{}",
        spread(tally.per_chunk_tokens.finish(chunks)),
        spread(tally.per_chunk_words.finish(chunks)),
        spread(tally.per_chunk_others.finish(chunks)),
    );
    let mut lowered: HashMap<String, usize> = HashMap::new();
    let mut folded: HashMap<String, usize> = HashMap::new();
    let mut groups: Vec<(usize, usize, u64)> = Vec::with_capacity(tally.texts.len());
    let (mut odd, mut odd_texts, mut placed, mut placed_texts) = (0u64, 0u64, 0u64, 0u64);
    for (&own, &count) in &tally.texts {
        let text = String::from_utf8_lossy(own);
        let lower = text.to_lowercase();
        if !own.is_ascii() {
            if text.chars().any(|c| folds.odd.contains(&c)) {
                odd += count;
                odd_texts += 1;
            }
            if lower != text.chars().flat_map(char::to_lowercase).collect::<String>() {
                placed += count;
                placed_texts += 1;
            }
        }
        let next = lowered.len();
        let by_lower = *lowered.entry(lower).or_insert(next);
        let next = folded.len();
        let by_fold = *folded.entry(folds.folded(&text)).or_insert(next);
        groups.push((by_lower, by_fold, count));
    }
    let mut folds_of_lower: HashMap<usize, HashSet<usize>> = HashMap::new();
    let mut lowers_of_fold: HashMap<usize, HashSet<usize>> = HashMap::new();
    for &(by_lower, by_fold, _) in &groups {
        folds_of_lower.entry(by_lower).or_default().insert(by_fold);
        lowers_of_fold.entry(by_fold).or_default().insert(by_lower);
    }
    let apart: Vec<&(usize, usize, u64)> = groups.iter().filter(|(by_lower, by_fold, _)| folds_of_lower[by_lower].len() > 1 || lowers_of_fold[by_fold].len() > 1).collect();
    let word_lowered: HashSet<String> = tally.word_texts.iter().map(|own| String::from_utf8_lossy(own).to_lowercase()).collect();
    let word_folded: HashSet<String> = tally.word_texts.iter().map(|own| folds.folded(&String::from_utf8_lossy(own))).collect();
    println!(
        "vocabulary\t{name}\t{lex}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{odd}\t{odd_texts}\t{placed}\t{placed_texts}",
        tally.tokens,
        tally.word_tokens,
        tally.texts.len(),
        lowered.len(),
        folded.len(),
        tally.word_texts.len(),
        word_lowered.len(),
        word_folded.len(),
        apart.len(),
        apart.iter().map(|&&(_, _, count)| count).sum::<u64>(),
    );
    let mut words: Vec<(&&[u8], &Met)> = tally.met.iter().collect();
    words.sort_by(|a, b| a.0.cmp(b.0));
    for (word, met) in words {
        println!(
            "word\t{name}\t{lex}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            String::from_utf8_lossy(word),
            sort_of(word),
            met.token_chunks.len(),
            met.other_chunks.len(),
            met.token_chunks.intersection(&met.other_chunks).count(),
            met.token_units.len(),
            met.other_units.len(),
            met.token_units.intersection(&met.other_units).count(),
        );
    }
}

fn main() {
    let mut files = Vec::new();
    let mut each = WORDS;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--words" {
            let value = args.next().expect("--words takes a count");
            each = match value.parse() {
                Ok(count) => count,
                Err(why) => panic!("--words {value}: {why}"),
            };
        } else {
            files.push(arg);
        }
    }
    println!("trex {}", trex::version());
    println!("shares\tfile\tlex\tbytes\ttokens\ttokens with a word inside\ttheir bytes\tjoints\truns that are one token\truns that are not\tchunks\tchunks with neither\tunits\tunits with neither");
    println!("kind\tfile\tlex\tkind\ttokens\tbytes");
    println!("joint\tfile\tlex\tkinds\tjoints");
    println!("stream\tfile\tlex\tevery token\tbytes a token\tkept as tokens, bytes a byte\tkept as kinds and spans, bytes a byte");
    println!("filter\tfile\tlex\ttoken texts a chunk: mean\tmedian\tninth decile\tmost\tfolded word texts a chunk: mean\tmedian\tninth decile\tmost\tother texts a chunk: mean\tmedian\tninth decile\tmost");
    println!("vocabulary\tfile\tlex\ttokens\tword tokens\ttexts\tlowercased\tfolded\tword texts\tlowercased\tfolded\ttexts grouped differently\ttheir tokens\ttokens with an odd character\ttheir texts\ttokens lowercased by place\ttheir texts");
    println!("word\tfile\tlex\tword\tsort\tchunks as a token\tchunks otherwise\tchunks both\tunits as a token\tunits otherwise\tunits both");
    let folds = Folds::new();
    for file in &files {
        let path = Path::new(file);
        let name = path.file_name().map_or_else(|| file.clone(), |n| n.to_string_lossy().into_owned());
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(why) => panic!("{}: {why}", path.display()),
        };
        let chunks = bytes.len().div_ceil(CHUNK);
        let words = words_of(&bytes, &trex::lexer::lex(&bytes), each);
        let mut scan = Tally::new(Lex::Scan, &words, &folds);
        scan.read(&bytes, 0, 0, None);
        report(&name, &bytes, scan, chunks);
        let mut lines = Tally::new(Lex::Lines, &words, &folds);
        let mut start = 0;
        let mut line = 0;
        while start < bytes.len() {
            let end = bytes[start..].iter().position(|&b| b == b'\n').map_or(bytes.len(), |feed| start + feed);
            lines.read(&bytes[start..end], start, line, Some(start / CHUNK));
            start = end + 1;
            line += 1;
        }
        report(&name, &bytes, lines, line);
        eprintln!("read {name}");
    }
}
