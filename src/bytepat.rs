//! Byte-patterns: patterns over bytes, read in one of two places.
//!
//! Between backticks, in a token pattern or as a shape's definition, a
//! byte-pattern matches a token's bytes whole, from the first byte to the
//! last ([`parse`]). As a raw search ([`parse_raw`]) it matches anywhere in
//! the input. Matching follows sets of positions, as the token engine does,
//! so a byte-pattern never backtracks, and that includes a raw search's
//! lookaround, references and atomic groups.
//!
//! ## What a byte-pattern takes
//!
//! - A character written in the pattern is one atom, however many bytes it
//!   takes, so `é+` repeats `é`. `\xHH` is the one byte HH, and `\x{H...}`
//!   the character whose code point it names. `\n`, `\t`, `\r`, `\f` and
//!   `\v` are a line feed, a tab, a carriage return, a form feed and a
//!   vertical tab.
//! - `.`, a class `[...]` and `\p{...}` match one character, however many
//!   bytes it takes. A class range is over code points, so `[a-z]` and a
//!   range of Greek letters are the same construct; in a class, `\x80` to
//!   `\xFF` are bytes, as outside one.
//! - `\d`, `\w`, `\s`, `\a`, `\l`, `\u` and `\h` match one ASCII byte: a
//!   digit; a letter, a digit or `_`; a space, tab, line feed, form feed or
//!   carriage return; a letter; a lowercase letter; an uppercase letter; a
//!   hex digit. `\D`, `\W` and `\S` match what `\d`, `\w` or `\s` does not:
//!   one byte inside a token, and one character or one stray byte in a raw
//!   search. `\p{L}` matches a letter in any script.
//! - A class takes `\d`, `\w`, `\s`, `\a`, `\l`, `\u` and `\h` as members, and
//!   the ASCII POSIX names `[:alnum:]`, `[:alpha:]`, `[:blank:]`,
//!   `[:cntrl:]`, `[:digit:]`, `[:graph:]`, `[:lower:]`, `[:print:]`,
//!   `[:punct:]`, `[:space:]`, `[:upper:]`, `[:word:]` and `[:xdigit:]`.
//! - `\` before punctuation is that punctuation, inside a class or out.
//! - `*`, `+`, `?` and `{m,n}` repeat what comes before them. A `?` after one
//!   of them prefers the shortest match. Inside a token the match is the
//!   whole token, so it matches the same tokens as the quantifier alone.
//! - `(...)` groups. In a raw search it also captures, numbered from 1 by its
//!   opening parenthesis, and `(?<name>...)`, `(?P<name>...)` and a group
//!   with `:name` right after it capture by name as well. Inside a token a
//!   plain group only groups, and a named group binds the part of the token
//!   it took as a register of the token pattern; a shape binds nothing, so
//!   its definition refuses one. `(?:...)` groups without capturing.
//! - `^` and `$` match at a line's start and end, `\A` and `\z` at the
//!   input's. `\b` matches between a word character and one that is not, a
//!   word character being a letter or a digit of any script, or `_`; `\B`
//!   matches where `\b` does not. Inside a token the anchors are refused, and
//!   `\b` and `\B` read the token alone, its edges as the text's edges.
//! - `(?flags)` sets flags for the rest of its group and `(?flags:...)` for
//!   the group it opens; flags after a `-` are turned off. `i`: letters of
//!   any script match either case. `m`, on by default: `^` and `$` match at
//!   every line, and off, only at the input's ends. `s`, on by default: `.`
//!   matches a line feed. `x`: whitespace outside a class is ignored, and `#`
//!   starts a comment to the line's end. `U`: a quantifier prefers the
//!   shortest match unless a `?` follows it. Inside a token `m` and `s` are
//!   refused, since a token holds no lines.
//!
//! A raw search takes these besides, and refuses them inside a token:
//!
//! - `(?=...)` and `(?!...)` hold where what they hold matches from the
//!   position, or does not; `(?<=...)` and `(?<!...)` where it matches ending
//!   there. A lookbehind's longest match must be bounded. A group inside a
//!   positive one keeps what the reading it prefers took; in a lookbehind
//!   that can start at several places, the reading from the start nearest
//!   the position.
//! - `\1` to `\99`, `\g1`, `\g{N}`, `\g{-N}`, `\g{name}`, `(?P=name)`,
//!   `\k<name>`, `\k{name}` and `\k'name'` match the bytes a group last took.
//!   `\g{-N}` counts back among the groups opened so far, so `(a(b))\g{-1}`
//!   names group 2. A reference to a group that has taken none fails. It may
//!   name a group opened later, or one still open, which a loop can set for a
//!   later run. Where `(?i)` is on at the reference it matches character by
//!   character by the fold sets a literal takes, a stray byte as that byte.
//!   `\N` reads two digits where they follow and `\gN` every digit that
//!   follows, so `\g{1}0` is a group and a digit.
//! - `(?>...)` keeps the reading it prefers, which what follows cannot
//!   change. A `+` after a quantifier makes it possessive, the same thing
//!   around the quantifier: it takes as many as it can and keeps them,
//!   under `(?U)` too.
//!
//! These are parse errors, each with a message: `\` before a letter not
//! listed above, or before a digit where it names no group; `\u` followed by
//! four hex digits; `\u{` inside a class; `\x` with no byte or code point
//! after it; a quantifier with nothing before it, as a second quantifier
//! has; a group extension other than the ones above; an unknown flag; a name
//! taken twice; a reference naming no group; `\g<N>`, which calls a group in
//! PCRE and Ruby; three octal digits after a backslash; a lookbehind with no
//! bound; an unknown POSIX name; an escape or a POSIX name at either end of a
//! range, and a range from a character to a byte past ASCII.
//!
//! `\p{...}` takes the categories `L`, `N`, `Alnum`, `Lu`, `Ll`, `White_Space`
//! and `C`, and their long names such as `Letter` and `Uppercase`; an unknown
//! name is a parse error.
//!
//! Inside a token malformed bytes match nothing but `\xHH` and a class's
//! bytes, so a class never matches part of a character there. In a raw
//! search `.`, a negated class, `\D`, `\W` and `\S` match one stray byte
//! where no character starts.
//!
//! [`BytePat::max_len`] counts a class or `.` as four bytes, the most one
//! character takes.

/// A byte-level pattern node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BytePat {
    /// The empty pattern.
    Empty,
    /// A literal byte.
    Byte(u8),
    /// Any single character (`.`).
    Any,
    /// A character class `[...]` or negated `[^...]`: a list of inclusive
    /// code point ranges and a negation flag. An escape or a POSIX name
    /// written in the class is held as its ranges.
    ///
    /// Ranges are over characters rather than bytes, so `[a-z]` and a range
    /// of Greek letters are the same construct.
    Class(Vec<(char, char)>, bool),
    /// `\p{...}` and its negation `\P{...}`: a Unicode general category.
    Property(UnicodeClass, bool),
    /// `\d`, `\w`, `\s`, their negations `\D`, `\W`, `\S`, and `\a`, `\l`,
    /// `\u`, `\h`.
    Builtin(ByteClassKind),
    /// A sequence.
    Concat(Vec<BytePat>),
    /// Unordered alternation (standard regular-expression `|`).
    Alt(Vec<BytePat>),
    /// `P*`.
    Star(Box<BytePat>),
    /// `P+`.
    Plus(Box<BytePat>),
    /// `P?`.
    Opt(Box<BytePat>),
    /// `P{m,n}`; `n` is `None` for `P{m,}`.
    Repeat(Box<BytePat>, usize, Option<usize>),
    /// `.` under `(?-s)`: any character but a line feed.
    AnyButLineFeed,
    /// A class holding bytes past ASCII, `[\x80-\xFF]` or `[a\xE9]`: a byte
    /// `bytes` names matches that one byte at any offset, inside a character
    /// or not, and a range of `chars` a character. Negated, it matches one
    /// character not among `chars`, or in a raw search one stray byte not
    /// among `bytes`.
    Mixed { chars: Vec<(char, char)>, bytes: Vec<(u8, u8)>, negated: bool },
    /// A zero-width assertion: `^`, `$`, `\A`, `\z`, `\b` or `\B`.
    Look(Look),
    /// A group that captures what its pattern matches.
    Group(Box<BytePat>, Capture),
    /// A quantifier that prefers the shortest match, `*?`, `+?`, `??` or
    /// `{m,n}?`, holding the quantified pattern.
    Lazy(Box<BytePat>),
    /// `(?=P)`, or `(?!P)` where `negated` holds: `body` matches from the
    /// position, or does not, and no byte is taken. A positive one keeps the
    /// groups of the reading `body` prefers. In a raw search alone.
    LookAhead {
        /// The pattern read from the position.
        body: Box<BytePat>,
        /// Whether the assertion holds where `body` does not match.
        negated: bool,
    },
    /// `(?<=P)`, or `(?<!P)` where `negated` holds: `body` matches ending at
    /// the position, or does not, and no byte is taken. A positive one keeps
    /// the groups of the reading `body` prefers. In a raw search alone.
    LookBehind {
        /// The pattern that ends at the position.
        body: Box<BytePat>,
        /// Whether the assertion holds where `body` does not match.
        negated: bool,
    },
    /// `\N`, `\g{N}`, `(?P=name)`, `\k<name>` or `\k{name}`: the bytes `group`
    /// last took, and nothing where it has taken none, or under `fold` the
    /// characters those fold with. In a raw search alone.
    BackRef {
        /// The group's number.
        group: usize,
        /// The fold in force at the reference: that of `(?i)` or `(?ia)`, and
        /// none where neither was.
        fold: Option<ByteFold>,
    },
    /// `(?>P)`, and `P` a quantifier with a `+` after it: the reading `P`
    /// prefers alone, which what follows cannot change. In a raw search alone.
    Atomic(Box<BytePat>),
}

/// A zero-width assertion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// `^`: the input's start, or after a line feed.
    LineStart,
    /// `$`: the input's end, or before a line feed.
    LineEnd,
    /// `\A`, and `^` under `(?-m)`: the input's start.
    Start,
    /// `\z`, and `$` under `(?-m)`: the input's end.
    End,
    /// `\b`: between a word character and one that is not, the edges of the
    /// text counting as not.
    WordBoundary,
    /// `\B`: where `\b` does not hold.
    NotWordBoundary,
    /// No character of grep's `\w` ends here, which opens a `-w` search. It has no
    /// spelling in a pattern.
    NoWordBefore,
    /// No character of grep's `\w` starts here, which closes a `-w` search. It has
    /// no spelling in a pattern.
    NoWordAfter,
}

/// The case fold in force in a byte-pattern. Each folds one character to one,
/// so a class holds a character's every form. A fold that takes a character
/// to several, or that reads where a letter is in its text, is none a
/// byte-pattern takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ByteFold {
    /// `(?ia)`: `A` to `Z` fold with `a` to `z`, and every other character is
    /// itself.
    Ascii,
    /// `(?i)`: Unicode simple case folding.
    Simple,
}

impl ByteFold {
    /// The fold of a byte-pattern that the width `fold` of the case rung
    /// names.
    ///
    /// # Errors
    ///
    /// Full case folding and whole-text lowercase, each with why a
    /// byte-pattern does not take it.
    pub(crate) fn of(fold: crate::orbit::CaseFold) -> Result<ByteFold, String> {
        use crate::orbit::CaseFold;
        const TAKES: &str = "it takes simple case folding, (?i) or the group case, and ASCII case folding, (?ia) or case/ascii";
        match fold {
            CaseFold::Ascii => Ok(ByteFold::Ascii),
            CaseFold::Simple => Ok(ByteFold::Simple),
            CaseFold::Full => Err(format!("a regular expression folds one character to one, and full case folding changes a text's length; {TAKES}")),
            CaseFold::Lower => Err(format!("a regular expression folds one character to one, and lowercase depends on a letter's place in its text; {TAKES}")),
        }
    }
}

/// The lower-case byte of a class holding one ASCII letter in its two cases and
/// nothing else, as `(?i)` makes of most letters; `None` for any other class,
/// such as the class of `k`, which also holds the Kelvin sign.
fn ascii_case_pair(ranges: &[(char, char)]) -> Option<u8> {
    match ranges {
        [(a, a_to), (b, b_to)] if a == a_to && b == b_to && a != b && a.is_ascii_alphabetic() && a.eq_ignore_ascii_case(b) => Some(a.to_ascii_lowercase() as u8),
        _another_class => None,
    }
}

/// What a pattern's literal bytes say about its matches.
#[derive(Default)]
struct Literals {
    /// Every match takes `best` and nothing else.
    adjacent: bool,
    /// No assertion holds a match back from where its bytes occur.
    certain: bool,
    /// The bytes every match opens with.
    prefix: Vec<u8>,
    /// The bytes every match ends with.
    suffix: Vec<u8>,
    /// The longest run every match holds.
    best: Vec<u8>,
}

impl Literals {
    /// The literals of a pattern that takes `bytes` and nothing else.
    fn exactly(bytes: Vec<u8>) -> Literals {
        Literals { adjacent: true, certain: true, prefix: bytes.clone(), suffix: bytes.clone(), best: bytes }
    }

    /// The literals of a pattern taking one or more runs of this one.
    fn repeated(self) -> Literals {
        Literals { adjacent: false, certain: false, ..self }
    }

    /// Follows these literals with those of the next pattern in a sequence.
    fn append(&mut self, next: Literals) {
        let joined = if next.adjacent { &next.best } else { &next.prefix };
        if self.adjacent {
            self.prefix.extend_from_slice(joined);
        }
        self.suffix.extend_from_slice(joined);
        if self.suffix.len() > self.best.len() {
            self.best.clone_from(&self.suffix);
        }
        if next.adjacent {
            self.certain &= next.certain;
            return;
        }
        if next.best.len() > self.best.len() {
            self.best = next.best;
        }
        self.suffix = next.suffix;
        self.adjacent = false;
        self.certain = false;
    }
}

/// How a group captures: by the number its opening parenthesis gives it in a
/// raw search, by a name, or both. Inside a token only a named group captures,
/// numbered among the named groups for the program that reads its span.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capture {
    /// The group's number from 1, by opening parenthesis in a raw search and
    /// among the named groups inside a token.
    pub index: Option<usize>,
    /// The group's name, from `(?<name>...)`, `(?P<name>...)` or `:name`.
    pub name: Option<String>,
}

/// Where a byte-pattern is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Between backticks or as a shape: matched against one token's bytes
    /// whole.
    Token,
    /// A raw search over the input's bytes, a match starting and ending
    /// anywhere.
    Raw,
}

/// A Unicode general category a `\p{...}` class can name.
///
/// The set is what the standard library answers exactly, and no more. A
/// category needs a table to decide, `char` already carries the tables for
/// these, and offering one it cannot decide would mean shipping a partial
/// answer that looks total - an unknown name is refused at parse time
/// instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnicodeClass {
    /// `\p{L}`, any letter.
    Letter,
    /// `\p{N}`, any numeric character.
    Number,
    /// `\p{Alnum}`, letter or number.
    Alphanumeric,
    /// `\p{Lu}`, an uppercase letter.
    Uppercase,
    /// `\p{Ll}`, a lowercase letter.
    Lowercase,
    /// `\p{White_Space}`.
    Whitespace,
    /// `\p{C}`, a control character.
    Control,
}

impl UnicodeClass {
    /// The category named, or `None` when it is not one this can decide.
    #[must_use]
    pub fn parse(name: &str) -> Option<UnicodeClass> {
        Some(match name {
            "L" | "Letter" | "Alphabetic" => UnicodeClass::Letter,
            "N" | "Number" | "Numeric" => UnicodeClass::Number,
            "Alnum" | "Alphanumeric" => UnicodeClass::Alphanumeric,
            "Lu" | "Uppercase" => UnicodeClass::Uppercase,
            "Ll" | "Lowercase" => UnicodeClass::Lowercase,
            "White_Space" | "Whitespace" | "Z" => UnicodeClass::Whitespace,
            "C" | "Control" => UnicodeClass::Control,
            _ => return None,
        })
    }

    /// The names accepted, for a diagnostic.
    pub(crate) const NAMES: &'static str =
        "L, N, Alnum, Lu, Ll, White_Space, C (with long aliases)";

    #[must_use]
    fn holds(self, c: char) -> bool {
        match self {
            UnicodeClass::Letter => c.is_alphabetic(),
            UnicodeClass::Number => c.is_numeric(),
            UnicodeClass::Alphanumeric => c.is_alphanumeric(),
            UnicodeClass::Uppercase => c.is_uppercase(),
            UnicodeClass::Lowercase => c.is_lowercase(),
            UnicodeClass::Whitespace => c.is_whitespace(),
            UnicodeClass::Control => c.is_control(),
        }
    }
}

/// The escapes that match one ASCII byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ByteClassKind {
    /// `\d`.
    Digit,
    /// `\D`.
    NotDigit,
    /// `\w`.
    Word,
    /// `\W`.
    NotWord,
    /// `\s`.
    Space,
    /// `\S`.
    NotSpace,
    /// `\a`, an ASCII letter.
    Alpha,
    /// `\l`, an ASCII lowercase letter.
    Lower,
    /// `\u`, an ASCII uppercase letter.
    Upper,
    /// `\h`, a hex digit.
    Hex,
}

impl BytePat {
    /// Whether a group of this pattern has a name.
    #[must_use]
    pub fn binds(&self) -> bool {
        match self {
            BytePat::Group(inner, capture) => capture.name.is_some() || inner.binds(),
            BytePat::Concat(parts) | BytePat::Alt(parts) => parts.iter().any(BytePat::binds),
            BytePat::Star(q) | BytePat::Plus(q) | BytePat::Opt(q) | BytePat::Repeat(q, ..) | BytePat::Lazy(q) | BytePat::Atomic(q) => q.binds(),
            BytePat::LookAhead { body, .. } | BytePat::LookBehind { body, .. } => body.binds(),
            BytePat::Empty
            | BytePat::Byte(_)
            | BytePat::Any
            | BytePat::AnyButLineFeed
            | BytePat::Class(..)
            | BytePat::Property(..)
            | BytePat::Builtin(_)
            | BytePat::Mixed { .. }
            | BytePat::BackRef { .. }
            | BytePat::Look(_) => false,
        }
    }

    /// This pattern as a token reads it with no group bound: the same bytes
    /// match, and a named group is the plain group a token parses to its
    /// pattern.
    #[must_use]
    pub fn without_names(&self) -> BytePat {
        let boxed = |q: &BytePat| Box::new(q.without_names());
        match self {
            BytePat::Group(inner, _) => inner.without_names(),
            BytePat::Concat(parts) => BytePat::Concat(parts.iter().map(BytePat::without_names).collect()),
            BytePat::Alt(parts) => BytePat::Alt(parts.iter().map(BytePat::without_names).collect()),
            BytePat::Star(q) => BytePat::Star(boxed(q)),
            BytePat::Plus(q) => BytePat::Plus(boxed(q)),
            BytePat::Opt(q) => BytePat::Opt(boxed(q)),
            BytePat::Lazy(q) => BytePat::Lazy(boxed(q)),
            BytePat::Repeat(q, low, high) => BytePat::Repeat(boxed(q), *low, *high),
            BytePat::Atomic(q) => BytePat::Atomic(boxed(q)),
            BytePat::LookAhead { body, negated } => BytePat::LookAhead { body: boxed(body), negated: *negated },
            BytePat::LookBehind { body, negated } => BytePat::LookBehind { body: boxed(body), negated: *negated },
            BytePat::Empty
            | BytePat::Byte(_)
            | BytePat::Any
            | BytePat::AnyButLineFeed
            | BytePat::Class(..)
            | BytePat::Property(..)
            | BytePat::Builtin(_)
            | BytePat::Mixed { .. }
            | BytePat::BackRef { .. }
            | BytePat::Look(_) => self.clone(),
        }
    }

    /// Whether this pattern matches the entire byte slice.
    ///
    /// This is a token's reading, so a raw search's own constructs, which
    /// [`crate::byte_search`] runs, match nothing here: lookaround, a
    /// reference and an atomic group.
    #[must_use]
    pub fn matches_whole(&self, text: &[u8]) -> bool {
        if text.len() <= BITSET_TEXT_MAX {
            return (reach_bits(self, text, 1, Alone) & (1 << text.len())) != 0;
        }
        reach(self, text, vec![0], Alone).contains(&text.len())
    }

    /// The bytes every match of this pattern opens with: its leading literal
    /// bytes, and none when it opens with anything else.
    #[must_use]
    pub fn literal_prefix(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.push_literal_prefix(&mut out);
        out
    }

    /// Appends the leading literal bytes, returning whether the whole of
    /// `self` is literal, so that a sibling after it may go on.
    fn push_literal_prefix(&self, out: &mut Vec<u8>) -> bool {
        match self {
            BytePat::Empty => true,
            BytePat::Byte(b) => {
                out.push(*b);
                true
            }
            BytePat::Concat(v) => v.iter().all(|p| p.push_literal_prefix(out)),
            BytePat::Group(inner, _) | BytePat::Atomic(inner) => inner.push_literal_prefix(out),
            // An assertion takes no byte, so the literal bytes after it still
            // open every match.
            BytePat::Look(_) | BytePat::LookAhead { .. } | BytePat::LookBehind { .. } => true,
            _ => false,
        }
    }

    /// The longest run of bytes every match of this pattern holds, empty where
    /// no run is certain, and whether those bytes are the whole of it: a match
    /// is then exactly where they occur, with no assertion to hold.
    #[must_use]
    pub fn required_bytes(&self) -> (Vec<u8>, bool) {
        let found = self.literals();
        let whole = found.adjacent && found.certain;
        (found.best, whole)
    }

    /// Runs of bytes, each folded to ASCII lower case, one of which every match
    /// of this pattern holds: one for each branch of an alternation the pattern
    /// is, through groups and the assertions beside it, and else the longest run
    /// every match holds, a letter's class under `(?i)` read as the letter where
    /// it holds the letter's two cases and nothing else. Empty where some match
    /// need hold no run at all.
    #[must_use]
    pub fn folded_runs(&self) -> Vec<Vec<u8>> {
        let mut top = self;
        loop {
            match top {
                BytePat::Group(inner, _) | BytePat::Atomic(inner) => top = inner,
                BytePat::Concat(parts) if parts.iter().filter(|part| !part.takes_no_byte()).count() == 1 => {
                    match parts.iter().find(|part| !part.takes_no_byte()) {
                        Some(part) => top = part,
                        None => return Vec::new(),
                    }
                }
                _neither => break,
            }
        }
        let runs: Vec<Vec<u8>> = match top {
            BytePat::Alt(branches) if branches.len() > 1 => branches.iter().map(|branch| branch.literals_folding(true).best).collect(),
            other => vec![other.literals_folding(true).best],
        };
        if runs.iter().any(Vec::is_empty) { Vec::new() } else { runs }
    }

    /// Whether this pattern is an assertion, which takes no byte.
    fn takes_no_byte(&self) -> bool {
        matches!(self, BytePat::Look(_) | BytePat::LookAhead { .. } | BytePat::LookBehind { .. })
    }

    /// What this pattern's literal bytes say about its matches.
    fn literals(&self) -> Literals {
        self.literals_folding(false)
    }

