//! A pattern string read by inference as a token pattern or as a raw byte
//! search, which every message calls a TREX pattern and a regular expression.
//!
//! The two grammars share many spellings and give some of them different
//! meanings: `\W` is a Word token in a token pattern and a non-word byte in a
//! byte search, `.` is one token or one byte, and a space separates two atoms
//! or matches a space byte. [`read`] decides in this order: a hint names the
//! grammar; the byte sigil `/inside/flags`, its letters all raw-search flags,
//! reads its inside as a byte search; a string only one grammar parses takes
//! that one; a bare word is the token equal to it, the quoted literal [`source_of`]
//! writes; the signs of each grammar are counted, and the side with more takes
//! the string.
//!
//! A sign is a construct that one grammar uses and the other gives no meaning
//! to, or a meaning nobody writes it for. `^`, `.*`, `\d` and `[a-z]` are signs
//! of a byte search, but not beside a name that only a token pattern has, such
//! as `@novel`, `\{jwt}` or `\W:user`. A word without quotes is a sign of a byte
//! search too, so `disk full` and `10.0.0.7` are text to search for as it is
//! written. [`read_over`] settles an even count by the input: both readings run
//! over it, equal spans need no choice, one reading empty where the other finds
//! takes the one that finds, and the rest reads as a token pattern. An even
//! count for a string without a token, such as the empty string, is a byte
//! search whatever the input is, since a token pattern finds tokens only.
//! [`read_against`] parses the token reading against the declarations in force,
//! so a named atom is a token pattern where it names a declared shape, kind or
//! sub-pattern.

use std::ops::Range;

use crate::ast::Pattern;
use crate::custom::ShapeSet;
use crate::engine::Span;
use crate::parser::{LENS_NAMES, ParseError, one_slip};

/// The grammar a pattern string is read in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Grammar {
    /// A token pattern, [`crate::parser::parse`].
    Tokens,
    /// A raw byte search, [`crate::parser::parse_bytes`].
    Bytes,
}

/// What chose a reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The caller's hint named the grammar.
    Hint,
    /// The byte sigil `/inside/flags` named the byte grammar.
    Sigil,
    /// The other grammar refused the string.
    OnlyOneParses,
    /// A bare word, which is the token equal to it.
    BareWord,
    /// The signs each grammar alone gives meaning to, counted.
    Signs {
        /// Signs of a token pattern.
        tokens: usize,
        /// Signs of a byte search.
        bytes: usize,
    },
    /// An even count for a string whose token pattern takes no token, such as
    /// the empty string: that pattern finds nothing in any input.
    NoToken,
    /// Both readings found the same spans in the input.
    SameSpans,
    /// One reading found nothing in the input where the other found matches.
    OnlyOneFinds,
    /// An even count no input settled: a token pattern.
    Even,
}

/// A pattern string read in one grammar.
#[derive(Clone, Debug)]
pub struct Reading {
    /// The grammar it was read in.
    pub grammar: Grammar,
    /// The pattern parsed in that grammar.
    pub pattern: Pattern,
    /// What chose the grammar.
    pub why: Why,
    /// Whether both grammars parsed the string and only the input or the
    /// even count chose: the reading a caller names, with the hint for the
    /// other.
    pub close: bool,
    /// The other grammar's refusal, where it refused the string.
    pub other_refused: Option<ParseError>,
}

impl Grammar {
    /// The grammar's name in a message: "a TREX pattern" or "a regular
    /// expression".
    #[must_use]
    pub fn described(self) -> &'static str {
        match self {
            Grammar::Tokens => "a TREX pattern",
            Grammar::Bytes => "a regular expression",
        }
    }

    /// The grammar that is not this one.
    fn other(self) -> Grammar {
        match self {
            Grammar::Tokens => Grammar::Bytes,
            Grammar::Bytes => Grammar::Tokens,
        }
    }
}

impl Reading {
    /// Why `src` was read as this reading, in the words every surface gives:
    /// `over` names the input a tie was read over, where one was.
    #[must_use]
    pub fn reason(&self, src: &str, over: Option<&str>) -> String {
        let input = over.unwrap_or("the input");
        match self.why {
            Why::Hint => "an option names it".to_string(),
            Why::Sigil => "text between slashes, /PATTERN/FLAGS, is a regular expression".to_string(),
            Why::OnlyOneParses => match &self.other_refused {
                Some(refused) => {
                    // After the first `; ` a refusal explains how to write the
                    // pattern in the kind that was not meant.
                    let what = refused.msg.split_once("; ").map_or(refused.msg.as_str(), |(what, _advice)| what);
                    format!("it is not valid as {}: {what} (byte {})", self.grammar.other().described(), refused.pos)
                }
                None => format!("it is not valid as {}", self.grammar.other().described()),
            },
            Why::BareWord => format!("one word matches that whole word, \"{src}\""),
            Why::Signs { tokens, bytes } => {
                let plural = if tokens == 1 { "" } else { "s" };
                format!("it has {tokens} sign{plural} of a TREX pattern and {bytes} of a regular expression")
            }
            Why::NoToken => "a TREX pattern without a token finds nothing".to_string(),
            Why::SameSpans => format!("both kinds find the same matches in {input}"),
            Why::OnlyOneFinds => format!("this kind finds a match in {input} where the other finds none"),
            Why::Even => match over {
                Some(input) => format!("both kinds find matches in {input}, and a TREX pattern is the default"),
                None => "it can be read as both kinds, and a TREX pattern is the default".to_string(),
            },
        }
    }
}

/// The bytes of a piece a tie is read over by default, `TieOver::Pieces`'s
/// size where a caller names none: 64 KiB.
pub const TIE_PIECE: usize = 1 << 16;

/// How an even count of signs is settled over an input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TieOver {
    /// Both readings run over the whole input, and their totals decide.
    Whole,
    /// Both readings run over the input a piece at a time, a piece ending at
    /// the first line end at or past this many bytes; the first piece where
    /// they differ decides, and pieces that agree read on.
    Pieces(usize),
}

/// The signs a command's switches give, counted in the signs step beside the
/// pattern's own: how many of the switches given only a token pattern takes,
/// and how many only a byte search takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SwitchSigns {
    /// Switches only a token pattern takes, as `--lib` or `--shape`.
    pub tokens: usize,
    /// Switches only a byte search takes, as `--decode`.
    pub bytes: usize,
}

/// Why a pattern string has no reading.
#[derive(Clone, Debug)]
pub enum ReadError {
    /// The grammar the hint named refused the string.
    Hinted(Grammar, ParseError),
    /// The grammar the string is written in refused it: the one with more
    /// signs in it, the command's switches among them. The other grammar
    /// refuses it too, or reads it as something it was not written as.
    Signed(Grammar, ParseError),
    /// Both grammars refused the string, and its signs name neither.
    Neither {
        /// The token parser's refusal.
        tokens: ParseError,
        /// The byte parser's refusal.
        bytes: ParseError,
    },
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadError::Hinted(_, why) | ReadError::Signed(_, why) => write!(f, "{why}"),
            ReadError::Neither { tokens, bytes } if tokens == bytes => write!(f, "{tokens}"),
            ReadError::Neither { tokens, bytes } => {
                write!(f, "{tokens}; read as {}: {} (byte {})", Grammar::Bytes.described(), bytes.msg, bytes.pos)
            }
        }
    }
}

impl std::error::Error for ReadError {}

impl ReadError {
    /// The grammar that `src` is written in and that refused it, where the
    /// other grammar parses `src`: the message for such an error also names the
    /// option for the other grammar. `None` where the other refuses it too, and
    /// where a hint named the grammar.
    #[must_use]
    pub fn only_one_refused(&self, src: &str) -> Option<Grammar> {
        match self {
            ReadError::Signed(Grammar::Tokens, _) if crate::parser::parse_bytes(src).is_ok() => Some(Grammar::Tokens),
            ReadError::Signed(..) | ReadError::Hinted(..) | ReadError::Neither { .. } => None,
        }
    }

