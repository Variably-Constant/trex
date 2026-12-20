//! Where a raw search for a whole word and the token pattern that names the same
//! word find different things, read off real files.
//!
//! Usage: `where_a_word_search_and_its_token_pattern_differ <file>... [--words N]`
//!
//! A raw search for `\bW\b` finds `W` wherever no word character touches it, a
//! word character being a letter or a number of any script, or `_`. The token
//! pattern `"W"` finds every token whose text is `W`. The two find the same
//! spans only where every such occurrence is one whole token. This reads where
//! that fails, in both directions, so a rule that runs one as the other can be
//! checked against what real input holds.
//!
//! The words of a file are read off its own tokens, among the texts made of word
//! characters: the most common, those in the middle of the list ordered by count,
//! and the first ones seen once or twice, `N` of each, 8 unless `--words` says.
//! For each word it compares:
//!
//! - over the whole input, the spans `\bW\b` finds against those `"W"` finds, and
//!   the spans `(?i)\bW\b` finds against those `(?orbit:case "W")` finds;
//! - line by line, the lines `trex grep -w W` prints against those `trex grep -t
//!   '"W"'` prints, and the same two under `-i`. grep -t lexes each line alone and
//!   the inside of each quoted string again, and a line holds a match where one
//!   of those lexes holds a token with the word's text.
//!
//! Each span or line one side finds and the other does not goes in a class by
//! how the lexer read it: inside a token of some kind, across several tokens, or
//! a whole token a word character touches. A row is printed for every word with
//! a difference, and then each class with its count and the bytes around its
//! first example.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use trex::token::{Token, TokenKind};

/// How many words of each sort a file gives where `--words` names no count.
const WORDS: usize = 8;

/// How many bytes either side of a difference an example shows.
const AROUND: usize = 24;

/// Whether `c` is a word character to a raw search's `\b`: a letter or a number of
/// any script, or `_`, as the byte-pattern reads `\p{L}` and `\p{N}`.
fn word_char(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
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

/// The character whose UTF-8 form ends at `at` of `bytes`, where a whole one does.
fn char_before(bytes: &[u8], at: usize) -> Option<char> {
    (1..=4.min(at)).find_map(|width| match char_at(bytes, at - width) {
        Some((c, taken)) if taken == width => Some(c),
        _no_character_ends_here => None,
    })
}

/// `text` as a string, where it is well-formed and every character of it is a word
/// character.
fn word_of(text: &[u8]) -> Option<String> {
    let mut word = String::new();
    let mut at = 0;
    while at < text.len() {
        let (c, width) = char_at(text, at)?;
        if !word_char(c) {
            return None;
        }
        word.push(c);
        at += width;
    }
    (!word.is_empty()).then_some(word)
}

/// What sort of word character `c` is, for a class's name.
fn sort_of(c: char) -> &'static str {
    if c.is_ascii_digit() {
        "an ASCII digit"
    } else if c.is_ascii_alphabetic() {
        "an ASCII letter"
    } else if c == '_' {
        "an underscore"
    } else if c.is_numeric() {
        "a number of another script"
    } else if c.is_alphabetic() {
        "a letter of another script"
    } else {
        "a word character"
    }
}

/// The bytes around `start..end` of `bytes`, the span itself in brackets.
fn around(bytes: &[u8], start: usize, end: usize) -> String {
    let lo = start.saturating_sub(AROUND);
    let hi = (end + AROUND).min(bytes.len());
    format!(
        "{:?} [{:?}] {:?}",
        String::from_utf8_lossy(&bytes[lo..start]),
        String::from_utf8_lossy(&bytes[start..end]),
        String::from_utf8_lossy(&bytes[end..hi])
    )
}

/// The tokens of `tokens`, which are in order and cover every byte, that cover any
/// byte of `start..end`.
fn covering(tokens: &[Token], start: usize, end: usize) -> &[Token] {
    let first = tokens.partition_point(|t| t.end() <= start);
    let last = tokens.partition_point(|t| t.start() < end);
    &tokens[first..last.max(first)]
}

/// The class of a span the raw search finds and the token pattern does not.
fn class_of_raw_only(tokens: &[Token], start: usize, end: usize) -> String {
    match covering(tokens, start, end) {
        [one] if one.start() == start && one.end() == end => format!("raw only: a whole {:?} token", one.kind),
        [one] => format!("raw only: inside a {:?} token", one.kind),
        several => {
            let kinds: Vec<String> = several.iter().map(|t| format!("{:?}", t.kind)).collect();
            format!("raw only: across {}", kinds.join(" + "))
        }
    }
}

/// The class of a span the token pattern finds and the raw search does not: the
/// word character that touches it, and the kind of the token that character is in.
fn class_of_token_only(bytes: &[u8], tokens: &[Token], start: usize, end: usize) -> String {
    let before = char_before(bytes, start).filter(|&c| word_char(c));
    let after = char_at(bytes, end).map(|(c, _)| c).filter(|&c| word_char(c));
    let kind_at = |at: usize| covering(tokens, at, at + 1).first().map_or_else(|| "nothing".to_string(), |t| format!("{:?}", t.kind));
    match (before, after) {
        (Some(c), _) => format!("token only: {} before it, in a {} token", sort_of(c), kind_at(start - c.len_utf8())),
        (None, Some(c)) => format!("token only: {} after it, in a {} token", sort_of(c), kind_at(end)),
        (None, None) => "token only: no word character touches it".to_string(),
    }
}