    /// What this pattern's literal bytes say about its matches, each byte folded
    /// to ASCII lower case where `fold` says, a letter's class under `(?i)` read
    /// as the letter where it holds the letter's two cases and nothing else.
    fn literals_folding(&self, fold: bool) -> Literals {
        match self {
            BytePat::Byte(b) => Literals::exactly(vec![if fold { b.to_ascii_lowercase() } else { *b }]),
            BytePat::Empty => Literals::exactly(Vec::new()),
            // An assertion takes no byte, so the bytes around it stay neighbors,
            // and it can still refuse a place they occur.
            BytePat::Look(_) | BytePat::LookAhead { .. } | BytePat::LookBehind { .. } => {
                Literals { certain: false, ..Literals::exactly(Vec::new()) }
            }
            BytePat::Group(inner, _) | BytePat::Atomic(inner) | BytePat::Lazy(inner) => inner.literals_folding(fold),
            BytePat::Plus(inner) => inner.literals_folding(fold).repeated(),
            BytePat::Repeat(inner, least, most) => match (*least, *most) {
                (0, _) => Literals::default(),
                (1, Some(1)) => inner.literals_folding(fold),
                _at_least_one => inner.literals_folding(fold).repeated(),
            },
            BytePat::Concat(parts) => {
                let mut whole = Literals::exactly(Vec::new());
                for part in parts {
                    whole.append(part.literals_folding(fold));
                }
                whole
            }
            BytePat::Alt(branches) => match branches.as_slice() {
                [one] => one.literals_folding(fold),
                _several => Literals::default(),
            },
            BytePat::Class(ranges, false) if fold => match ascii_case_pair(ranges) {
                Some(letter) => Literals::exactly(vec![letter]),
                None => Literals::default(),
            },
            BytePat::Any
            | BytePat::AnyButLineFeed
            | BytePat::Class(..)
            | BytePat::Property(..)
            | BytePat::Builtin(_)
            | BytePat::Mixed { .. }
            | BytePat::Star(_)
            | BytePat::Opt(_)
            | BytePat::BackRef { .. } => Literals::default(),
        }
    }

    /// The longest byte length this pattern can ever match, or `None` when it
    /// is unbounded (`*`, `+`, or an open `{m,}`).
    ///
    /// A bounded length is what lets a recognizer read a fixed window from a
    /// position instead of the whole remaining input, so a lexer using one
    /// stays linear. An unbounded pattern is refused where that matters rather
    /// than silently scanning to the end.
    #[must_use]
    pub fn max_len(&self) -> Option<usize> {
        match self {
            BytePat::Empty => Some(0),
            // A literal byte and the ASCII built-ins are one byte; `.`, a
            // class and a property each match one character, which is up to
            // four. The bound stays honest by widening rather than by
            // treating a character as a byte, so a caller sizing a window
            // from this reads a little more than it needs instead of
            // truncating one.
            BytePat::Byte(_) | BytePat::Builtin(_) => Some(1),
            BytePat::Any | BytePat::AnyButLineFeed | BytePat::Class(..) | BytePat::Property(..) | BytePat::Mixed { .. } => Some(MAX_CHAR_BYTES),
            BytePat::Look(_) | BytePat::LookAhead { .. } | BytePat::LookBehind { .. } => Some(0),
            BytePat::Group(inner, _) | BytePat::Lazy(inner) | BytePat::Atomic(inner) => inner.max_len(),
            // A reference takes what its group took, which this node does not
            // hold.
            BytePat::BackRef { .. } => None,
            BytePat::Concat(parts) => {
                let mut total = 0usize;
                for p in parts {
                    total = total.checked_add(p.max_len()?)?;
                }
                Some(total)
            }
            BytePat::Alt(parts) => {
                let mut mx = 0usize;
                for p in parts {
                    mx = mx.max(p.max_len()?);
                }
                Some(mx)
            }
            BytePat::Opt(inner) => inner.max_len(),
            BytePat::Star(_) | BytePat::Plus(_) | BytePat::Repeat(_, _, None) => None,
            BytePat::Repeat(inner, _, Some(hi)) => inner.max_len()?.checked_mul(*hi),
        }
    }

    /// The longest prefix of `text` this pattern matches, or `None` when it
    /// matches no prefix at all. A zero-length match is reported as `Some(0)`.
    #[must_use]
    pub fn longest_prefix(&self, text: &[u8]) -> Option<usize> {
        if text.len() <= BITSET_TEXT_MAX {
            let ends = reach_bits(self, text, 1, Alone);
            return (ends != 0).then(|| (Bits::BITS - 1 - ends.leading_zeros()) as usize);
        }
        reach(self, text, vec![0], Alone).into_iter().max()
    }

    /// Every prefix length of `text` this pattern matches, ascending; empty
    /// when it matches no prefix.
    #[must_use]
    pub fn prefix_ends(&self, text: &[u8]) -> Vec<usize> {
        if text.len() <= BITSET_TEXT_MAX {
            let ends = reach_bits(self, text, 1, Alone);
            return (0..=text.len()).filter(|&i| (ends & (1 << i)) != 0).collect();
        }
        reach(self, text, vec![0], Alone)
    }

    /// The longest part of `input` that this pattern matches from `start` on,
    /// ends at `stop` at the latest and has a length that `accepts` takes.
    /// `\b` and `\B` read the characters of `input` around the part.
    pub(crate) fn longest_inside(&self, input: &[u8], start: usize, stop: usize, accepts: impl Fn(usize) -> bool) -> Option<usize> {
        let (text, around) = (&input[start..stop], Inside { input, start });
        if text.len() <= BITSET_TEXT_MAX {
            let mut ends = reach_bits(self, text, 1, around);
            while ends != 0 {
                let len = (Bits::BITS - 1 - ends.leading_zeros()) as usize;
                if accepts(len) {
                    return Some(len);
                }
                ends &= !(1 << len);
            }
            return None;
        }
        reach(self, text, vec![0], around).into_iter().rev().find(|&len| accepts(len))
    }

    /// Why a raw search for this pattern finds nothing in any text, in words: "$
    /// is the end of a line" for `$HOME`. `None` where a text can have a match, as
    /// far as `^`, `$`, `\A` and `\z` decide it, the only conditions compared.
    #[must_use]
    pub fn never_matches(&self) -> Option<&'static str> {
        let matches = |ignored| places_after(self, 1, ignored) != 0;
        if matches(None) {
            return None;
        }
        let reasons = [
            (Look::LineEnd, "$ is the end of a line"),
            (Look::LineStart, "^ is the start of a line"),
            (Look::End, "nothing comes after the end of the input"),
            (Look::Start, "nothing comes before the start of the input"),
        ];
        let reason = reasons.into_iter().find(|&(look, _words)| matches(Some(look)));
        Some(reason.map_or("its conditions exclude each other", |(_look, words)| words))
    }
}

/// The places to which `step` leads from each of `from`. A place is two numbers.
/// The first is for what comes before it: 0 where the match has no byte yet, 1 for
/// a line feed and 2 for any other byte. The second is for what comes after it: 0
/// for anything, 1 for the end of a line and 2 for the end of the input. A set of
/// places has the bit `3 * first + second` of each.
fn stepped(from: u16, step: impl Fn(u16, u16) -> Option<(u16, u16)>) -> u16 {
    let places = (0..9u16).filter(|bit| from & (1 << bit) != 0);
    places.filter_map(|bit| step(bit / 3, bit % 3)).fold(0, |to, (before, after)| to | 1 << (3 * before + after))
}

/// The places after a match of `p` that begins at one of `from`, each a pair as
/// [`stepped`] writes it. The condition `ignored` is taken to hold everywhere.
/// The set can have places that no text leads to, and lacks none.
fn places_after(p: &BytePat, from: u16, ignored: Option<Look>) -> u16 {
    let after = |q: &BytePat, from: u16| places_after(q, from, ignored);
    // One character, which can be a line feed where `feed` and another one where
    // `other`.
    let character = |feed: bool, other: bool| {
        let by_feed = if feed { stepped(from, |_before, after| (after < 2).then_some((1, 0))) } else { 0 };
        let by_other = if other { stepped(from, |_before, after| (after == 0).then_some((2, 0))) } else { 0 };
        by_feed | by_other
    };
    // The places after any number of matches of `q`.
    let repeated = |q: &BytePat, mut places: u16| loop {
        let more = places | after(q, places);
        if more == places {
            break places;
        }
        places = more;
    };
    let has_feed = |ranges: &[(char, char)]| ranges.iter().any(|&(lo, hi)| (lo..=hi).contains(&'\n'));
    match p {
        BytePat::Empty => from,
        BytePat::Byte(b) => character(*b == b'\n', *b != b'\n'),
        BytePat::Any => character(true, true),
        BytePat::AnyButLineFeed => character(false, true),
        BytePat::Class(ranges, negated) => character(has_feed(ranges) != *negated, true),
        BytePat::Property(class, negated) => character(class.holds('\n') != *negated, true),
        BytePat::Builtin(kind) => character(builtin_match(*kind, b'\n'), true),
        BytePat::Mixed { chars, negated, .. } => character(has_feed(chars) != *negated, true),
        BytePat::Concat(parts) => parts.iter().fold(from, |places, part| after(part, places)),
        BytePat::Alt(parts) => parts.iter().fold(0, |places, part| places | after(part, from)),
        BytePat::Star(q) => repeated(q, from),
        BytePat::Plus(q) => repeated(q, after(q, from)),
        BytePat::Opt(q) => from | after(q, from),
        BytePat::Repeat(q, low, high) => {
            let least = (0..(*low).min(2)).fold(from, |places, _run| after(q, places));
            if *high == Some(*low) && *low <= 2 { least } else { repeated(q, least) }
        }
        BytePat::Group(q, _) | BytePat::Lazy(q) | BytePat::Atomic(q) => after(q, from),
        BytePat::LookAhead { body, negated: false } => {
            stepped(from, |before, next| (after(body, 1 << (3 * before + next)) != 0).then_some((before, next)))
        }
        BytePat::LookAhead { .. } | BytePat::LookBehind { .. } => from,
        BytePat::BackRef { .. } => repeated(&BytePat::Any, from),
        BytePat::Look(look) if Some(*look) == ignored => from,
        BytePat::Look(look) => stepped(from, |before, after| match look {
            Look::LineStart => (before != 2).then_some((before, after)),
            Look::Start => (before == 0).then_some((before, after)),
            Look::LineEnd => Some((before, after.max(1))),
            Look::End => Some((before, 2)),
            Look::WordBoundary | Look::NotWordBoundary | Look::NoWordBefore | Look::NoWordAfter => Some((before, after)),
        }),
    }
}

/// The positions of a byte-pattern whose every leaf tests one ASCII byte, as a
/// machine that reads a token a byte at a time.
///
/// [`BytePat::matches_whole`] walks the pattern's tree for every token it is
/// asked about, which on `cond_[0-9]+` over a ten-byte token measured 47
/// nanoseconds and is 2.3623 ms of the 4.9927 the byte-pattern route spends on
/// a 7.34 MB input. This reads one table entry and one word operation a byte.
///
/// A position is a leaf, and the state is the set of positions that could
/// consume the next byte, held in one word. Two tables decide a step: `accept`
/// says which positions take a given byte, `follow` which positions can come
/// after one. There is no state to construct and none to cap, so no pattern
/// this accepts can explode it.
///
/// [`BytePat::automaton`] refuses everything else, and the caller falls back to
/// the tree walk, which answers every pattern.
pub struct ByteAutomaton {
    /// Which positions accept each byte.
    accept: Box<[u64; 256]>,
    /// Which positions can follow each position.
    follow: Vec<u64>,
    /// The positions a match can open at.
    first: u64,
    /// The positions a match can close at.
    last: u64,
    /// Whether the pattern matches the empty token.
    nullable: bool,
}

/// The most positions one word of state holds. A pattern with more falls back
/// to the tree walk, which has no such limit.
const MAX_POSITIONS: usize = 64;

/// What one position tests.
enum ByteTest {
    /// Exactly this byte.
    Byte(u8),
    /// One of `\d`, `\w`, `\s` or a negation, which are ASCII and one byte.
    Builtin(ByteClassKind),
    /// An inclusive ASCII range of a positive class.
    Ranges(Vec<(u8, u8)>),
}

/// The positions built so far and what can follow each.
struct Positions {
    tests: Vec<ByteTest>,
    follow: Vec<u64>,
}

impl Positions {
    /// Record a leaf, reporting it as a sub-pattern: never nullable, opening
    /// and closing at itself.
    fn leaf(&mut self, test: ByteTest) -> Option<(bool, u64, u64)> {
        if self.tests.len() == MAX_POSITIONS {
            return None;
        }
        let bit = 1u64 << self.tests.len();
        self.tests.push(test);
        self.follow.push(0);
        Some((false, bit, bit))
    }
}

/// The positions of `p`, with `follow` filled in: whether it matches empty,
/// where it can open, and where it can close.
fn positions_of(p: &BytePat, b: &mut Positions) -> Option<(bool, u64, u64)> {
    match p {
        BytePat::Empty => Some((true, 0, 0)),
        // A byte outside ASCII is left to the tree walk. A class and `.` read a
        // character there, and a pattern mixing the two readings is one this
        // has no reason to be trusted about.
        BytePat::Byte(x) if *x < 0x80 => b.leaf(ByteTest::Byte(*x)),
        BytePat::Builtin(k) => b.leaf(ByteTest::Builtin(*k)),
        BytePat::Class(ranges, false) => {
            let mut rs = Vec::with_capacity(ranges.len());
            for &(lo, hi) in ranges {
                if lo > '\u{7f}' || hi > '\u{7f}' {
                    return None;
                }
                rs.push((lo as u8, hi as u8));
            }
            b.leaf(ByteTest::Ranges(rs))
        }
        BytePat::Concat(v) => {
            let (mut nullable, mut first, mut last) = (true, 0u64, 0u64);
            for part in v {
                let (n, f, l) = positions_of(part, b)?;
                for i in set_bits(last) {
                    b.follow[i] |= f;
                }
                if nullable {
                    first |= f;
                }
                last = if n { last | l } else { l };
                nullable &= n;
            }
            Some((nullable, first, last))
        }
        BytePat::Alt(v) => {
            let (mut nullable, mut first, mut last) = (false, 0u64, 0u64);
            for part in v {
                let (n, f, l) = positions_of(part, b)?;
                nullable |= n;
                first |= f;
                last |= l;
            }
            Some((nullable, first, last))
        }
        BytePat::Star(p) => {
            let (_, f, l) = positions_of(p, b)?;
            for i in set_bits(l) {
                b.follow[i] |= f;
            }
            Some((true, f, l))
        }
        BytePat::Plus(p) => {
            let (n, f, l) = positions_of(p, b)?;
            for i in set_bits(l) {
                b.follow[i] |= f;
            }
            Some((n, f, l))
        }
        BytePat::Opt(p) => {
            let (_, f, l) = positions_of(p, b)?;
            Some((true, f, l))
        }
        // A bounded repeat is its copies written out, which is what gives each
        // one its own positions; an open one closes with a star.
        BytePat::Repeat(p, lo, hi) => {
            let mut parts: Vec<BytePat> = Vec::new();
            for _ in 0..*lo {
                parts.push((**p).clone());
            }
            match hi {
                Some(hi) => {
                    for _ in *lo..*hi {
                        parts.push(BytePat::Opt(p.clone()));
                    }
                }
                None => parts.push(BytePat::Star(p.clone())),
            }
            positions_of(&BytePat::Concat(parts), b)
        }
        BytePat::Group(inner, _) | BytePat::Lazy(inner) => positions_of(inner, b),
        // An assertion reads the bytes around a position, which a machine
        // stepping one byte at a time does not keep.
        BytePat::Byte(_)
        | BytePat::Any
        | BytePat::AnyButLineFeed
        | BytePat::Property(..)
        | BytePat::Class(_, true)
        | BytePat::Mixed { .. }
        | BytePat::Look(_)
        | BytePat::LookAhead { .. }
        | BytePat::LookBehind { .. }
        | BytePat::BackRef { .. }
        | BytePat::Atomic(_) => None,
    }
}

/// The indices of the set bits of `mask`, low to high.
fn set_bits(mask: u64) -> impl Iterator<Item = usize> {
    std::iter::successors((mask != 0).then_some(mask), |m| {
        let next = *m & (*m - 1);
        (next != 0).then_some(next)
    })
    .map(|m| m.trailing_zeros() as usize)
}

impl ByteAutomaton {
    /// Whether the pattern matches the whole of `text`.
    ///
    /// Answers what [`BytePat::matches_whole`] answers for every pattern
    /// [`BytePat::automaton`] accepts.
    #[must_use]
    pub fn matches_whole(&self, text: &[u8]) -> bool {
        let Some((&last_byte, head)) = text.split_last() else {
            return self.nullable;
        };
        let mut cur = self.first;
        for &byte in head {
            cur &= self.accept[byte as usize];
            if cur == 0 {
                return false;
            }
            cur = self.step(cur);
        }
        cur & self.accept[last_byte as usize] & self.last != 0
    }

    /// How many positions the automaton holds.
    #[must_use]
    pub(crate) fn positions(&self) -> usize {
        self.follow.len()
    }

    /// Whether the pattern matches the empty string.
    #[must_use]
    pub(crate) fn is_nullable(&self) -> bool {
        self.nullable
    }

    /// One byte of a search, in which a match can start at every byte.
    /// `alive` holds the positions a match that has begun can take its next
    /// byte at. The answer is the positions alive after `byte`, and whether
    /// a match ends at it.
    #[must_use]
    pub(crate) fn advance(&self, alive: u64, byte: u8) -> (u64, bool) {
        let took = (alive | self.first) & self.accept[byte as usize];
        (self.step(took), took & self.last != 0)
    }

    /// The positions reachable after the ones in `cur` have each consumed a
    /// byte.
    #[inline]
    fn step(&self, cur: u64) -> u64 {
        let (mut m, mut out) = (cur, 0u64);
        while m != 0 {
            out |= self.follow[m.trailing_zeros() as usize];
            m &= m - 1;
        }
        out
    }
}

impl BytePat {
    /// A byte machine for this pattern, or `None` where a leaf reads a
    /// character rather than an ASCII byte, or there are more positions than
    /// one word of state holds.
    ///
    /// `.`, `\p{...}`, a negated class, a class reaching past ASCII and a
    /// literal byte past ASCII are each refused: those read a character, and a
    /// machine stepping bytes would answer a different question from the tree
    /// walk about a token carrying one.
    #[must_use]
    pub fn automaton(&self) -> Option<ByteAutomaton> {
        let mut b = Positions { tests: Vec::new(), follow: Vec::new() };
        let (nullable, first, last) = positions_of(self, &mut b)?;
        let mut accept = Box::new([0u64; 256]);
        for (i, test) in b.tests.iter().enumerate() {
            let bit = 1u64 << i;
            for (byte, slot) in accept.iter_mut().enumerate() {
                let byte = byte as u8;
                let takes = match test {
                    ByteTest::Byte(x) => byte == *x,
                    ByteTest::Builtin(k) => builtin_match(*k, byte),
                    ByteTest::Ranges(rs) => {
                        byte < 0x80 && rs.iter().any(|&(lo, hi)| byte >= lo && byte <= hi)
                    }
                };
                if takes {
                    *slot |= bit;
                }
            }
        }
        Some(ByteAutomaton { accept, follow: b.follow, first, last, nullable })
    }
}

/// Whether the ASCII escape `kind` takes the byte `b`.
pub(crate) fn builtin_match(kind: ByteClassKind, b: u8) -> bool {
    match kind {
        ByteClassKind::Digit => b.is_ascii_digit(),
        ByteClassKind::NotDigit => !b.is_ascii_digit(),
        ByteClassKind::Word => b == b'_' || b.is_ascii_alphanumeric(),
        ByteClassKind::NotWord => !(b == b'_' || b.is_ascii_alphanumeric()),
        ByteClassKind::Space => b.is_ascii_whitespace(),
        ByteClassKind::NotSpace => !b.is_ascii_whitespace(),
        ByteClassKind::Alpha => b.is_ascii_alphabetic(),
        ByteClassKind::Lower => b.is_ascii_lowercase(),
        ByteClassKind::Upper => b.is_ascii_uppercase(),
        ByteClassKind::Hex => b.is_ascii_hexdigit(),
    }
}

/// The ranges a backslash escape stands for as a member of a class, or
/// `None` for a letter that is no escape a class takes.
fn class_escape(c: u8) -> Option<Vec<(char, char)>> {
    Some(match c {
        b'd' => vec![('0', '9')],
        b'w' => vec![('0', '9'), ('A', 'Z'), ('_', '_'), ('a', 'z')],
        b's' => vec![('\t', '\n'), ('\x0C', '\r'), (' ', ' ')],
        b'a' => vec![('A', 'Z'), ('a', 'z')],
        b'l' => vec![('a', 'z')],
        b'u' => vec![('A', 'Z')],
        b'h' => vec![('0', '9'), ('A', 'F'), ('a', 'f')],
        _ => return None,
    })
}

/// Why `\u` followed by four hex digits is refused: in a regex it is a
/// Unicode escape for one character, and a byte-pattern has no such escape.
const UNICODE_ESCAPE: &str = "\\u followed by four hex digits is a Unicode escape in other tools, and TREX has none; write the character itself, or (\\u) for an uppercase letter followed by hex digits";

/// Why `\u{` is refused inside a class: inside a class `{` is not a count,
/// so `\u{` there can only be a Unicode escape copied from a regex.
const UNICODE_BRACE_IN_CLASS: &str = "\\u{ in a class is a Unicode escape in other tools, and TREX has none; write the character itself, or \\u\\{ for an uppercase letter and a brace";

/// Why `^`, `$`, `\A` and `\z` are refused inside a token.
const ANCHORS: &str = "a regular expression between backticks takes no `^`, `$`, `\\A` or `\\z`, since it always matches a whole token; write \\^ or \\$ for the character, or ^ and $ outside of the backticks for the start and the end of a line";

/// Why lookaround is refused between backticks.
const LOOKAROUND: &str = "a regular expression between backticks takes no lookaround, `(?=`, `(?!`, `(?<=` or `(?<!`, since it reads only its own token; \\b and \\B are its only conditions, and a regular expression that is the whole pattern takes lookaround too";

/// Why an atomic group is refused between backticks.
const ATOMIC: &str = "a regular expression between backticks takes no atomic group, `(?>`, since it always matches a whole token; a regular expression that is the whole pattern takes one";

/// Why what follows `\g` is refused.
const REFERENCE_BY_G: &str = "\\g takes a group's number, as \\g1 or \\g{1}, a count back, as \\g{-1}, or a name, as \\g{name}";

/// Why `\g<N>` is refused.
const SUBROUTINE: &str = "\\g<...> calls a group as a subroutine in PCRE and Ruby, and TREX has no subroutine calls; write \\g{N} for the text that group N matched";

/// Why three octal digits after a backslash are refused.
const OCTAL_ESCAPE: &str = "three octal digits after a backslash are one byte in other tools, and TREX has no octal escape; write \\xHH for the byte, or \\g{N} for a group followed by a digit";

/// Why a pattern whose last character is a backslash is refused, in a token
/// pattern too.
pub(crate) const LONE_BACKSLASH: &str = "the '\\' at the end needs a character after it; for the character itself, write \\\\";

/// Why a count whose second number is less than its first is refused, in a
/// token pattern too.
pub(crate) fn count_out_of_order(first: usize, second: usize) -> String {
    format!("the count {{{first},{second}}} has its numbers in the wrong order; write {{{second},{first}}}")
}

/// Why a class of characters or a set of tokens with no `]` is refused.
pub(crate) const OPEN_CLASS: &str = "expected ']'";

/// Why a lookbehind that can take any length is refused.
const UNBOUNDED_LOOKBEHIND: &str = "a lookbehind's longest match must be bounded, so that a search knows how far back it reads, and this one has no bound; limit its quantifiers with {m,n}";

/// Why `\x` with no byte or code point after it is refused.
const HEX_ESCAPE: &str = "\\x takes two hex digits, one byte, as \\xE9, or a code point in braces, one character, as \\x{E9}";

/// Why a range from a character to a byte past ASCII is refused.
const RANGE_OF_A_CHARACTER_AND_A_BYTE: &str = "a range in a class goes from one character to another, as [a-z] or [\\x{80}-\\x{FF}], or from one byte past ASCII to another, as [\\x80-\\xFF], and not from a character to a byte";

/// The byte a control escape's letter names: `\n`, `\t`, `\r`, `\f` or `\v`.
fn control_byte(letter: u8) -> u8 {
    match letter {
        b'n' => b'\n',
        b't' => b'\t',
        b'r' => b'\r',
        b'f' => 0x0C,
        _ => 0x0B,
    }
}

/// The value of `d`, which the caller has checked is a hex digit.
fn hex_value(d: u8) -> u32 {
    u32::from(match d {
        b'0'..=b'9' => d - b'0',
        b'a'..=b'f' => d - b'a' + 10,
        _ => d - b'A' + 10,
    })
}