    /// Whether neither grammar parses `src`, as for text such as `{{ user }}`.
    /// Where a hint named the grammar, only that one was tried, so this is false.
    #[must_use]
    pub fn refused_by_both(&self, src: &str) -> bool {
        match self {
            ReadError::Neither { .. } => true,
            ReadError::Signed(..) => self.only_one_refused(src).is_none(),
            ReadError::Hinted(..) => false,
        }
    }
}

/// The text `reading` of `src` runs as, in its grammar's own syntax: a bare
/// word as the quoted literal token equal to it, a sigil's inside with its
/// flags as a leading group, and any other string as written.
#[must_use]
pub fn source_of(src: &str, reading: &Reading) -> String {
    match reading.why {
        Why::BareWord => format!("\"{src}\""),
        Why::Sigil => match sigil_source(src) {
            Some((source, _group)) => source,
            None => src.to_string(),
        },
        Why::Hint | Why::OnlyOneParses | Why::Signs { .. } | Why::NoToken | Why::SameSpans | Why::OnlyOneFinds | Why::Even => src.to_string(),
    }
}

/// Reads `src` in the grammar `hint` names, or by inference where it names
/// none; an even count of signs reads as a token pattern.
pub fn read(src: &str, hint: Option<Grammar>) -> Result<Reading, ReadError> {
    read_against(src, hint, &ShapeSet::new(), SwitchSigns::default(), None)
}

/// Reads `src` as [`read`] does, an even count of signs settled by running
/// both readings over the whole of `input`.
pub fn read_over(src: &str, hint: Option<Grammar>, input: &[u8]) -> Result<Reading, ReadError> {
    read_against(src, hint, &ShapeSet::new(), SwitchSigns::default(), Some((input, TieOver::Whole)))
}

/// Reads `src` as [`read`] does with its token reading parsed against the
/// declarations in `shapes`: a named atom `\{name}` naming a declared shape,
/// kind or sub-pattern parses as a token pattern, and one naming nothing
/// declared or shipped is refused by the token grammar. The command's
/// `switches` count in the signs step beside the pattern's own signs. An even
/// count of signs is settled over the input given, read as its [`TieOver`]
/// says. Against a raw set ([`ShapeSet::raw`]) every string is a byte search,
/// whatever the hint.
pub fn read_against(
    src: &str,
    hint: Option<Grammar>,
    shapes: &ShapeSet,
    switches: SwitchSigns,
    input: Option<(&[u8], TieOver)>,
) -> Result<Reading, ReadError> {
    let hint = if shapes.is_raw() { Some(Grammar::Bytes) } else { hint };
    if let Some(grammar) = hint {
        let parsed = match grammar {
            Grammar::Tokens => parse_tokens(src, shapes).map(|(pattern, _bare_words)| pattern),
            Grammar::Bytes => crate::parser::parse_bytes(src),
        };
        return match parsed {
            Ok(pattern) => Ok(Reading { grammar, pattern, why: Why::Hint, close: false, other_refused: None }),
            Err(why) => Err(ReadError::Hinted(grammar, why)),
        };
    }
    if let Some((source, group)) = sigil_source(src) {
        return match crate::parser::parse_bytes(&source) {
            Ok(pattern) => Ok(Reading { grammar: Grammar::Bytes, pattern, why: Why::Sigil, close: false, other_refused: None }),
            Err(why) => Err(ReadError::Hinted(Grammar::Bytes, at_sigil_inside(why, &group))),
        };
    }
    let (as_tokens, bare_words, as_bytes) = match (parse_tokens(src, shapes), crate::parser::parse_bytes(src)) {
        (Ok((tokens, bare_words)), Ok(bytes)) => (tokens, bare_words, bytes),
        (Ok((tokens, _bare_words)), Err(refused)) => {
            return Ok(Reading {
                grammar: Grammar::Tokens,
                pattern: tokens,
                why: Why::OnlyOneParses,
                close: false,
                other_refused: Some(refused),
            });
        }
        (Err(refused), Ok(bytes)) => {
            let of_bytes = byte_signs(src) + word_sign(src, unquoted_words(src));
            if token_signs(src) + switches.tokens > of_bytes + switches.bytes {
                return Err(ReadError::Signed(Grammar::Tokens, refused));
            }
            return Ok(Reading {
                grammar: Grammar::Bytes,
                pattern: bytes,
                why: Why::OnlyOneParses,
                close: false,
                other_refused: Some(refused),
            });
        }
        (Err(tokens), Err(bytes)) => {
            let (of_tokens, of_bytes) = (token_signs(src) + switches.tokens, byte_signs(src) + switches.bytes);
            return Err(match of_tokens.cmp(&of_bytes) {
                std::cmp::Ordering::Greater => ReadError::Signed(Grammar::Tokens, tokens),
                std::cmp::Ordering::Less => ReadError::Signed(Grammar::Bytes, bytes),
                std::cmp::Ordering::Equal => ReadError::Neither { tokens, bytes },
            });
        }
    };
    let take = |grammar: Grammar, why: Why, close: bool| {
        let pattern = match grammar {
            Grammar::Tokens => as_tokens.clone(),
            Grammar::Bytes => as_bytes.clone(),
        };
        Reading { grammar, pattern, why, close, other_refused: None }
    };
    if bare_word(src) {
        let word = Pattern::Atom(crate::ast::Atom::literal(src));
        return Ok(Reading { grammar: Grammar::Tokens, pattern: word, why: Why::BareWord, close: false, other_refused: None });
    }
    let tokens = token_signs(src) + switches.tokens;
    let bytes = byte_signs(src) + word_sign(src, bare_words) + switches.bytes;
    if tokens > bytes {
        return Ok(take(Grammar::Tokens, Why::Signs { tokens, bytes }, false));
    }
    if bytes > tokens {
        return Ok(take(Grammar::Bytes, Why::Signs { tokens, bytes }, false));
    }
    if as_tokens.max_tokens() == Some(0) {
        return Ok(take(Grammar::Bytes, Why::NoToken, false));
    }
    if let Some((input, over)) = input
        && let Some((grammar, why)) = settle(&as_tokens, &as_bytes, input, over)
    {
        return Ok(take(grammar, why, why != Why::SameSpans));
    }
    Ok(take(Grammar::Tokens, Why::Even, true))
}

/// What `input` says of a tie, read as `over` says: the same spans need no
/// choice, and one reading empty where the other finds takes the one that
/// finds; both finding different spans settles nothing.
fn settle(as_tokens: &Pattern, as_bytes: &Pattern, input: &[u8], over: TieOver) -> Option<(Grammar, Why)> {
    match over {
        TieOver::Whole => verdict(&crate::engine::scan(as_tokens, input), &crate::engine::scan(as_bytes, input)),
        TieOver::Pieces(size) => {
            for piece in pieces(input, size) {
                let by_tokens = crate::engine::scan(as_tokens, piece);
                let by_bytes = crate::engine::scan(as_bytes, piece);
                if by_tokens != by_bytes {
                    return verdict(&by_tokens, &by_bytes);
                }
            }
            Some((Grammar::Tokens, Why::SameSpans))
        }
    }
}

/// The verdict of one reading's spans against the other's.
fn verdict(by_tokens: &[Span], by_bytes: &[Span]) -> Option<(Grammar, Why)> {
    if by_tokens == by_bytes {
        return Some((Grammar::Tokens, Why::SameSpans));
    }
    if by_tokens.is_empty() {
        return Some((Grammar::Bytes, Why::OnlyOneFinds));
    }
    if by_bytes.is_empty() {
        return Some((Grammar::Tokens, Why::OnlyOneFinds));
    }
    None
}