/// One file's bytes, its whole lex, and where its lines start.
struct Read {
    bytes: Vec<u8>,
    tokens: Vec<Token>,
    line_starts: Vec<usize>,
}

impl Read {
    fn of(path: &Path) -> Read {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(why) => panic!("{}: {why}", path.display()),
        };
        let tokens = trex::lexer::lex(&bytes);
        let mut line_starts = vec![0];
        line_starts.extend(bytes.iter().enumerate().filter(|&(_, &b)| b == b'\n').map(|(at, _)| at + 1));
        Read { bytes, tokens, line_starts }
    }

    /// The line `at` is in, counted from 0.
    fn line_of(&self, at: usize) -> usize {
        self.line_starts.partition_point(|&start| start <= at) - 1
    }

    /// The bytes of line `n`, without its line feed.
    fn line(&self, n: usize) -> &[u8] {
        let start = self.line_starts[n];
        let end = self.line_starts.get(n + 1).map_or(self.bytes.len(), |&next| next - 1);
        &self.bytes[start..end]
    }
}

/// The texts of the tokens of `text` lexed alone, and of each quoted string's
/// inside lexed again, as grep -t reads a line: each significant token's text, and
/// under `fold` its text as the case orbit folds it.
fn grep_t_texts(text: &[u8], fold: bool, into: &mut HashSet<String>) {
    for token in trex::lexer::lex(text) {
        let (start, end) = (token.start(), token.end());
        if token.is_significant() {
            let own = &text[start..end];
            into.insert(if fold { trex::canonical(own, trex::OrbitGroup::Case(trex::CaseFold::Simple)) } else { String::from_utf8_lossy(own).into_owned() });
        }
        if token.kind == TokenKind::Quoted && end - start > 2 {
            grep_t_texts(&text[start + 1..end - 1], fold, into);
        }
    }
}

/// The words to read from `read`: `each` most common texts made of word characters,
/// `each` from the middle of that list, and the first `each` seen once or twice.
fn words_of(read: &Read, each: usize) -> Vec<String> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for token in read.tokens.iter().filter(|t| t.is_significant()) {
        let Some(word) = word_of(&read.bytes[token.start()..token.end()]) else { continue };
        let count = counts.entry(word.clone()).or_insert(0);
        if *count == 0 {
            order.push(word);
        }
        *count += 1;
    }
    let mut ranked: Vec<(&String, usize)> = counts.iter().map(|(word, &count)| (word, count)).collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let mut words: Vec<String> = ranked.iter().take(each).map(|&(word, _)| word.clone()).collect();
    let middle = ranked.len() / 2;
    words.extend(ranked.iter().skip(middle).take(each).map(|&(word, _)| word.clone()));
    words.extend(order.iter().filter(|&word| counts[word] <= 2).take(each).cloned());
    let mut seen = HashSet::new();
    words.retain(|word| seen.insert(word.clone()));
    words
}

/// The spans `pattern` finds in `bytes`, read as a raw search where `raw` holds and
/// as a token pattern otherwise.
fn spans(pattern: &str, raw: bool, bytes: &[u8]) -> Vec<(usize, usize)> {
    let parsed = match if raw { trex::parse_bytes(pattern) } else { trex::parse(pattern) } {
        Ok(parsed) => parsed,
        Err(why) => panic!("{pattern}: {}", why.msg),
    };
    trex::scan(&parsed, bytes).iter().map(|s| (s.start(), s.end())).collect()
}

/// The spans grep -w finds for `word` in `bytes`, under -i where `fold` holds.
fn grep_w_spans(word: &str, fold: bool, bytes: &[u8]) -> Vec<(usize, usize)> {
    let source = if fold { format!("(?i){word}") } else { word.to_string() };
    let pattern = match trex::bytepat::parse_raw(source.as_bytes()) {
        Ok(pattern) => pattern,
        Err(why) => panic!("{word}: {why}"),
    };
    let regex = trex::byte_search::RawRegex::compile(&trex::posix::whole_word(pattern));
    regex.find_iter(bytes).map(|m| (m.start, m.end)).collect()
}

/// The counts of each class and the first example of each.
#[derive(Default)]
struct Classes {
    count: BTreeMap<String, usize>,
    example: BTreeMap<String, String>,
}