/// The atom matching the bytes of `c`.
fn char_bytes(c: char) -> BytePat {
    let mut buf = [0u8; MAX_CHAR_BYTES];
    let bytes = c.encode_utf8(&mut buf).as_bytes();
    match bytes {
        [b] => BytePat::Byte(*b),
        _ => BytePat::Concat(bytes.iter().map(|&b| BytePat::Byte(b)).collect()),
    }
}

/// Whether `c` is a word character to `\b` and `\B`: a letter or a digit of
/// any script, as `\p{L}` and `\p{N}` read them, or `_`.
#[must_use]
pub(crate) fn is_word_char(c: char) -> bool {
    c == '_' || UnicodeClass::Letter.holds(c) || UnicodeClass::Number.holds(c)
}

/// Whether the character starting at `at` of `text` is a word character; a
/// stray byte and the text's end are not.
#[must_use]
pub(crate) fn word_at(text: &[u8], at: usize) -> bool {
    next_char(text, at).is_some_and(|(c, _)| is_word_char(c))
}

/// Whether the character ending at `at` of `text` is a word character; a
/// stray byte and the text's start are not.
#[must_use]
pub(crate) fn word_before(text: &[u8], at: usize) -> bool {
    (1..=MAX_CHAR_BYTES).take_while(|&width| width <= at).find_map(|width| match next_char(text, at - width) {
        Some((c, w)) if w == width => Some(is_word_char(c)),
        _ => None,
    }) == Some(true)
}

/// Whether `look` holds at position `at` of `text`, the text's edges being
/// the input's.
#[must_use]
pub(crate) fn look_holds(look: Look, text: &[u8], at: usize) -> bool {
    match look {
        Look::Start => at == 0,
        Look::End => at == text.len(),
        Look::LineStart => at == 0 || text.get(at - 1) == Some(&b'\n'),
        Look::LineEnd => at == text.len() || text.get(at) == Some(&b'\n'),
        Look::WordBoundary => word_before(text, at) != word_at(text, at),
        Look::NotWordBoundary => word_before(text, at) == word_at(text, at),
        Look::NoWordBefore => !crate::posix::word_character_before(text, at),
        Look::NoWordAfter => !crate::posix::word_character_at(text, at),
    }
}

/// One past the last byte [`look_holds`] reads to answer at `at` of `text`;
/// past the end of `text` where the answer turns on a byte still to come.
#[must_use]
pub(crate) fn look_read_end(look: Look, text: &[u8], at: usize) -> usize {
    match look {
        Look::Start => 0,
        Look::LineStart | Look::NoWordBefore => at,
        Look::End | Look::LineEnd => at + 1,
        Look::WordBoundary | Look::NotWordBoundary | Look::NoWordAfter => char_read_end(text, at),
    }
}

/// The characters `c` folds with under `fold`, in character order and `c`
/// among them, each as a class's range of one, where it folds with another.
/// Under simple folding they are the characters with its folding in
/// Unicode's CaseFolding.txt, so `k` folds with `K` and the Kelvin sign; under
/// ASCII folding an ASCII letter folds with its other case and nothing else.
fn fold_class(c: char, fold: ByteFold) -> Option<Vec<(char, char)>> {
    match fold {
        ByteFold::Simple => crate::casefold::class(c).map(|set| set.iter().map(|&f| (f, f)).collect()),
        ByteFold::Ascii if c.is_ascii_alphabetic() => {
            let (upper, lower) = (c.to_ascii_uppercase(), c.to_ascii_lowercase());
            Some(vec![(upper, upper), (lower, lower)])
        }
        ByteFold::Ascii => None,
    }
}

/// Whether `a` and `b` are one character under `fold`.
pub(crate) fn folds_with(a: char, b: char, fold: ByteFold) -> bool {
    match fold {
        ByteFold::Ascii => a.eq_ignore_ascii_case(&b),
        ByteFold::Simple => crate::casefold::simple(a) == crate::casefold::simple(b),
    }
}

/// `ranges` with every character in them joined by those it folds with under
/// `fold`, sorted and merged.
pub(crate) fn fold_ranges(ranges: &[(char, char)], fold: ByteFold) -> Vec<(char, char)> {
    let mut out = ranges.to_vec();
    match fold {
        ByteFold::Ascii => {
            for &(lo, hi) in ranges {
                let (from, to) = (lo.max('A'), hi.min('Z'));
                if from <= to {
                    out.push((from.to_ascii_lowercase(), to.to_ascii_lowercase()));
                }
                let (from, to) = (lo.max('a'), hi.min('z'));
                if from <= to {
                    out.push((from.to_ascii_uppercase(), to.to_ascii_uppercase()));
                }
            }
        }
        ByteFold::Simple => {
            // A range within ASCII is read a character at a time. The wider
            // ranges are read together, each set of characters with one
            // folding joining where a range holds one of them.
            let mut wider = Vec::new();
            for &(lo, hi) in ranges {
                if hi.is_ascii() {
                    out.extend((lo..=hi).filter_map(crate::casefold::class).flatten().map(|&c| (c, c)));
                } else {
                    wider.push((lo, hi));
                }
            }
            if !wider.is_empty() {
                let wider = merge_ranges(wider);
                let held = |c: char| {
                    let at = wider.partition_point(|&(_, hi)| hi < c);
                    wider.get(at).is_some_and(|&(lo, _)| lo <= c)
                };
                for set in crate::casefold::classes() {
                    if set.iter().any(|&c| held(c)) {
                        out.extend(set.iter().map(|&c| (c, c)));
                    }
                }
            }
        }
    }
    merge_ranges(out)
}

/// `ranges` sorted, with overlapping and touching ranges joined.
pub(crate) fn merge_ranges(mut ranges: Vec<(char, char)>) -> Vec<(char, char)> {
    ranges.sort_unstable();
    let mut out: Vec<(char, char)> = Vec::with_capacity(ranges.len());
    for (lo, hi) in ranges {
        match out.last_mut() {
            Some(last) if u32::from(lo) <= u32::from(last.1).saturating_add(1) => last.1 = last.1.max(hi),
            _ => out.push((lo, hi)),
        }
    }
    out
}

/// The characters `class` holds, as sorted ranges, computed once a class.
#[must_use]
pub(crate) fn property_ranges(class: UnicodeClass) -> &'static [(char, char)] {
    static TABLES: [crate::set_once::SetOnce<Vec<(char, char)>>; 7] = [const { crate::set_once::SetOnce::new() }; 7];
    let slot = match class {
        UnicodeClass::Letter => 0,
        UnicodeClass::Number => 1,
        UnicodeClass::Alphanumeric => 2,
        UnicodeClass::Uppercase => 3,
        UnicodeClass::Lowercase => 4,
        UnicodeClass::Whitespace => 5,
        UnicodeClass::Control => 6,
    };
    TABLES[slot].get_or_build(|| {
        let mut out: Vec<(char, char)> = Vec::new();
        for c in (0..=0x10FFFF_u32).filter_map(char::from_u32).filter(|&c| class.holds(c)) {
            match out.last_mut() {
                Some(last) if u32::from(last.1) + 1 == u32::from(c) => last.1 = c,
                _ => out.push((c, c)),
            }
        }
        out
    })
}

/// Why a `+` after a quantifier is refused between backticks.
const POSSESSIVE: &str = "a regular expression between backticks takes no possessive quantifier; write the quantifier without the + after it, or \\+ for a plus sign; a regular expression that is the whole pattern takes one";

/// Whether the bytes at `at` are a count: `{m}`, `{m,}` or `{m,n}`.
fn count_at(s: &[u8], at: usize) -> bool {
    let digits = |from: usize| s.get(from..).map_or(0, |t| t.iter().take_while(|b| b.is_ascii_digit()).count());
    if s.get(at) != Some(&b'{') {
        return false;
    }
    let m = digits(at + 1);
    if m == 0 {
        return false;
    }
    let mut end = at + 1 + m;
    if s.get(end) == Some(&b',') {
        end += 1 + digits(end + 1);
    }
    s.get(end) == Some(&b'}')
}

/// Why an escape such as `\d` or a POSIX name cannot be either end of a
/// range.
const RANGE_OF_A_SET: &str = "each end of a range in a class is one character, and an escape such as \\d or a POSIX name such as [:alpha:] matches many; to put a hyphen in the class, write it last or as \\-";

/// Whether the four bytes at `at` are hex digits.
fn hex4_at(s: &[u8], at: usize) -> bool {
    s.get(at..at + 4).is_some_and(|h| h.iter().all(u8::is_ascii_hexdigit))
}

/// The POSIX class names a class takes as `[:name:]`.
const POSIX_NAMES: &str = "alnum alpha blank cntrl digit graph lower print punct space upper word xdigit";

/// The ranges of the ASCII POSIX class `name`, or `None` for a name that is
/// none.
fn posix_class(name: &str) -> Option<Vec<(char, char)>> {
    Some(match name {
        "alnum" => vec![('0', '9'), ('A', 'Z'), ('a', 'z')],
        "alpha" => vec![('A', 'Z'), ('a', 'z')],
        "blank" => vec![('\t', '\t'), (' ', ' ')],
        "cntrl" => vec![('\0', '\x1F'), ('\x7F', '\x7F')],
        "digit" => vec![('0', '9')],
        "graph" => vec![('!', '~')],
        "lower" => vec![('a', 'z')],
        "print" => vec![(' ', '~')],
        "punct" => vec![('!', '/'), (':', '@'), ('[', '`'), ('{', '~')],
        "space" => vec![('\t', '\r'), (' ', ' ')],
        "upper" => vec![('A', 'Z')],
        "word" => vec![('0', '9'), ('A', 'Z'), ('_', '_'), ('a', 'z')],
        "xdigit" => vec![('0', '9'), ('A', 'F'), ('a', 'f')],
        _ => return None,
    })
}

fn class_match(c: char, ranges: &[(char, char)], negated: bool) -> bool {
    let inside = ranges.iter().any(|&(lo, hi)| c >= lo && c <= hi);
    inside != negated
}

/// Decode the character starting at `at`, with how many bytes it took.
///
/// `None` where no character starts there: a continuation byte, a lead byte
/// no character uses, a truncated sequence, an overlong form, which spells a
/// value in more bytes than its UTF-8 form takes, or a value that is not a
/// character. That is the reading rather than a dropped error - a token
/// carrying malformed bytes fails a character class instead of panicking or
/// matching a lone byte, so a pattern can never half-match its way into the
/// middle of a character.
pub(crate) fn next_char(text: &[u8], at: usize) -> Option<(char, usize)> {
    let lead = *text.get(at)?;
    let (width, mut code) = match lead {
        0x00..=0x7f => return Some((char::from(lead), 1)),
        0xc2..=0xdf => (2usize, u32::from(lead & 0x1f)),
        0xe0..=0xef => (3, u32::from(lead & 0x0f)),
        0xf0..=0xf4 => (4, u32::from(lead & 0x07)),
        _ => return None,
    };
    for k in 1..width {
        let b = *text.get(at + k)?;
        if b & 0xc0 != 0x80 {
            return None;
        }
        code = (code << 6) | u32::from(b & 0x3f);
    }
    // C0 and C1 lead only overlong two-byte forms and are refused above; a
    // longer form is overlong where its value fits in fewer bytes.
    let least = match width {
        3 => 0x800,
        4 => 0x1_0000,
        _ => 0,
    };
    if code < least {
        return None;
    }
    char::from_u32(code).map(|c| (c, width))
}

/// One past the last byte [`next_char`] reads at `at`; past the end of `text`
/// where its answer turns on a byte still to come.
#[must_use]
pub(crate) fn char_read_end(text: &[u8], at: usize) -> usize {
    let width = match text.get(at) {
        None => return at + 1,
        Some(0xc2..=0xdf) => 2,
        Some(0xe0..=0xef) => 3,
        Some(0xf0..=0xf4) => 4,
        Some(_) => 1,
    };
    (1..width).find(|&k| text.get(at + k).is_none_or(|b| b & 0xc0 != 0x80)).map_or(at + width, |k| at + k + 1)
}

/// The longest a single character can be, in bytes. What a class or `.` costs
/// a caller sizing a window from [`BytePat::max_len`].
const MAX_CHAR_BYTES: usize = 4;

fn dedup(mut positions: Vec<usize>) -> Vec<usize> {
    positions.sort_unstable();
    positions.dedup();
    positions
}

/// Where an assertion finds the characters around the bytes that a pattern is
/// matched against.
trait Around: Copy {
    /// Whether `look` is true at `at` of `text`.
    fn holds(self, look: Look, text: &[u8], at: usize) -> bool;
}

/// The bytes are the whole text, so a word ends at each of its ends.
#[derive(Clone, Copy)]
struct Alone;

impl Around for Alone {
    fn holds(self, look: Look, text: &[u8], at: usize) -> bool {
        look_holds(look, text, at)
    }
}

/// The bytes are the part of `input` from `start` on, and `\b` and `\B` read
/// `input`.
#[derive(Clone, Copy)]
struct Inside<'t> {
    input: &'t [u8],
    start: usize,
}

impl Around for Inside<'_> {
    fn holds(self, look: Look, text: &[u8], at: usize) -> bool {
        match look {
            Look::WordBoundary | Look::NotWordBoundary => look_holds(look, self.input, self.start + at),
            Look::Start | Look::End | Look::LineStart | Look::LineEnd | Look::NoWordBefore | Look::NoWordAfter => look_holds(look, text, at),
        }
    }
}

/// The set of end positions reachable by matching `p` from each start
/// position in `starts` over `text`, in ascending order.
fn reach<A: Around>(p: &BytePat, text: &[u8], starts: Vec<usize>, around: A) -> Vec<usize> {
    match p {
        BytePat::Empty => dedup(starts),
        BytePat::Byte(b) => one_byte(starts, text, |c| c == *b),
        // `.` and the classes step a character, so they never land inside
        // one; the built-ins stay ASCII and step a byte. See the header.
        BytePat::Any => one_char(starts, text, |_| true),
        BytePat::Class(ranges, neg) => one_char(starts, text, |c| class_match(c, ranges, *neg)),
        BytePat::Property(class, neg) => {
            one_char(starts, text, |c| class.holds(c) != *neg)
        }
        BytePat::Builtin(kind) => one_byte(starts, text, |c| builtin_match(*kind, c)),
        BytePat::Concat(parts) => {
            parts.iter().fold(dedup(starts), |acc, part| reach(part, text, acc, around))
        }
        BytePat::Alt(parts) => {
            let mut out = Vec::new();
            for part in parts {
                out.extend(reach(part, text, starts.clone(), around));
            }
            dedup(out)
        }
        BytePat::Opt(inner) => {
            let mut out = starts.clone();
            out.extend(reach(inner, text, starts, around));
            dedup(out)
        }
        BytePat::Star(inner) => closure(inner, text, starts, around),
        BytePat::Plus(inner) => {
            let once = reach(inner, text, starts, around);
            closure(inner, text, once, around)
        }
        BytePat::Repeat(inner, m, n) => repeat(inner, *m, *n, text, starts, around),
        BytePat::AnyButLineFeed => one_char(starts, text, |c| c != '\n'),
        BytePat::Mixed { chars, bytes, negated } => mixed(starts, text, chars, bytes, *negated),
        BytePat::Look(look) => dedup(starts.into_iter().filter(|&s| around.holds(*look, text, s)).collect()),
        // The match is the whole token, so a group and either reading of a
        // quantifier reach the same ends.
        BytePat::Group(inner, _) | BytePat::Lazy(inner) => reach(inner, text, starts, around),
        // A raw search's own constructs, which [`crate::byte_search`] runs and
        // no token's byte-pattern holds, match nothing here.
        BytePat::LookAhead { .. } | BytePat::LookBehind { .. } | BytePat::BackRef { .. } | BytePat::Atomic(_) => Vec::new(),
    }
}

/// Whether `b` is among the byte ranges `bytes`.
fn byte_in(b: u8, bytes: &[(u8, u8)]) -> bool {
    bytes.iter().any(|&(lo, hi)| b >= lo && b <= hi)
}

/// [`BytePat::Mixed`] inside a token: a byte it names steps that byte, and a
/// character it names, or negated one it does not, steps the character.
/// Malformed bytes match nothing negated, as in every class inside a token.
fn mixed(starts: Vec<usize>, text: &[u8], chars: &[(char, char)], bytes: &[(u8, u8)], negated: bool) -> Vec<usize> {
    let mut out = Vec::new();
    for s in starts {
        if !negated && text.get(s).is_some_and(|&b| byte_in(b, bytes)) {
            out.push(s + 1);
        }
        if let Some((c, width)) = next_char(text, s)
            && class_match(c, chars, negated)
        {
            out.push(s + width);
        }
    }
    dedup(out)
}

fn one_byte(starts: Vec<usize>, text: &[u8], pred: impl Fn(u8) -> bool) -> Vec<usize> {
    let mut out = Vec::new();
    for s in starts {
        if s < text.len() && pred(text[s]) {
            out.push(s + 1);
        }
    }
    dedup(out)
}

/// Step one character, advancing by however many bytes it occupies.
fn one_char(starts: Vec<usize>, text: &[u8], pred: impl Fn(char) -> bool) -> Vec<usize> {
    let mut out = Vec::new();
    for s in starts {
        if let Some((c, width)) = next_char(text, s)
            && pred(c)
        {
            out.push(s + width);
        }
    }
    dedup(out)
}

fn closure<A: Around>(inner: &BytePat, text: &[u8], starts: Vec<usize>, around: A) -> Vec<usize> {
    let mut seen = dedup(starts);
    let mut frontier = seen.clone();
    loop {
        let next = reach(inner, text, frontier, around);
        let fresh: Vec<usize> = next.into_iter().filter(|q| !seen.contains(q)).collect();
        if fresh.is_empty() {
            break;
        }
        for q in &fresh {
            seen.push(*q);
        }
        frontier = fresh;
    }
    dedup(seen)
}

fn repeat<A: Around>(
    inner: &BytePat,
    m: usize,
    n: Option<usize>,
    text: &[u8],
    starts: Vec<usize>,
    around: A,
) -> Vec<usize> {
    let mut cur = dedup(starts);
    for _ in 0..m {
        cur = reach(inner, text, cur, around);
        if cur.is_empty() {
            return cur;
        }
    }
    match n {
        None => closure(inner, text, cur, around),
        Some(nn) => {
            let mut acc = cur.clone();
            let mut frontier = cur;
            for _ in m..nn {
                let next = reach(inner, text, frontier, around);
                let fresh: Vec<usize> = next.into_iter().filter(|q| !acc.contains(q)).collect();
                if fresh.is_empty() {
                    break;
                }
                for q in &fresh {
                    acc.push(*q);
                }
                frontier = fresh;
            }
            dedup(acc)
        }
    }
}

/// A set of positions in a text of at most [`BITSET_TEXT_MAX`] bytes: bit
/// `i` set means position `i`, from the start to one past the last byte.
type Bits = u128;

/// The longest text whose positions fit [`Bits`]. A token is far shorter
/// but for a blob, which takes the vector form.
const BITSET_TEXT_MAX: usize = (Bits::BITS - 1) as usize;

/// [`reach`] over [`Bits`]: the same end positions, with no vector built
/// at any node. The matcher runs once per token the engine offers a
/// byte-pattern atom, and the vector form's allocation and sort at every
/// node cost more than the match.
fn reach_bits<A: Around>(p: &BytePat, text: &[u8], starts: Bits, around: A) -> Bits {
    if starts == 0 {
        return 0;
    }
    match p {
        BytePat::Empty => starts,
        BytePat::Byte(b) => step_byte(starts, text, |c| c == *b),
        BytePat::Any => step_char(starts, text, |_| true),
        BytePat::Class(ranges, neg) => step_char(starts, text, |c| class_match(c, ranges, *neg)),
        BytePat::Property(class, neg) => step_char(starts, text, |c| class.holds(c) != *neg),
        BytePat::Builtin(kind) => step_byte(starts, text, |c| builtin_match(*kind, c)),
        BytePat::Concat(parts) => parts.iter().fold(starts, |acc, part| reach_bits(part, text, acc, around)),
        BytePat::Alt(parts) => parts.iter().fold(0, |acc, part| acc | reach_bits(part, text, starts, around)),
        BytePat::Opt(inner) => starts | reach_bits(inner, text, starts, around),
        BytePat::Star(inner) => closure_bits(inner, text, starts, around),
        BytePat::Plus(inner) => {
            let once = reach_bits(inner, text, starts, around);
            closure_bits(inner, text, once, around)
        }
        BytePat::Repeat(inner, m, n) => {
            let mut cur = starts;
            for _ in 0..*m {
                cur = reach_bits(inner, text, cur, around);
                if cur == 0 {
                    return 0;
                }
            }
            match n {
                None => closure_bits(inner, text, cur, around),
                Some(nn) => {
                    let mut acc = cur;
                    let mut frontier = cur;
                    for _ in *m..*nn {
                        let fresh = reach_bits(inner, text, frontier, around) & !acc;
                        if fresh == 0 {
                            break;
                        }
                        acc |= fresh;
                        frontier = fresh;
                    }
                    acc
                }
            }
        }
        BytePat::AnyButLineFeed => step_char(starts, text, |c| c != '\n'),
        BytePat::Mixed { chars, bytes, negated } => step_mixed(starts, text, chars, bytes, *negated),
        BytePat::Look(look) => {
            let mut out = 0;
            let mut rest = starts;
            while rest != 0 {
                let s = rest.trailing_zeros() as usize;
                rest &= rest - 1;
                if around.holds(*look, text, s) {
                    out |= 1 << s;
                }
            }
            out
        }
        BytePat::Group(inner, _) | BytePat::Lazy(inner) => reach_bits(inner, text, starts, around),
        // As in [`reach`].
        BytePat::LookAhead { .. } | BytePat::LookBehind { .. } | BytePat::BackRef { .. } | BytePat::Atomic(_) => 0,
    }
}

/// [`mixed`] over [`Bits`].
fn step_mixed(starts: Bits, text: &[u8], chars: &[(char, char)], bytes: &[(u8, u8)], negated: bool) -> Bits {
    let mut out = 0;
    let mut rest = starts;
    while rest != 0 {
        let s = rest.trailing_zeros() as usize;
        rest &= rest - 1;
        if !negated && text.get(s).is_some_and(|&b| byte_in(b, bytes)) {
            out |= 1 << (s + 1);
        }
        if let Some((c, width)) = next_char(text, s)
            && class_match(c, chars, negated)
        {
            out |= 1 << (s + width);
        }
    }
    out
}

fn step_byte(starts: Bits, text: &[u8], pred: impl Fn(u8) -> bool) -> Bits {
    let mut out = 0;
    let mut rest = starts;
    while rest != 0 {
        let s = rest.trailing_zeros() as usize;
        rest &= rest - 1;
        if s < text.len() && pred(text[s]) {
            out |= 1 << (s + 1);
        }
    }
    out
}

/// Step one character, advancing by however many bytes it occupies.
fn step_char(starts: Bits, text: &[u8], pred: impl Fn(char) -> bool) -> Bits {
    let mut out = 0;
    let mut rest = starts;
    while rest != 0 {
        let s = rest.trailing_zeros() as usize;
        rest &= rest - 1;
        if let Some((c, width)) = next_char(text, s)
            && pred(c)
        {
            out |= 1 << (s + width);
        }
    }
    out
}

fn closure_bits<A: Around>(inner: &BytePat, text: &[u8], starts: Bits, around: A) -> Bits {
    let mut seen = starts;
    let mut frontier = starts;
    loop {
        let fresh = reach_bits(inner, text, frontier, around) & !seen;
        if fresh == 0 {
            return seen;
        }
        seen |= fresh;
        frontier = fresh;
    }
}

/// Parse a byte-pattern from its source bytes as it is read between
/// backticks: matched against one token's bytes whole, a named group binding
/// the part of the token it took.
///
/// # Errors
///
/// Returns a message describing the first malformed construct.
pub fn parse(src: &[u8]) -> Result<BytePat, String> {
    parse_in(src, Mode::Token)
}

/// Parse a byte-pattern from its source bytes as a raw search over the
/// input's bytes, where anchors and every flag are read and a plain group
/// captures by number.
///
/// # Errors
///
/// Returns a message describing the first malformed construct.
pub fn parse_raw(src: &[u8]) -> Result<BytePat, String> {
    parse_in(src, Mode::Raw)
}