/// `input` in pieces, each ending at the first line end at or past `size`
/// bytes, or at the input's end.
fn pieces(input: &[u8], size: usize) -> impl Iterator<Item = &[u8]> {
    let mut rest = input;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let cut = match rest.get(size..).and_then(|after| after.iter().position(|&b| b == b'\n')) {
            Some(at) => size + at + 1,
            None => rest.len(),
        };
        let (piece, after) = rest.split_at(cut);
        rest = after;
        Some(piece)
    })
}

/// The inside and the flags of `src` where it is a byte sigil: a slash, a
/// non-empty inside holding no unescaped slash, the slash that closes it, and
/// after that only raw-search flags, `a`, `i`, `m`, `s`, `x` or `U`, or none.
fn sigil(src: &str) -> Option<(&str, &str)> {
    let rest = src.strip_prefix('/')?;
    let bytes = rest.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i] != b'/' {
        i += if bytes[i] == b'\\' { 2 } else { 1 };
    }
    if i == 0 || i >= bytes.len() {
        return None;
    }
    let (inside, flags) = (&rest[..i], &rest[i + 1..]);
    flags.bytes().all(|b| b"aimsxU".contains(&b)).then_some((inside, flags))
}

/// Where `src` is a byte sigil, the raw search it reads as, its inside after
/// its flags as an inline group, and that group's flags. The flags are a set,
/// written in the order the raw search reads them: `a` narrows `i`, so it
/// comes after it.
pub fn sigil_source(src: &str) -> Option<(String, String)> {
    let (inside, flags) = sigil(src)?;
    let group: String = "imsxUa".chars().filter(|c| flags.contains(*c)).collect();
    let source = if group.is_empty() { inside.to_string() } else { format!("(?{group}){inside}") };
    Some((source, group))
}

/// `why`, a refusal of a sigil's inside read with the flags `group` before it
/// as an inline group, placed at the byte of the whole string it names.
fn at_sigil_inside(why: ParseError, group: &str) -> ParseError {
    let written = if group.is_empty() { 0 } else { group.len() + 3 };
    ParseError { pos: why.pos.saturating_sub(written) + 1, msg: why.msg }
}

/// `src` parsed as a token pattern against `shapes`, as
/// [`crate::parser::parse`] parses one against an empty set, and how many
/// words it has without quotes.
fn parse_tokens(src: &str, shapes: &ShapeSet) -> Result<(Pattern, usize), ParseError> {
    let (rest, _) = crate::parser::split_empty_loop(src)?;
    crate::parser::parse_with_bare_words(rest, shapes)
}

/// Letters, digits and underscores, not starting with a digit.
fn bare_word(src: &str) -> bool {
    let mut bytes = src.bytes();
    match bytes.next() {
        Some(first) if first.is_ascii_alphabetic() || first == b'_' => bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_'),
        _ => false,
    }
}

/// Whether a pattern's bytes have one kind of sign.
type Sign = fn(&[u8]) -> bool;

/// The signs that make a string a token pattern whatever else both grammars
/// read in it: a name that only a token pattern has, and a kind with a condition
/// or with a name for its text.
const ONLY_TOKENS: [Sign; 4] = [lens_or_anchor, named_atom, kind_predicate, bound_kind];

/// The other signs of a token pattern.
const OF_TOKENS: [Sign; 12] = [
    kind_atom,
    reference,
    quoted_literal,
    token_set,
    fuzzy_literal,
    condition_around,
    run_alternation,
    backtick_bytes,
    balanced_group,
    orbit_group,
    two_atoms,
    anchor_inside,
];

/// The signs of a byte search to which a token pattern gives no meaning.
const ONLY_BYTES: [Sign; 5] = [word_boundary, inline_flags, named_group, escape, json_key];

/// The signs of a byte search that a token pattern has a use for too.
const OF_BYTES: [Sign; 7] = [bracket_class, character_class, anchor, dot_run, quantified_letter, quantified_space, tight_bar];

/// How many of the kinds of sign `signs` checks for are in `s`.
fn count(signs: &[Sign], s: &[u8]) -> usize {
    signs.iter().filter(|sign| sign(s)).count()
}

/// The count of the kinds of sign of a token pattern.
fn token_signs(src: &str) -> usize {
    count(&ONLY_TOKENS, src.as_bytes()) + count(&OF_TOKENS, src.as_bytes())
}

/// The count of the kinds of sign of a byte search, read with the parts of a
/// token pattern that hold text blanked. The signs both grammars have a use for
/// count only where none of [`ONLY_TOKENS`] is there.
fn byte_signs(src: &str) -> usize {
    let s = blank_texts(src.as_bytes());
    count(&ONLY_BYTES, &s) + if count(&ONLY_TOKENS, src.as_bytes()) == 0 { count(&OF_BYTES, &s) } else { 0 }
}

/// One sign of a byte search where `src` has `bare_words` words without quotes,
/// as `disk full` or `10.0.0.7`. No sign where the rest is written as a token
/// pattern: one of [`ONLY_TOKENS`], an atom of both grammars on its own, as in
/// `user \W`, or a bar with a space on each side, as in `ERROR | WARN`.
fn word_sign(src: &str, bare_words: usize) -> usize {
    let s = src.as_bytes();
    usize::from(bare_words > 0 && count(&ONLY_TOKENS, s) == 0 && !shared_atom_alone(s) && !contains(s, b" | "))
}

/// The words without quotes of a string that the token grammar refuses, as
/// `import` in `@import "x.css"`: each run of two or more letters, digits or
/// underscores. [`parse_tokens`] counts those of a string it reads.
fn unquoted_words(src: &str) -> usize {
    let mut s = blank_byte_atoms(src.as_bytes());
    for text in quoted_texts(&s) {
        s[text].fill(BLANK);
    }
    s.split(|b| !b.is_ascii_alphanumeric() && *b != b'_').filter(|word| word.len() > 1).count()
}

/// `\W`, `\D`, `\%` or `\$`, which both grammars read, on its own: after a
/// space or at the start, and before a space, a quantifier, a condition, a name
/// or the end.
fn shared_atom_alone(s: &[u8]) -> bool {
    (0..s.len()).any(|i| {
        s[i] == b'\\'
            && starts_unit(s, i)
            && b"WD%$".contains(&at(s, i + 1))
            && matches!(at(s, i + 2), 0 | b' ' | b'+' | b'*' | b'?' | b'{' | b':')
    })
}

/// The byte that fills a blanked part of a pattern, which is no sign.
const BLANK: u8 = 0;

/// `s` with the parts of a token pattern that hold text blanked: each byte
/// pattern ([`blank_byte_atoms`]), each set of tokens, and each quoted text of
/// signs alone, as `"["`.
fn blank_texts(s: &[u8]) -> Vec<u8> {
    let mut out = blank_byte_atoms(s);
    let of_signs = |text: &Range<usize>| s[text.clone()].iter().all(|b| *b == b' ' || (b.is_ascii_punctuation() && *b != b'\\'));
    for part in token_sets(s).into_iter().chain(quoted_texts(s).into_iter().filter(of_signs)) {
        out[part].fill(BLANK);
    }
    out
}