impl Classes {
    fn add(&mut self, class: String, example: impl FnOnce() -> String) {
        let count = self.count.entry(class.clone()).or_insert(0);
        if *count == 0 {
            self.example.insert(class, example());
        }
        *count += 1;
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
    println!("file\tword\tfold\traw\ttoken\traw only\ttoken only\tgrep -w lines\tgrep -t lines\t-w only\t-t only");
    let mut scan_classes = Classes::default();
    let mut line_classes = Classes::default();
    let mut totals = [0usize; 8];
    for file in &files {
        let path = Path::new(file);
        let name = path.file_name().map_or_else(|| file.clone(), |n| n.to_string_lossy().into_owned());
        let read = Read::of(path);
        let words = words_of(&read, each);
        let texts_of_lines: Vec<Vec<HashSet<String>>> = [false, true]
            .into_iter()
            .map(|fold| {
                (0..read.line_starts.len())
                    .map(|n| {
                        let mut set = HashSet::new();
                        grep_t_texts(read.line(n), fold, &mut set);
                        set
                    })
                    .collect()
            })
            .collect();
        for word in &words {
            for fold in [false, true] {
                let (raw_source, token_source) = if fold {
                    (format!(r"(?i)\b{word}\b"), format!("(?orbit:case \"{word}\")"))
                } else {
                    (format!(r"\b{word}\b"), format!("\"{word}\""))
                };
                let raw: HashSet<(usize, usize)> = spans(&raw_source, true, &read.bytes).into_iter().collect();
                let token: HashSet<(usize, usize)> = spans(&token_source, false, &read.bytes).into_iter().collect();
                let mut raw_only: Vec<&(usize, usize)> = raw.difference(&token).collect();
                let mut token_only: Vec<&(usize, usize)> = token.difference(&raw).collect();
                raw_only.sort_unstable();
                token_only.sort_unstable();
                for &&(start, end) in &raw_only {
                    scan_classes.add(class_of_raw_only(&read.tokens, start, end), || format!("{name} {word:?}: {}", around(&read.bytes, start, end)));
                }
                for &&(start, end) in &token_only {
                    scan_classes.add(class_of_token_only(&read.bytes, &read.tokens, start, end), || format!("{name} {word:?}: {}", around(&read.bytes, start, end)));
                }
                let w_spans = grep_w_spans(word, fold, &read.bytes);
                let w_lines: HashSet<usize> = w_spans.iter().map(|&(start, _)| read.line_of(start)).collect();
                let key = if fold { trex::canonical(word.as_bytes(), trex::OrbitGroup::Case(trex::CaseFold::Simple)) } else { word.clone() };
                let texts = &texts_of_lines[usize::from(fold)];
                let t_lines: HashSet<usize> = (0..texts.len()).filter(|&n| texts[n].contains(&key)).collect();
                let mut w_only: Vec<usize> = w_lines.difference(&t_lines).copied().collect();
                let mut t_only: Vec<usize> = t_lines.difference(&w_lines).copied().collect();
                w_only.sort_unstable();
                t_only.sort_unstable();
                for &n in &w_only {
                    let line_start = read.line_starts[n];
                    let line = read.line(n);
                    let line_tokens = trex::lexer::lex(line);
                    let first = w_spans.iter().find(|&&(start, _)| read.line_of(start) == n).copied().expect("a -w line has a -w span");
                    let (start, end) = (first.0 - line_start, first.1 - line_start);
                    let class = class_of_raw_only(&line_tokens, start, end).replacen("raw only", "grep -w only", 1);
                    line_classes.add(class, || format!("{name} {word:?} line {}: {}", n + 1, around(line, start, end)));
                }
                for &n in &t_only {
                    let line = read.line(n);
                    let line_tokens = trex::lexer::lex(line);
                    let found = line_tokens.iter().find(|t| {
                        let own = &line[t.start()..t.end()];
                        let text = if fold { trex::canonical(own, trex::OrbitGroup::Case(trex::CaseFold::Simple)) } else { String::from_utf8_lossy(own).into_owned() };
                        t.is_significant() && text == key
                    });
                    let class = match found {
                        Some(t) => class_of_token_only(line, &line_tokens, t.start(), t.end()).replacen("token only", "grep -t only", 1),
                        None => "grep -t only: inside a quoted string's inside".to_string(),
                    };
                    let (start, end) = found.map_or((0, line.len().min(2 * AROUND)), |t| (t.start(), t.end()));
                    line_classes.add(class, || format!("{name} {word:?} line {}: {}", n + 1, around(line, start, end)));
                }
                let row = [raw.len(), token.len(), raw_only.len(), token_only.len(), w_lines.len(), t_lines.len(), w_only.len(), t_only.len()];
                for (total, value) in totals.iter_mut().zip(row) {
                    *total += value;
                }
                if raw_only.len() + token_only.len() + w_only.len() + t_only.len() > 0 {
                    let fold_name = if fold { "-i" } else { "" };
                    let cells: Vec<String> = row.iter().map(ToString::to_string).collect();
                    println!("{name}\t{word}\t{fold_name}\t{}", cells.join("\t"));
                }
            }
        }
        eprintln!("read {name}: {} words", words.len());
    }
    let cells: Vec<String> = totals.iter().map(ToString::to_string).collect();
    println!("all\t\t\t{}", cells.join("\t"));
    for (title, classes) in [("spans over the whole input", &scan_classes), ("lines, grep -w against grep -t", &line_classes)] {
        println!("\n{title}:");
        for (class, count) in &classes.count {
            println!("{count:>9}  {class}");
            println!("           {}", classes.example[class]);
        }
    }
}