/// Parse a byte-pattern from its source bytes, read in `mode`.
///
/// # Errors
///
/// Returns a message describing the first malformed construct.
pub fn parse_in(src: &[u8], mode: Mode) -> Result<BytePat, String> {
    parse_in_to_depth(src, mode, crate::parser::NEST_LIMIT)
}

/// [`parse_in`] refusing a pattern that nests deeper than `limit` groups,
/// the whole pattern counting as one.
///
/// The parser, the raw search's compiler and every matcher descend the
/// pattern's tree recursively, so nesting depth is stack depth, and a refusal
/// at a stated depth is an error a caller can handle where an unbounded one
/// overflows the stack. [`parse_in`] takes [`crate::parser::NEST_LIMIT`], the
/// token parser's limit, and `examples/nest_ceiling` measures the depth each
/// reading's stack holds.
///
/// # Errors
///
/// Returns a message describing the first malformed construct, or naming
/// `limit` for a pattern nesting past it.
pub fn parse_in_to_depth(src: &[u8], mode: Mode, limit: u32) -> Result<BytePat, String> {
    parse_within(src, mode, 0, limit)
}

/// [`parse_in_to_depth`] for a byte-pattern written inside `outer` groups of
/// a token pattern, whose groups and the byte-pattern's count toward the same
/// `limit`, since both nest on one stack.
pub(crate) fn parse_within(src: &[u8], mode: Mode, outer: u32, limit: u32) -> Result<BytePat, String> {
    parse_from(src, mode, Flags::default(), outer, limit).map_err(|(_, msg)| msg)
}

/// A raw search read as [`parse_in_to_depth`] reads one, with `(?i)` in force
/// from its start where `fold` holds and `(?U)` where `swap_greed` does, as a
/// builder's knobs set them for the whole pattern; the source's own flags
/// still turn them off.
///
/// # Errors
///
/// Returns a message describing the first malformed construct, or naming
/// `limit` for a pattern nesting past it.
pub fn parse_raw_with(src: &[u8], limit: u32, fold: bool, swap_greed: bool) -> Result<BytePat, String> {
    parse_raw_at(src, limit, fold.then_some(ByteFold::Simple), swap_greed).map_err(|(_, msg)| msg)
}

/// [`parse_raw_with`] with the fold named, `(?ia)` in force from the start
/// under [`ByteFold::Ascii`], a refusal giving the byte the reading stopped
/// at beside its message.
pub(crate) fn parse_raw_at(src: &[u8], limit: u32, fold: Option<ByteFold>, swap_greed: bool) -> Result<BytePat, (usize, String)> {
    let flags = Flags { fold: fold.is_some(), ascii: fold == Some(ByteFold::Ascii), swap_greed, ..Flags::default() };
    parse_from(src, Mode::Raw, flags, 0, limit)
}

/// A raw search written inside `outer` groups of a token pattern, whose groups
/// count toward the same `limit`, with `(?U)` in force from its start where
/// `swap_greed` holds; a refusal gives the byte the reading stopped at.
pub(crate) fn parse_raw_within(src: &[u8], outer: u32, limit: u32, swap_greed: bool) -> Result<BytePat, (usize, String)> {
    parse_from(src, Mode::Raw, Flags { swap_greed, ..Flags::default() }, outer, limit)
}

/// The byte-pattern `src` read in `mode` under `flags` at its start, inside
/// `outer` groups of a token pattern, nesting at most `limit` deep; a
/// refusal gives the byte the reading stopped at.
fn parse_from(src: &[u8], mode: Mode, flags: Flags, outer: u32, limit: u32) -> Result<BytePat, (usize, String)> {
    let mut p = BParser {
        s: src,
        i: 0,
        mode,
        flags,
        groups: 0,
        names: Vec::new(),
        references: Vec::new(),
        unnamed: Vec::new(),
        behinds: Vec::new(),
        depth: outer,
        outer,
        limit,
    };
    match p.alt() {
        // Only a `)` that nothing opened ends the reading early.
        Ok(_) if p.i != p.s.len() => Err((p.i, "the ')' here closes nothing; for the character, write \\)".to_string())),
        Ok(mut pat) => {
            p.settle(&mut pat)?;
            Ok(pat)
        }
        Err(msg) => Err((p.i, msg)),
    }
}

/// Where the group numbers a reference by name holds until its name is found
/// begin: past any group a pattern opens.
const UNNAMED: usize = usize::MAX / 2;

/// `p` with each reference by name given its group's number: the `k`-th of
/// them numbered `UNNAMED + k` becomes `numbers[k]`.
fn name_references(p: &mut BytePat, numbers: &[usize]) {
    match p {
        BytePat::BackRef { group, .. } if *group >= UNNAMED => *group = numbers[*group - UNNAMED],
        BytePat::Concat(parts) | BytePat::Alt(parts) => parts.iter_mut().for_each(|q| name_references(q, numbers)),
        BytePat::Star(q) | BytePat::Plus(q) | BytePat::Opt(q) | BytePat::Repeat(q, ..) | BytePat::Group(q, _) | BytePat::Lazy(q) | BytePat::Atomic(q) => {
            name_references(q, numbers);
        }
        BytePat::LookAhead { body, .. } | BytePat::LookBehind { body, .. } => name_references(body, numbers),
        BytePat::Empty
        | BytePat::Byte(_)
        | BytePat::Any
        | BytePat::AnyButLineFeed
        | BytePat::Class(..)
        | BytePat::Property(..)
        | BytePat::Builtin(_)
        | BytePat::Mixed { .. }
        | BytePat::Look(_)
        | BytePat::BackRef { .. } => {}
    }
}

/// How many bytes a pattern takes: the fewest, and the most, `None` where no
/// number bounds it.
pub(crate) type ByteLengths = (usize, Option<usize>);

/// The body of each capturing group in a raw search, by number, which the
/// length of a reference to one turns on, and the lengths worked out so far.
pub(crate) struct Lengths<'p> {
    bodies: Vec<Option<&'p BytePat>>,
    known: Vec<Option<ByteLengths>>,
    /// The groups whose length is being worked out, so that a group holding a
    /// reference to itself reads as unbounded.
    open: Vec<bool>,
}

impl<'p> Lengths<'p> {
    /// The lengths in `p`, whose groups are numbered up to `groups`.
    pub(crate) fn of_pattern(p: &'p BytePat, groups: usize) -> Lengths<'p> {
        let mut bodies = vec![None; groups + 1];
        collect_bodies(p, &mut bodies);
        Lengths { bodies, known: vec![None; groups + 1], open: vec![false; groups + 1] }
    }

    /// The bytes group `k` takes: `None` for a number no group has.
    fn group(&mut self, k: usize) -> ByteLengths {
        if let Some(known) = self.known.get(k).copied().flatten() {
            return known;
        }
        let body = self.bodies.get(k).copied().flatten();
        let Some(body) = body.filter(|_| !self.open[k]) else { return (0, None) };
        self.open[k] = true;
        let lengths = self.of(body);
        self.open[k] = false;
        self.known[k] = Some(lengths);
        lengths
    }

    /// The bytes `p` takes.
    pub(crate) fn of(&mut self, p: &BytePat) -> ByteLengths {
        match p {
            BytePat::Empty | BytePat::Look(_) | BytePat::LookAhead { .. } | BytePat::LookBehind { .. } => (0, Some(0)),
            BytePat::Byte(_) | BytePat::Builtin(_) => (1, Some(1)),
            BytePat::Class(ranges, false) => {
                let least = ranges.iter().map(|&(lo, _)| lo.len_utf8()).min();
                let most = ranges.iter().map(|&(_, hi)| hi.len_utf8()).max();
                (least.unwrap_or(1), Some(most.unwrap_or(1)))
            }
            BytePat::Any | BytePat::AnyButLineFeed | BytePat::Class(_, true) | BytePat::Property(..) | BytePat::Mixed { .. } => (1, Some(MAX_CHAR_BYTES)),
            BytePat::Group(q, _) | BytePat::Lazy(q) | BytePat::Atomic(q) => self.of(q),
            BytePat::Concat(parts) => parts.iter().fold((0, Some(0)), |(least, most), q| {
                let (lo, hi) = self.of(q);
                (least.saturating_add(lo), most.zip(hi).and_then(|(a, b)| a.checked_add(b)))
            }),
            BytePat::Alt(parts) => {
                let each: Vec<ByteLengths> = parts.iter().map(|q| self.of(q)).collect();
                let least = each.iter().map(|&(lo, _)| lo).min();
                let most = each.iter().map(|&(_, hi)| hi).try_fold(0usize, |m, hi| hi.map(|h| m.max(h)));
                (least.unwrap_or(0), most)
            }
            BytePat::Opt(q) => (0, self.of(q).1),
            BytePat::Star(q) => (0, repeated(self.of(q).1, None)),
            BytePat::Plus(q) => {
                let (lo, hi) = self.of(q);
                (lo, repeated(hi, None))
            }
            BytePat::Repeat(q, low, high) => {
                let (lo, hi) = self.of(q);
                (lo.saturating_mul(*low), repeated(hi, *high))
            }
            // A reference takes the bytes its group took, and under `(?i)`
            // each character it folds with, which can differ in length. An
            // ASCII letter and its other case are a byte each.
            BytePat::BackRef { group, fold: None | Some(ByteFold::Ascii) } => self.group(*group),
            BytePat::BackRef { group, fold: Some(ByteFold::Simple) } => {
                let (lo, hi) = self.group(*group);
                (lo.div_ceil(MAX_CHAR_BYTES), hi.and_then(|h| h.checked_mul(MAX_CHAR_BYTES)))
            }
        }
    }
}

/// The most bytes `count` runs of a pattern taking at most `most` bytes take,
/// any number of runs where `count` is `None`.
fn repeated(most: Option<usize>, count: Option<usize>) -> Option<usize> {
    match (most, count) {
        (Some(0), _) => Some(0),
        (Some(m), Some(n)) => m.checked_mul(n),
        _ => None,
    }
}

/// A run of bytes every match of a pattern holds, and where a match that
/// holds it can start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HeldRun {
    /// The run's bytes.
    pub(crate) bytes: Vec<u8>,
    /// The fewest bytes from a match's start to the run.
    pub(crate) least: usize,
    /// The most, `None` where no count bounds it.
    pub(crate) most: Option<usize>,
    /// The bytes that can come between a match's start and the run, a bit a
    /// byte, `None` where any byte can.
    pub(crate) before: Option<[u64; 4]>,
    /// Whether a wide part comes ahead of the run, and after how many bytes.
    pub(crate) wide: Wide,
}

/// Whether a wide part comes between a match's start and a run: a part that
/// takes every byte but those it names, as a dot and a negated class do, or
/// whose bytes the pattern does not spell, as a property's and a reference's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wide {
    /// None does: each part ahead of the run names the bytes it takes.
    No,
    /// One does, the first after at most this many bytes of a match, `None`
    /// where no count bounds them.
    After(Option<usize>),
}

/// Each run of literal bytes every match of `p` holds, in the pattern's
/// order, `lengths` being the lengths in `p`: the bytes its top sequence
/// spells, through groups, the assertions between them and the first run of a
/// repeat that runs at least once. A run inside an alternation of several
/// branches, or under a repeat that may run no time, is certain of no match
/// and is not among them.
pub(crate) fn held_runs(p: &BytePat, lengths: &mut Lengths<'_>) -> Vec<HeldRun> {
    let mut walk = RunWalk { lengths, runs: Vec::new(), least: 0, most: Some(0), before: Some([0; 4]), wide: Wide::No, open: None };
    walk.read(p);
    walk.close();
    walk.runs
}

/// The walk that finds a pattern's held runs: what the part read so far
/// takes, and the run being read.
struct RunWalk<'w, 'p> {
    lengths: &'w mut Lengths<'p>,
    runs: Vec<HeldRun>,
    /// The fewest bytes the part read so far takes, the run being read left
    /// out.
    least: usize,
    /// The most, `None` where no count bounds it.
    most: Option<usize>,
    /// The bytes the part read so far can take, `None` where any byte.
    before: Option<[u64; 4]>,
    /// Whether the part read so far holds a wide part, and where its first
    /// begins.
    wide: Wide,
    /// The run being read, which the next literal byte extends.
    open: Option<HeldRun>,
}

impl RunWalk<'_, '_> {
    /// Reads `p`, a part every match takes in full, after what was read.
    fn read(&mut self, p: &BytePat) {
        match p {
            BytePat::Byte(b) => {
                let (least, most, before, wide) = (self.least, self.most, self.before, self.wide);
                self.open.get_or_insert_with(|| HeldRun { bytes: Vec::new(), least, most, before, wide }).bytes.push(*b);
            }
            // An assertion takes no byte, so the bytes around it stay
            // neighbors.
            BytePat::Empty | BytePat::Look(_) | BytePat::LookAhead { .. } | BytePat::LookBehind { .. } => {}
            BytePat::Concat(parts) => parts.iter().for_each(|part| self.read(part)),
            BytePat::Group(inner, _) | BytePat::Atomic(inner) | BytePat::Lazy(inner) => self.read(inner),
            BytePat::Alt(branches) if branches.len() == 1 => self.read(&branches[0]),
            // A repeat that runs at least once opens with one run of its
            // body, which every match takes. The runs after it are certain
            // of no match.
            BytePat::Plus(body) => {
                self.read(body);
                self.more(body, 0, None);
            }
            BytePat::Repeat(body, low, high) if *low >= 1 => {
                self.read(body);
                if (*low, *high) != (1, Some(1)) {
                    self.more(body, *low - 1, high.map(|high| high.saturating_sub(1)));
                }
            }
            uncertain => self.pass(uncertain),
        }
    }

    /// Passes `p`, a part that spells no certain byte: it ends the run being
    /// read, and what it takes comes before every later run.
    fn pass(&mut self, p: &BytePat) {
        self.close();
        self.widen(p);
        let (least, most) = self.lengths.of(p);
        self.least = self.least.saturating_add(least);
        self.most = self.most.zip(most).and_then(|(so_far, more)| so_far.checked_add(more));
        takes(p, &mut self.before);
    }

    /// Notes that the first wide part begins with `p`, the part about to be
    /// passed, where `p` holds one and none came before it.
    fn widen(&mut self, p: &BytePat) {
        if self.wide == Wide::No && is_wide(p) {
            self.wide = Wide::After(self.most);
        }
    }

    /// Passes from `fewest` to `most` more runs of `body`, after the one
    /// read.
    fn more(&mut self, body: &BytePat, fewest: usize, most: Option<usize>) {
        self.close();
        self.widen(body);
        let (least, longest) = self.lengths.of(body);
        self.least = self.least.saturating_add(least.saturating_mul(fewest));
        self.most = self.most.zip(repeated(longest, most)).and_then(|(so_far, more)| so_far.checked_add(more));
        takes(body, &mut self.before);
    }

    /// Ends the run being read: it is held, and its bytes come before every
    /// later run.
    fn close(&mut self) {
        let Some(run) = self.open.take() else { return };
        self.least = self.least.saturating_add(run.bytes.len());
        self.most = self.most.and_then(|most| most.checked_add(run.bytes.len()));
        if let Some(before) = &mut self.before {
            run.bytes.iter().for_each(|&byte| mark(before, byte));
        }
        self.runs.push(run);
    }
}

/// Sets the bit of `byte` in `bits`.
pub(crate) fn mark(bits: &mut [u64; 4], byte: u8) {
    bits[usize::from(byte >> 6)] |= 1 << (byte & 63);
}

/// Whether the bit of `byte` is set in `bits`.
pub(crate) fn marked(bits: &[u64; 4], byte: u8) -> bool {
    bits[usize::from(byte >> 6)] & (1 << (byte & 63)) != 0
}

/// Whether `p` holds a wide part: a dot, a negated class or escape, a
/// property, a class that mixes kinds, or a reference.
fn is_wide(p: &BytePat) -> bool {
    match p {
        BytePat::Any | BytePat::AnyButLineFeed | BytePat::Property(..) | BytePat::Mixed { .. } | BytePat::BackRef { .. } => true,
        BytePat::Class(_, negated) => *negated,
        BytePat::Builtin(kind) => matches!(kind, ByteClassKind::NotDigit | ByteClassKind::NotWord | ByteClassKind::NotSpace),
        BytePat::Empty | BytePat::Byte(_) | BytePat::Look(_) | BytePat::LookAhead { .. } | BytePat::LookBehind { .. } => false,
        BytePat::Concat(parts) | BytePat::Alt(parts) => parts.iter().any(is_wide),
        BytePat::Star(inner)
        | BytePat::Plus(inner)
        | BytePat::Opt(inner)
        | BytePat::Repeat(inner, ..)
        | BytePat::Group(inner, _)
        | BytePat::Lazy(inner)
        | BytePat::Atomic(inner) => is_wide(inner),
    }
}

/// Adds to `set` the bytes `p` can take, `set` turning to `None` where `p`
/// can take any byte.
fn takes(p: &BytePat, set: &mut Option<[u64; 4]>) {
    let Some(bits) = set else { return };
    match p {
        BytePat::Empty | BytePat::Look(_) | BytePat::LookAhead { .. } | BytePat::LookBehind { .. } => {}
        BytePat::Byte(b) => mark(bits, *b),
        BytePat::Builtin(kind) => (0..=u8::MAX).filter(|&b| builtin_match(*kind, b)).for_each(|b| mark(bits, b)),
        // A class takes the ASCII characters its ranges hold, or those they
        // leave out where it is negated, and any byte past ASCII where a
        // character past ASCII is among what it takes: such a character's
        // bytes are all past ASCII, and so is a stray byte.
        BytePat::Class(ranges, negated) => {
            let among = |b: u8| ranges.iter().any(|&(low, high)| low <= char::from(b) && char::from(b) <= high);
            (0..=0x7Fu8).filter(|&b| among(b) != *negated).for_each(|b| mark(bits, b));
            if *negated || ranges.iter().any(|&(_low, high)| high > '\x7F') {
                (0x80..=u8::MAX).for_each(|b| mark(bits, b));
            }
        }
        BytePat::AnyButLineFeed => (0..=u8::MAX).filter(|&b| b != b'\n').for_each(|b| mark(bits, b)),
        BytePat::Any | BytePat::Property(..) | BytePat::Mixed { .. } | BytePat::BackRef { .. } => *set = None,
        BytePat::Concat(parts) | BytePat::Alt(parts) => parts.iter().for_each(|part| takes(part, set)),
        BytePat::Star(inner)
        | BytePat::Plus(inner)
        | BytePat::Opt(inner)
        | BytePat::Repeat(inner, ..)
        | BytePat::Group(inner, _)
        | BytePat::Lazy(inner)
        | BytePat::Atomic(inner) => takes(inner, set),
    }
}

/// Records the body of each capturing group in `p`.
fn collect_bodies<'p>(p: &'p BytePat, bodies: &mut [Option<&'p BytePat>]) {
    match p {
        BytePat::Group(q, Capture { index, .. }) => {
            if let Some(k) = *index
                && let Some(slot) = bodies.get_mut(k)
            {
                *slot = Some(&**q);
            }
            collect_bodies(q, bodies);
        }
        BytePat::Concat(parts) | BytePat::Alt(parts) => parts.iter().for_each(|q| collect_bodies(q, bodies)),
        BytePat::Star(q) | BytePat::Plus(q) | BytePat::Opt(q) | BytePat::Repeat(q, ..) | BytePat::Lazy(q) | BytePat::Atomic(q) => collect_bodies(q, bodies),
        BytePat::LookAhead { body, .. } | BytePat::LookBehind { body, .. } => collect_bodies(body, bodies),
        BytePat::Empty
        | BytePat::Byte(_)
        | BytePat::Any
        | BytePat::AnyButLineFeed
        | BytePat::Class(..)
        | BytePat::Property(..)
        | BytePat::Builtin(_)
        | BytePat::Mixed { .. }
        | BytePat::Look(_)
        | BytePat::BackRef { .. } => {}
    }
}

/// The first lookbehind in `p` with no bound on its longest match, in the
/// order their parentheses open, `seen` counting those passed so far.
fn unbounded_lookbehind(p: &BytePat, lengths: &mut Lengths<'_>, seen: &mut usize) -> Option<usize> {
    match p {
        BytePat::LookBehind { body, .. } => {
            let at = *seen;
            *seen += 1;
            if lengths.of(body).1.is_none() {
                return Some(at);
            }
            unbounded_lookbehind(body, lengths, seen)
        }
        BytePat::Concat(parts) | BytePat::Alt(parts) => parts.iter().find_map(|q| unbounded_lookbehind(q, lengths, seen)),
        BytePat::Star(q) | BytePat::Plus(q) | BytePat::Opt(q) | BytePat::Repeat(q, ..) | BytePat::Group(q, _) | BytePat::Lazy(q) | BytePat::Atomic(q) => {
            unbounded_lookbehind(q, lengths, seen)
        }
        BytePat::LookAhead { body, .. } => unbounded_lookbehind(body, lengths, seen),
        BytePat::Empty
        | BytePat::Byte(_)
        | BytePat::Any
        | BytePat::AnyButLineFeed
        | BytePat::Class(..)
        | BytePat::Property(..)
        | BytePat::Builtin(_)
        | BytePat::Mixed { .. }
        | BytePat::Look(_)
        | BytePat::BackRef { .. } => None,
    }
}

/// Whether `p` can match without taking a byte. A reference can, its group
/// having taken none.
#[must_use]
pub(crate) fn nullable(p: &BytePat) -> bool {
    match p {
        BytePat::Empty
        | BytePat::Look(_)
        | BytePat::LookAhead { .. }
        | BytePat::LookBehind { .. }
        | BytePat::BackRef { .. }
        | BytePat::Star(_)
        | BytePat::Opt(_) => true,
        BytePat::Byte(_)
        | BytePat::Any
        | BytePat::AnyButLineFeed
        | BytePat::Class(..)
        | BytePat::Property(..)
        | BytePat::Builtin(_)
        | BytePat::Mixed { .. } => false,
        BytePat::Concat(parts) => parts.iter().all(nullable),
        BytePat::Alt(parts) => parts.iter().any(nullable),
        BytePat::Plus(q) | BytePat::Group(q, _) | BytePat::Lazy(q) | BytePat::Atomic(q) => nullable(q),
        BytePat::Repeat(q, low, _) => *low == 0 || nullable(q),
    }
}

/// The bytes a match of `p` can begin with, as a set of 256 bits: every byte
/// where `p` can match without taking one, since an empty match begins
/// anywhere. A class that reaches past ASCII or is negated, a property, `.`
/// and a reference count every byte they could take first, so the set has
/// every byte a match begins with, and can have more.
#[must_use]
pub(crate) fn first_bytes(p: &BytePat) -> [u64; 4] {
    let mut set = [0u64; 4];
    if nullable(p) {
        return [u64::MAX; 4];
    }
    add_first_bytes(p, &mut set);
    set
}