/// `s` with each byte pattern that is an atom of a token pattern blanked: a
/// backtick pair and what is between, and a `\{bytes:...}` atom to the brace
/// that closes it, an escaped brace inside counted as no brace.
fn blank_byte_atoms(s: &[u8]) -> Vec<u8> {
    const OPEN: &[u8] = b"\\{bytes:";
    let mut out = s.to_vec();
    let ticks: Vec<usize> = s.iter().enumerate().filter(|(_, b)| **b == b'`').map(|(i, _)| i).collect();
    let (pairs, _unpaired) = ticks.as_chunks::<2>();
    for [open, close] in pairs {
        out[*open..=*close].fill(BLANK);
    }
    let mut from = 0;
    while let Some(found) = s[from..].windows(OPEN.len()).position(|w| w == OPEN) {
        let start = from + found;
        let (mut depth, mut i) = (1usize, start + OPEN.len());
        while i < s.len() && depth > 0 {
            match s[i] {
                b'\\' => i += 2,
                b'{' => {
                    depth += 1;
                    i += 1;
                }
                b'}' => {
                    depth -= 1;
                    i += 1;
                }
                _ => i += 1,
            }
        }
        let end = i.min(s.len());
        out[start..end].fill(BLANK);
        from = end;
    }
    out
}

fn at(s: &[u8], i: usize) -> u8 {
    match s.get(i) {
        Some(&b) => b,
        None => 0,
    }
}

fn starts_unit(s: &[u8], i: usize) -> bool {
    i == 0 || s[i - 1].is_ascii_whitespace()
}

/// Whether an atom of a token pattern can begin at `i`.
fn opens(s: &[u8], i: usize) -> bool {
    starts_unit(s, i) || matches!(s[i - 1], b'(' | b'^' | b'|')
}

/// Whether an atom of a token pattern can end before `i`.
fn closes(s: &[u8], i: usize) -> bool {
    s.get(i).is_none_or(|&b| b.is_ascii_whitespace() || b == b')')
}

/// Whether the backslash or bracket at `i` has no backslash before it.
fn unescaped(s: &[u8], i: usize) -> bool {
    i == 0 || s[i - 1] != b'\\'
}

/// How many lowercase letters, digits and underscores `s` has from `from` on.
fn name_len(s: &[u8], from: usize) -> usize {
    s[from.min(s.len())..].iter().take_while(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || **b == b'_').count()
}

/// Where the first `b` at or after `from` is.
fn next(s: &[u8], from: usize, b: u8) -> Option<usize> {
    s.get(from..)?.iter().position(|&other| other == b).map(|k| from + k)
}

/// Where the spaces that start at `from` end.
fn past_spaces(s: &[u8], from: usize) -> usize {
    from + s[from.min(s.len())..].iter().take_while(|b| b.is_ascii_whitespace()).count()
}

fn contains(s: &[u8], needle: &[u8]) -> bool {
    s.windows(needle.len()).any(|w| w == needle)
}

/// `\N`, `\E`, `\U` or `\I` not followed by a letter.
fn kind_atom(s: &[u8]) -> bool {
    (0..s.len()).any(|i| s[i] == b'\\' && b"NEUI".contains(&at(s, i + 1)) && !at(s, i + 2).is_ascii_alphabetic())
}

/// A condition in braces after a kind, as `\N{mag>6}` or `\R{>1s}`; digits in
/// the braces, as in `\W{3}`, are a count in both grammars.
fn kind_predicate(s: &[u8]) -> bool {
    (0..s.len()).any(|i| {
        s[i] == b'\\' && at(s, i + 1).is_ascii_uppercase() && at(s, i + 2) == b'{' && matches!(at(s, i + 3), b'a'..=b'z' | b'<' | b'>' | b'=' | b'!')
    })
}

/// A name for the text of a kind, as `\W:who` or `\$:amount`.
fn bound_kind(s: &[u8]) -> bool {
    (0..s.len()).any(|i| {
        s[i] == b'\\'
            && unescaped(s, i)
            && (at(s, i + 1).is_ascii_uppercase() || matches!(at(s, i + 1), b'%' | b'$'))
            && at(s, i + 2) == b':'
            && at(s, i + 3).is_ascii_lowercase()
    })
}

/// The text saved under a name, as `=who`, in a string with something that can
/// save one: a kind, a quoted text, a byte pattern or a name. In a string
/// without any, as in `x =y`, it is text.
fn reference(s: &[u8]) -> bool {
    let can_save = s.iter().any(|b| matches!(b, b'\\' | b'"' | b'`'))
        || s.windows(2).any(|two| two[0] == b':' && two[1].is_ascii_lowercase());
    can_save && (0..s.len()).any(|i| s[i] == b'=' && opens(s, i) && at(s, i + 1).is_ascii_lowercase())
}

/// The inside of each quoted text that is an atom of its own, `"text"`, or a
/// template, `#"W(N)"`.
fn quoted_texts(s: &[u8]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut i = 0;
    while let Some(open) = next(s, i, b'"') {
        let begins = opens(s, open) || (s[open - 1] == b'#' && opens(s, open - 1));
        match next(s, open + 1, b'"') {
            Some(close) if begins && close > open + 1 && (closes(s, close + 1) || s[close + 1] == b'~') => {
                found.push(open + 1..close);
                i = close + 1;
            }
            _ => i = open + 1,
        }
    }
    found
}

/// A quoted text with no class, repetition or bracket of a byte search in it:
/// `"\w+"` is a byte search for a word in quotes.
fn quoted_literal(s: &[u8]) -> bool {
    quoted_texts(s).into_iter().any(|text| {
        let text = &s[text];
        !bracket_class(text)
            && !text.windows(2).any(|two| match two {
                [b'\\', letter] => letter.is_ascii_alphabetic(),
                [b'.' | b']' | b')', b'*' | b'+'] => true,
                _ => false,
            })
    })
}

/// The name of a lens or an anchor, as `@call` or `@echo>2`, or a field, `@2`
/// before an atom. A misspelled name counts where the sign after it is one that
/// only a token pattern writes there, as in `@shpe:rare`; any other name, as
/// `@param` or `@media`, is text.
fn lens_or_anchor(s: &[u8]) -> bool {
    (0..s.len()).any(|i| {
        if s[i] != b'@' || !opens(s, i) {
            return false;
        }
        let digits = s[i + 1..].iter().take_while(|b| b.is_ascii_digit()).count();
        if digits > 0 && at(s, i + 1 + digits).is_ascii_whitespace() {
            return true;
        }
        let end = i + 1 + name_len(s, i + 1);
        let (name, after) = (&s[i + 1..end], at(s, end));
        if LENS_NAMES.iter().any(|known| known.as_bytes() == name) {
            return closes(s, end) || b":<>=({|".contains(&after);
        }
        b":<>({".contains(&after) && LENS_NAMES.iter().any(|known| one_slip(name, known.as_bytes()))
    })
}

/// A named atom, as `\{qty}` or `\{bytes:...}`, or one with its condition
/// inside the same braces, the mistyped `\{qty>1min}`.
fn named_atom(s: &[u8]) -> bool {
    (0..s.len()).any(|i| {
        if s[i] != b'\\' || at(s, i + 1) != b'{' || !unescaped(s, i) {
            return false;
        }
        let end = i + 2 + name_len(s, i + 2);
        match at(s, end) {
            _ if end == i + 2 => false,
            b'}' => true,
            b':' => &s[i + 2..end] == b"bytes",
            b'<' | b'>' | b'=' | b'!' | b',' | b'{' => next(s, end, b'}').is_some_and(|close| !s[end..close].contains(&b'\\')),
            _ => false,
        }
    })
}

/// A fuzzy literal, as `"vector"~1`.
fn fuzzy_literal(s: &[u8]) -> bool {
    (0..s.len()).any(|i| s[i] == b'"' && at(s, i + 1) == b'~' && at(s, i + 2).is_ascii_digit())
}

/// A condition on the text around: `!~`, or one of `~(`, `~<(`, `~#(`, `~"` and
/// `~within{` as an atom of its own.
fn condition_around(s: &[u8]) -> bool {
    const FORMS: [&[u8]; 5] = [b"~(", b"~<(", b"~#(", b"~\"", b"~within{"];
    contains(s, b"!~") || (0..s.len()).any(|i| opens(s, i) && FORMS.iter().any(|form| s[i..].starts_with(form)))
}

