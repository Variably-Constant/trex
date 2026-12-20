//! A pattern string read by inference as a token pattern or as a raw byte
//! search.
//!
//! The two grammars share many spellings and give some of them different
//! meanings: `\W` is a Word token in a token pattern and a non-word byte in a
//! byte search, `.` is one token or one byte, and a space separates two atoms
//! or matches a space byte. [`read`] decides in this order: a hint names the
//! grammar; the byte sigil `/inside/flags`, its letters all raw-search flags,
//! reads its inside as a byte search; a string only one grammar parses takes
//! that one; a bare word is the token equal to it, the quoted literal [`source_of`]
//! writes; the signs only one grammar gives meaning to are counted, and the
//! side with more takes the string. [`read_over`] settles an even count by the
//! input: both readings run over it, equal spans need no choice, one reading
//! empty where the other finds takes the one that finds, and the rest reads as
//! a token pattern. [`read_against`] parses the token reading against the
//! declarations in force, so a named atom is a token pattern where it names a
//! declared shape, kind or sub-pattern.

use crate::ast::Pattern;
use crate::custom::ShapeSet;
use crate::engine::Span;
use crate::parser::ParseError;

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
    /// The grammar's name in a sentence: "a token pattern" or "a byte search".
    #[must_use]
    pub fn described(self) -> &'static str {
        match self {
            Grammar::Tokens => "a token pattern",
            Grammar::Bytes => "a byte search",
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
            Why::Hint => "a switch names the grammar".to_string(),
            Why::Sigil => "the byte sigil /PATTERN/FLAGS names a byte search".to_string(),
            Why::OnlyOneParses => match &self.other_refused {
                Some(refused) => format!("the other grammar refuses it at byte {}: {}", refused.pos, refused.msg),
                None => "the other grammar refuses it".to_string(),
            },
            Why::BareWord => format!("a bare word is the token equal to it, \"{src}\""),
            Why::Signs { tokens, bytes } => {
                format!("{tokens} of its signs mean something only to a token pattern and {bytes} only to a byte search")
            }
            Why::SameSpans => format!("both readings find the same spans in {input}"),
            Why::OnlyOneFinds => format!("only this reading finds a match in {input}"),
            Why::Even => format!("neither the pattern nor {input} tells the two readings apart, and a token pattern is the default"),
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
    /// The token grammar refused a string written as a token pattern: more of
    /// its signs, the command's switches among them, mean something only to a
    /// token pattern than only to a byte search, so the byte search that
    /// reads it is not what it was written as.
    Signed(Grammar, ParseError),
    /// Both grammars refused the string.
    Neither {
        /// The token parser's refusal.
        tokens: ParseError,
        /// The byte parser's refusal.
        bytes: ParseError,
    },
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
        Why::Hint | Why::OnlyOneParses | Why::Signs { .. } | Why::SameSpans | Why::OnlyOneFinds | Why::Even => src.to_string(),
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
            Grammar::Tokens => parse_tokens(src, shapes),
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
    let (as_tokens, as_bytes) = match (parse_tokens(src, shapes), crate::parser::parse_bytes(src)) {
        (Ok(tokens), Ok(bytes)) => (tokens, bytes),
        (Ok(tokens), Err(refused)) => {
            return Ok(Reading {
                grammar: Grammar::Tokens,
                pattern: tokens,
                why: Why::OnlyOneParses,
                close: false,
                other_refused: Some(refused),
            });
        }
        (Err(refused), Ok(bytes)) => {
            if token_signs(src) + switches.tokens > byte_signs(src) + switches.bytes {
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
        (Err(tokens), Err(bytes)) => return Err(ReadError::Neither { tokens, bytes }),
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
    let (tokens, bytes) = (token_signs(src) + switches.tokens, byte_signs(src) + switches.bytes);
    if tokens > bytes {
        return Ok(take(Grammar::Tokens, Why::Signs { tokens, bytes }, false));
    }
    if bytes > tokens {
        return Ok(take(Grammar::Bytes, Why::Signs { tokens, bytes }, false));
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
/// [`crate::parser::parse`] parses one against an empty set.
fn parse_tokens(src: &str, shapes: &ShapeSet) -> Result<Pattern, ParseError> {
    let (rest, _) = crate::parser::split_empty_loop(src)?;
    crate::parser::parse_with_shapes(rest, shapes)
}

/// Letters, digits and underscores, not starting with a digit.
fn bare_word(src: &str) -> bool {
    let mut bytes = src.bytes();
    match bytes.next() {
        Some(first) if first.is_ascii_alphabetic() || first == b'_' => bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_'),
        _ => false,
    }
}

/// The count of the kinds of sign only a token pattern gives meaning to.
fn token_signs(src: &str) -> usize {
    let s = src.as_bytes();
    let checks: [fn(&[u8]) -> bool; 13] = [
        kind_atom,
        kind_predicate,
        bind_or_reference,
        quoted_literal,
        unit_predicate,
        named_atom,
        fuzzy_literal,
        negated_literal,
        run_alternation,
        backtick_bytes,
        balanced_group,
        orbit_group,
        atom_space_atom,
    ];
    checks.iter().filter(|check| check(s)).count()
}

/// The count of the kinds of sign only a byte search gives meaning to, read
/// with every byte pattern a token pattern holds as an atom blanked.
fn byte_signs(src: &str) -> usize {
    let s = blank_byte_atoms(src.as_bytes());
    let checks: [fn(&[u8]) -> bool; 10] = [
        bracket_class,
        word_boundary,
        lowercase_class,
        anchor,
        dot_run,
        quantified_letter,
        inline_flags,
        named_group,
        hex_or_class_escape,
        tight_bar,
    ];
    checks.iter().filter(|check| check(&s)).count()
}

/// `s` with each byte pattern it holds as an atom of a token pattern turned to
/// spaces: a backtick pair and what it holds, and a `\{bytes:...}` atom to the
/// brace that closes it, an escaped brace inside counted as no brace.
fn blank_byte_atoms(s: &[u8]) -> Vec<u8> {
    const OPEN: &[u8] = b"\\{bytes:";
    let mut out = s.to_vec();
    let ticks: Vec<usize> = s.iter().enumerate().filter(|(_, b)| **b == b'`').map(|(i, _)| i).collect();
    let (pairs, _unpaired) = ticks.as_chunks::<2>();
    for [open, close] in pairs {
        out[*open..=*close].fill(b' ');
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
        out[start..end].fill(b' ');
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

fn contains(s: &[u8], needle: &[u8]) -> bool {
    s.windows(needle.len()).any(|w| w == needle)
}

/// `\N`, `\E`, `\U` or `\I` not followed by a letter.
fn kind_atom(s: &[u8]) -> bool {
    (0..s.len()).any(|i| s[i] == b'\\' && b"NEUI".contains(&at(s, i + 1)) && !at(s, i + 2).is_ascii_alphabetic())
}

/// A predicate in braces after a kind, as `\N{mag>6}`.
fn kind_predicate(s: &[u8]) -> bool {
    (0..s.len()).any(|i| s[i] == b'\\' && at(s, i + 1).is_ascii_uppercase() && at(s, i + 2) == b'{' && at(s, i + 3).is_ascii_lowercase())
}

/// A bind after an atom (`\W:who`) or a reference (`=who`).
fn bind_or_reference(s: &[u8]) -> bool {
    (0..s.len()).any(|i| {
        (s[i] == b'\\' && at(s, i + 1).is_ascii_alphabetic() && at(s, i + 2) == b':' && at(s, i + 3).is_ascii_lowercase())
            || (s[i] == b'=' && starts_unit(s, i) && at(s, i + 1).is_ascii_lowercase())
    })
}

/// A quoted literal starting a unit and ending at a space, the end, or `~`.
fn quoted_literal(s: &[u8]) -> bool {
    (0..s.len()).any(|i| {
        s[i] == b'"'
            && starts_unit(s, i)
            && match s[i + 1..].iter().position(|&b| b == b'"') {
                Some(close) => {
                    let end = i + 1 + close;
                    close > 0 && (end + 1 == s.len() || at(s, end + 1).is_ascii_whitespace() || at(s, end + 1) == b'~')
                }
                None => false,
            }
    })
}

/// A predicate on a unit, as `@super` or `@echo>2`.
fn unit_predicate(s: &[u8]) -> bool {
    (0..s.len()).any(|i| s[i] == b'@' && starts_unit(s, i) && at(s, i + 1).is_ascii_lowercase())
}

/// A named atom, as `\{qty}` or `\{bytes:...}`.
fn named_atom(s: &[u8]) -> bool {
    (0..s.len()).any(|i| {
        if s[i] != b'\\' || at(s, i + 1) != b'{' {
            return false;
        }
        let name = s[i + 2..].iter().take_while(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || **b == b'_').count();
        name > 0 && matches!(at(s, i + 2 + name), b'}' | b':')
    })
}

/// A fuzzy literal, as `"vector"~1`.
fn fuzzy_literal(s: &[u8]) -> bool {
    (0..s.len()).any(|i| s[i] == b'"' && at(s, i + 1) == b'~' && at(s, i + 2).is_ascii_digit())
}

/// A negated literal, `!~`.
fn negated_literal(s: &[u8]) -> bool {
    contains(s, b"!~")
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

/// An atom, a space, an atom, as `\W \N`.
fn atom_space_atom(s: &[u8]) -> bool {
    (0..s.len()).any(|i| {
        if s[i] != b'\\' || !at(s, i + 1).is_ascii_alphabetic() {
            return false;
        }
        let mut j = i + 2;
        if matches!(at(s, j), b'+' | b'*' | b'?') {
            j += 1;
        }
        let spaces = s[j.min(s.len())..].iter().take_while(|b| b.is_ascii_whitespace()).count();
        spaces > 0 && at(s, j + spaces) == b'\\' && at(s, j + spaces + 1).is_ascii_alphabetic()
    })
}

/// A bracket class with something inside it.
fn bracket_class(s: &[u8]) -> bool {
    (0..s.len()).any(|i| {
        s[i] == b'[' && (i == 0 || s[i - 1] != b'\\') && s[i + 1..].iter().position(|&b| b == b']').is_some_and(|close| close > 0)
    })
}

/// A word boundary, `\b`.
fn word_boundary(s: &[u8]) -> bool {
    contains(s, b"\\b")
}

/// A lowercase class, `\d`, `\s` or `\w`.
fn lowercase_class(s: &[u8]) -> bool {
    contains(s, b"\\d") || contains(s, b"\\s") || contains(s, b"\\w")
}

/// `^` at the start or `$` at the end.
fn anchor(s: &[u8]) -> bool {
    s.first() == Some(&b'^') || s.last() == Some(&b'$')
}

/// `.*` or `.+`.
fn dot_run(s: &[u8]) -> bool {
    contains(s, b".*") || contains(s, b".+")
}

/// A quantifier after an unescaped letter or digit, as `a+`.
fn quantified_letter(s: &[u8]) -> bool {
    (1..s.len()).any(|i| matches!(s[i], b'*' | b'+' | b'?') && s[i - 1].is_ascii_alphanumeric() && (i < 2 || s[i - 2] != b'\\'))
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

/// `\x`, `\u` or `\p`.
fn hex_or_class_escape(s: &[u8]) -> bool {
    contains(s, b"\\x") || contains(s, b"\\u") || contains(s, b"\\p")
}

/// A `|` with no space or other `|` beside it.
fn tight_bar(s: &[u8]) -> bool {
    (1..s.len().saturating_sub(1)).any(|i| s[i] == b'|' && !matches!(s[i - 1], b' ' | b'|') && !matches!(s[i + 1], b' ' | b'|'))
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
        assert_eq!(byte_signs("\\{bytes:\\d{2}} x+"), 1);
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
            Err(ReadError::Signed(Grammar::Tokens, why)) => assert!(why.msg.contains("unknown named atom"), "{why:?}"),
            other => panic!("an undeclared named atom gave {other:?}"),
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

    #[test]
    fn every_pattern_the_two_grammars_read_apart_reads_as_the_rules_give() {
        let mut checked = 0;
        for line in PROBE.lines().filter(|line| !line.starts_with('#')) {
            let fields: Vec<&str> = line.split('\t').collect();
            let [source, meant, expected, tokens, bytes, hex] = fields[..] else {
                panic!("a line of six fields: {line:?}");
            };
            let src = from_hex(hex);
            let counts: (usize, usize) = (tokens.parse().expect("a count"), bytes.parse().expect("a count"));
            assert_eq!((token_signs(&src), byte_signs(&src)), counts, "{source} {meant} {src:?}");
            let reading = read_as(&src);
            let read = match (reading.grammar, reading.why) {
                (Grammar::Tokens, Why::Even) => "even",
                (Grammar::Tokens, Why::BareWord | Why::Signs { .. }) => "tokens",
                (Grammar::Bytes, Why::Signs { .. }) => "bytes",
                (grammar, why) => panic!("{source} {src:?} read as {grammar:?} by {why:?}, where both grammars parse it"),
            };
            assert_eq!(read, expected, "{source} {meant} {src:?}");
            checked += 1;
        }
        assert_eq!(checked, 442);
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