/// Adds to `set` the bytes a match of `p` can take first.
fn add_first_bytes(p: &BytePat, set: &mut [u64; 4]) {
    fn add(set: &mut [u64; 4], b: u8) {
        set[usize::from(b >> 6)] |= 1 << (b & 63);
    }
    fn add_chars(set: &mut [u64; 4], lo: char, hi: char) {
        // A character's first byte grows with the character, so a range's
        // first bytes run from its first character's to its last's within
        // each UTF-8 length.
        for (from, to) in [('\0', '\u{7F}'), ('\u{80}', '\u{7FF}'), ('\u{800}', '\u{FFFF}'), ('\u{10000}', char::MAX)] {
            let (lo, hi) = (lo.max(from), hi.min(to));
            if lo <= hi {
                let first = |c: char| c.encode_utf8(&mut [0; 4]).as_bytes()[0];
                for b in first(lo)..=first(hi) {
                    add(set, b);
                }
            }
        }
    }
    match p {
        BytePat::Empty | BytePat::Look(_) | BytePat::LookAhead { .. } | BytePat::LookBehind { .. } => {}
        BytePat::Byte(b) => add(set, *b),
        BytePat::Any | BytePat::BackRef { .. } | BytePat::Class(_, true) | BytePat::Mixed { negated: true, .. } => *set = [u64::MAX; 4],
        BytePat::AnyButLineFeed => (0..=u8::MAX).filter(|&b| b != b'\n').for_each(|b| add(set, b)),
        BytePat::Class(ranges, false) => ranges.iter().for_each(|&(lo, hi)| add_chars(set, lo, hi)),
        BytePat::Mixed { chars, bytes, negated: false } => {
            chars.iter().for_each(|&(lo, hi)| add_chars(set, lo, hi));
            bytes.iter().for_each(|&(lo, hi)| (lo..=hi).for_each(|b| add(set, b)));
        }
        BytePat::Property(class, negated) => {
            (0..0x80u8).filter(|&b| class.holds(char::from(b)) != *negated).for_each(|b| add(set, b));
            (0x80..=u8::MAX).for_each(|b| add(set, b));
        }
        BytePat::Builtin(kind) => (0..=u8::MAX).filter(|&b| builtin_match(*kind, b)).for_each(|b| add(set, b)),
        BytePat::Concat(parts) => {
            for part in parts {
                add_first_bytes(part, set);
                if !nullable(part) {
                    break;
                }
            }
        }
        BytePat::Alt(parts) => parts.iter().for_each(|part| add_first_bytes(part, set)),
        BytePat::Star(q)
        | BytePat::Plus(q)
        | BytePat::Opt(q)
        | BytePat::Repeat(q, ..)
        | BytePat::Group(q, _)
        | BytePat::Lazy(q)
        | BytePat::Atomic(q) => add_first_bytes(q, set),
    }
}

/// Whether `p` holds a construct only the set engine in
/// [`crate::byte_search`] runs: lookaround, a reference, or an atomic group.
#[must_use]
pub(crate) fn needs_set_engine(p: &BytePat) -> bool {
    match p {
        BytePat::LookAhead { .. } | BytePat::LookBehind { .. } | BytePat::BackRef { .. } | BytePat::Atomic(_) => true,
        BytePat::Concat(parts) | BytePat::Alt(parts) => parts.iter().any(needs_set_engine),
        BytePat::Star(q) | BytePat::Plus(q) | BytePat::Opt(q) | BytePat::Repeat(q, ..) | BytePat::Group(q, _) | BytePat::Lazy(q) => needs_set_engine(q),
        BytePat::Empty
        | BytePat::Byte(_)
        | BytePat::Any
        | BytePat::AnyButLineFeed
        | BytePat::Class(..)
        | BytePat::Property(..)
        | BytePat::Builtin(_)
        | BytePat::Mixed { .. }
        | BytePat::Look(_) => false,
    }
}

/// Whether the backtracking empty-loop reading needs the set engine for `p`:
/// whether a repetition in it runs a body that can match nothing at least
/// twice past its least count. One optional run reads alike either way, as
/// the two readings differ only in what follows an empty run.
#[must_use]
pub(crate) fn empty_loop_needs_set_engine(p: &BytePat) -> bool {
    match p {
        BytePat::Star(q) | BytePat::Plus(q) => nullable(q) || empty_loop_needs_set_engine(q),
        BytePat::Repeat(q, low, high) => (nullable(q) && high.is_none_or(|h| h.saturating_sub(*low) > 1)) || empty_loop_needs_set_engine(q),
        BytePat::Concat(parts) | BytePat::Alt(parts) => parts.iter().any(empty_loop_needs_set_engine),
        BytePat::Opt(q) | BytePat::Group(q, _) | BytePat::Lazy(q) | BytePat::Atomic(q) => empty_loop_needs_set_engine(q),
        BytePat::LookAhead { body, .. } | BytePat::LookBehind { body, .. } => empty_loop_needs_set_engine(body),
        BytePat::Empty
        | BytePat::Byte(_)
        | BytePat::Any
        | BytePat::AnyButLineFeed
        | BytePat::Class(..)
        | BytePat::Property(..)
        | BytePat::Builtin(_)
        | BytePat::Mixed { .. }
        | BytePat::Look(_)
        | BytePat::BackRef { .. } => false,
    }
}

/// The flags in force at a point of a byte-pattern.
#[derive(Clone, Copy, Debug)]
struct Flags {
    /// `i`: a letter matches its every form under Unicode simple case
    /// folding.
    fold: bool,
    /// `a`: the fold of `i` reaches the ASCII letters alone.
    ascii: bool,
    /// `m`: `^` and `$` match at every line, and not only at the input's ends.
    lines: bool,
    /// `s`: `.` matches a line feed.
    dot_line_feed: bool,
    /// `x`: whitespace outside a class is ignored, and `#` starts a comment.
    verbose: bool,
    /// `U`: a quantifier prefers the shortest match unless a `?` follows it.
    swap_greed: bool,
}

impl Default for Flags {
    fn default() -> Self {
        Flags { fold: false, ascii: false, lines: true, dot_line_feed: true, verbose: false, swap_greed: false }
    }
}

impl Flags {
    /// The fold in force: none without `i`, and with it simple case folding,
    /// or under `a` the fold of the ASCII letters alone.
    fn letter_fold(self) -> Option<ByteFold> {
        self.fold.then_some(if self.ascii { ByteFold::Ascii } else { ByteFold::Simple })
    }
}

/// One member of a class as written: a character, or a byte past ASCII
/// written as `\xHH` or as a byte that starts no character.
#[derive(Clone, Copy)]
enum Member {
    Char(char),
    Byte(u8),
}

struct BParser<'a> {
    s: &'a [u8],
    i: usize,
    mode: Mode,
    flags: Flags,
    /// The capturing groups opened so far; the next takes the number after.
    groups: usize,
    /// The names groups have taken so far, each with its group's number.
    names: Vec<(String, usize)>,
    /// Each reference by number and the byte it is written at, checked
    /// against the groups once all are counted, since one may name a group
    /// opened after it.
    references: Vec<(usize, usize)>,
    /// Each reference to a name no group had taken when it was read, and the
    /// byte it is written at.
    unnamed: Vec<(String, usize)>,
    /// The byte each lookbehind ends at, in the order they open.
    behinds: Vec<usize>,
    /// How many groups the parser is inside, the whole pattern counting as
    /// one and a token pattern's groups around it included, how many of those
    /// are the token pattern's, and how many it may be.
    depth: u32,
    outer: u32,
    limit: u32,
}