/// A set of tokens, as `["ERROR" "WARN"]` or `[\W && \h]`.
fn token_set(s: &[u8]) -> bool {
    !token_sets(s).is_empty()
}

/// Each set of tokens in `s`, its brackets included.
fn token_sets(s: &[u8]) -> Vec<Range<usize>> {
    (0..s.len()).filter(|&i| s[i] == b'[' && unescaped(s, i)).filter_map(|i| token_set_end(s, i).map(|end| i..end)).collect()
}

/// Where the set of tokens whose `[` is at `open` ends, past its `]`: atoms with
/// spaces between them, of which one is a quoted text or two have `&&` or `--`
/// between them. `None` for a class of characters, as `["']` and `["a-z]`.
fn token_set_end(s: &[u8], open: usize) -> Option<usize> {
    let mut i = past_spaces(s, open + 1 + usize::from(at(s, open + 1) == b'^'));
    let mut of_tokens = false;
    loop {
        let end = match (at(s, i), at(s, i + 1)) {
            (b'"', _) => {
                let close = next(s, i + 1, b'"')?;
                let text = &s[i + 1..close];
                let range = text.windows(3).any(|three| matches!(three, b"a-z" | b"A-Z" | b"0-9"));
                if text.is_empty() || range || text.iter().any(|b| matches!(b, b']' | b'\\')) {
                    return None;
                }
                of_tokens = true;
                close + 1
            }
            (b'`', _) => next(s, i + 1, b'`')? + 1,
            (b'\\', b'{') => next(s, i, b'}')? + 1,
            (b'\\', c) if c.is_ascii_alphabetic() || matches!(c, b'%' | b'$') => {
                if at(s, i + 2) == b'{' { next(s, i, b'}')? + 1 } else { i + 2 }
            }
            _ => return None,
        };
        i = past_spaces(s, end);
        if at(s, i) == b']' {
            return of_tokens.then_some(i + 1);
        }
        if i == end {
            return None;
        }
        if s[i.min(s.len())..].starts_with(b"&& ") || s[i.min(s.len())..].starts_with(b"-- ") {
            of_tokens = true;
            i = past_spaces(s, i + 2);
        }
    }
}

/// An alternation of runs, ` || `.
fn run_alternation(s: &[u8]) -> bool {
    contains(s, b" || ")
}

/// A byte pattern held in backticks.
fn backtick_bytes(s: &[u8]) -> bool {
    match s.iter().position(|&b| b == b'`') {
        Some(open) => s[open + 1..].iter().position(|&b| b == b'`').is_some_and(|close| close > 0),
        None => false,
    }
}

/// A balanced group, `\B(...)`.
fn balanced_group(s: &[u8]) -> bool {
    contains(s, b"\\B(")
}

/// An orbit group, `(?orbit:`.
fn orbit_group(s: &[u8]) -> bool {
    contains(s, b"(?orbit:")
}

/// Two atoms with a space between them, one of them a kind, as `\W \N` or
/// `\W \d`. Two classes of characters, as `\d+ \w+` and `\S+ \S+`, are a byte
/// search more often.
fn two_atoms(s: &[u8]) -> bool {
    let kind = |c: u8| c.is_ascii_uppercase() && c != b'S';
    (0..s.len()).any(|i| {
        if s[i] != b'\\' || !at(s, i + 1).is_ascii_alphabetic() {
            return false;
        }
        let end = i + 2 + usize::from(matches!(at(s, i + 2), b'+' | b'*' | b'?'));
        let spaces = s[end.min(s.len())..].iter().take_while(|b| b.is_ascii_whitespace()).count();
        let after = at(s, end + spaces + 1);
        spaces > 0 && at(s, end + spaces) == b'\\' && after.is_ascii_alphabetic() && (kind(s[i + 1]) || kind(after))
    })
}

/// `^` after another atom or `$` before one, as an atom of its own: neither can
/// match there in a byte search.
fn anchor_inside(s: &[u8]) -> bool {
    (0..s.len()).any(|i| {
        let alone = (starts_unit(s, i) || s[i - 1] == b'(') && closes(s, i + 1);
        alone
            && match s[i] {
                b'^' => s[..i].iter().any(|b| !matches!(b, b' ' | b'(')),
                b'$' => s[i + 1..].iter().any(|b| !matches!(b, b' ' | b')')),
                _ => false,
            }
    })
}

/// A bracket class with something inside it.
fn bracket_class(s: &[u8]) -> bool {
    (0..s.len()).any(|i| s[i] == b'[' && unescaped(s, i) && next(s, i + 1, b']').is_some_and(|close| close > i + 1))
}

/// A word boundary, `\b`.
fn word_boundary(s: &[u8]) -> bool {
    contains(s, b"\\b")
}

/// A class of characters: `\d`, `\s`, `\w` or `\u`, or an `\S` with a quantifier
/// or a neighbor, as in `\S+` and `:\S`. An `\S` alone is a quoted string in a
/// token pattern.
fn character_class(s: &[u8]) -> bool {
    (0..s.len()).any(|i| {
        s[i] == b'\\'
            && unescaped(s, i)
            && match at(s, i + 1) {
                b'd' | b's' | b'w' | b'u' => true,
                b'S' => !(opens(s, i) && closes(s, i + 2)),
                _ => false,
            }
    })
}

/// `^` at the start or `$` at the end, with no space between it and the rest.
fn anchor(s: &[u8]) -> bool {
    (s.first() == Some(&b'^') && at(s, 1) != b' ') || (s.last() == Some(&b'$') && !s.ends_with(b" $"))
}

/// `.*` or `.+`.
fn dot_run(s: &[u8]) -> bool {
    contains(s, b".*") || contains(s, b".+")
}

/// A quantifier after an unescaped letter or digit, as `a+`.
fn quantified_letter(s: &[u8]) -> bool {
    (1..s.len()).any(|i| matches!(s[i], b'*' | b'+' | b'?') && s[i - 1].is_ascii_alphanumeric() && (i < 2 || s[i - 2] != b'\\'))
}

/// A quantifier after a space and at the text it goes with, as in `^ +x` and
/// `[a-z] {4}`; with a space on each side, as in `a + b`, it is text.
fn quantified_space(s: &[u8]) -> bool {
    (1..s.len()).any(|i| {
        s[i - 1] == b' '
            && match s[i] {
                b'*' | b'+' | b'?' => at(s, i + 1) != b' ',
                b'{' => at(s, i + 1).is_ascii_digit(),
                _ => false,
            }
    })
}

/// An inline flag group, as `(?i)` or `(?s:`.
fn inline_flags(s: &[u8]) -> bool {
    (0..s.len()).any(|i| {
        if s[i] != b'(' || at(s, i + 1) != b'?' {
            return false;
        }
        let flags = s[i + 2..].iter().take_while(|b| b"imsxuU-".contains(b)).count();
        flags > 0 && matches!(at(s, i + 2 + flags), b':' | b')')
    })
}

/// A named group, `(?<` or `(?P<`.
fn named_group(s: &[u8]) -> bool {
    contains(s, b"(?<") || contains(s, b"(?P<")
}

/// An escape for a byte or a property: `\x`, `\p`, `\t`, `\n`, `\r`, `\f` or `\v`.
fn escape(s: &[u8]) -> bool {
    (0..s.len()).any(|i| s[i] == b'\\' && unescaped(s, i) && b"xptnrfv".contains(&at(s, i + 1)))
}

/// A quoted key, a colon and the start of its value, as `"active": true` and
/// `"id":\d+`. In a token pattern the name of a saved text comes after the
/// colon, as in `"WARN":first`.
fn json_key(s: &[u8]) -> bool {
    let mut from = 0;
    while let Some(open) = next(s, from, b'"') {
        let Some(close) = next(s, open + 1, b'"') else {
            return false;
        };
        let colon = past_spaces(s, close + 1);
        if close > open + 1 && at(s, colon) == b':' && starts_a_value(&s[colon + 1..]) {
            return true;
        }
        from = open + 1;
    }
    false
}

/// Whether `s`, the text after a key's colon, is a space, the end, or the start
/// of a text, a list, an object, a number, a class, `true`, `false` or `null`.
fn starts_a_value(s: &[u8]) -> bool {
    let is_word = |word: &[u8]| s.starts_with(word) && !matches!(at(s, word.len()), b'_' | b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z');
    match s.first() {
        None | Some(b' ' | b'\t' | b'"' | b'[' | b'{' | b'\\' | b'-' | b'0'..=b'9') => true,
        Some(_) => is_word(b"true") || is_word(b"false") || is_word(b"null"),
    }
}

/// A `|` with a text at both sides: no space, other `|` or blanked part.
fn tight_bar(s: &[u8]) -> bool {
    let apart = |b: u8| matches!(b, b' ' | b'|' | BLANK);
    (1..s.len()).any(|i| s[i] == b'|' && !apart(s[i - 1]) && !apart(at(s, i + 1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_as(src: &str) -> Reading {
        match read(src, None) {
            Ok(reading) => reading,
            Err(why) => panic!("{src:?} has no reading: {why:?}"),
        }
    }

    #[test]
    fn a_hint_names_the_grammar_whatever_the_signs_say() {
        let reading = read("\\W:who", Some(Grammar::Bytes)).expect("the byte grammar parses it");
        assert_eq!((reading.grammar, reading.why), (Grammar::Bytes, Why::Hint));
        let reading = read("[a-z]+", Some(Grammar::Tokens));
        assert!(matches!(reading, Ok(Reading { grammar: Grammar::Tokens, .. }) | Err(ReadError::Hinted(Grammar::Tokens, _))));
    }

    #[test]
    fn a_bare_word_is_a_token() {
        for word in ["error", "foo", "a", "abc_1"] {
            let reading = read_as(word);
            assert_eq!((reading.grammar, reading.why), (Grammar::Tokens, Why::BareWord), "{word}");
            assert!(
                matches!(&reading.pattern, Pattern::Atom(crate::ast::Atom::Literal(text, _)) if text == word),
                "{word} reads as the token equal to it, not {:?}",
                reading.pattern
            );
            assert_eq!(source_of(word, &reading), format!("\"{word}\""));
        }
        let finds = |src: &str, text: &[u8]| match read(src, None) {
            Ok(reading) => !crate::engine::scan(&reading.pattern, text).is_empty(),
            Err(why) => panic!("{src}: {why:?}"),
        };
        assert!(finds("alpha", b"beta alpha gamma"), "a bare word finds its token");
        assert!(!finds("alpha", b"alphabet"), "and not a longer token that holds it");
    }

    #[test]
    fn text_with_a_word_is_a_byte_search_with_no_input_read() {
        for src in [
            "disk full", "connection refused", "user-agent", "10.0.0.7", "os.environ", "1.5", "404", "caf\u{e9}", "(abc)+",
            "GET \\S+ 404", "100\\%", "costs \\$5", "paid \\$",
        ] {
            let reading = read_as(src);
            assert_eq!((reading.grammar, reading.close), (Grammar::Bytes, false), "{src} by {:?}", reading.why);
        }
    }

    #[test]
    fn a_word_beside_a_token_atom_is_part_of_a_token_pattern() {
        for src in [
            "order \\N", "took \\R", "from \\I", "user \\W logged in", "load \\%", "paid \\$ today", "commit \\D",
            "\"user\" name", "ERROR | WARN",
        ] {
            assert_eq!(read_as(src).grammar, Grammar::Tokens, "{src}");
        }
        let over = |src: &str, input: &[u8]| read_over(src, None, input).expect("both grammars parse it").grammar;
        assert_eq!(over("user \\W logged in", b"user anna logged in"), Grammar::Tokens);
        assert_eq!(over("user \\W logged in", b"user ! logged in"), Grammar::Bytes);
    }

    #[test]
    fn a_pattern_without_a_token_is_a_byte_search() {
        for src in ["", "  ", "()", "|", ".{0}"] {
            let reading = read_as(src);
            assert_eq!((reading.grammar, reading.why, reading.close), (Grammar::Bytes, Why::NoToken, false), "{src:?}");
            assert_eq!(reading.reason(src, None), "a TREX pattern without a token finds nothing");
        }
        assert_eq!(read_as(".?").why, Why::Even, "a pattern that can take a token is a tie");
    }

    #[test]
    fn a_reading_runs_as_its_grammar_s_own_text() {
        for (src, runs) in [("/ab/i", "(?i)ab"), ("\\W \\N", "\\W \\N"), ("[a-z]+x", "[a-z]+x")] {
            match read(src, None) {
                Ok(reading) => assert_eq!(source_of(src, &reading), runs, "{src}"),
                Err(why) => panic!("{src}: {why:?}"),
            }
        }
    }

    #[test]
    fn the_signs_take_the_side_with_more() {
        for src in ["\\W \\N", "\"by\" \\W:who", "@super .", "\\W:x =x", "`\\p{L}+`", "\\W || \\W \\W"] {
            assert_eq!(read_as(src).grammar, Grammar::Tokens, "{src}");
        }
        for src in ["[a-z]+x", "\\bfoo\\b", "foo.*bar", "(?i)error", "^abc$", "\\d+"] {
            assert_eq!(read_as(src).grammar, Grammar::Bytes, "{src}");
        }
    }

    #[test]
    fn signs_inside_a_byte_atom_belong_to_the_token_pattern() {
        assert_eq!(byte_signs("`[a-z]+\\d`"), 0);
        assert_eq!(byte_signs("[a-z]+\\d"), 2);
        assert_eq!(byte_signs("\\{bytes:\\d{2}|[a-z]+} \\W"), 0);
        // Beside a name that only a token pattern has, `x+` is no sign and
        // `\b` is one.
        assert_eq!(byte_signs("\\{bytes:\\d{2}} x+"), 0);
        assert_eq!(byte_signs("\\{bytes:\\d{2}} \\bx+"), 1);
    }

    /// Searches that a developer types, each a regular expression: the text of
    /// a file as it is, and the signs of a regular expression.
    const BYTE_SEARCHES: &str = r##"
@staticmethod
@param
@param \w+
@app\.route
@app.route("/x")
@media print
@media .*
@Override
@example.com
@import "x.css"
@click="save"
@types/node
@return
@(Test|Before)
"name": "trex"
"version": "\d+
"status":200
"active":true
"active": true
name="x"
href="[^"]*"
"(\w+)": "(\w+)"
"id": \d+
"[^"]*"
'[^']*'
^#
^\s*#
^import
^from \w+ import
^\[.*\]$
^\d{4}-\d\d
^ +\S
^ *-
^  \w
^    return
\$\d+
\$HOME
\$\{HOME\}
foo\(\)
foo\(.*\)
fetch\(.*?\)
\.rs$
\.(js|ts)$
[A-Z]{3}
[0-9a-f]{8}
["']
[^"]*
[\w.]+@[\w.]+
\S+@\S+
https?://\S+
\S+ \S+
[a-z ]+
[A-Z ]{4,}
\bfoo\b
\b\d+ \w+\b
foo|bar
(foo|bar)baz
a != b
std::fmt
Vec<u8>
&str
#\[derive
#include <
x = 5
x=5
=x
x =y
timeout =high
key: value
2026-03-02
09:14:02
GET /index.html
50%
node.js
foo .* bar
error .* timeout
--help
\d+ms
\d+ \w+
\w+ \w+
\w+:\w+
\s+$
^\s*$
.*error.*
(?i)error
foo\tbar
\t
\x00
[[:alpha:]]+
\p{L}+
version = "([^"]+)"
version = ".*"
"GET .* HTTP/1.1" 5\d\d
"\w+" "\w+"
\{user\}
\{\{ user \}\}
\{\w+\}
\{"id": \d+\}
function \w+\(
def \w+\(self
class \w+:
end\. The
<div>
</div>
<a href=
&amp;
"##;

    /// Token patterns, each read as one.
    const TOKEN_PATTERNS: &str = r##"
\I
\S
\W \N
\R{>1s}
"on" .*? "off"
"on" .*? $ .
"[" .* "]"
["on" "off"]
["on" "off"] \W
[^"on" "off"]
[\W && \h]
[\W -- "x"]
^ \W
^ \W:level .*$
^ @shape:rare .*? $ .
^ @shape:rare \W .*? $ .
^ @kin:super("x y") .*? $ .
@shape:rare .*? $ .
@seam:byte [a-z]+
^@novel \d+$
@novel \I
@super:call \W
@order:desc
@list
@2 .
$ \W
"on":first .*? ^ (=kin:super first):next
^ \W:name "=" (.*? $ .):value
@ambiguous>0.4 .*? $ . (.*):rest
\{jwt} .*$
^ \{jwt}
\{jwt}{alg:none}
\{qty}{>1min}
\W:who =who
\W || \W \W
"a" | "b"
("a" | "b") \W
~<("on") \W
~<(("user" | "mail") "=") .
#"W(N,N)"
\W+ "=" .*
"user" \W+
\W{len>10}
"vector"~1
user \W logged in
order \N
"##;

    #[test]
    fn a_search_reads_as_the_grammar_it_is_written_in() {
        let mut wrong = Vec::new();
        for (list, grammar) in [(BYTE_SEARCHES, Grammar::Bytes), (TOKEN_PATTERNS, Grammar::Tokens)] {
            for src in list.lines().filter(|line| !line.is_empty()) {
                match read(src, None) {
                    Ok(reading) if reading.grammar == grammar => {}
                    Ok(reading) => wrong.push(format!("{src} is {:?} by {:?}", reading.grammar, reading.why)),
                    Err(why) => wrong.push(format!("{src} is refused: {why}")),
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn a_mistyped_token_pattern_is_refused_with_its_own_error() {
        for (src, says) in [
            ("\\{qty>1min}", "\\{qty}{>1min}"),
            ("^ \\{qty>1min} .*", "\\{qty}{>1min}"),
            ("\\{ticket}", "unknown name \\{ticket}"),
            ("\\{emial}", "did you mean \\{email}?"),
            ("@shpe:rare", "did you mean @shape?"),
            ("^ @shpe:rare .*? $ .", "did you mean @shape?"),
            ("@nestd>2", "did you mean @nested?"),
            ("\\W =who", "no text is saved as who"),
            ("\"user\" =who", "no text is saved as who"),
        ] {
            match read(src, None) {
                Err(ReadError::Signed(Grammar::Tokens, why)) => assert!(why.msg.contains(says), "{src}: {why}"),
                other => panic!("{src} gave {other:?}"),
            }
        }
    }

    #[test]
    fn each_collision_class_reads_as_the_rules_give() {
        let word = read_as("\\W");
        assert_eq!((word.grammar, word.why, word.close), (Grammar::Tokens, Why::Even, true));
        let in_spaces = read_over("\\W", None, b"   ").expect("both grammars parse it");
        assert_eq!((in_spaces.grammar, in_spaces.why), (Grammar::Bytes, Why::OnlyOneFinds));
        let in_a_word = read_over("\\W", None, b"word").expect("both grammars parse it");
        assert_eq!((in_a_word.grammar, in_a_word.why), (Grammar::Tokens, Why::OnlyOneFinds));
        let number = read_as("\\N");
        assert_eq!((number.grammar, number.why), (Grammar::Tokens, Why::OnlyOneParses));
        let digit = read_as("\\d");
        assert_eq!((digit.grammar, digit.why), (Grammar::Bytes, Why::Signs { tokens: 0, bytes: 1 }));
        let dot = read_as(".");
        assert_eq!((dot.grammar, dot.why, dot.close), (Grammar::Tokens, Why::Even, true));
        let one_letter = read_over(".", None, b"x").expect("both grammars parse it");
        assert_eq!((one_letter.grammar, one_letter.why, one_letter.close), (Grammar::Tokens, Why::SameSpans, false));
        let quoted = read_as("\"error\"");
        assert_eq!((quoted.grammar, quoted.why), (Grammar::Tokens, Why::Signs { tokens: 1, bytes: 0 }));
    }

    #[test]
    fn a_named_atom_reads_against_the_declarations_in_force() {
        // A named atom naming nothing declared is written as a token pattern,
        // so the token grammar's refusal is the error, and not a byte search
        // for the escaped brace and the letters after it.
        match read("\\{zork}", None) {
            Err(ReadError::Signed(Grammar::Tokens, why)) => assert!(why.msg.contains("unknown name \\{zork}"), "{why:?}"),
            other => panic!("an undeclared name gave {other:?}"),
        }
        // A string only the byte grammar parses, written with no sign of a
        // token pattern, is a byte search.
        let group = read_as("(?<w>\\w+)");
        assert_eq!((group.grammar, group.why), (Grammar::Bytes, Why::OnlyOneParses));
        assert!(group.other_refused.is_some());
        let mut shapes = ShapeSet::new();
        shapes.declare_let("zork = \\N \\W").expect("the declaration reads");
        let declared = read_against("\\{zork}", None, &shapes, SwitchSigns::default(), None).expect("both grammars parse it");
        assert_eq!((declared.grammar, declared.why), (Grammar::Tokens, Why::Signs { tokens: 1, bytes: 0 }));
        let raw = read_against("\\W \\W", None, &ShapeSet::raw(), SwitchSigns::default(), None).expect("the byte grammar parses it");
        assert_eq!((raw.grammar, raw.why), (Grammar::Bytes, Why::Hint));
    }

    #[test]
    fn a_commands_switch_signs_count_beside_the_patterns_own() {
        let shapes = ShapeSet::new();
        let read_with = |src: &str, tokens: usize, bytes: usize| match read_against(src, None, &shapes, SwitchSigns { tokens, bytes }, None) {
            Ok(reading) => (reading.grammar, reading.why),
            Err(why) => panic!("{src:?} has no reading: {why:?}"),
        };
        assert_eq!(read_with("a b", 1, 0), (Grammar::Tokens, Why::Signs { tokens: 1, bytes: 0 }));
        assert_eq!(read_with("a b", 0, 1), (Grammar::Bytes, Why::Signs { tokens: 0, bytes: 1 }));
        assert_eq!(read_with("[a-z]+\\d", 1, 0), (Grammar::Bytes, Why::Signs { tokens: 1, bytes: 2 }));
        assert_eq!(read_with("error", 0, 1), (Grammar::Tokens, Why::BareWord));
    }

    #[test]
    fn a_tie_read_in_pieces_is_decided_by_the_first_piece_where_the_readings_differ() {
        let shapes = ShapeSet::new();
        let over = |input: &[u8], tie: TieOver| match read_against("a b", None, &shapes, SwitchSigns::default(), Some((input, tie))) {
            Ok(reading) => (reading.grammar, reading.why),
            Err(why) => panic!("both grammars parse a b: {why:?}"),
        };
        let input = b"xa by\nx a  b y\n";
        assert_eq!(over(input, TieOver::Pieces(1)), (Grammar::Bytes, Why::OnlyOneFinds));
        assert_eq!(over(input, TieOver::Whole), (Grammar::Tokens, Why::Even));
        assert_eq!(over(b"zzz\nzzz\n", TieOver::Pieces(1)), (Grammar::Tokens, Why::SameSpans));
        let cut: Vec<&[u8]> = pieces(b"ab\ncd\nef", 1).collect();
        assert_eq!(cut, [&b"ab\n"[..], b"cd\n", b"ef"]);
    }

    fn spans_of(pattern: &Pattern, input: &[u8]) -> Vec<(u32, u32)> {
        crate::engine::scan(pattern, input).iter().map(|s| (s.start, s.end)).collect()
    }

    #[test]
    fn the_byte_sigil_reads_its_inside_as_a_byte_search() {
        let folded = read_as("/abc/i");
        assert_eq!((folded.grammar, folded.why, folded.close), (Grammar::Bytes, Why::Sigil, false));
        assert_eq!(spans_of(&folded.pattern, b"x ABC abc"), [(2, 5), (6, 9)]);
        let plain = read_as("/a.c/");
        assert_eq!((plain.grammar, plain.why), (Grammar::Bytes, Why::Sigil));
        let slashed = read_as("/a\\/b/");
        assert_eq!(spans_of(&slashed.pattern, b"a/b"), [(0, 3)]);
        for flags in ["i", "m", "s", "x", "U", "ia", "ai", "aimsxU"] {
            assert_eq!(read_as(&format!("/ab/{flags}")).why, Why::Sigil, "{flags}");
        }
        match read("/ab/a", None) {
            Err(ReadError::Hinted(Grammar::Bytes, why)) => assert!(why.msg.contains("(?ia)"), "{why:?}"),
            other => panic!("a without i is refused by the byte grammar, not {other:?}"),
        }
    }

    #[test]
    fn a_string_almost_in_the_sigils_form_reads_by_inference() {
        for src in ["/usr/local", "/foo/g", "/ab/u", "/usr/bin/", "//", "/", "/a", "/a/-m"] {
            assert_ne!(read_as(src).why, Why::Sigil, "{src}");
        }
    }

    #[test]
    fn a_hint_beside_a_sigil_shaped_string_reads_it_as_written() {
        let as_bytes = read("/abc/i", Some(Grammar::Bytes)).expect("the byte grammar parses it");
        assert_eq!(as_bytes.why, Why::Hint);
        assert_eq!(spans_of(&as_bytes.pattern, b"/abc/i ABC"), [(0, 6)]);
        let as_tokens = read("/abc/i", Some(Grammar::Tokens)).expect("the token grammar parses it");
        assert_eq!((as_tokens.grammar, as_tokens.why), (Grammar::Tokens, Why::Hint));
    }

    #[test]
    fn a_sigils_inside_the_byte_grammar_refuses_is_named_inside_the_sigil() {
        match read("/a[/i", None) {
            Err(ReadError::Hinted(Grammar::Bytes, why)) => assert!((1..=3).contains(&why.pos), "{why:?}"),
            other => panic!("expected the byte grammar's refusal, got {other:?}"),
        }
    }

    /// Pattern strings both grammars parse with different spans over real
    /// text, each with the reading the rules give it with no input.
    const PROBE: &str = include_str!("pattern_reading/probe_differ.tsv");

    /// The pattern a line of the table spells in hex, `-` for the empty one.
    fn from_hex(hex: &str) -> String {
        if hex == "-" {
            return String::new();
        }
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("two hex digits"))
            .collect();
        String::from_utf8(bytes).expect("a pattern is UTF-8")
    }

    /// The six fields of a line of the table.
    fn fields_of(line: &str) -> [&str; 6] {
        match line.split('\t').collect::<Vec<_>>()[..] {
            [source, meant, read, tokens, bytes, hex] => [source, meant, read, tokens, bytes, hex],
            _ => panic!("a line of six fields: {line:?}"),
        }
    }

    /// The table's word for the reading of `src`, which both grammars parse.
    fn reading_in_the_table(src: &str) -> &'static str {
        let reading = read_as(src);
        match (reading.grammar, reading.why) {
            (Grammar::Tokens, Why::Even) => "even",
            (Grammar::Tokens, Why::BareWord | Why::Signs { .. }) => "tokens",
            (Grammar::Bytes, Why::Signs { .. } | Why::NoToken) => "bytes",
            (grammar, why) => panic!("{src:?} read as {grammar:?} by {why:?}, where both grammars parse it"),
        }
    }

    #[test]
    fn every_pattern_the_two_grammars_read_apart_reads_as_the_rules_give() {
        let mut checked = 0;
        for line in PROBE.lines().filter(|line| !line.starts_with('#')) {
            let [source, meant, expected, tokens, bytes, hex] = fields_of(line);
            let src = from_hex(hex);
            let counts: (usize, usize) = (tokens.parse().expect("a count"), bytes.parse().expect("a count"));
            assert_eq!((token_signs(&src), byte_signs(&src)), counts, "{source} {meant} {src:?}");
            assert_eq!(reading_in_the_table(&src), expected, "{source} {meant} {src:?}");
            checked += 1;
        }
        assert_eq!(checked, 442);
    }

    /// Writes the table with the readings and counts of the rules as they are to
    /// the file that `TREX_READINGS_TABLE` names.
    #[test]
    #[ignore = "writes the table of readings anew"]
    fn write_the_table_of_readings() {
        let path = std::env::var("TREX_READINGS_TABLE").expect("TREX_READINGS_TABLE names the file to write");
        let mut table = String::new();
        for line in PROBE.lines() {
            if line.starts_with('#') {
                table.push_str(line);
            } else {
                let [source, meant, _read, _tokens, _bytes, hex] = fields_of(line);
                let src = from_hex(hex);
                table += &format!("{source}\t{meant}\t{}\t{}\t{}\t{hex}", reading_in_the_table(&src), token_signs(&src), byte_signs(&src));
            }
            table.push('\n');
        }
        std::fs::write(path, table).expect("the table is written");
    }

    #[test]
    fn one_mistake_is_one_error_in_both_grammars() {
        for src in ["(a", "((a)", "[a", "x\\", "a{2", "a{2,x}", "a{3,1}"] {
            let (tokens, bytes) = (crate::parser::parse(src).expect_err(src), crate::parser::parse_bytes(src).expect_err(src));
            assert_eq!(tokens, bytes, "{src}");
        }
    }

    #[test]
    fn an_escaped_letter_before_a_quantifier_is_not_a_quantified_letter() {
        assert!(!quantified_letter(b"\\W+"));
        assert!(quantified_letter(b"ab+"));
    }

    #[test]
    fn the_input_settles_an_even_count() {
        // Two bare words with a space: no sign on either side.
        assert_eq!((token_signs("a b"), byte_signs("a b")), (0, 0));
        let across_two_spaces = read_over("a b", None, b"x a  b y").expect("both grammars parse it");
        assert_eq!((across_two_spaces.grammar, across_two_spaces.why), (Grammar::Tokens, Why::OnlyOneFinds));
        assert!(across_two_spaces.close);
        let inside_words = read_over("a b", None, b"xa by").expect("both grammars parse it");
        assert_eq!((inside_words.grammar, inside_words.why), (Grammar::Bytes, Why::OnlyOneFinds));
        let nowhere = read_over("a b", None, b"zzz").expect("both grammars parse it");
        assert_eq!((nowhere.grammar, nowhere.why), (Grammar::Tokens, Why::SameSpans));
        let unsettled = read("a b", None).expect("both grammars parse it");
        assert_eq!((unsettled.grammar, unsettled.why, unsettled.close), (Grammar::Tokens, Why::Even, true));
    }

    #[test]
    fn a_string_only_one_grammar_parses_takes_it_and_keeps_the_refusal() {
        let reading = read_as("\\N{mag>6}");
        assert_eq!(reading.grammar, Grammar::Tokens);
        if reading.why == Why::OnlyOneParses {
            assert!(reading.other_refused.is_some());
        }
    }
}