impl BParser<'_> {
    /// What only the whole of `pat` can answer: the group each reference by
    /// name means, whether every number names a group, and whether every
    /// lookbehind is bounded, a reference in one taking its group's length.
    fn settle(&self, pat: &mut BytePat) -> Result<(), (usize, String)> {
        let mut numbers = Vec::with_capacity(self.unnamed.len());
        for (name, at) in &self.unnamed {
            match self.names.iter().find(|(taken, _)| taken == name) {
                Some(&(_, k)) => numbers.push(k),
                None => return Err((*at, format!("no group of this regular expression is named {name}"))),
            }
        }
        if !numbers.is_empty() {
            name_references(pat, &numbers);
        }
        if let Some(&(number, at)) = self.references.iter().find(|&&(number, _)| number > self.groups) {
            return Err((at, format!("the reference names group {number}, and this regular expression has {} groups", self.groups)));
        }
        if !self.behinds.is_empty() {
            let mut seen = 0;
            let mut lengths = Lengths::of_pattern(pat, self.groups);
            if let Some(k) = unbounded_lookbehind(pat, &mut lengths, &mut seen) {
                return Err((self.behinds[k], UNBOUNDED_LOOKBEHIND.to_string()));
            }
        }
        Ok(())
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let b = self.peek();
        if b.is_some() {
            self.i += 1;
        }
        b
    }

    fn alt(&mut self) -> Result<BytePat, String> {
        // Every descent into a group arrives here, so the depth is counted
        // once rather than at each place that descends.
        self.depth += 1;
        if self.depth > self.limit {
            let limit = self.limit;
            self.depth -= 1;
            return Err(if self.outer == 0 {
                format!("a regular expression nests deeper than {limit} groups")
            } else {
                format!("the pattern nests deeper than {limit} groups, with the groups of the regular expression in it")
            });
        }
        let out = self.alt_inner();
        self.depth -= 1;
        out
    }

    fn alt_inner(&mut self) -> Result<BytePat, String> {
        let mut alts = vec![self.concat()?];
        while self.peek() == Some(b'|') {
            self.bump();
            alts.push(self.concat()?);
        }
        Ok(if alts.len() == 1 { alts.pop().unwrap() } else { BytePat::Alt(alts) })
    }

    fn concat(&mut self) -> Result<BytePat, String> {
        let mut items = Vec::new();
        loop {
            self.skip_verbose();
            if matches!(self.peek(), None | Some(b'|' | b')')) {
                break;
            }
            if self.flag_directive()? {
                continue;
            }
            items.push(self.postfix()?);
        }
        Ok(match items.len() {
            0 => BytePat::Empty,
            1 => items.pop().unwrap(),
            _ => BytePat::Concat(items),
        })
    }

    /// Under `(?x)`, steps past whitespace and `#` comments, which run to the
    /// line's end.
    fn skip_verbose(&mut self) {
        while self.flags.verbose {
            match self.peek() {
                Some(c) if c.is_ascii_whitespace() => self.i += 1,
                Some(b'#') => {
                    while !matches!(self.peek(), None | Some(b'\n')) {
                        self.i += 1;
                    }
                }
                _ => return,
            }
        }
    }

    fn postfix(&mut self) -> Result<BytePat, String> {
        let atom = self.atom()?;
        self.skip_verbose();
        let quantified = match self.peek() {
            Some(b'*') => {
                self.bump();
                BytePat::Star(Box::new(atom))
            }
            Some(b'+') => {
                self.bump();
                BytePat::Plus(Box::new(atom))
            }
            Some(b'?') => {
                self.bump();
                BytePat::Opt(Box::new(atom))
            }
            Some(b'{') => self.repeat(atom)?,
            _ => return Ok(atom),
        };
        // A `?` after a quantifier prefers the shortest match, and (?U) swaps
        // which of the two readings a quantifier takes. Inside a token the
        // match is the whole token, so either reading matches the same tokens.
        // A `+` makes it possessive, which takes as many as it can and keeps
        // them, under (?U) too.
        self.skip_verbose();
        let lazy = match self.peek() {
            Some(b'?') => {
                self.bump();
                true
            }
            Some(b'+') if self.mode == Mode::Token => return Err(POSSESSIVE.to_string()),
            Some(b'+') => {
                self.bump();
                return Ok(BytePat::Atomic(Box::new(quantified)));
            }
            _ => false,
        };
        Ok(if lazy == self.flags.swap_greed { quantified } else { BytePat::Lazy(Box::new(quantified)) })
    }

    fn repeat(&mut self, inner: BytePat) -> Result<BytePat, String> {
        let open = self.i;
        self.bump(); // '{'
        if !self.peek().is_some_and(|c| c.is_ascii_digit()) {
            return Err("expected a number after '{', as in {2} or {2,5}; for the character, write \\{".to_string());
        }
        let m = self.number()?;
        let n = if self.peek() == Some(b',') {
            self.bump();
            if self.peek() == Some(b'}') { None } else { Some(self.number()?) }
        } else {
            Some(m)
        };
        if self.peek() != Some(b'}') {
            return Err("expected '}' after a count, as in {2} or {2,5}".to_string());
        }
        if let Some(n) = n.filter(|&n| n < m) {
            self.i = open;
            return Err(count_out_of_order(m, n));
        }
        self.bump();
        Ok(BytePat::Repeat(Box::new(inner), m, n))
    }

    fn number(&mut self) -> Result<usize, String> {
        let start = self.i;
        while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
            self.bump();
        }
        if self.i == start {
            return Err("expected a number".to_string());
        }
        std::str::from_utf8(&self.s[start..self.i])
            .ok()
            .and_then(|t| t.parse().ok())
            .ok_or_else(|| "invalid number".to_string())
    }

    fn atom(&mut self) -> Result<BytePat, String> {
        match self.peek() {
            Some(b'\\') => {
                self.bump();
                self.escape()
            }
            Some(b'^') => {
                self.bump();
                self.anchor(if self.flags.lines { Look::LineStart } else { Look::Start })
            }
            Some(b'$') => {
                self.bump();
                self.anchor(if self.flags.lines { Look::LineEnd } else { Look::End })
            }
            Some(c @ (b'*' | b'+' | b'?')) => Err(format!(
                "`{}` has nothing before it to repeat; write \\{} for the character",
                c as char, c as char
            )),
            Some(b'{') if count_at(self.s, self.i) => {
                Err("a count such as `{2}` has nothing before it to repeat; write \\{ for the brace".to_string())
            }
            Some(b'.') => {
                self.bump();
                Ok(if self.flags.dot_line_feed { BytePat::Any } else { BytePat::AnyButLineFeed })
            }
            Some(b'[') => self.class(),
            Some(b'(') => {
                self.bump();
                self.group()
            }
            Some(_) => Ok(self.literal()),
            None => Err("expected a character or a group".to_string()),
        }
    }

    /// A character written as itself, one atom however many bytes it takes;
    /// a byte that starts no character is that byte.
    fn literal(&mut self) -> BytePat {
        match next_char(self.s, self.i) {
            Some((c, width)) => {
                self.i += width;
                self.char_atom(c)
            }
            None => {
                let b = self.s[self.i];
                self.i += 1;
                BytePat::Byte(b)
            }
        }
    }

    /// The atom matching the character `c`: its bytes, or under the fold in
    /// force a class of every character it folds with.
    fn char_atom(&self, c: char) -> BytePat {
        match self.flags.letter_fold().and_then(|fold| fold_class(c, fold)) {
            Some(set) => BytePat::Class(set, false),
            None => char_bytes(c),
        }
    }

    /// The escape after a backslash.
    fn escape(&mut self) -> Result<BytePat, String> {
        let c = self.bump().ok_or(LONE_BACKSLASH)?;
        Ok(match c {
            b'd' => BytePat::Builtin(ByteClassKind::Digit),
            b'D' => self.not_builtin(ByteClassKind::NotDigit, b'd'),
            b'w' => BytePat::Builtin(ByteClassKind::Word),
            b'W' => self.not_builtin(ByteClassKind::NotWord, b'w'),
            b's' => BytePat::Builtin(ByteClassKind::Space),
            b'S' => self.not_builtin(ByteClassKind::NotSpace, b's'),
            b'a' => BytePat::Builtin(ByteClassKind::Alpha),
            b'l' => BytePat::Builtin(self.case_class(ByteClassKind::Lower)),
            b'u' if hex4_at(self.s, self.i) => return Err(UNICODE_ESCAPE.to_string()),
            b'u' => BytePat::Builtin(self.case_class(ByteClassKind::Upper)),
            b'h' => BytePat::Builtin(ByteClassKind::Hex),
            b'p' | b'P' => return self.property(c == b'P'),
            b'n' | b't' | b'r' | b'f' | b'v' => BytePat::Byte(control_byte(c)),
            b'x' => {
                return Ok(match self.hex_escape()? {
                    Member::Char(c) => self.char_atom(c),
                    Member::Byte(b) => BytePat::Byte(b),
                });
            }
            b'b' => BytePat::Look(Look::WordBoundary),
            b'B' => BytePat::Look(Look::NotWordBoundary),
            b'A' => return self.anchor(Look::Start),
            b'z' => return self.anchor(Look::End),
            b'g' if self.mode == Mode::Raw => return self.reference_by_g(),
            b'k' if self.mode == Mode::Raw => return self.name_in_brackets(),
            other if other.is_ascii_alphabetic() => {
                return Err(format!(
                    "\\{} is not an escape of a regular expression; the escapes are \\d \\D \\w \\W \\s \\S \\a \\l \\u \\h \\p{{..}} \\P{{..}}, \\n \\t \\r \\f \\v, \\xHH for a byte, \\x{{..}} for a character, \\b \\B, and \\A \\z \\g{{N}} \\k<name> \\k{{name}} where it is the whole pattern; a backslash before punctuation is that punctuation",
                    other as char
                ));
            }
            b'0' if self.mode == Mode::Raw => {
                return Err("\\0 names no group, since groups are numbered from 1; for the byte zero, write \\x00".to_string());
            }
            digit if digit.is_ascii_digit() && self.mode == Mode::Raw => return self.numbered_reference(digit),
            digit if digit.is_ascii_digit() => {
                return Err(format!(
                    "a regular expression between backticks has no backreferences, so \\{} has no meaning there; write the digit without the backslash, or compare whole tokens with =name",
                    digit as char
                ));
            }
            // A backslash before a character past ASCII is that character.
            other if other >= 0x80 => {
                self.i -= 1;
                self.literal()
            }
            other => BytePat::Byte(other),
        })
    }

    /// A reference to group `number`, written at the byte `at`, which folds
    /// by the fold in force here.
    fn reference(&mut self, number: usize, at: usize) -> BytePat {
        self.references.push((number, at));
        BytePat::BackRef { group: number, fold: self.flags.letter_fold() }
    }

    /// `\N` with its first digit `first` read: the digit, and a second where
    /// one follows, as Python's re reads them. A third would make three octal
    /// digits, which a regex reads as one byte, and is refused rather than
    /// read as a group and a digit.
    fn numbered_reference(&mut self, first: u8) -> Result<BytePat, String> {
        let at = self.i - 2;
        let octal = |d: u8| (b'0'..=b'7').contains(&d);
        let mut number = usize::from(first - b'0');
        if let Some(second) = self.peek().filter(u8::is_ascii_digit) {
            if octal(first) && octal(second) && self.s.get(self.i + 1).copied().is_some_and(octal) {
                return Err(OCTAL_ESCAPE.to_string());
            }
            self.bump();
            number = 10 * number + usize::from(second - b'0');
        }
        Ok(self.reference(number, at))
    }

    /// What follows `\g`: a group's number, bare or in braces, or in braces a
    /// count back among the groups opened so far or a group's name.
    fn reference_by_g(&mut self) -> Result<BytePat, String> {
        let at = self.i - 2;
        let braced = match self.peek() {
            Some(b'{') => {
                self.bump();
                true
            }
            Some(b'<') => return Err(SUBROUTINE.to_string()),
            _ => false,
        };
        let reference = match self.peek() {
            Some(c) if c.is_ascii_digit() => {
                let number = self.number()?;
                if number == 0 {
                    return Err("\\g{0} names no group: groups are numbered from 1".to_string());
                }
                self.reference(number, at)
            }
            Some(b'-') if braced => {
                self.bump();
                if !self.peek().is_some_and(|c| c.is_ascii_digit()) {
                    return Err(REFERENCE_BY_G.to_string());
                }
                let back = self.number()?;
                if back == 0 || back > self.groups {
                    return Err(format!("\\g{{-{back}}} counts back past the first group: {} are open or closed before it", self.groups));
                }
                self.reference(self.groups + 1 - back, at)
            }
            Some(_) if braced => {
                let name = self.group_name()?;
                self.named_reference(name, at)
            }
            _ => return Err(REFERENCE_BY_G.to_string()),
        };
        if braced && self.bump() != Some(b'}') {
            return Err(REFERENCE_BY_G.to_string());
        }
        Ok(reference)
    }

    /// What follows `\k`: a group's name in angle brackets, braces or single
    /// quotes.
    fn name_in_brackets(&mut self) -> Result<BytePat, String> {
        let at = self.i - 2;
        let close = match self.bump() {
            Some(b'<') => b'>',
            Some(b'{') => b'}',
            Some(b'\'') => b'\'',
            _ => return Err("\\k takes a group's name in angle brackets, braces or single quotes, as \\k<name>, \\k{name} or \\k'name'".to_string()),
        };
        let name = self.group_name()?;
        if self.bump() != Some(close) {
            return Err(format!("expected `{}` after the group name {name}", close as char));
        }
        Ok(self.named_reference(name, at))
    }

    /// A reference to the group named `name`, written at the byte `at`,
    /// numbered now where a group has taken the name and at the pattern's end
    /// where one takes it later.
    fn named_reference(&mut self, name: String, at: usize) -> BytePat {
        let fold = self.flags.letter_fold();
        if let Some(&(_, group)) = self.names.iter().find(|(taken, _)| *taken == name) {
            return BytePat::BackRef { group, fold };
        }
        self.unnamed.push((name, at));
        BytePat::BackRef { group: UNNAMED + self.unnamed.len() - 1, fold }
    }

    /// `\D`, `\W` or `\S`: one byte inside a token, and in a raw search the
    /// negated class of the positive escape `positive`, one character or one
    /// stray byte.
    fn not_builtin(&self, kind: ByteClassKind, positive: u8) -> BytePat {
        match (self.mode, class_escape(positive)) {
            (Mode::Raw, Some(ranges)) => BytePat::Class(ranges, true),
            _ => BytePat::Builtin(kind),
        }
    }

    /// `\l` or `\u` as `kind`, or under `(?i)` the letters of either case.
    fn case_class(&self, kind: ByteClassKind) -> ByteClassKind {
        if self.flags.fold { ByteClassKind::Alpha } else { kind }
    }

    /// The anchor `look`, refused inside a token, whose match is the whole
    /// token.
    fn anchor(&self, look: Look) -> Result<BytePat, String> {
        match self.mode {
            Mode::Raw => Ok(BytePat::Look(look)),
            Mode::Token => Err(ANCHORS.to_string()),
        }
    }

    /// What follows `\x`: `HH`, one byte, which below 0x80 is also the
    /// character it spells; or `{H...}`, the character of that code point.
    fn hex_escape(&mut self) -> Result<Member, String> {
        if self.peek() == Some(b'{') {
            self.bump();
            let start = self.i;
            while self.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
                self.bump();
            }
            let digits = &self.s[start..self.i];
            if self.bump() != Some(b'}') || digits.is_empty() || digits.len() > 6 {
                return Err("\\x{ takes the hex digits of a code point and a closing brace, as \\x{263A}".to_string());
            }
            let code = digits.iter().fold(0u32, |n, &d| (n << 4) | hex_value(d));
            return char::from_u32(code).map(Member::Char).ok_or_else(|| format!("\\x{{{}}} names no character", String::from_utf8_lossy(digits)));
        }
        let (Some(hi), Some(lo)) = (self.s.get(self.i).copied(), self.s.get(self.i + 1).copied()) else {
            return Err(HEX_ESCAPE.to_string());
        };
        if !hi.is_ascii_hexdigit() || !lo.is_ascii_hexdigit() {
            return Err(HEX_ESCAPE.to_string());
        }
        self.i += 2;
        let byte = (hex_value(hi) << 4 | hex_value(lo)) as u8;
        Ok(if byte < 0x80 { Member::Char(char::from(byte)) } else { Member::Byte(byte) })
    }

    /// The number a plain group takes: the count so far plus one in a raw
    /// search, and none inside a token, where a plain group captures nothing.
    fn next_index(&mut self) -> Option<usize> {
        match self.mode {
            Mode::Raw => {
                self.groups += 1;
                Some(self.groups)
            }
            Mode::Token => None,
        }
    }

    /// A group after its `(`: a plain group, or an extension after `(?`.
    fn group(&mut self) -> Result<BytePat, String> {
        if self.peek() != Some(b'?') {
            let index = self.next_index();
            return self.group_body(Capture { index, name: None }, None, true);
        }
        self.bump();
        match (self.peek(), self.s.get(self.i + 1).copied()) {
            (Some(b':'), _) => {
                self.bump();
                self.group_body(Capture { index: None, name: None }, None, false)
            }
            (Some(b'P'), Some(b'<')) => {
                self.i += 2;
                self.named_group()
            }
            (Some(b'P'), Some(b'=')) if self.mode == Mode::Raw => {
                let at = self.i - 2;
                self.i += 2;
                let name = self.group_name()?;
                if self.bump() != Some(b')') {
                    return Err(format!("expected `)` after the group name {name}"));
                }
                Ok(self.named_reference(name, at))
            }
            (Some(b'<'), Some(look @ (b'=' | b'!'))) if self.mode == Mode::Raw => {
                self.i += 2;
                let k = self.behinds.len();
                self.behinds.push(0);
                let body = Box::new(self.enclosed(None)?);
                self.behinds[k] = self.i;
                Ok(BytePat::LookBehind { body, negated: look == b'!' })
            }
            (Some(b'<'), Some(b'=' | b'!')) => Err(LOOKAROUND.to_string()),
            (Some(b'<'), _) => {
                self.bump();
                self.named_group()
            }
            (Some(look @ (b'=' | b'!')), _) if self.mode == Mode::Raw => {
                self.bump();
                let body = Box::new(self.enclosed(None)?);
                Ok(BytePat::LookAhead { body, negated: look == b'!' })
            }
            (Some(b'=' | b'!'), _) => Err(LOOKAROUND.to_string()),
            (Some(b'>'), _) if self.mode == Mode::Raw => {
                self.bump();
                Ok(BytePat::Atomic(Box::new(self.enclosed(None)?)))
            }
            (Some(b'>'), _) => Err(ATOMIC.to_string()),
            (Some(b'#'), _) => Err("TREX has no comment group `(?#`; under (?x) a # starts a comment that runs to the end of the line".to_string()),
            (Some(b'P'), _) if self.mode == Mode::Raw => Err("`(?P` takes a name, as (?P<name>...) for a group and (?P=name) for a reference to one".to_string()),
            (Some(b'P'), _) => Err("`(?P` takes a name in angle brackets, as (?P<name>...); a regular expression between backticks has no backreferences or recursion".to_string()),
            _ => {
                let flags = self.read_flags()?;
                if self.bump() != Some(b':') {
                    return Err("expected `:` or `)` after the flags of a group".to_string());
                }
                self.group_body(Capture { index: None, name: None }, Some(flags), false)
            }
        }
    }

    /// A group after `(?<` or `(?P<`: its name, its `>`, and its pattern.
    fn named_group(&mut self) -> Result<BytePat, String> {
        let name = self.group_name()?;
        if self.bump() != Some(b'>') {
            return Err(format!("expected `>` after the group name {name}"));
        }
        self.groups += 1;
        let index = Some(self.groups);
        self.take_name(&name, index)?;
        self.group_body(Capture { index, name: Some(name) }, None, false)
    }

    /// A group's pattern, under `flags` where it sets them, its `)`, and a
    /// name right after it in TREX's `:name` spelling where `named` allows
    /// one. A group that captures nothing is its pattern.
    fn group_body(&mut self, capture: Capture, flags: Option<Flags>, named: bool) -> Result<BytePat, String> {
        let inner = self.enclosed(flags)?;
        let capture = self.bound_name(capture, named)?;
        Ok(if capture.index.is_none() && capture.name.is_none() { inner } else { BytePat::Group(Box::new(inner), capture) })
    }

    /// A pattern up to its `)`, under `flags` where it sets them, the flags
    /// outside it back in force after it. A lookaround or an atomic group
    /// reads no more than this, since neither can bind: a colon after one is a
    /// colon.
    fn enclosed(&mut self, flags: Option<Flags>) -> Result<BytePat, String> {
        let outer = self.flags;
        if let Some(f) = flags {
            self.flags = f;
        }
        let inner = self.alt();
        self.flags = outer;
        let inner = inner?;
        if self.bump() != Some(b')') {
            return Err("expected ')'".to_string());
        }
        Ok(inner)
    }

    /// `capture` with the name a `:name` right after the group gives it,
    /// where one follows: only after a plain group, which takes one name.
    fn bound_name(&mut self, capture: Capture, named: bool) -> Result<Capture, String> {
        let starts_name = self.peek() == Some(b':') && self.s.get(self.i + 1).is_some_and(|&c| c == b'_' || c.is_ascii_alphabetic());
        if !starts_name {
            return Ok(capture);
        }
        if !named {
            return Err("only a plain group takes a :name after it; a named group has its name, and (?:...) captures nothing, so write (...):name, or \\: for a colon".to_string());
        }
        self.bump();
        let name = self.group_name()?;
        // Inside a token a plain group has no number until its name makes it
        // capture.
        let index = capture.index.or_else(|| {
            self.groups += 1;
            Some(self.groups)
        });
        self.take_name(&name, index)?;
        Ok(Capture { index, name: Some(name) })
    }

    /// A group's name, as a register's is spelled: a letter or `_`, then
    /// letters, digits and `_`, with `.` joining such parts.
    fn group_name(&mut self) -> Result<String, String> {
        let start = self.i;
        loop {
            if !self.peek().is_some_and(|c| c == b'_' || c.is_ascii_alphabetic()) {
                return Err("a group name starts with a letter or `_`".to_string());
            }
            while self.peek().is_some_and(|c| c == b'_' || c.is_ascii_alphanumeric()) {
                self.bump();
            }
            if self.peek() != Some(b'.') {
                break;
            }
            self.bump();
        }
        Ok(String::from_utf8_lossy(&self.s[start..self.i]).into_owned())
    }

    /// Records `name` as taken by the group numbered `index`, refusing it
    /// when a group took it already. Only a raw search numbers a group, and
    /// only a raw search names one.
    fn take_name(&mut self, name: &str, index: Option<usize>) -> Result<(), String> {
        if self.names.iter().any(|(taken, _)| taken == name) {
            return Err(format!("the group name {name} is taken twice"));
        }
        if let Some(k) = index {
            self.names.push((name.to_string(), k));
        }
        Ok(())
    }

    /// A `(?flags)` at the cursor, which sets its flags for the rest of the
    /// group it is in: read and taken where it is one, and `false` where the
    /// cursor holds anything else.
    fn flag_directive(&mut self) -> Result<bool, String> {
        if !self.s[self.i..].starts_with(b"(?") {
            return Ok(false);
        }
        let mut end = self.i + 2;
        while self.s.get(end).is_some_and(|c| c.is_ascii_alphabetic() || *c == b'-') {
            end += 1;
        }
        if self.s.get(end) != Some(&b')') {
            return Ok(false);
        }
        self.i += 2;
        self.flags = self.read_flags()?;
        self.bump();
        Ok(true)
    }

    /// The flags after `(?` up to the `)` or `:` that ends them, on before a
    /// `-` and off after it, applied to the flags in force. The flag `a`
    /// narrows the fold of `i` to the ASCII letters, so turning it on where
    /// `i` is not in force is refused.
    fn read_flags(&mut self) -> Result<Flags, String> {
        let mut flags = self.flags;
        let (mut on, mut named, mut narrowed) = (true, false, false);
        while let Some(c) = self.peek() {
            let flag = match c {
                b')' | b':' => break,
                b'-' if on => {
                    on = false;
                    self.bump();
                    continue;
                }
                b'i' => &mut flags.fold,
                b'a' => {
                    narrowed |= on;
                    &mut flags.ascii
                }
                b'x' => &mut flags.verbose,
                b'U' => &mut flags.swap_greed,
                b'm' | b's' if self.mode == Mode::Token => {
                    return Err(format!("the flag {} means nothing inside a token, which holds no lines; the flags a token takes are a, i, x and U", c as char));
                }
                b'm' => &mut flags.lines,
                b's' => &mut flags.dot_line_feed,
                other => {
                    return Err(format!("{} is not a flag of a regular expression; the flags are a, i, m, s, x and U, and those after a - are turned off", char::from(other)));
                }
            };
            *flag = on;
            named = true;
            self.bump();
        }
        if !named {
            return Err("expected a flag after `(?`: a, i, m, s, x or U".to_string());
        }
        if narrowed && !flags.fold {
            return Err("the flag a narrows the fold of i to the ASCII letters, and i is not in force here; write (?ia)".to_string());
        }
        Ok(flags)
    }

    /// Parse `{Name}` after `\p` or `\P`.
    fn property(&mut self, negated: bool) -> Result<BytePat, String> {
        if self.bump() != Some(b'{') {
            return Err("expected '{' after \\p, as in \\p{L}".to_string());
        }
        let start = self.i;
        while matches!(self.peek(), Some(c) if c != b'}') {
            self.bump();
        }
        let raw = &self.s[start..self.i];
        if self.bump() != Some(b'}') {
            return Err("expected '}' to close \\p{".to_string());
        }
        let name = match std::str::from_utf8(raw) {
            Ok(n) => n,
            Err(e) => return Err(format!("\\p{{...}} name is not UTF-8: {e}")),
        };
        match (UnicodeClass::parse(name), self.flags.letter_fold()) {
            // Under (?i) a category folds as every class does, so
            // (?i)\p{Lu} holds every cased letter.
            (Some(class), Some(fold)) => Ok(BytePat::Class(fold_ranges(property_ranges(class), fold), negated)),
            (Some(class), None) => Ok(BytePat::Property(class, negated)),
            // Refused rather than approximated: a category this cannot decide
            // would otherwise match nothing and read as "no such character".
            (None, _) => Err(format!(
                "unknown Unicode class {name:?} (known: {})",
                UnicodeClass::NAMES
            )),
        }
    }

    /// Take one class member that is a single character or byte: a control
    /// escape, `\xHH` or `\x{...}`, a backslash before punctuation, which is
    /// that punctuation, or a character as written, so a member can be any
    /// character rather than one byte of one; a byte that starts no character
    /// is that byte.
    fn class_member(&mut self) -> Result<Member, String> {
        if self.peek() == Some(b'\\') {
            self.bump();
            match self.peek() {
                Some(c @ (b'n' | b't' | b'r' | b'f' | b'v')) => {
                    self.bump();
                    return Ok(Member::Char(char::from(control_byte(c))));
                }
                Some(b'x') => {
                    self.bump();
                    return self.hex_escape();
                }
                _ => {}
            }
        }
        match next_char(self.s, self.i) {
            Some((c, width)) => {
                self.i += width;
                Ok(Member::Char(c))
            }
            None => match self.bump() {
                Some(b) => Ok(Member::Byte(b)),
                None => Err(OPEN_CLASS.to_string()),
            },
        }
    }

    /// Take a class member that matches a set of characters, an escape such
    /// as `\d` or a POSIX name such as `[:alpha:]`, returning its ranges; or
    /// take nothing and return `None` where the member is a single character.
    fn class_set(&mut self) -> Result<Option<Vec<(char, char)>>, String> {
        match self.peek() {
            Some(b'[') if self.s.get(self.i + 1) == Some(&b':') => {
                let start = self.i + 2;
                let mut end = start;
                while self.s.get(end).is_some_and(u8::is_ascii_alphabetic) {
                    end += 1;
                }
                if self.s.get(end) != Some(&b':') || self.s.get(end + 1) != Some(&b']') {
                    return Ok(None);
                }
                let name: String = self.s[start..end].iter().map(|&b| char::from(b)).collect();
                let Some(set) = posix_class(&name) else {
                    return Err(format!("[:{name}:] is not a POSIX class; the names are {POSIX_NAMES}"));
                };
                self.i = end + 2;
                Ok(Some(set))
            }
            Some(b'\\') => {
                let Some(&e) = self.s.get(self.i + 1) else {
                    return Err(LONE_BACKSLASH.to_string());
                };
                if !e.is_ascii_alphabetic() || matches!(e, b'n' | b't' | b'r' | b'f' | b'v' | b'x') {
                    return Ok(None);
                }
                if e == b'u' && hex4_at(self.s, self.i + 2) {
                    return Err(UNICODE_ESCAPE.to_string());
                }
                if e == b'u' && self.s.get(self.i + 2) == Some(&b'{') {
                    return Err(UNICODE_BRACE_IN_CLASS.to_string());
                }
                let Some(set) = class_escape(e) else {
                    return Err(format!(
                        "\\{} is not an escape in a class; a class takes \\d \\w \\s \\a \\l \\u \\h and [:name:], \\n \\t \\r \\f \\v, \\xHH and \\x{{..}}, and a backslash before punctuation is that punctuation",
                        e as char
                    ));
                };
                self.i += 2;
                Ok(Some(set))
            }
            _ => Ok(None),
        }
    }

    /// Whether the cursor is at a `-` joining two members into a range, rather
    /// than a `-` written last before `]`, which is a hyphen.
    fn at_range_dash(&self) -> bool {
        self.peek() == Some(b'-') && self.s.get(self.i + 1).is_some_and(|&n| n != b']')
    }

    fn class(&mut self) -> Result<BytePat, String> {
        self.bump(); // '['
        let negated = if self.peek() == Some(b'^') {
            self.bump();
            true
        } else {
            false
        };
        let (mut chars, mut bytes) = (Vec::new(), Vec::new());
        while let Some(c) = self.peek() {
            if c == b']' {
                self.bump();
                return Ok(self.class_of(chars, bytes, negated));
            }
            if let Some(set) = self.class_set()? {
                if self.at_range_dash() {
                    return Err(RANGE_OF_A_SET.to_string());
                }
                chars.extend(set);
                continue;
            }
            let lo = self.class_member()?;
            if self.at_range_dash() {
                self.bump(); // '-'
                if self.class_set()?.is_some() {
                    return Err(RANGE_OF_A_SET.to_string());
                }
                match (lo, self.class_member()?) {
                    (Member::Char(a), Member::Char(b)) => chars.push((a.min(b), a.max(b))),
                    (Member::Byte(a), Member::Byte(b)) => bytes.push((a.min(b), a.max(b))),
                    _ => return Err(RANGE_OF_A_CHARACTER_AND_A_BYTE.to_string()),
                }
            } else {
                match lo {
                    Member::Char(a) => chars.push((a, a)),
                    Member::Byte(b) => bytes.push((b, b)),
                }
            }
        }
        Err(OPEN_CLASS.to_string())
    }

    /// The class of `chars` and `bytes`, its characters folded by the fold in
    /// force.
    fn class_of(&self, chars: Vec<(char, char)>, bytes: Vec<(u8, u8)>, negated: bool) -> BytePat {
        let chars = match self.flags.letter_fold() {
            Some(fold) => fold_ranges(&chars, fold),
            None => chars,
        };
        if bytes.is_empty() { BytePat::Class(chars, negated) } else { BytePat::Mixed { chars, bytes, negated } }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_bytes_are_the_bytes_a_raw_match_can_begin_with() {
        let set = |src: &str| -> Vec<u8> {
            let bits = first_bytes(&parse_raw(src.as_bytes()).expect("the pattern parses"));
            (0..=u8::MAX).filter(|&b| bits[usize::from(b >> 6)] & (1 << (b & 63)) != 0).collect()
        };
        assert_eq!(set("ed"), b"e");
        assert_eq!(set(r"\bed"), b"e", "an assertion takes no byte");
        assert_eq!(set(r"\d+px"), b"0123456789");
        assert_eq!(set("[a-c]|x"), b"abcx");
        assert_eq!(set("(?i)q"), b"Qq");
        assert_eq!(set("a?b"), b"ab");
        assert_eq!(set("\u{e9}"), [0xC3], "a character past ASCII begins with its first byte");
        assert_eq!(set("a*").len(), 256, "a pattern that can match nothing begins anywhere");
    }

    #[test]
    fn a_pattern_that_goes_on_after_the_end_of_a_line_never_matches() {
        let why = |src: &str| parse_raw(src.as_bytes()).expect("the pattern parses").never_matches();
        for src in ["$HOME", "$100", "a$b", "(x|$)+y$z", "$[a-z]", "(?=$HOME)", "$$1", "a($b)+c", "$ORACLE_HOME/bin$"] {
            assert_eq!(why(src), Some("$ is the end of a line"), "{src}");
        }
        for src in ["a^b", "x(^y)+", r"\w^"] {
            assert_eq!(why(src), Some("^ is the start of a line"), "{src}");
        }
        assert_eq!(why(r"\zx"), Some("nothing comes after the end of the input"));
        assert_eq!(why(r"x\A"), Some("nothing comes before the start of the input"));
        assert_eq!(why("a$b^c"), Some("its conditions exclude each other"));
        let can_match = [
            "HOME$", "^HOME", "$", "^$", "a$|b", "(^|x)a", "$?a", "($)*a", "a$\nb", r"a$\s*b", "a$.b", "a\n^b", "(?-s)a.^b|c",
            "a{0}^b", "(a|^){2}b", r"(a)?\1$", r"$(?!x)", "", "[^a]^b", "disk full", r"$\b",
        ];
        for src in can_match {
            assert_eq!(why(src), None, "{src}");
        }
    }

    fn m(pat: &str, text: &str) -> bool {
        parse(pat.as_bytes()).unwrap().matches_whole(text.as_bytes())
    }

    #[test]
    fn the_bitset_reach_is_the_vector_reach() {
        // Every construct, over texts that exercise empty matches, the closure's
        // fixpoint, a bounded repeat, multi-byte characters, a malformed byte
        // and the position one past the last byte: the two forms must name the
        // same end positions from every start.
        let pats = [
            "cond_[0-9]+", "a*b", "(ab|a)(c|bcd)", "x{2,3}", "x{2,}", "x{0,2}y", ".+", "\\w+\\d",
            "[a-c\u{e9}]+", "a?b*", "(a|ab)(bc|c)?", "", "\\s*\\S+", "[^x]{1,3}", "\\u?\\l+\\d?",
            "[\\a\\d]+", "[[:alnum:]_]+", "\\bab\\b", "a\\Bb", "(?i)a[b-d]+", "[\\x80-\\xff]+",
            "[^\\x80-\\xff]+", "(a|b)+?c?", "a+?b*?", "\u{e9}+", "\\x{e9}a",
        ];
        let texts: &[&[u8]] = &[
            b"", b"a", b"ab", b"abc", b"abcd", b"cond_42", b"cond_", b"xx", b"xxx", b"xxxxy",
            b"aaab", b"ba", "\u{e9}a\u{e9}".as_bytes(), b"a\xffb", b"snake_case2", b"  two words ",
        ];
        for pat in pats {
            let p = parse(pat.as_bytes()).unwrap();
            for text in texts {
                let vector = reach(&p, text, vec![0], Alone);
                let bits = reach_bits(&p, text, 1, Alone);
                let from_bits: Vec<usize> = (0..=text.len()).filter(|&i| (bits & (1 << i)) != 0).collect();
                assert_eq!(from_bits, vector, "{pat} over {text:?}");
                assert_eq!(p.longest_prefix(text), vector.iter().copied().max(), "{pat} over {text:?}");
                // The same, over every part of the text.
                for start in 0..=text.len() {
                    for stop in start..=text.len() {
                        let around = Inside { input: text, start };
                        let vector = reach(&p, &text[start..stop], vec![0], around);
                        let bits = reach_bits(&p, &text[start..stop], 1, around);
                        let from_bits: Vec<usize> = (0..=stop - start).filter(|&i| (bits & (1 << i)) != 0).collect();
                        assert_eq!(from_bits, vector, "{pat} over {start}..{stop} of {text:?}");
                    }
                }
            }
        }
    }

    /// A pattern over a part of an input: `\b` and `\B` read the characters
    /// around the part, and the longest length that the caller accepts is
    /// taken.
    #[test]
    fn a_part_of_an_input_reads_the_word_around_it() {
        let longest = |pat: &str, input: &str, start: usize, stop: usize| {
            parse(pat.as_bytes()).unwrap().longest_inside(input.as_bytes(), start, stop, |len| len > 0)
        };
        assert_eq!(longest("C\\d{5}\\b", "C0004217", 0, 6), None, "a digit follows");
        assert_eq!(longest("C\\d{5}\\B", "C0004217", 0, 6), Some(6));
        assert_eq!(longest("C\\d{5}\\b", "C00042 17", 0, 6), Some(6));
        assert_eq!(longest("C\\d{5}\\b", "C00042", 0, 6), Some(6), "the input ends");
        assert_eq!(longest("C\\d{5}\\b", "C00042\u{e9}", 0, 6), None, "a letter of two bytes follows");
        assert_eq!(longest("\\bC\\d", "xC1", 1, 3), None, "a letter is before the part");
        assert_eq!(longest("\\BC\\d", "xC1", 1, 3), Some(2));
        let long = format!("{}1", "a".repeat(200));
        assert_eq!(longest("a{1,200}\\b", &long, 0, 200), None, "the form for a long text");
        assert_eq!(longest("a{1,200}\\B", &long, 0, 200), Some(200));
        let shorter = parse(b"\\d{1,8}").unwrap().longest_inside(b"12345678", 0, 8, |len| len % 3 == 0);
        assert_eq!(shorter, Some(6), "the longest length that is accepted");
    }

    #[test]
    fn classes_and_quantifiers() {
        assert!(m("[A-Z][a-z]+", "Title"));
        assert!(!m("[A-Z][a-z]+", "title"));
        assert!(!m("[A-Z][a-z]+", "TITLE"));
        assert!(m("\\d{4}", "2026"));
        assert!(!m("\\d{4}", "202"));
        assert!(m("\\w+", "snake_case2"));
        assert!(m("a|bc|d", "bc"));
        assert!(m("(ab)+", "ababab"));
        assert!(!m("(ab)+", "aba"));
        assert!(m("[^0-9]+", "letters"));
        assert!(!m("[^0-9]+", "ha2"));
    }

    #[test]
    fn a_class_range_spans_characters_not_bytes() {
        // A byte range cannot express these: above 0x7f the individual bytes
        // of a character carry no order a range could read.
        assert!(m("[\u{3b1}-\u{3c9}]+", "\u{3b1}\u{3b2}\u{3b3}"), "a greek range");
        assert!(!m("[\u{3b1}-\u{3c9}]+", "abc"), "and it excludes latin");
        assert!(m("[\u{430}-\u{44f}]+", "\u{434}\u{430}"), "a cyrillic range");
        // ASCII is the same construct, so the existing spellings keep working.
        assert!(m("[a-z]+", "abc"));
    }

    #[test]
    fn a_property_class_reads_unicode_where_the_ascii_builtins_do_not() {
        assert!(m("\\p{L}+", "\u{3b1}\u{3b2}"), "greek letters are letters");
        assert!(m("\\p{L}+", "abc"));
        assert!(m("\\p{N}+", "123"));
        assert!(m("\\p{Lu}\\p{Ll}+", "Title"));
        assert!(m("\\P{L}+", "123"), "the negation excludes letters");
        assert!(!m("\\P{L}+", "abc"));

        // The stated narrowing: the ASCII built-ins stay ASCII, because the
        // lexer's recognizers are written against them and widening \w would
        // change what lexes as what rather than only what matches.
        assert!(!m("\\w+", "\u{3b1}\u{3b2}"), "\\w is ASCII by decision");
        assert!(m("\\p{L}+", "\u{3b1}\u{3b2}"), "and \\p{{L}} is the wide spelling");
    }

    #[test]
    fn an_unknown_property_is_refused_rather_than_matching_nothing() {
        // A class that silently matched nothing would read as "no such
        // character in the input", which is indistinguishable from a pattern
        // that works.
        let err = parse(b"\\p{Nonesuch}").expect_err("unknown category is refused");
        assert!(err.contains("Nonesuch"), "the diagnostic names it: {err}");
        assert!(err.contains('L'), "and lists what is known: {err}");
        assert!(parse(b"\\p{L").is_err(), "unterminated");
        assert!(parse(b"\\pL").is_err(), "missing brace");
    }

    #[test]
    fn an_escape_flag_or_class_backslash_it_does_not_define_is_refused() {
        for pat in ["\\Z", "\\L", "\\U", "\\H", "\\e", "\\c", "\\o"] {
            let err = parse(pat.as_bytes()).expect_err(pat);
            assert!(err.contains("is not an escape of a regular expression"), "{pat}: {err}");
        }
        let err = parse(b"(?s:.){4}").expect_err("a line flag inside a token");
        assert!(err.contains("means nothing inside a token"), "{err}");
        let err = parse(b"(?q)a").expect_err("an unknown flag");
        assert!(err.contains("is not a flag of a regular expression"), "{err}");
        for pat in ["[\\D]", "[\\W]", "[\\S]", "[\\p{L}]", "[\\b]", "[\\e]"] {
            let err = parse(pat.as_bytes()).expect_err(pat);
            assert!(err.contains("is not an escape in a class"), "{pat}: {err}");
        }
        let err = parse(b"[\\x00-\\xff]{4}").expect_err("a range from a character to a byte past ASCII");
        assert!(err.contains("not from a character to a byte"), "{err}");
        for pat in ["\\x", "\\xg0", "\\x{}", "\\x{110000}", "\\x{d800}", "\\x{263a"] {
            assert!(parse(pat.as_bytes()).is_err(), "{pat}");
        }
        for ok in ["\\d", "\\D", "\\w", "\\W", "\\s", "\\S", "\\a", "\\l", "\\u", "\\h", "\\p{L}", "\\P{L}"] {
            assert!(parse(ok.as_bytes()).is_ok(), "{ok}");
        }
        assert!(m("a\\.b", "a.b"), "punctuation stays literal");
        assert!(!m("a\\.b", "axb"));
        assert!(m("\\(\\d+\\)", "(12)"));
    }

    #[test]
    fn the_letter_escapes_match_ascii_letters_and_hex_digits() {
        assert!(m("\\a+", "Title"));
        assert!(!m("\\a+", "ab1"));
        assert!(m("\\l+", "lower"));
        assert!(!m("\\l+", "Lower"));
        assert!(m("\\u+", "UPPER"));
        assert!(!m("\\u+", "UPPEr"));
        assert!(m("\\h+", "09afAF"));
        assert!(!m("\\h+", "0x1f"));
        assert!(!m("\\a", "\u{e9}"), "\\a is ASCII, as \\w is");
        assert!(m("\\u{2}\\d{4}", "AB1234"), "a quantifier after \\u counts letters");
    }

    #[test]
    fn a_class_takes_escapes_and_posix_names_as_members() {
        let token = "aB3".repeat(12);
        assert!(m("npm_[\\a\\d]{36}", &format!("npm_{token}")));
        let underscored = format!("npm_{}_", &token[..35]);
        assert!(!m("npm_[\\a\\d]{36}", &underscored), "letters and digits, not _");
        assert!(m("npm_\\w{36}", &underscored), "where \\w takes _");
        assert!(m("[\\l\\d]+", "ab12"));
        assert!(!m("[\\l\\d]+", "Ab12"));
        assert!(m("[\\u_]+", "MAX_LEN"));
        assert!(m("[\\h:]+", "fe80::1"));
        assert!(m("[\\s,]+", " ,\t"));
        assert!(m("[\\w-]+", "kebab-case_2"), "a hyphen last is a hyphen");
        assert!(m("[^\\d]+", "abc"));
        assert!(!m("[^\\d]+", "a1"));
        assert!(m("[[:alnum:]]+", "ab12"));
        assert!(!m("[[:alnum:]]+", "ab_12"));
        assert!(m("[[:xdigit:]]{4}", "beEF"));
        assert!(m("[[:upper:][:digit:]]+", "A1B2"));
        assert!(m("[[:punct:]]+", "!/:@[`{~"));
        assert!(!m("[[:punct:]]+", "a"));
        assert!(m("[[:space:]]+", " \t\r\n\x0b\x0c"));
        assert!(m("[\\]]", "]"), "a backslash before punctuation is that punctuation");
        assert!(m("[\\\\]", "\\"));
        assert!(m("[!-\\]]+", "!]"), "and it can end a range");
        // Without `:]` to close it, `[:` is two characters.
        assert!(m("[[:alpha]+", "[:a"));
    }

    #[test]
    fn an_unknown_posix_name_or_a_range_ending_at_a_set_is_refused() {
        let err = parse(b"[[:foo:]]").expect_err("an unknown POSIX name");
        assert!(err.contains("[:foo:] is not a POSIX class"), "{err}");
        assert!(err.contains("alnum"), "and it lists the names: {err}");
        for pat in ["[\\w-.]", "[a-\\d]", "[[:alpha:]-z]", "[a-[:digit:]]"] {
            let err = parse(pat.as_bytes()).expect_err(pat);
            assert!(err.contains("each end of a range in a class is one character"), "{pat}: {err}");
        }
        assert!(m("[\\w.-]+", "a.b-c"), "the hyphen written last");
        assert!(m("[\\w\\-.]+", "a.b-c"), "or as \\-");
    }

    #[test]
    fn a_regex_unicode_escape_is_refused_rather_than_read_as_an_uppercase_letter() {
        for pat in ["\\u0041", "x\\uFFFF", "[\\u00e9]", "[a\\u0041]"] {
            let err = parse(pat.as_bytes()).expect_err(pat);
            assert!(err.contains("write the character itself"), "{pat}: {err}");
        }
        assert!(m("(\\u)0041", "A0041"), "a group puts an uppercase letter before hex digits");
        assert!(m("\\u\\d{4}", "A0041"));
        assert!(m("[\\u\\d]+", "A1B2"), "\\u before another escape is an uppercase letter");
        assert!(m("\\u00", "A00"), "fewer than four hex digits are an uppercase letter and digits");

        // Inside a class `{` is not a count, so `\u{` there can only be a
        // Unicode escape copied from a regex; outside a class it is a count.
        for pat in ["[\\u{2018}\\u{2019}]", "[a\\u{41}]", "[\\u{]"] {
            let err = parse(pat.as_bytes()).expect_err(pat);
            assert!(err.contains("\\u{ in a class"), "{pat}: {err}");
        }
        assert!(m("[\\u\\{]+", "A{B"), "a brace after \\u in a class is written \\{{");
        assert!(m("\\u{2}", "AB"));
        assert!(!m("\\u{2}", "A{2}"));
    }

    #[test]
    fn a_range_from_upper_to_lower_case_takes_the_six_characters_between() {
        // [A-z] is 0x41 to 0x7a, which holds [ \ ] ^ _ and the backtick as well
        // as the letters.
        for c in ["[", "\\", "]", "^", "_", "`"] {
            assert!(m("[A-z]", c), "{c}");
        }
        assert!(!m("[\\a]", "_"), "\\a is the letters alone");
    }

    #[test]
    fn an_anchor_a_count_with_nothing_to_repeat_a_possessive_quantifier_and_a_backreference_are_refused() {
        for (pat, says) in [
            ("^[a-z]+$", "matches a whole token"),
            ("[a-z]+$", "matches a whole token"),
            ("a|^b", "matches a whole token"),
            ("\\Aa", "matches a whole token"),
            ("a\\z", "matches a whole token"),
            ("*ab", "nothing before it to repeat"),
            ("a|+b", "nothing before it to repeat"),
            ("a**", "nothing before it to repeat"),
            ("{2}a", "nothing before it to repeat"),
            ("a{2}{3}", "nothing before it to repeat"),
            ("a{3,1}", "the count {3,1} has its numbers in the wrong order; write {1,3}"),
            ("a++", "no possessive quantifier"),
            ("a*+", "no possessive quantifier"),
            ("a{2,3}+", "no possessive quantifier"),
            ("(ab)\\1", "no backreferences"),
            ("\\0", "no backreferences"),
        ] {
            let err = parse(pat.as_bytes()).expect_err(pat);
            assert!(err.contains(says), "{pat}: {err}");
        }
        assert!(m("\\^\\$", "^$"), "a backslash writes the character");
        assert!(m("\\$\\d+", "$100"));
        assert!(m("a\\*\\+\\?", "a*+?"));
        assert!(m("[$^]+", "$^"), "inside a class they are characters");
        assert!(m("[^$]+", "abc"), "and ^ first in a class negates it");
        assert!(m("{a}", "{a}"), "a brace that holds no count is a character");
    }

    #[test]
    fn a_lazy_quantifier_matches_the_tokens_the_plain_one_matches() {
        let texts = ["", "a", "aa", "aaa", "aaaa", "b", "ab", "aab", "ba", "a?"];
        for (lazy, plain) in [
            ("a+?", "a+"),
            ("a*?b", "a*b"),
            ("ab??", "ab?"),
            ("a{2,3}?", "a{2,3}"),
            ("(a|aa)+?b?", "(a|aa)+b?"),
        ] {
            for text in texts {
                assert_eq!(m(lazy, text), m(plain, text), "{lazy} over {text:?}");
            }
        }
        assert!(!m("a+?", "a?"), "the ? is not a character");
        assert!(m("a+\\?", "a?"), "a backslash writes it");
    }

    #[test]
    fn dot_steps_a_character_not_a_byte() {
        // Three characters, six bytes. Stepping bytes would need six dots and
        // would land inside a character on the way.
        assert!(m("...", "\u{3b1}\u{3b2}\u{3b3}"));
        assert!(!m("......", "\u{3b1}\u{3b2}\u{3b3}"));
        assert_eq!(parse(b".").unwrap().max_len(), Some(MAX_CHAR_BYTES));
        assert_eq!(parse(b"[a-z]").unwrap().max_len(), Some(MAX_CHAR_BYTES));
        // A literal byte and the ASCII built-ins are still one byte.
        assert_eq!(parse(b"a").unwrap().max_len(), Some(1));
        assert_eq!(parse(b"\\d").unwrap().max_len(), Some(1));
    }

    #[test]
    fn malformed_bytes_match_nothing_rather_than_panicking() {
        let pat = parse(b".").expect("parses");
        // A lone continuation byte, a truncated two-byte sequence, a lead byte
        // no character uses, overlong forms of U+0000 and U+FFFF, and a
        // surrogate's form. None starts a character, so none matches, and a
        // pattern cannot land in the middle of one.
        let malformed: [&[u8]; 7] =
            [&[0x80], &[0xc3], &[0xff], &[0xe2, 0x28], &[0xe0, 0x80, 0x80], &[0xf0, 0x8f, 0xbf, 0xbf], &[0xed, 0xa0, 0x80]];
        for bad in malformed {
            assert!(!pat.matches_whole(bad), "no match on {bad:?}");
        }
        let cls = parse("[\u{3b1}-\u{3c9}]".as_bytes()).expect("parses");
        assert!(!cls.matches_whole(&[0xce]), "a truncated greek lead byte");
        let negated = parse(b"[^a]").expect("parses");
        assert!(!negated.matches_whole(&[0xe0, 0x80, 0x80]), "an overlong form is no character a negated class takes");
    }

    /// A byte-pattern nested to the limit parses and matches, the whole
    /// pattern counting as one level, and one nested deeper is refused with a
    /// message naming the limit rather than overflowing the stack.
    #[test]
    fn a_pattern_nesting_past_the_limit_is_refused() {
        let nested = |depth: usize| format!("{}a{}", "(".repeat(depth), ")".repeat(depth));
        parse_in_to_depth(nested(2).as_bytes(), Mode::Token, 3).expect("three levels");
        let err = parse_in_to_depth(nested(3).as_bytes(), Mode::Token, 3).expect_err("four levels");
        assert_eq!(err, "a regular expression nests deeper than 3 groups");
        let limit = crate::parser::NEST_LIMIT as usize;
        assert!(parse(nested(limit - 1).as_bytes()).expect("nested to the limit").matches_whole(b"a"));
        let err = parse_raw(nested(10_000).as_bytes()).expect_err("ten thousand groups");
        assert_eq!(err, format!("a regular expression nests deeper than {limit} groups"));
        let err = parse_within(b"(a)", Mode::Token, 2, 3).expect_err("a group past the token pattern's two");
        assert_eq!(err, "the pattern nests deeper than 3 groups, with the groups of the regular expression in it");
    }

    /// `next_char` reads a character exactly where UTF-8 does: over every
    /// sequence of one to three bytes, and every four-byte sequence led by a
    /// byte that opens a four-byte form, it gives the first character
    /// `std::str::from_utf8` reads, or none where the bytes open with none.
    #[test]
    fn next_char_reads_a_character_where_utf8_does() {
        let theirs = |seq: &[u8]| -> Option<(char, usize)> {
            let valid = match std::str::from_utf8(seq) {
                Ok(text) => text,
                Err(e) => std::str::from_utf8(&seq[..e.valid_up_to()]).expect("the bytes before the error are UTF-8"),
            };
            valid.chars().next().map(|c| (c, c.len_utf8()))
        };
        let check = |seq: &[u8]| assert_eq!(next_char(seq, 0), theirs(seq), "{seq:02X?}");
        for a in 0..=255u8 {
            check(&[a]);
            for b in 0..=255u8 {
                check(&[a, b]);
                for c in 0..=255u8 {
                    check(&[a, b, c]);
                }
            }
        }
        for lead in 0xF0..=0xF4u8 {
            for b in 0x7F..=0xC0u8 {
                for c in 0x7F..=0xC0u8 {
                    for d in 0x7F..=0xC0u8 {
                        check(&[lead, b, c, d]);
                    }
                }
            }
        }
    }

    /// The byte machine answers what the tree walk answers, for every pattern
    /// it accepts, over texts holding an empty match, a bounded repeat, an open
    /// repeat, a multi-byte character and a malformed byte. A pattern it
    /// refuses is not a failure; a different answer is.
    #[test]
    fn the_byte_machine_answers_what_the_tree_walk_answers() {
        let pats = [
            "cond_[0-9]+", "a*b", "(ab|a)(c|bcd)", "x{2,3}", "x{2,}", "x{0,2}y", "\\w+\\d",
            "a?b*", "(a|ab)(bc|c)?", "", "\\s*\\S+", "[0-9a-f]{2,}", "v[0-9]+\\.[0-9]+",
            ".+", "[a-c\u{e9}]+", "\\p{L}+", "[^x]{1,3}", "\\h{2,}", "\\u\\l+", "[\\a\\d]{2,}",
            "[[:alnum:]_]+",
        ];
        let texts: &[&[u8]] = &[
            b"", b"a", b"ab", b"abc", b"abcd", b"cond_42", b"cond_", b"xx", b"xxx", b"xxxxy",
            b"aaab", b"ba", "\u{e9}a\u{e9}".as_bytes(), b"a\xffb", b"snake_case2",
            b"  two words ", b"deadbeef", b"v1.20", b"cond_", b"_0", b"Title", b"A1b2",
        ];
        let mut taken = 0usize;
        for src in pats {
            let p = parse(src.as_bytes()).expect("parses");
            let Some(machine) = p.automaton() else { continue };
            taken += 1;
            for text in texts {
                assert_eq!(
                    machine.matches_whole(text),
                    p.matches_whole(text),
                    "{src:?} over {text:?}"
                );
            }
        }
        assert!(taken >= 12, "the machine took {taken} of the patterns");
        // The gate itself: a leaf reading a character, or a negation over one,
        // is refused rather than stepped a byte at a time.
        for src in [".+", "[a-c\u{e9}]+", "\\p{L}+", "[^x]{1,3}", "[\u{3b1}-\u{3c9}]"] {
            let p = parse(src.as_bytes()).expect("parses");
            assert!(p.automaton().is_none(), "{src:?} reads characters and must be refused");
        }
    }

    #[test]
    fn whole_anchored() {
        // matches_whole requires the whole token, not a substring.
        assert!(!m("\\d+", "12a"));
        assert!(m(".*\\d.*", "12a"));
    }

    /// The control escapes, `\xHH` and `\x{...}` name a line feed, a tab, a
    /// carriage return, a form feed and a vertical tab; one byte; one
    /// character by its code point.
    #[test]
    fn the_control_escapes_and_hex_escapes_name_their_bytes() {
        for (pat, text) in [
            ("a\\nb", "a\nb"),
            ("\\t", "\t"),
            ("\\r\\n", "\r\n"),
            ("\\f\\v", "\x0c\x0b"),
            ("[\\n\\t]+", "\n\t\n"),
            ("\\x41\\x62", "Ab"),
            ("\\x{263A}", "\u{263a}"),
            ("[\\x{3b1}-\\x{3c9}]+", "\u{3b1}\u{3b2}"),
        ] {
            assert!(m(pat, text), "{pat} over {text:?}");
        }
        // \xE9 is one byte, and \x{E9} the character é, whose bytes are C3 A9.
        let byte = parse(b"\\xE9").expect("parses");
        assert!(byte.matches_whole(&[0xe9]) && !byte.matches_whole("\u{e9}".as_bytes()));
        let character = parse(b"\\x{E9}").expect("parses");
        assert!(character.matches_whole("\u{e9}".as_bytes()) && !character.matches_whole(&[0xe9]));
        // In a class \x80 to \xFF are bytes, as outside one.
        let bytes = parse(b"[\\x80-\\xFF]+").expect("parses");
        assert!(bytes.matches_whole("\u{e9}".as_bytes()), "the two bytes of é");
        assert!(bytes.matches_whole(&[0xe9]), "a lone byte");
        assert!(!bytes.matches_whole(b"e"));
        let not_bytes = parse(b"[^\\x80-\\xFF]").expect("parses");
        assert!(not_bytes.matches_whole("\u{e9}".as_bytes()), "a negated class reads a character, and é is none of its bytes");
        assert!(!not_bytes.matches_whole(&[0xe9]), "a stray byte matches nothing negated inside a token");
        // \a stays a letter rather than the bell character.
        assert!(m("\\a", "q") && !m("\\a", "\x07"));
    }

    /// A character written in the pattern is one atom, so a quantifier after
    /// it repeats the whole character.
    #[test]
    fn a_written_character_is_one_atom() {
        assert!(m("\u{e9}+", "\u{e9}\u{e9}\u{e9}"));
        assert!(m("caf\u{e9}?", "caf"));
        assert!(m("\u{3b1}{2}", "\u{3b1}\u{3b1}"));
        let repeated = parse("\u{e9}+".as_bytes()).expect("parses");
        assert!(!repeated.matches_whole(&[0xc3, 0xa9, 0xa9]), "the quantifier repeats the character, not its last byte");
        // A backslash before one is that character.
        assert!(m("\\\u{e9}", "\u{e9}"));
    }

    /// `(?i)` folds letters of any script, in a literal, a class, an escape
    /// and a property, for the rest of its group or for the group it opens.
    #[test]
    fn case_folds_letters_of_any_script_where_i_is_on() {
        assert!(m("(?i)abc", "AbC"));
        assert!(m("(?i)[a-c]+", "ABCabc"));
        assert!(m("(?i)\u{e9}", "\u{c9}"), "é folds with É");
        assert!(m("(?i)\u{3c3}", "\u{3a3}") && m("(?i)\u{3c3}", "\u{3c2}"), "σ with Σ and ς");
        assert!(m("(?i)k", "\u{212a}"), "k with the Kelvin sign");
        assert!(!m("(?i)i", "\u{131}"), "the dotless i keeps to itself");
        assert!(m("(?i)\\l+", "MiXed"), "\\l folds to every letter");
        assert!(m("(?i)\\p{Lu}+", "aB"), "(?i)\\p{{Lu}} holds every cased letter");
        assert!(m("(?i)\\x41", "a"), "a byte below 0x80 is the letter it spells");
        assert!(m("a(?i:b)c", "aBc") && !m("a(?i:b)c", "aBC"), "a scoped flag ends with its group");
        assert!(m("(?i)a(?-i)b", "Ab") && !m("(?i)a(?-i)b", "AB"), "and - turns it off");
        assert!(m("(a(?i)b)c", "aBc") && !m("(a(?i)b)c", "aBC"), "a flag directive holds to its group's end");
        assert!(m("(?i)a|b", "B"), "and across the alternatives after it");
        assert!(m("(?i)[^a]", "b") && !m("(?i)[^a]", "A"), "a negated class folds before it negates");
    }

    /// `(?x)` ignores whitespace and `#` comments outside a class and keeps
    /// whitespace inside one; `(?U)` swaps which quantifiers are lazy.
    #[test]
    fn verbose_mode_ignores_whitespace_outside_a_class_and_swap_greed_swaps() {
        assert!(m("(?x) a b # a comment\n c", "abc"));
        assert!(m("(?x)[a b]+", "a b"), "a space in a class is kept");
        assert!(m("(?x)a\\ b", "a b"), "an escaped space is a space");
        assert!(m("(?x)a +", "aaa"), "whitespace between an atom and its quantifier");
        assert!(matches!(parse(b"(?U)a+").expect("parses"), BytePat::Lazy(_)), "(?U) makes a plain quantifier lazy");
        assert!(matches!(parse(b"(?U)a+?").expect("parses"), BytePat::Plus(_)), "and a ? after one greedy");
        assert!(matches!(parse(b"a+?").expect("parses"), BytePat::Lazy(_)));
    }

    /// Inside a token the anchors and the line flags are refused, `\b` and
    /// `\B` read the token alone, and a plain group only groups; a raw search
    /// reads each.
    #[test]
    fn inside_a_token_b_reads_the_token_alone_and_the_anchors_are_refused() {
        assert!(m("\\bfoo\\b", "foo"), "the token's edges are the text's edges");
        assert!(m("foo\\Bbar", "foobar") && !m("foo\\bbar", "foobar"));
        assert!(m("a\\b-\\bb", "a-b"));
        assert!(m("\\B-", "-"), "between the start and a character that is no word character");
        assert!(m("\u{3b1}\\b \\b\u{3b2}", "\u{3b1} \u{3b2}"), "letters of any script are word characters");
        assert!(!m("x\\b\u{e9}", "x\u{e9}"), "x and é are both word characters");
        assert!(m("\u{b2}\\B_", "\u{b2}_"), "a digit of any script is a word character");
        for pat in ["^a", "a$", "\\Aa", "a\\z", "(?m)a", "(?s:.)", "(?-s)."] {
            assert!(parse(pat.as_bytes()).is_err(), "{pat}");
            assert!(parse_raw(pat.as_bytes()).is_ok(), "{pat} in a raw search");
        }
        assert_eq!(parse(b"(ab)").expect("parses"), parse(b"ab").expect("parses"), "a plain group only groups");
        assert_eq!(parse_raw(b"(ab)").expect("parses"), BytePat::Group(Box::new(parse(b"ab").expect("parses")), Capture { index: Some(1), name: None }));
        assert_eq!(parse_raw(b"^.$").expect("parses"), BytePat::Concat(vec![BytePat::Look(Look::LineStart), BytePat::Any, BytePat::Look(Look::LineEnd)]));
        assert_eq!(parse_raw(b"(?-m)^(?-s).$").expect("parses"), BytePat::Concat(vec![BytePat::Look(Look::Start), BytePat::AnyButLineFeed, BytePat::Look(Look::End)]));
        assert_eq!(parse_raw(b"\\W").expect("parses"), BytePat::Class(vec![('0', '9'), ('A', 'Z'), ('_', '_'), ('a', 'z')], true), "\\W is a negated class in a raw search");
        assert_eq!(parse(b"\\W").expect("parses"), BytePat::Builtin(ByteClassKind::NotWord), "and one byte inside a token");
    }

    /// Groups capture by number in a raw search, counted by opening
    /// parenthesis, and by name in both places.
    #[test]
    fn groups_capture_by_number_and_by_name() {
        fn captures(p: &BytePat, out: &mut Vec<Capture>) {
            match p {
                BytePat::Group(inner, c) => {
                    out.push(c.clone());
                    captures(inner, out);
                }
                BytePat::Concat(v) | BytePat::Alt(v) => v.iter().for_each(|q| captures(q, out)),
                BytePat::Star(q) | BytePat::Plus(q) | BytePat::Opt(q) | BytePat::Repeat(q, ..) | BytePat::Lazy(q) => captures(q, out),
                _ => {}
            }
        }
        let of = |p: &BytePat| {
            let mut out = Vec::new();
            captures(p, &mut out);
            out
        };
        let numbered = |index: usize, name: Option<&str>| Capture { index: Some(index), name: name.map(str::to_string) };
        let raw = parse_raw(b"(a(?<y>b)(?:c)(?P<z>d))(e):w").expect("parses");
        assert_eq!(of(&raw), [numbered(1, None), numbered(2, Some("y")), numbered(3, Some("z")), numbered(4, Some("w"))]);
        assert_eq!(of(&parse_raw(b"(a):user.name").expect("parses")), [numbered(1, Some("user.name"))], "a name takes the dotted parts a register's does");
        // Inside a token only a named group captures, each numbered among the
        // named groups, and the same bytes match with its name taken away.
        let token = parse(b"v(?<major>\\d+)(a)(\\d+):minor(?P<rest>.)").expect("parses");
        assert_eq!(of(&token), [numbered(1, Some("major")), numbered(2, Some("minor")), numbered(3, Some("rest"))]);
        assert!(token.binds());
        assert!(!token.without_names().binds());
        assert_eq!(token.without_names(), parse(b"v(\\d+)(a)(\\d+)(.)").expect("parses"));
        assert!(!parse(b"v(\\d+)(?:a)").expect("parses").binds());
        assert!(parse(b"(?<a>x)(?<a>y)").expect_err("a name taken twice").contains("taken twice"));
        // A colon before anything but a name stays a colon, and \: always is
        // one.
        assert!(m("(\\d+):(\\d+)", "12:30"));
        assert!(m("(a)\\:b", "a:b"));
        for (pat, says) in [
            ("(?<a>x)(?<a>y)", "taken twice"),
            ("(x):a(y):a", "taken twice"),
            ("(?<a>x):b", "only a plain group takes a :name"),
            ("(?:x):b", "only a plain group takes a :name"),
            ("(?#note)", "(?#"),
            ("(?Px:a)", "takes a name"),
            ("(?<1a>x)", "starts with a letter"),
            ("(?)", "expected a flag after"),
            ("(?i", "expected"),
        ] {
            let err = parse_raw(pat.as_bytes()).expect_err(pat);
            assert!(err.contains(says), "{pat}: {err}");
        }
    }

    /// Between backticks lookaround, references, atomic groups and possessive
    /// quantifiers stay refused, with a message naming the raw search that
    /// takes them, and a raw search reads each as its node.
    #[test]
    fn only_a_raw_search_takes_lookaround_references_and_atomic_groups() {
        for (pat, says) in [
            ("(?=x)", "lookaround"),
            ("(?!x)", "lookaround"),
            ("(?<=x)y", "lookaround"),
            ("(?<!x)y", "lookaround"),
            ("(?>x)", "no atomic group"),
            ("x*+", "no possessive quantifier"),
            ("x++", "no possessive quantifier"),
            ("x?+", "no possessive quantifier"),
            ("x{1,2}+", "no possessive quantifier"),
            ("(x)\\1", "no backreferences"),
            ("(?P=x)", "(?P"),
        ] {
            let err = parse(pat.as_bytes()).expect_err(pat);
            assert!(err.contains(says), "{pat}: {err}");
        }
        for pat in ["\\g{1}", "\\k<x>", "\\k{x}"] {
            let err = parse(pat.as_bytes()).expect_err(pat);
            assert!(err.contains("is not an escape of a regular expression"), "{pat}: {err}");
        }
        let body = |pat: &str| Box::new(parse_raw(pat.as_bytes()).expect(pat));
        assert_eq!(parse_raw(b"(?=a)").expect("parses"), BytePat::LookAhead { body: body("a"), negated: false });
        assert_eq!(parse_raw(b"(?!a)").expect("parses"), BytePat::LookAhead { body: body("a"), negated: true });
        assert_eq!(parse_raw(b"(?<=a)").expect("parses"), BytePat::LookBehind { body: body("a"), negated: false });
        assert_eq!(parse_raw(b"(?<!a)").expect("parses"), BytePat::LookBehind { body: body("a"), negated: true });
        assert_eq!(parse_raw(b"(?>a)").expect("parses"), BytePat::Atomic(body("a")));
        for (possessive, quantifier) in [("a*+", "a*"), ("a++", "a+"), ("a?+", "a?"), ("a{1,2}+", "a{1,2}")] {
            assert_eq!(parse_raw(possessive.as_bytes()).expect(possessive), BytePat::Atomic(body(quantifier)), "{possessive}");
        }
        // None of these can bind, so a colon after one is a colon.
        let colon = |pat: &str| BytePat::Concat(vec![*body(pat), BytePat::Byte(b':'), BytePat::Byte(b'b')]);
        for assertion in ["(?=a)", "(?!a)", "(?<=a)", "(?<!a)", "(?>a)"] {
            let written = format!("{assertion}:b");
            assert_eq!(parse_raw(written.as_bytes()).expect(&written), colon(assertion), "{written}");
        }
    }

    /// A possessive quantifier stays greedy under `(?U)`, and a `?` after one
    /// has nothing to repeat.
    #[test]
    fn a_possessive_quantifier_stays_greedy_under_swapped_greed() {
        let greedy = parse_raw(b"a*").expect("parses");
        assert_eq!(parse_raw(b"(?U)a*+").expect("parses"), BytePat::Atomic(Box::new(greedy.clone())));
        assert_eq!(parse_raw_with(b"a*+", crate::parser::NEST_LIMIT, false, true).expect("parses"), BytePat::Atomic(Box::new(greedy)));
        for pat in ["a*+?", "a*?+", "a++?", "a*++", "a{2}+?"] {
            let err = parse_raw(pat.as_bytes()).expect_err(pat);
            assert!(err.contains("nothing before it to repeat"), "{pat}: {err}");
        }
    }

    /// The spellings of a reference, the group each means, and where the
    /// flag in force at it says it folds.
    #[test]
    fn a_reference_names_a_group_by_number_or_by_name() {
        fn found(p: &BytePat, out: &mut Vec<(usize, bool)>) {
            match p {
                BytePat::BackRef { group, fold } => out.push((*group, fold.is_some())),
                BytePat::Concat(v) | BytePat::Alt(v) => v.iter().for_each(|q| found(q, out)),
                BytePat::Group(q, _) | BytePat::Star(q) | BytePat::Plus(q) | BytePat::Opt(q) | BytePat::Lazy(q) | BytePat::Atomic(q) => found(q, out),
                BytePat::LookAhead { body, .. } | BytePat::LookBehind { body, .. } => found(body, out),
                _ => {}
            }
        }
        let references = |pat: &str| {
            let mut out = Vec::new();
            found(&parse_raw(pat.as_bytes()).expect(pat), &mut out);
            out
        };
        assert_eq!(references("(a)\\1"), [(1, false)]);
        assert_eq!(references("(a)\\g{1}"), [(1, false)]);
        assert_eq!(references("(?<x>a)(?P=x)"), [(1, false)]);
        assert_eq!(references("(?<x>a)\\k<x>"), [(1, false)]);
        assert_eq!(references("(?P<x>a)\\k{x}"), [(1, false)]);
        assert_eq!(references("(?<x>a)\\k'x'"), [(1, false)]);
        assert_eq!(references("(a)\\g1"), [(1, false)]);
        assert_eq!(references("(?<x>a)\\g{x}"), [(1, false)]);
        assert_eq!(references("(a)(b)\\g{-1}"), [(2, false)]);
        assert_eq!(references("(a)(b)\\g{-2}"), [(1, false)]);
        assert_eq!(references("(a(b))\\g{-1}"), [(2, false)], "groups count as they open");
        assert_eq!(references("(a\\g{-1})"), [(1, false)], "a group still open");
        assert_eq!(references("\\g{x}(?<x>a)"), [(1, false)], "a name taken later");
        assert_eq!(references("(a):x\\k<x>"), [(1, false)], "a :name is a name too");
        assert_eq!(references("(?P=x)(?<x>a)"), [(1, false)], "a name taken later");
        assert_eq!(references("\\2(a)(b)"), [(2, false)], "a number opened later");
        assert_eq!(references("(a\\1)"), [(1, false)], "a group still open");
        assert_eq!(references("(a):x(\\k<x>)(b\\k<y>):y"), [(1, false), (3, false)]);
        assert_eq!(references("(a)(?i)\\1"), [(1, true)]);
        assert_eq!(references("(?i:(a))\\1"), [(1, false)], "the flag at the reference decides");
        assert_eq!(references("(?i)(a)(?-i)\\1"), [(1, false)]);
        let twenty = "(a)".repeat(20);
        assert_eq!(references(&format!("{twenty}\\12")), [(12, false)], "two digits");
        assert_eq!(references(&format!("{twenty}\\g{{1}}2")), [(1, false)]);
        assert_eq!(references(&format!("{twenty}\\189")), [(18, false)], "an 8 or a 9 is no octal digit");
    }

    /// A reference to no group, and the spellings a reference does not take,
    /// are refused, each saying why.
    #[test]
    fn a_reference_that_names_no_group_or_is_spelled_otherwise_is_refused() {
        for (pat, says) in [
            ("(a)\\2", "names group 2"),
            ("(a)\\10", "names group 10"),
            ("\\1", "names group 1"),
            ("(a)\\g{2}", "names group 2"),
            ("(?P=x)", "named x"),
            ("(?<y>a)\\k<x>", "named x"),
            ("\\k{x}", "named x"),
            ("\\0", "numbered from 1"),
            ("\\g{0}", "numbered from 1"),
            ("(a)\\g<1>", "subroutine"),
            ("(?<x>a)\\g<x>", "subroutine"),
            ("(a)\\g-1", "a count back"),
            ("(a)\\g", "a count back"),
            ("(a)\\gx", "a count back"),
            ("(a)\\g{-", "a count back"),
            ("(a)\\g{-x}", "a count back"),
            ("(a)\\g{1", "a count back"),
            ("(?<x>a)\\g{x", "a count back"),
            ("(a)\\g{}", "starts with a letter"),
            ("(a)\\g12", "names group 12"),
            ("(?<x>a)\\g{y}", "named y"),
            ("(?<x>a)\\k'y'", "named y"),
            ("\\g{-1}(a)", "counts back past the first group"),
            ("(a)\\g{-2}", "counts back past the first group"),
            ("(a)\\g{-0}", "counts back past the first group"),
            ("(a)\\k[x]", "single quotes"),
            ("(?<x>a)\\k<x", "expected `>`"),
            ("(?<x>a)\\k{x", "expected `}`"),
            ("(?<x>a)\\k'x", "expected `'`"),
            ("(?<x>a)(?P=x", "expected `)`"),
            ("\\123", "octal"),
            ("(a)\\012", "numbered from 1"),
        ] {
            let err = parse_raw(pat.as_bytes()).expect_err(pat);
            assert!(err.contains(says), "{pat}: {err}");
        }
    }

    /// A lookbehind is taken where its longest match is bounded, a reference
    /// in one counting its group's length, and refused where it is not.
    #[test]
    fn a_lookbehind_needs_a_bound_on_its_longest_match() {
        for pat in ["(?<=a|bc)x", "(?<=a{1,3})x", "(?<=.)x", "(?<=[a-z\u{e9}])x", "(a)(?<=\\1)x", "(?<=\\b)x", "(?<=(?:)*)x", "(?<=\\1)(a)"] {
            assert!(parse_raw(pat.as_bytes()).is_ok(), "{pat}");
        }
        for pat in ["(?<=a*)x", "(?<!a+)x", "(?<=a{2,})x", "(a*)(?<=\\1)x", "(?<=\\1)(a+)", "(a\\1)(?<=\\1)", "(?<=a(?<=b*))x"] {
            let err = parse_raw(pat.as_bytes()).expect_err(pat);
            assert!(err.contains("must be bounded"), "{pat}: {err}");
        }
    }

    /// The bytes a pattern takes, a reference counting its group's, under
    /// `(?i)` the characters that fold with those.
    #[test]
    fn the_lengths_of_a_pattern_count_its_parts() {
        let lengths = |pat: &str| {
            let p = parse_raw(pat.as_bytes()).expect(pat);
            Lengths::of_pattern(&p, 4).of(&p)
        };
        assert_eq!(lengths("a"), (1, Some(1)));
        assert_eq!(lengths("."), (1, Some(4)));
        assert_eq!(lengths("[a-z]"), (1, Some(1)));
        assert_eq!(lengths("[a\u{e9}]"), (1, Some(2)));
        assert_eq!(lengths("\u{e9}"), (2, Some(2)));
        assert_eq!(lengths("a|bcd"), (1, Some(3)));
        assert_eq!(lengths("a?b"), (1, Some(2)));
        assert_eq!(lengths("(?:ab){2,3}"), (4, Some(6)));
        assert_eq!(lengths("a+"), (1, None));
        assert_eq!(lengths("(?:\\b)*"), (0, Some(0)));
        assert_eq!(lengths("(?=abc)"), (0, Some(0)));
        assert_eq!(lengths("(?>ab)"), (2, Some(2)));
        assert_eq!(lengths("(ab)\\1"), (4, Some(4)));
        assert_eq!(lengths("(?i)(ab)\\1"), (3, Some(10)), "each of two characters folding with four bytes at most");
        assert_eq!(lengths("(a\\1)"), (2, None), "a group holding a reference to itself");
    }

    /// Each character's sets of the Unicode Consortium's CaseFolding.txt, by
    /// its C and S lines: the characters with its simple case folding, in
    /// character order, for every character two or more have one folding.
    fn simple_fold_sets() -> std::collections::BTreeMap<char, Vec<char>> {
        let file = crate::oracle::case_foldings();
        let mut by_folding: std::collections::BTreeMap<char, Vec<char>> = std::collections::BTreeMap::new();
        for (&c, &folded) in &file.simple {
            by_folding.entry(folded).or_insert_with(|| vec![folded]).push(c);
        }
        let mut sets = std::collections::BTreeMap::new();
        for set in by_folding.values_mut() {
            set.sort_unstable();
            for &c in set.iter() {
                sets.insert(c, set.clone());
            }
        }
        sets
    }

    /// Under `(?i)` a character is the class of every character with its
    /// simple case folding in the Unicode Consortium's CaseFolding.txt, the
    /// corpus source unicode-casefolding, and a character alone in its
    /// folding is its own bytes. Two characters fold together, as a range
    /// and by a reference, exactly where the file gives them one folding.
    #[test]
    fn under_i_a_character_is_every_character_with_its_simple_folding() {
        let sets = simple_fold_sets();
        assert_eq!(sets.len(), 1533 + 1502, "the 1,533 characters with a C or an S line and the 1,502 they fold to, none of which folds");
        let spelled = |flags: &str, c: char| parse_raw(format!("{flags}\\x{{{:X}}}", u32::from(c)).as_bytes()).expect("parses");
        for (&c, set) in &sets {
            let class: Vec<(char, char)> = set.iter().map(|&f| (f, f)).collect();
            assert_eq!(spelled("(?i)", c), BytePat::Class(class.clone(), false), "U+{:04X}", u32::from(c));
            assert_eq!(fold_ranges(&[(c, c)], ByteFold::Simple), merge_ranges(class), "U+{:04X}", u32::from(c));
            for &d in set {
                assert!(folds_with(c, d, ByteFold::Simple), "U+{:04X} and U+{:04X}", u32::from(c), u32::from(d));
            }
        }
        // The dotted capital I and the dotless i have a Turkic line alone, and
        // a letter with no case has none: each is its own bytes.
        for c in ['\u{130}', '\u{131}', '\u{5D0}', '7'] {
            assert!(!sets.contains_key(&c));
            assert_eq!(spelled("(?i)", c), spelled("", c), "U+{:04X}", u32::from(c));
            assert_eq!(fold_ranges(&[(c, c)], ByteFold::Simple), [(c, c)]);
        }
        assert!(!folds_with('I', '\u{131}', ByteFold::Simple));
        assert!(!folds_with('i', '\u{130}', ByteFold::Simple));
        // A range holds the set of every character in it.
        let latin: Vec<(char, char)> = ('\u{0}'..='\u{24F}').flat_map(|c| sets.get(&c).cloned().into_iter().flatten()).map(|f| (f, f)).collect();
        assert_eq!(fold_ranges(&[('\u{0}', '\u{24F}')], ByteFold::Simple), merge_ranges([latin, vec![('\u{0}', '\u{24F}')]].concat()));
        let lower: Vec<(char, char)> = ('a'..='z').flat_map(|c| sets[&c].clone()).map(|f| (f, f)).collect();
        assert_eq!(fold_ranges(&[('a', 'z')], ByteFold::Simple), merge_ranges(lower));
        assert_eq!(fold_ranges(&[('a', 'z')], ByteFold::Simple), [('A', 'Z'), ('a', 'z'), ('\u{17F}', '\u{17F}'), ('\u{212A}', '\u{212A}')]);
    }

    /// The simple fold sets are what the regex crate's `(?i)` matches, for
    /// every character that folds with another: a second reading of the same
    /// Unicode data. A character the regex crate's own tables do not yet
    /// assign is left out of the comparison.
    #[test]
    fn the_fold_sets_are_the_regex_crates_case_folding() {
        let unassigned = regex::Regex::new(r"^\p{Cn}$").expect("compiles");
        let cased: Vec<char> = crate::casefold::classes().flatten().copied().filter(|c| !unassigned.is_match(&c.to_string())).collect();
        assert!(cased.len() > 2_900, "{} characters fold", cased.len());
        let theirs = |c: char| {
            let re = regex::Regex::new(&format!("(?i)^\\x{{{:X}}}$", u32::from(c))).expect("compiles");
            cased.iter().copied().filter(|d| re.is_match(&d.to_string())).collect::<Vec<char>>()
        };
        for &c in &cased {
            let ours: Vec<char> = crate::casefold::class(c).into_iter().flatten().copied().filter(|d| cased.contains(d)).collect();
            assert_eq!(theirs(c), ours, "the folds of {c:?}, U+{:04X}", u32::from(c));
        }
        for c in ['\u{131}', '\u{130}'] {
            assert_eq!(theirs(c), Vec::<char>::new(), "{c:?} folds with no character that folds");
        }
    }

    /// Under `(?ia)` an ASCII letter is its two cases and every other
    /// character is itself: `k` is not the Kelvin sign and `s` is not the long
    /// s, which `(?i)` folds them with (`212A; C; 006B` and `017F; C; 0073`
    /// in CaseFolding.txt), in a class, in a range, by a reference and inside
    /// a token alike.
    #[test]
    fn under_ia_an_ascii_letter_is_its_two_cases_and_nothing_else() {
        let spelled = |pat: &str| parse_raw(pat.as_bytes()).expect(pat);
        for c in (0..128u8).map(char::from) {
            let narrow = spelled(&format!("(?ia)\\x{{{:X}}}", u32::from(c)));
            if c.is_ascii_alphabetic() {
                let (upper, lower) = (c.to_ascii_uppercase(), c.to_ascii_lowercase());
                assert_eq!(narrow, BytePat::Class(vec![(upper, upper), (lower, lower)], false), "{c:?}");
            } else {
                assert_eq!(narrow, spelled(&format!("\\x{{{:X}}}", u32::from(c))), "{c:?}");
            }
            for d in (0..128u8).map(char::from) {
                assert_eq!(folds_with(c, d, ByteFold::Ascii), c.eq_ignore_ascii_case(&d), "{c:?} and {d:?}");
            }
        }
        assert_eq!(spelled("(?ia)\u{e9}"), spelled("\u{e9}"), "a letter past ASCII is itself");
        assert_eq!(spelled("(?ia)[a-z]"), BytePat::Class(vec![('A', 'Z'), ('a', 'z')], false));
        assert_eq!(spelled("(?ia)[k\u{e9}]"), BytePat::Class(vec![('K', 'K'), ('k', 'k'), ('\u{e9}', '\u{e9}')], false));
        assert_eq!(fold_ranges(&[('0', '\u{17F}')], ByteFold::Ascii), [('0', '\u{17F}')]);
        assert_eq!(fold_ranges(&[('M', 'c')], ByteFold::Ascii), [('A', 'C'), ('M', 'c'), ('m', 'z')]);
        assert!(folds_with('k', '\u{212A}', ByteFold::Simple) && !folds_with('k', '\u{212A}', ByteFold::Ascii));
        assert!(folds_with('\u{17F}', 's', ByteFold::Simple) && !folds_with('\u{17F}', 's', ByteFold::Ascii));
        let whole = |pat: &str, text: &str| parse(pat.as_bytes()).expect(pat).matches_whole(text.as_bytes());
        assert!(whole("(?i)kelvin", "\u{212A}ELVIN") && !whole("(?ia)kelvin", "\u{212A}ELVIN"));
        assert!(whole("(?ia)kelvin", "KELVIN") && whole("(?ia)Kelvin", "kelvin"));
        assert!(whole("(?ia)is(?-a)is", "ISI\u{17F}") && !whole("(?ia)isis", "ISI\u{17F}"));
        assert!(!whole("(?ia)is(?-a)is", "I\u{17F}IS"), "the first two letters fold by ASCII alone");
        // The flag at a reference decides how it folds.
        let fold_at = |pat: &str| match spelled(pat) {
            BytePat::Concat(parts) => parts.iter().find_map(|part| match part {
                BytePat::BackRef { fold, .. } => Some(*fold),
                _another_part => None,
            }),
            _no_sequence => None,
        };
        assert_eq!(fold_at("(a)\\1"), Some(None));
        assert_eq!(fold_at("(a)(?i)\\1"), Some(Some(ByteFold::Simple)));
        assert_eq!(fold_at("(a)(?ia)\\1"), Some(Some(ByteFold::Ascii)));
        assert_eq!(fold_at("(?ia)(a)(?-a)\\1"), Some(Some(ByteFold::Simple)));
        assert_eq!(fold_at("(?ia)(a)(?-i)\\1"), Some(None));
    }

    /// The flag `a` narrows `i`, so it is refused where `i` is not in force,
    /// and a letter that is no flag is refused with the flags there are.
    #[test]
    fn the_flag_a_is_refused_where_i_is_not_in_force() {
        for pat in ["(?a)x", "(?a:x)", "(?ia-i)x", "(?i)x(?-i)(?a)y", "(?x)(?a)y"] {
            let err = parse_raw(pat.as_bytes()).expect_err(pat);
            assert!(err.contains("the flag a narrows the fold of i to the ASCII letters"), "{pat}: {err}");
        }
        for pat in ["(?ia)x", "(?i)(?a)x", "(?i)(?a:x)", "(?ai)x", "(?i-a)x", "(?ia)x(?-a)y", "(?ia)x(?-i)y(?i)z", "(?-a)x"] {
            if let Err(why) = parse_raw(pat.as_bytes()) {
                panic!("{pat} is refused: {why}");
            }
        }
        let err = parse_raw(b"(?q)x").expect_err("no such flag");
        assert!(err.contains("the flags are a, i, m, s, x and U"), "{err}");
        let err = parse(b"(?m)x").expect_err("no lines inside a token");
        assert!(err.contains("the flags a token takes are a, i, x and U"), "{err}");
    }

    /// The fold a width of the case rung names for a byte-pattern: simple and
    /// ASCII folding, and a refusal that says why for the two that fold no
    /// character to one character.
    #[test]
    fn a_byte_pattern_takes_the_simple_and_the_ascii_fold() {
        use crate::orbit::CaseFold;
        for (width, taken) in [(CaseFold::Simple, ByteFold::Simple), (CaseFold::Ascii, ByteFold::Ascii)] {
            match ByteFold::of(width) {
                Ok(fold) => assert_eq!(fold, taken, "{width:?}"),
                Err(why) => panic!("{width:?} is refused: {why}"),
            }
        }
        let full = ByteFold::of(CaseFold::Full).expect_err("full folding");
        assert!(full.contains("full case folding changes a text's length") && full.contains("(?ia)"), "{full}");
        let lower = ByteFold::of(CaseFold::Lower).expect_err("lowercase");
        assert!(lower.contains("lowercase depends on a letter's place in its text") && lower.contains("(?i)"), "{lower}");
    }

    /// The runs a folded cut can go by: the whole literal folded, each branch of
    /// an alternation through its group, a letter's class under `(?i)` read as
    /// the letter, a run broken where a class holds more than a letter's two
    /// cases, and none where some match need hold no run.
    #[test]
    fn folded_runs_name_what_every_match_holds() {
        let runs = |src: &[u8], fold: bool| parse_raw_with(src, 100, fold, false).expect("parses").folded_runs();
        assert_eq!(runs(b"Whale", false), vec![b"whale".to_vec()]);
        assert_eq!(runs(b"Whale", true), vec![b"whale".to_vec()]);
        assert_eq!(runs(b"(Bulkington|Tashtego)", false), vec![b"bulkington".to_vec(), b"tashtego".to_vec()]);
        assert_eq!(runs(b"Bulkington", true), vec![b"ington".to_vec()], "k folds with the Kelvin sign too");
        let narrow = match parse_raw_at(b"Bulkington", 100, Some(ByteFold::Ascii), false) {
            Ok(pattern) => pattern.folded_runs(),
            Err((at, why)) => panic!("refused at byte {at}: {why}"),
        };
        assert_eq!(narrow, vec![b"bulkington".to_vec()], "under ASCII folding k is its two cases alone");
        assert_eq!(runs(b"whale|[a-z]+", false), Vec::<Vec<u8>>::new(), "a branch holding no run leaves no cut");
        assert_eq!(runs(b"x*", false), Vec::<Vec<u8>>::new());
    }
}
