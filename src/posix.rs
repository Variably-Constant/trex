//! Grep's basic and extended regular expressions, translated into the syntax
//! of a raw search.
//!
//! [`translate`] reads one pattern as GNU grep reads it under a UTF-8 locale
//! and writes the raw search that finds the same lines, one line at a time:
//! `^` and `$` are the line's edges because the line is the whole input. The
//! two syntaxes share one reader, and what differs is which spelling of an
//! operator is the operator:
//!
//! | | basic | extended |
//! |---|---|---|
//! | group | `\(` `\)` | `(` `)` |
//! | alternation | `\|` | `\|` |
//! | one or more, none or one | `\+` `\?` | `+` `?` |
//! | a count | `\{m,n\}` | `{m,n}` |
//!
//! A repetition with nothing before it reads differently in each. In a basic
//! expression it is the character: `*a` finds `*a`, and so does `^*a`, an
//! anchor being no atom there. In an extended one it repeats nothing and is
//! dropped, so `*a` finds `a`, while one after an anchor repeats the anchor,
//! so `^*a` finds any `a` and `^+a` a line starting with one.
//!
//! The classes are the locale's. `\w`, `\s`, `\b` and the bracket classes
//! read Unicode letters, digits and spaces, `[[:digit:]]` and `[[:xdigit:]]`
//! stay ASCII, and `.` and a negated class take one character and never a
//! stray byte. A class is therefore written out as its characters' ranges,
//! the negated ones as what is left of every character, since a raw search's
//! `.` and `[^x]` take a stray byte.
//!
//! ```
//! use trex::byte_search::RawRegex;
//! use trex::posix::{Syntax, translate};
//!
//! let basic = translate(br"\(ab\)\1\{2\}", Syntax::Basic, false, 0).unwrap();
//! assert_eq!(basic.source, br"(ab)\g{1}{2}");
//! assert_eq!(basic.groups, 1);
//!
//! // `+` is a plus sign in a basic expression and an operator in an extended one.
//! let plus = translate(b"a+", Syntax::Basic, false, 0).unwrap();
//! assert!(RawRegex::new(&plus.source).unwrap().find_at(b"a+", 0).is_some());
//! assert!(RawRegex::new(&plus.source).unwrap().find_at(b"aa", 0).is_none());
//! let plus = translate(b"a+", Syntax::Extended, false, 0).unwrap();
//! assert!(RawRegex::new(&plus.source).unwrap().find_at(b"aa", 0).is_some());
//! ```

use std::io::Write as _;
use crate::set_once::SetOnce;

use crate::bytepat::{BytePat, Look, UnicodeClass, fold_ranges, merge_ranges, next_char, property_ranges};

/// Which of grep's two syntaxes a pattern is written in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Syntax {
    /// Basic regular expressions, grep's default and its `-G`.
    Basic,
    /// Extended regular expressions, its `-E`.
    Extended,
}

/// A pattern translated into a raw search's source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Translated {
    /// The raw search's source.
    pub source: Vec<u8>,
    /// How many groups the pattern opens, which offsets the references of a
    /// pattern joined after it.
    pub groups: usize,
}

/// Grep's words for what it refuses.
const TRAILING_BACKSLASH: &str = "Trailing backslash";
const UNMATCHED_OPEN: &str = "Unmatched ( or \\(";
const UNMATCHED_CLOSE: &str = "Unmatched ) or \\)";
const UNMATCHED_BRACE: &str = "Unmatched \\{";
const UNMATCHED_BRACKET: &str = "Unmatched [, [^, [:, [., or [=";
const BAD_CONTENT: &str = "Invalid content of \\{\\}";
const TOO_BIG: &str = "Regular expression too big";
const BAD_REFERENCE: &str = "Invalid back reference";
const BAD_RANGE: &str = "Invalid range end";
const BAD_CLASS: &str = "Invalid character class name";
const BAD_COLLATION: &str = "Invalid collation character";
const COLON_CLASS: &str = "character class syntax is [[:space:]], not [:space:]";

/// The largest count an interval takes.
const COUNT_MAX: u32 = 32767;

/// The longest name a bracket symbol holds.
const SYMBOL_MAX: usize = 32;

/// Translate `pattern`, one line of what grep takes, into a raw search that
/// finds the lines it finds, read one at a time. `fold` says the search will
/// run under `(?i)`, which a negated class has to know before it is written
/// out. The pattern's references are numbered past `groups_before`, the groups
/// of the patterns joined before it.
///
/// # Errors
///
/// What grep refuses, in grep's words.
pub fn translate(pattern: &[u8], syntax: Syntax, fold: bool, groups_before: usize) -> Result<Translated, String> {
    let mut reader = Reader {
        s: pattern,
        i: 0,
        syntax,
        fold,
        base: groups_before,
        out: Vec::with_capacity(pattern.len() * 2),
        opened: 0,
        closed: 0,
        frames: vec![Frame { number: 0, at: 0, before: 0, others: 0 }],
        atom: None,
        repeated: false,
        leading: true,
        opening: true,
        skipped: false,
    };
    while reader.i < reader.s.len() {
        reader.token()?;
    }
    if reader.frames.len() > 1 {
        return Err(UNMATCHED_OPEN.to_string());
    }
    Ok(Translated { source: reader.out, groups: reader.opened })
}

/// The raw search for `pattern` as plain text, grep's `-F`.
#[must_use]
pub fn literal(pattern: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pattern.len() * 2);
    let mut at = 0;
    while at < pattern.len() {
        at += push_text(&mut out, &pattern[at..]);
    }
    out
}

/// The raw search for any of `sources`, each a search of its own, grep's
/// patterns joined.
#[must_use]
pub fn any_of(sources: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    for (k, source) in sources.iter().enumerate() {
        if k > 0 {
            out.push(b'|');
        }
        out.extend_from_slice(b"(?:");
        out.extend_from_slice(source);
        out.push(b')');
    }
    out
}

/// The raw search for `source` matching a whole line, grep's `-x`.
#[must_use]
pub fn whole_line(source: &[u8]) -> Vec<u8> {
    [br"\A(?:".as_slice(), source, br")\z"].concat()
}

/// `pattern` matching where no word character touches either end of the match,
/// grep's `-w`.
#[must_use]
pub fn whole_word(pattern: BytePat) -> BytePat {
    BytePat::Concat(vec![BytePat::Look(Look::NoWordBefore), pattern, BytePat::Look(Look::NoWordAfter)])
}

/// Whether no word character touches `start..end` of `line` from outside it.
#[must_use]
pub fn word_edges(line: &[u8], start: usize, end: usize) -> bool {
    !crate::bytepat::word_before(line, start) && !crate::bytepat::word_at(line, end)
}

/// Whether `start..end` of `text` is clear of the characters [`whole_word`]
/// keeps away from a match, the one thing that search checks on a match it has.
#[must_use]
pub fn clear_of_words(text: &[u8], start: usize, end: usize) -> bool {
    !word_character_before(text, start) && !word_character_at(text, end)
}

/// Whether a character of grep's `\w` ends at `at` of `text`; a stray byte and the
/// text's start are not one.
#[must_use]
pub fn word_character_before(text: &[u8], at: usize) -> bool {
    let before = (1..=4).take_while(|&width| width <= at).find_map(|width| match next_char(text, at - width) {
        Some((c, taken)) if taken == width => Some(c),
        _no_character_ends_here => None,
    });
    before.is_some_and(is_word_character)
}

/// Whether a character of grep's `\w` starts at `at` of `text`; a stray byte and
/// the text's end are not one.
#[must_use]
pub fn word_character_at(text: &[u8], at: usize) -> bool {
    next_char(text, at).is_some_and(|(c, _width)| is_word_character(c))
}

/// Whether [`whole_word`] counts `c` as a word character: what
/// [`word_characters`] holds, read off the character with no table to build.
pub(crate) fn is_word_character(c: char) -> bool {
    c == '_' || (c.is_alphanumeric() && !enclosed_letter(c))
}

/// Write the first character of `text`, or its first byte where no character
/// starts, as a raw search reads it plainly, and answer how many bytes it took.
fn push_text(out: &mut Vec<u8>, text: &[u8]) -> usize {
    match next_char(text, 0) {
        Some((c, width)) => {
            push_char(out, c);
            width
        }
        None => {
            push_format(out, format_args!("\\x{:02X}", text[0]));
            1
        }
    }
}

/// Write `c` as a raw search reads it plainly.
fn push_char(out: &mut Vec<u8>, c: char) {
    if c.is_ascii_alphanumeric() || c == ' ' {
        out.push(c as u8);
    } else if c.is_ascii_punctuation() {
        out.extend([b'\\', c as u8]);
    } else if c.is_ascii() {
        push_format(out, format_args!("\\x{{{:x}}}", u32::from(c)));
    } else {
        out.extend(c.encode_utf8(&mut [0; 4]).as_bytes());
    }
}

/// Write `args` into `out`.
fn push_format(out: &mut Vec<u8>, args: std::fmt::Arguments<'_>) {
    out.write_fmt(args).expect("a Vec takes every write");
}

/// A group, or the pattern's own level, while it is being read.
struct Frame {
    /// Its number, the pattern's level being 0.
    number: usize,
    /// Where its `(` is in the output.
    at: usize,
    /// The groups closed before it opened: what a reference in any of its
    /// branches can name from outside it.
    before: u16,
    /// The groups closed in its branches before the one being read, which
    /// count again once it ends.
    others: u16,
}

/// What a read of an interval found.
enum Interval {
    /// A count, the end of the interval beside it.
    Count { least: u32, most: Option<u32>, end: usize },
    /// Not an interval, which an extended expression reads as text.
    Text,
    /// Refused, in grep's words, wherever an interval can be.
    Refused(&'static str),
}

/// What a read of a number in an interval found.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Number {
    /// No digits.
    Absent,
    /// Something that is no digit.
    Malformed,
    /// A number, held at one past the largest count.
    Value(u32),
}

/// What ended a number in an interval.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    Comma,
    Close,
    End,
}

/// One member of a bracket expression.
enum Element {
    /// One character, which can end a range.
    Char(char),
    /// `[.c.]`, which can end a range.
    Symbol(char),
    /// `[=c=]`, which cannot.
    Equivalent(char),
    /// One byte no character starts at.
    Stray(u8),
    /// `[:name:]`, which cannot.
    Class(Vec<(char, char)>),
}

/// The reader of one pattern.
struct Reader<'p> {
    s: &'p [u8],
    i: usize,
    syntax: Syntax,
    fold: bool,
    base: usize,
    out: Vec<u8>,
    /// Groups opened so far.
    opened: usize,
    /// The groups from 1 to 9 a reference here can name, by bit.
    closed: u16,
    /// The pattern's level, then each group open here.
    frames: Vec<Frame>,
    /// Where the atom a repetition would take starts in the output.
    atom: Option<usize>,
    /// Whether that atom carries a repetition already.
    repeated: bool,
    /// Whether only zero-width items separate here from the pattern's start,
    /// a group's opening or an alternative's.
    leading: bool,
    /// Whether nothing at all does.
    opening: bool,
    /// Whether the last item was a repetition dropped for having nothing to
    /// repeat, after which a `)` is the character.
    skipped: bool,
}

impl Reader<'_> {
    fn extended(&self) -> bool {
        self.syntax == Syntax::Extended
    }

    /// Read one item.
    fn token(&mut self) -> Result<(), String> {
        let c = self.s[self.i];
        let skipped = std::mem::take(&mut self.skipped);
        if !self.extended() {
            return match c {
                b'\\' => self.escape(),
                b'[' => self.bracket(),
                b'.' => {
                    self.i += 1;
                    self.any();
                    Ok(())
                }
                b'*' if self.leading => {
                    self.text();
                    Ok(())
                }
                b'*' => {
                    self.i += 1;
                    self.repeat(b"*");
                    Ok(())
                }
                b'^' if self.opening => {
                    self.i += 1;
                    self.anchor(br"\A");
                    Ok(())
                }
                b'$' if self.ends_a_branch(self.i + 1) => {
                    self.i += 1;
                    self.anchor(br"\z");
                    Ok(())
                }
                _ => {
                    self.text();
                    Ok(())
                }
            };
        }
        match c {
            b'\\' => return self.escape(),
            b'[' => return self.bracket(),
            b'.' => {
                self.i += 1;
                self.any();
            }
            b'^' => {
                self.i += 1;
                self.anchor(br"\A");
            }
            b'$' => {
                self.i += 1;
                self.anchor(br"\z");
            }
            b'*' | b'+' | b'?' => {
                self.i += 1;
                self.repeat(&[c]);
            }
            b'{' => return self.extended_interval(),
            b'(' => {
                self.i += 1;
                self.open();
            }
            b')' if skipped || self.frames.len() == 1 => self.text(),
            b')' => {
                self.i += 1;
                self.close();
            }
            b'|' => {
                self.i += 1;
                self.bar();
            }
            _ => self.text(),
        }
        Ok(())
    }

    /// Whether a basic expression's branch ends at `at`, the one place its `$`
    /// is an anchor.
    fn ends_a_branch(&self, at: usize) -> bool {
        at == self.s.len() || matches!(self.s.get(at..at + 2), Some(br"\)" | br"\|"))
    }

    /// The next item as plain text.
    fn text(&mut self) {
        self.begin_atom();
        self.i += push_text(&mut self.out, &self.s[self.i..]);
    }

    fn begin_atom(&mut self) {
        self.atom = Some(self.out.len());
        self.repeated = false;
        self.leading = false;
        self.opening = false;
    }

    /// An item that takes no bytes: it can be repeated, and it leaves the
    /// branch as leading as it was.
    fn anchor(&mut self, source: &[u8]) {
        self.atom = Some(self.out.len());
        self.repeated = false;
        self.opening = false;
        self.out.extend_from_slice(source);
    }

    /// Repeat the atom before this as `op` says. A second repetition takes the
    /// first as a whole, since a raw search reads `a+?` as lazy and refuses
    /// `a**`. With no atom in the branch it repeats nothing and is dropped.
    fn repeat(&mut self, op: &[u8]) {
        let Some(at) = self.atom else {
            self.skipped = true;
            return;
        };
        if self.repeated {
            self.out.splice(at..at, *b"(?:");
            self.out.push(b')');
        }
        self.out.extend_from_slice(op);
        self.repeated = true;
    }

    fn repeat_count(&mut self, least: u32, most: Option<u32>) {
        let op = match most {
            Some(most) if most == least => format!("{{{least}}}"),
            Some(most) => format!("{{{least},{most}}}"),
            None => format!("{{{least},}}"),
        };
        self.repeat(op.as_bytes());
    }

    fn open(&mut self) {
        self.opened += 1;
        self.frames.push(Frame { number: self.opened, at: self.out.len(), before: self.closed, others: 0 });
        self.out.push(b'(');
        self.begin_branch();
    }

    /// Close the group open here, which the caller has checked there is.
    fn close(&mut self) {
        let frame = self.frames.pop().expect("the pattern's own level stays");
        self.closed |= frame.others;
        if frame.number <= 9 {
            self.closed |= 1 << frame.number;
        }
        self.out.push(b')');
        self.atom = Some(frame.at);
        self.repeated = false;
        self.leading = false;
        self.opening = false;
    }

    /// An alternative: a reference in it names what closed before the
    /// alternation, not what closed in the alternative before it.
    fn bar(&mut self) {
        let closed = self.closed;
        let frame = self.frames.last_mut().expect("the pattern's own level stays");
        frame.others |= closed;
        self.closed = frame.before;
        self.out.push(b'|');
        self.begin_branch();
    }

    fn begin_branch(&mut self) {
        self.atom = None;
        self.repeated = false;
        self.leading = true;
        self.opening = true;
    }

    /// One character, of any kind and never a stray byte.
    fn any(&mut self) {
        self.begin_atom();
        push_set(&mut self.out, &[('\0', char::MAX)], &[]);
    }

    fn set(&mut self, chars: &[(char, char)]) {
        self.begin_atom();
        push_set(&mut self.out, chars, &[]);
    }

    /// Every character outside `chars`, which folds first under `-i`.
    fn outside(&mut self, chars: &[(char, char)]) {
        let held = self.left_over(chars);
        self.set(&held);
    }

    fn left_over(&self, chars: &[(char, char)]) -> Vec<(char, char)> {
        if self.fold { complement(&fold_ranges(chars, crate::bytepat::ByteFold::Simple)) } else { complement(chars) }
    }

    /// What follows a backslash.
    fn escape(&mut self) -> Result<(), String> {
        let Some(&c) = self.s.get(self.i + 1) else {
            return Err(TRAILING_BACKSLASH.to_string());
        };
        self.i += 2;
        let basic = !self.extended();
        match c {
            b'(' if basic => self.open(),
            b')' if basic => {
                if self.frames.len() == 1 {
                    return Err(UNMATCHED_CLOSE.to_string());
                }
                self.close();
            }
            b'|' if basic => self.bar(),
            b'{' if basic && self.leading => {
                self.i -= 1;
                self.text();
            }
            b'{' if basic => return self.basic_interval(),
            b'+' | b'?' if basic && self.leading => {
                self.i -= 1;
                self.text();
            }
            b'+' | b'?' if basic => self.repeat(&[c]),
            b'1'..=b'9' => {
                let k = u16::from(c - b'0');
                if self.closed & (1 << k) == 0 {
                    return Err(BAD_REFERENCE.to_string());
                }
                self.begin_atom();
                push_format(&mut self.out, format_args!("\\g{{{}}}", self.base + usize::from(k)));
            }
            b'w' => self.set(word_characters()),
            b'W' => self.outside(word_characters()),
            b's' => self.set(class_characters(ClassName::Space)),
            b'S' => self.outside(class_characters(ClassName::Space)),
            b'b' => self.anchor(br"\b"),
            b'B' => self.anchor(br"\B"),
            b'<' => self.word_edge(b"(?:\\b(?="),
            b'>' => self.word_edge(b"(?:\\b(?<="),
            b'`' => self.anchor(br"\A"),
            b'\'' => self.anchor(br"\z"),
            _ => {
                self.i -= 1;
                self.text();
            }
        }
        Ok(())
    }

    /// A word's start or end: a boundary with a word character on the side
    /// `opening` looks to.
    fn word_edge(&mut self, opening: &[u8]) {
        self.atom = Some(self.out.len());
        self.repeated = false;
        self.opening = false;
        self.out.extend_from_slice(opening);
        push_set(&mut self.out, word_characters(), &[]);
        self.out.extend_from_slice(b"))");
    }

    /// `\{` after an atom, the backslash and brace read.
    fn basic_interval(&mut self) -> Result<(), String> {
        match self.interval(self.i) {
            Interval::Count { least, most, end } => {
                self.i = end;
                self.repeat_count(least, most);
                Ok(())
            }
            Interval::Refused(why) => Err(why.to_string()),
            Interval::Text => unreachable!("a basic expression refuses what is no interval"),
        }
    }

    /// `{` in an extended expression, at the brace.
    fn extended_interval(&mut self) -> Result<(), String> {
        match self.interval(self.i + 1) {
            Interval::Count { least, most, end } => {
                self.i = end;
                self.repeat_count(least, most);
                Ok(())
            }
            Interval::Refused(why) if self.atom.is_some() => Err(why.to_string()),
            Interval::Refused(_) | Interval::Text => {
                self.text();
                Ok(())
            }
        }
    }

    /// Whether the interval's close starts at `at`.
    fn closes_at(&self, at: usize) -> Option<usize> {
        if self.extended() {
            (self.s.get(at) == Some(&b'}')).then_some(at + 1)
        } else {
            (self.s.get(at..at + 2) == Some(br"\}")).then_some(at + 2)
        }
    }

    /// The number at `at`, what ended it, and where reading goes on.
    fn number(&self, mut at: usize) -> (Number, Stop, usize) {
        let mut value = Number::Absent;
        loop {
            let Some(&c) = self.s.get(at) else {
                return (Number::Malformed, Stop::End, at);
            };
            if let Some(next) = self.closes_at(at) {
                return (value, Stop::Close, next);
            }
            at += 1;
            if c == b',' {
                return (value, Stop::Comma, at);
            }
            value = match (value, c) {
                (Number::Absent, b'0'..=b'9') => Number::Value(u32::from(c - b'0')),
                (Number::Value(n), b'0'..=b'9') => Number::Value((n * 10 + u32::from(c - b'0')).min(COUNT_MAX + 1)),
                _ => Number::Malformed,
            };
        }
    }

    /// The interval whose numbers start at `from`.
    fn interval(&self, from: usize) -> Interval {
        let (first, stop, at) = self.number(from);
        let least = match (first, stop) {
            (Number::Value(n), _) => n,
            (Number::Absent, Stop::Comma) => 0,
            (Number::Absent, _) => return Interval::Refused(BAD_CONTENT),
            (Number::Malformed, stop) => return self.malformed(stop),
        };
        let (second, stop, end) = match stop {
            Stop::Comma => self.number(at),
            _ => (Number::Value(least), stop, at),
        };
        let most = match second {
            Number::Value(n) => Some(n),
            Number::Absent => None,
            Number::Malformed => return self.malformed(stop),
        };
        if stop != Stop::Close || most.is_some_and(|m| least > m) {
            return Interval::Refused(BAD_CONTENT);
        }
        if most.unwrap_or(least) > COUNT_MAX {
            return Interval::Refused(TOO_BIG);
        }
        Interval::Count { least, most, end }
    }

    /// What an interval holding something other than numbers is: text in an
    /// extended expression, and refused in a basic one.
    fn malformed(&self, stop: Stop) -> Interval {
        if self.extended() {
            Interval::Text
        } else if stop == Stop::End {
            Interval::Refused(UNMATCHED_BRACE)
        } else {
            Interval::Refused(BAD_CONTENT)
        }
    }

    /// A bracket expression, at its `[`.
    fn bracket(&mut self) -> Result<(), String> {
        self.i += 1;
        let negated = self.s.get(self.i) == Some(&b'^');
        if negated {
            self.i += 1;
        }
        let (mut chars, mut strays) = (Vec::new(), Vec::new());
        let (mut first, mut last_colon, mut other, mut built) = (true, false, false, false);
        let mut first_colon = false;
        loop {
            let start = self.element(first)?;
            let is_colon = matches!(start, Element::Char(':'));
            if first {
                first_colon = is_colon;
            }
            first = false;
            let ranged = self.range_end(&start)?;
            match (&start, ranged) {
                (_, Some(end)) => {
                    built = true;
                    let (Some(lo), Some(hi)) = (end_of_range(&start), end_of_range(&end)) else {
                        return Err(BAD_RANGE.to_string());
                    };
                    if lo > hi {
                        return Err(BAD_RANGE.to_string());
                    }
                    chars.push((lo, hi));
                }
                (Element::Char(c), None) => {
                    chars.push((*c, *c));
                    last_colon = is_colon;
                    other |= !is_colon;
                }
                (Element::Symbol(c) | Element::Equivalent(c), None) => {
                    chars.push((*c, *c));
                    built = true;
                }
                (Element::Stray(b), None) => {
                    strays.push(*b);
                    other = true;
                }
                (Element::Class(class), None) => {
                    chars.extend_from_slice(class);
                    built = true;
                }
            }
            match self.s.get(self.i) {
                None => return Err(UNMATCHED_BRACKET.to_string()),
                Some(b']') => {
                    self.i += 1;
                    break;
                }
                Some(_) => {}
            }
        }
        if first_colon && last_colon && other && !built {
            return Err(COLON_CLASS.to_string());
        }
        self.begin_atom();
        if negated {
            let held = self.left_over(&chars);
            push_set(&mut self.out, &held, &[]);
        } else {
            push_set(&mut self.out, &merge_ranges(chars), &strays);
        }
        Ok(())
    }

    /// The end of a range opening with `start`, where the next item is a
    /// hyphen that makes one. A hyphen before the closing bracket is the
    /// character, and a class ends no range, so the hyphen after one is read
    /// as the next member.
    fn range_end(&mut self, start: &Element) -> Result<Option<Element>, String> {
        if matches!(start, Element::Class(_) | Element::Equivalent(_)) {
            return Ok(None);
        }
        match (self.s.get(self.i), self.s.get(self.i + 1)) {
            (None, _) | (Some(b'-'), None) => Err(UNMATCHED_BRACKET.to_string()),
            (Some(b'-'), Some(b']')) => Ok(None),
            (Some(b'-'), Some(_)) => {
                self.i += 1;
                self.element(true).map(Some)
            }
            _ => Ok(None),
        }
    }

    /// One member, at its first byte. Only the first member and a range's end
    /// can be a bare hyphen that is not last.
    fn element(&mut self, hyphen: bool) -> Result<Element, String> {
        let Some(&c) = self.s.get(self.i) else {
            return Err(UNMATCHED_BRACKET.to_string());
        };
        let next = self.s.get(self.i + 1).copied();
        match (c, next) {
            (b'[', Some(delimiter @ (b'.' | b'='))) => return self.symbol(delimiter),
            (b'[', Some(b':')) if self.i + 2 < self.s.len() => return self.symbol(b':'),
            (b'-', _) if !hyphen && next != Some(b']') => return Err(BAD_RANGE.to_string()),
            _ => {}
        }
        Ok(match next_char(self.s, self.i) {
            Some((c, width)) => {
                self.i += width;
                Element::Char(c)
            }
            None => {
                self.i += 1;
                Element::Stray(c)
            }
        })
    }

    /// `[:name:]`, `[.c.]` or `[=c=]`, at its `[`.
    fn symbol(&mut self, delimiter: u8) -> Result<Element, String> {
        let start = self.i + 2;
        let mut at = start;
        loop {
            if at + 1 >= self.s.len() || at - start >= SYMBOL_MAX {
                return Err(UNMATCHED_BRACKET.to_string());
            }
            if self.s[at] == delimiter && self.s[at + 1] == b']' {
                break;
            }
            at += 1;
        }
        let name = &self.s[start..at];
        self.i = at + 2;
        if delimiter == b':' {
            let named = class_name(name, self.fold).ok_or(BAD_CLASS)?;
            return Ok(Element::Class(class_characters(named).to_vec()));
        }
        match next_char(name, 0) {
            Some((c, width)) if width == name.len() => {
                Ok(if delimiter == b'.' { Element::Symbol(c) } else { Element::Equivalent(c) })
            }
            _ => Err(BAD_COLLATION.to_string()),
        }
    }
}

/// The character a range can run to or from, where `element` has one.
fn end_of_range(element: &Element) -> Option<char> {
    match element {
        Element::Char(c) | Element::Symbol(c) => Some(*c),
        Element::Equivalent(_) | Element::Stray(_) | Element::Class(_) => None,
    }
}

/// Write a class of `chars` and `strays`.
fn push_set(out: &mut Vec<u8>, chars: &[(char, char)], strays: &[u8]) {
    if chars.is_empty() && strays.is_empty() {
        out.extend_from_slice(b"(?!)");
        return;
    }
    out.push(b'[');
    for &(lo, hi) in chars {
        push_format(out, format_args!("\\x{{{:x}}}", u32::from(lo)));
        if hi != lo {
            push_format(out, format_args!("-\\x{{{:x}}}", u32::from(hi)));
        }
    }
    for b in strays {
        push_format(out, format_args!("\\x{b:02X}"));
    }
    out.push(b']');
}

/// Every character outside `chars`.
fn complement(chars: &[(char, char)]) -> Vec<(char, char)> {
    let mut out = Vec::new();
    let mut next = 0u32;
    for (lo, hi) in merge_ranges(chars.to_vec()) {
        push_gap(&mut out, next, u32::from(lo));
        next = u32::from(hi) + 1;
    }
    push_gap(&mut out, next, 0x11_0000);
    out
}

/// The characters from `from` up to `to`, leaving out the surrogates.
fn push_gap(out: &mut Vec<(char, char)>, from: u32, to: u32) {
    const SURROGATES: std::ops::Range<u32> = 0xD800..0xE000;
    for (from, to) in [(from, to.min(SURROGATES.start)), (from.max(SURROGATES.end), to)] {
        if from < to {
            let (Some(lo), Some(hi)) = (char::from_u32(from), char::from_u32(to - 1)) else {
                unreachable!("the surrogates are left out of both sides");
            };
            out.push((lo, hi));
        }
    }
}

/// A bracket class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClassName {
    Alnum,
    Alpha,
    Blank,
    Cntrl,
    Digit,
    Graph,
    Lower,
    Print,
    Punct,
    Space,
    Upper,
    Xdigit,
}

/// The class `name` names. Under `-i` the case classes are `alpha`, as grep
/// reads them.
fn class_name(name: &[u8], fold: bool) -> Option<ClassName> {
    Some(match name {
        b"alnum" => ClassName::Alnum,
        b"alpha" => ClassName::Alpha,
        b"blank" => ClassName::Blank,
        b"cntrl" => ClassName::Cntrl,
        b"digit" => ClassName::Digit,
        b"graph" => ClassName::Graph,
        b"lower" if fold => ClassName::Alpha,
        b"lower" => ClassName::Lower,
        b"print" => ClassName::Print,
        b"punct" => ClassName::Punct,
        b"space" => ClassName::Space,
        b"upper" if fold => ClassName::Alpha,
        b"upper" => ClassName::Upper,
        b"xdigit" => ClassName::Xdigit,
        _ => return None,
    })
}

/// The characters `predicate` holds, as sorted ranges.
fn characters_where(predicate: impl Fn(char) -> bool) -> Vec<(char, char)> {
    let mut out: Vec<(char, char)> = Vec::new();
    for c in (0..=0x10_FFFF_u32).filter_map(char::from_u32).filter(|&c| predicate(c)) {
        match out.last_mut() {
            Some(last) if u32::from(last.1) + 1 == u32::from(c) => last.1 = c,
            _ => out.push((c, c)),
        }
    }
    out
}

/// The characters of `name`, computed once a class.
fn class_characters(name: ClassName) -> &'static [(char, char)] {
    static TABLES: [SetOnce<Vec<(char, char)>>; 12] = [const { SetOnce::new() }; 12];
    match name {
        ClassName::Alnum => TABLES[7].get_or_build(|| characters_where(|c| c.is_alphanumeric() && !enclosed_letter(c))),
        ClassName::Cntrl => property_ranges(UnicodeClass::Control),
        ClassName::Lower => TABLES[8].get_or_build(|| characters_where(|c| c.is_lowercase() && !other_lowercase(c))),
        ClassName::Space => TABLES[5].get_or_build(|| characters_where(|c| c.is_whitespace() && c != '\u{85}')),
        ClassName::Upper => TABLES[6].get_or_build(|| characters_where(|c| c.is_uppercase() && !other_uppercase(c))),
        ClassName::Digit => &[('0', '9')],
        ClassName::Xdigit => &[('0', '9'), ('A', 'F'), ('a', 'f')],
        ClassName::Alpha => TABLES[0].get_or_build(|| characters_where(|c| c.is_alphabetic() && !enclosed_letter(c))),
        ClassName::Blank => TABLES[1].get_or_build(|| {
            characters_where(|c| c == '\t' || (c.is_whitespace() && !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}')))
        }),
        ClassName::Graph => TABLES[2].get_or_build(|| characters_where(|c| !c.is_control() && !c.is_whitespace())),
        ClassName::Print => TABLES[3].get_or_build(|| characters_where(|c| !c.is_control())),
        ClassName::Punct => TABLES[4].get_or_build(|| {
            characters_where(|c| !c.is_control() && !c.is_whitespace() && (!c.is_alphanumeric() || enclosed_letter(c)))
        }),
    }
}

/// Whether `c` is uppercase by Unicode's property and no letter: Roman
/// numerals and enclosed capitals, which grep's `[[:upper:]]` leaves out.
fn other_uppercase(c: char) -> bool {
    matches!(c, '\u{2160}'..='\u{216F}' | '\u{24B6}'..='\u{24CF}' | '\u{1F130}'..='\u{1F149}' | '\u{1F150}'..='\u{1F169}' | '\u{1F170}'..='\u{1F189}')
}

/// Whether `c` is lowercase by Unicode's property and no letter of a case
/// pair: modifiers, ordinals, Roman numerals and enclosed small letters, which
/// grep's `[[:lower:]]` leaves out.
fn other_lowercase(c: char) -> bool {
    matches!(
        c,
        '\u{AA}' | '\u{BA}' | '\u{2B0}'..='\u{2B8}' | '\u{2C0}'..='\u{2C1}' | '\u{2E0}'..='\u{2E4}' | '\u{345}' | '\u{37A}'
            | '\u{1D2C}'..='\u{1D6A}' | '\u{1D78}' | '\u{1D9B}'..='\u{1DBF}' | '\u{2071}' | '\u{207F}' | '\u{2090}'..='\u{209C}'
            | '\u{2170}'..='\u{217F}' | '\u{24D0}'..='\u{24E9}' | '\u{2C7C}'..='\u{2C7D}' | '\u{A69C}'..='\u{A69D}' | '\u{A770}'
            | '\u{A7F8}'..='\u{A7F9}' | '\u{AB5C}'..='\u{AB5F}'
    )
}

/// Whether `c` is an enclosed letter, which Unicode calls alphabetic and
/// grep's classes call punctuation.
pub(crate) fn enclosed_letter(c: char) -> bool {
    matches!(c, '\u{24B6}'..='\u{24E9}' | '\u{1F130}'..='\u{1F149}' | '\u{1F150}'..='\u{1F169}' | '\u{1F170}'..='\u{1F189}')
}

/// The characters `\w` takes: a letter or a digit of any script, or `_`.
fn word_characters() -> &'static [(char, char)] {
    static TABLE: SetOnce<Vec<(char, char)>> = SetOnce::new();
    TABLE.get_or_build(|| {
        let mut chars = class_characters(ClassName::Alnum).to_vec();
        chars.push(('_', '_'));
        merge_ranges(chars)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::byte_search::RawRegex;

    /// The lines GNU grep was measured over.
    const LINES: &[&str] = &[
        "a", "b", "ab", "aa", "aab", "abab", "*", "*a", "+", "+a", "?", "?a", "{", "{1}", "{1}a", "}", "a{", "a{1",
        "a{1,2", "a{x}", "a{,}", "a{,2}", "^", "^a", "a^", "a^b", "$", "$a", "a$", "a$b", "(", ")", "a)", "(a", "()", "|",
        "a|b", "\\", "a\\", "[", "]", "[]", "[a", "a]", "-", "z", "c", "_", "",
    ];

    fn found(pattern: &str, syntax: Syntax) -> Vec<&'static str> {
        let translated = translate(pattern.as_bytes(), syntax, false, 0)
            .unwrap_or_else(|e| panic!("{pattern}: {e}"));
        let re = RawRegex::new(&translated.source)
            .unwrap_or_else(|e| panic!("{pattern} as {}: {e:?}", String::from_utf8_lossy(&translated.source)));
        LINES.iter().copied().filter(|line| re.find_at(line.as_bytes(), 0).is_some()).collect()
    }

    fn refused(pattern: &str, syntax: Syntax) -> String {
        match translate(pattern.as_bytes(), syntax, false, 0) {
            Err(why) => why,
            Ok(t) => panic!("{pattern} became {}", String::from_utf8_lossy(&t.source)),
        }
    }

    fn holding(text: &str) -> Vec<&'static str> {
        LINES.iter().copied().filter(|line| line.contains(text)).collect()
    }

    /// The search of `source` with a lookaround over [`word_characters`] at either
    /// end, which is what [`whole_word`] means written out.
    fn word_lookaround(source: &[u8]) -> Vec<u8> {
        let mut word = Vec::new();
        push_set(&mut word, word_characters(), &[]);
        [b"(?<!".as_slice(), &word, b")(?:", source, b")(?!", &word, b")"].concat()
    }

    /// The check on a match's edges and [`whole_word`]'s assertions answer what
    /// the lookaround answers: for every character up to U+0300, a spread past it
    /// and the enclosed letters glibc counts as letters, with the character either
    /// side of a literal and on neither, and for stray bytes, a cut character and
    /// the bytes around a line feed.
    #[test]
    fn a_matchs_edges_read_what_the_whole_word_search_reads() {
        let looking = RawRegex::new(&word_lookaround(b"x")).expect("parses");
        let edges = RawRegex::compile(&whole_word(crate::bytepat::parse_raw(b"x").expect("parses")));
        let agrees = |text: &[u8]| {
            let at = text.iter().position(|&b| b == b'x').expect("a text holding the literal");
            let found = looking.find_at(text, 0).is_some_and(|m| m.start == at);
            assert_eq!(clear_of_words(text, at, at + 1), found, "{text:?}");
            assert_eq!(edges.find_at(text, 0).is_some_and(|m| m.start == at), found, "{text:?}");
        };
        let spread = (0x300..=0x10_FFFFu32).step_by(1009);
        let enclosed = [0x24B5, 0x24B6, 0x24E9, 0x24EA, 0x1F130, 0x1F149, 0x1F150, 0x1F169, 0x1F170, 0x1F189];
        for c in (0..0x300u32).chain(spread).chain(enclosed).filter_map(char::from_u32).filter(|&c| c != 'x') {
            let mut one = [0u8; 4];
            let c = c.encode_utf8(&mut one).as_bytes();
            agrees(&[c, b"x"].concat());
            agrees(&[b"x", c].concat());
            agrees(&[c, b"x", c].concat());
        }
        for text in [
            b"x".as_slice(), b"\xFFx", b"x\xFF", b"\xC3x", b"x\xC3", b"\xA9x", b"x\xA9", b"\xE2\x82x", b"\xC3\xA9\xA9x", b"\nx\n", b"\r\nx\r\n",
        ] {
            agrees(text);
        }
    }

    #[test]
    fn a_leading_repetition_is_the_character_in_a_basic_expression() {
        for (pattern, text) in [
            ("*", "*"), ("*a", "*a"), (r"\(*a\)", "*a"), ("^*", "*"), ("^*a", "*a"), (r"\(^*a\)", "*a"), (r"\+", "+"),
            (r"\+a", "+a"), (r"\?a", "?a"), (r"\(\+a\)", "+a"), (r"^\+a", "+a"), (r"\{1\}", "{1}"), (r"\{1\}a", "{1}a"),
            (r"\(\{1\}a\)", "{1}a"), (r"^\{1\}a", "{1}a"),
        ] {
            assert_eq!(found(pattern, Syntax::Basic), holding(text), "{pattern}");
        }
    }

    #[test]
    fn a_leading_repetition_repeats_nothing_in_an_extended_expression() {
        for pattern in ["*a", "(*a)", "^*a", "(^*a)", "+a", "?a", "(+a)", "(?a)", "^?a", "{1}a", "({1}a)", "()a", "()+a", "((a))"] {
            assert_eq!(found(pattern, Syntax::Extended), holding("a"), "{pattern}");
        }
        for pattern in ["*", "+", "?", "^*", "|*b", "{1}", "{,2}", "{,}", "()", "()*", "(())", "|", "a|", "|a", "(|a)", "(a|)", "a||b"] {
            assert_eq!(found(pattern, Syntax::Extended).len(), LINES.len(), "{pattern}");
        }
        let anchored: Vec<&str> = LINES.iter().copied().filter(|l| l.starts_with('a')).collect();
        assert_eq!(found("^+a", Syntax::Extended), anchored);
        assert_eq!(found("^{1}a", Syntax::Extended), anchored);
        assert_eq!(found("(^a)", Syntax::Extended), anchored);
    }

    #[test]
    fn the_operators_of_the_other_syntax_are_characters() {
        for (pattern, text) in [("+", "+"), ("?", "?"), ("|", "|"), ("(", "("), (")", ")"), ("{", "{"), ("}", "}"), ("a|b", "a|b"), ("a{1", "a{1")] {
            assert_eq!(found(pattern, Syntax::Basic), holding(text), "{pattern}");
        }
        for (pattern, text) in [(r"\(", "("), (r"\)", ")"), (r"\|", "|"), (r"\+", "+"), (r"\?", "?"), (r"\{", "{"), (r"\}", "}"), (r"\{1\}", "{1}")] {
            assert_eq!(found(pattern, Syntax::Extended), holding(text), "{pattern}");
        }
    }

    #[test]
    fn an_unfinished_interval_is_text_in_an_extended_expression_and_refused_in_a_basic_one() {
        for (pattern, text) in [("{", "{"), ("{a", "{a"), ("a{", "a{"), ("a{1", "a{1"), ("a{1,2", "a{1,2"), ("a{x}", "a{x}")] {
            assert_eq!(found(pattern, Syntax::Extended), holding(text), "{pattern}");
        }
        assert_eq!(refused(r"a\{1", Syntax::Basic), UNMATCHED_BRACE);
        assert_eq!(refused(r"a\{1,2", Syntax::Basic), UNMATCHED_BRACE);
        assert_eq!(refused(r"a\{x\}", Syntax::Basic), BAD_CONTENT);
        assert_eq!(refused(r"a\{2,1\}", Syntax::Basic), BAD_CONTENT);
        assert_eq!(refused("a{2,1}", Syntax::Extended), BAD_CONTENT);
        assert_eq!(refused("a{32768}", Syntax::Extended), TOO_BIG);
        assert_eq!(refused(r"a\{1,99999\}", Syntax::Basic), TOO_BIG);
    }

    #[test]
    fn a_repetition_stacks_on_a_repetition() {
        for pattern in ["a**", "a*+", "a+*", "a??", "a+?", "a*?", "a{1}*", "a{1}?", "(a)+?", "a{,}", "a{,2}", "a{0}", "(a){0}"] {
            assert_eq!(found(pattern, Syntax::Extended).len(), LINES.len(), "{pattern}");
        }
        for pattern in ["a**", r"a*\+", r"a\+*", r"a\?\?", r"a\{1\}*", r"a\{,\}", r"a\{,2\}"] {
            assert_eq!(found(pattern, Syntax::Basic).len(), LINES.len(), "{pattern}");
        }
        assert_eq!(found("a{1}{2}", Syntax::Extended), ["aa", "aab"]);
        assert_eq!(found(r"a\{1\}\{2\}", Syntax::Basic), ["aa", "aab"]);
        assert_eq!(found("a{1}+", Syntax::Extended), holding("a"));
    }

    #[test]
    fn an_anchor_is_one_only_where_its_syntax_says() {
        assert_eq!(found("a^", Syntax::Basic), holding("a^"));
        assert_eq!(found("a^b", Syntax::Basic), holding("a^b"));
        assert_eq!(found("$a", Syntax::Basic), holding("$a"));
        assert_eq!(found("a$b", Syntax::Basic), holding("a$b"));
        assert_eq!(found(r"x^*", Syntax::Basic), ["a{x}"]);
        for pattern in ["a^", "a^b", "$a", "a$b"] {
            assert!(found(pattern, Syntax::Extended).is_empty(), "{pattern}");
        }
        assert_eq!(found("x^*", Syntax::Extended), ["a{x}"]);
        for pattern in ["$", "^", r"\(^\)", r"\($\)"] {
            assert_eq!(found(pattern, Syntax::Basic).len(), LINES.len(), "{pattern}");
        }
        for pattern in ["$", "^", "(^)", "($)", "$*", "$+"] {
            assert_eq!(found(pattern, Syntax::Extended).len(), LINES.len(), "{pattern}");
        }
        assert_eq!(found("^$", Syntax::Basic), [""]);
        assert_eq!(found("^$", Syntax::Extended), [""]);
        let ended: Vec<&str> = LINES.iter().copied().filter(|l| l.ends_with('a')).collect();
        assert_eq!(found(r"\(a$\)", Syntax::Basic), ended);
        assert_eq!(found("(a$)", Syntax::Extended), ended);
    }

    #[test]
    fn a_group_must_be_opened_and_closed_as_its_syntax_says() {
        assert_eq!(refused(r"\(", Syntax::Basic), UNMATCHED_OPEN);
        assert_eq!(refused(r"\(a", Syntax::Basic), UNMATCHED_OPEN);
        assert_eq!(refused(r"\)", Syntax::Basic), UNMATCHED_CLOSE);
        assert_eq!(refused(r"a\)", Syntax::Basic), UNMATCHED_CLOSE);
        assert_eq!(refused("(", Syntax::Extended), UNMATCHED_OPEN);
        assert_eq!(refused("(a", Syntax::Extended), UNMATCHED_OPEN);
        assert_eq!(refused("(*)", Syntax::Extended), UNMATCHED_OPEN);
        assert_eq!(found(")", Syntax::Extended), holding(")"));
        assert_eq!(found("a)", Syntax::Extended), holding("a)"));
    }

    #[test]
    fn a_backslash_before_anything_else_is_that_character() {
        for pattern in [r"\d", r"\t", r"\n", r"\e", r"\y", r"\Z", r"\A", r"\G", r"\0", r"\."] {
            assert!(found(pattern, Syntax::Basic).is_empty(), "{pattern}");
        }
        assert_eq!(found(r"\z", Syntax::Basic), ["z"]);
        assert_eq!(found(r"\a", Syntax::Basic), holding("a"));
        assert_eq!(found(r"\\", Syntax::Extended), holding("\\"));
        assert_eq!(found(r"\*", Syntax::Extended), holding("*"));
        assert_eq!(found(r"\[", Syntax::Basic), holding("["));
        assert_eq!(found(r"\^", Syntax::Extended), holding("^"));
        assert_eq!(found(r"\$", Syntax::Extended), holding("$"));
        assert_eq!(refused("\\", Syntax::Basic), TRAILING_BACKSLASH);
        assert_eq!(refused("a\\", Syntax::Extended), TRAILING_BACKSLASH);
    }

    #[test]
    fn a_reference_names_a_group_closed_in_its_own_alternative() {
        for pattern in [r"\1", r"(a\1)", r"(a)\2", r"(a)|\1", r"(a)|b\1", r"\10", r"((a)\1)"] {
            assert_eq!(refused(pattern, Syntax::Extended), BAD_REFERENCE, "{pattern}");
        }
        for pattern in [r"\(a\1\)", r"\1\(a\)", r"\(a\)\2"] {
            assert_eq!(refused(pattern, Syntax::Basic), BAD_REFERENCE, "{pattern}");
        }
        assert_eq!(translate(r"(a)(b|c)\1\2".as_bytes(), Syntax::Extended, false, 0).unwrap().groups, 2);
        assert_eq!(translate(r"((a)|b)\1".as_bytes(), Syntax::Extended, false, 0).unwrap().groups, 2);
        assert!(found(r"(a)\10", Syntax::Extended).is_empty(), "a reference and then the digit");
        let later = translate(r"(a)\1".as_bytes(), Syntax::Extended, false, 3).unwrap();
        assert_eq!(later.source, br"(a)\g{4}");
    }

    #[test]
    fn a_bracket_expression_reads_as_grep_reads_it() {
        for pattern in ["[]", "[^]", "[a", "[a-", "[[:alpha:]", "[[:alpha]", "[[:alpha", "[[:", "[[:]", "[[:]]", "[[=", "[[.", "[[.a", "[[=a"] {
            assert_eq!(refused(pattern, Syntax::Basic), UNMATCHED_BRACKET, "{pattern}");
        }
        for pattern in ["[z-a]", "[b-a]", "[a-c-e]", "[[:alpha:]-z]", "[a-[:alpha:]]", "[[=a=]-c]"] {
            assert_eq!(refused(pattern, Syntax::Basic), BAD_RANGE, "{pattern}");
        }
        assert_eq!(refused("[[:foo:]]", Syntax::Basic), BAD_CLASS);
        assert_eq!(refused("[[=ab=]]", Syntax::Basic), BAD_COLLATION);
        assert_eq!(refused("[[.ab.]]", Syntax::Basic), BAD_COLLATION);
        assert_eq!(refused("[:alpha:]", Syntax::Basic), COLON_CLASS);
        assert_eq!(refused("[:a:]", Syntax::Basic), COLON_CLASS);
        for (pattern, text) in [("[]]", "]"), ("[[]", "["), ("[\\]", "\\"), ("[\\\\]", "\\"), ("[$]", "$"), ("[*]", "*"), ("[[.-.]]", "-"), ("[[.].]]", "]")] {
            assert_eq!(found(pattern, Syntax::Basic), holding(text), "{pattern}");
        }
        assert_eq!(found("[a]]", Syntax::Basic), holding("a]"));
        assert!(found(r"[\]]", Syntax::Basic).is_empty(), "a backslash and then a bracket");
        let either = |a: &str, b: &str| -> Vec<&'static str> {
            LINES.iter().copied().filter(|l| l.contains(a) || l.contains(b)).collect()
        };
        for pattern in ["[a-]", "[-a]"] {
            assert_eq!(found(pattern, Syntax::Basic), either("a", "-"), "{pattern}");
        }
        assert_eq!(found("[]a]", Syntax::Basic), either("a", "]"));
        assert_eq!(found("[:a]", Syntax::Basic), holding("a"));
        assert_eq!(found("[=a=]", Syntax::Basic), holding("a"));
        assert_eq!(found("[.a.]", Syntax::Basic), holding("a"));
        assert_eq!(found("[[=a=]]", Syntax::Basic), holding("a"));
        assert_eq!(found("[[.a.]]", Syntax::Basic), holding("a"));
        assert_eq!(found("[a-a]", Syntax::Basic), holding("a"));
        assert_eq!(found("[\\a]", Syntax::Basic), either("a", "\\"));
        assert_eq!(found("[[.a.]-c]", Syntax::Basic), found("[a-c]", Syntax::Basic));
        assert_eq!(found("[a-[.c.]]", Syntax::Basic), found("[a-c]", Syntax::Basic));
        assert!(!found("[+--]", Syntax::Basic).contains(&"a"), "a range of punctuation");
        assert!(found("[--a]", Syntax::Basic).contains(&"_"), "the range from - to a holds _");
        assert!(found("[]-a]", Syntax::Basic).contains(&"^"), "the range from ] to a holds ^");
        let none_of = |text: &str| -> Vec<&'static str> {
            LINES.iter().copied().filter(|l| l.chars().any(|c| !text.contains(c))).collect()
        };
        assert_eq!(found("[^a]", Syntax::Basic), none_of("a"));
        assert_eq!(found("[^]a]", Syntax::Basic), none_of("]a"));
        assert_eq!(found("[^^]", Syntax::Basic), none_of("^"));
        assert_eq!(found("[^-a]", Syntax::Basic), none_of("-a"));
    }

    #[test]
    fn classes_read_the_locale_and_never_a_stray_byte() {
        let finds = |pattern: &str, text: &[u8]| {
            let t = translate(pattern.as_bytes(), Syntax::Extended, false, 0).unwrap();
            RawRegex::new(&t.source).unwrap().find_at(text, 0).is_some()
        };
        for (pattern, text) in [
            (r"\w", "\u{e9}"), (r"\w", "\u{3b1}"), (r"\w", "\u{663}"), ("[[:alpha:]]", "\u{e9}"), ("[[:alpha:]]", "\u{2160}"),
            ("[[:alnum:]]", "\u{663}"), ("[[:upper:]]", "\u{c9}"), ("[[:lower:]]", "\u{e9}"), ("[[:punct:]]", "\u{a1}"),
            ("[[:punct:]]", "\u{2014}"), ("[[:punct:]]", "\u{20ac}"), ("[[:space:]]", "\u{a0}"), ("[[:space:]]", "\u{3000}"),
            (r"\s", "\u{2003}"), ("[[:print:]]", "\u{e9}"), (r"\W", "\u{a0}"), ("^.$", "\u{20ac}"), ("^.{2}$", "\u{e9}\u{e9}"),
            ("[^a]", "\u{e9}"),
        ] {
            assert!(finds(pattern, text.as_bytes()), "{pattern} over {text}");
        }
        for (pattern, text) in [
            ("[[:digit:]]", "\u{663}"), ("[[:alpha:]]", "\u{663}"), ("[[:print:]]", "\u{85}"), (r"\W", "\u{e9}"), (r"\bcaf", "\u{e9}caf"),
            (r"caf\b", "caf\u{e9}"), ("^.$", "ab"), ("^.{2}$", "\u{e9}"),
        ] {
            assert!(!finds(pattern, text.as_bytes()), "{pattern} over {text}");
        }
        for pattern in ["a.b", "a[^x]b"] {
            assert!(!finds(pattern, b"a\xFFb"), "{pattern} takes no stray byte");
            assert!(!finds(pattern, b"a\xC3b"), "{pattern} takes no stray byte");
        }
        assert!(finds("a.b", "a\u{e9}b".as_bytes()));
    }

    #[test]
    fn a_word_edge_reads_either_side_of_a_word() {
        let finds = |pattern: &str, text: &str| {
            let t = translate(pattern.as_bytes(), Syntax::Basic, false, 0).unwrap();
            RawRegex::new(&t.source).unwrap().find_at(text.as_bytes(), 0).map(|m| (m.start, m.end))
        };
        assert_eq!(finds(r"\<word", "a word"), Some((2, 6)));
        assert_eq!(finds(r"\<word", "sword"), None);
        assert_eq!(finds(r"word\>", "word."), Some((0, 4)));
        assert_eq!(finds(r"word\>", "words"), None);
        assert_eq!(finds(r"\bword\b", "a word here"), Some((2, 6)));
        assert_eq!(finds(r"\Bword", "sword"), Some((1, 5)));
        assert_eq!(finds(r"\`a", "ab"), Some((0, 1)));
        assert_eq!(finds(r"b\'", "ab"), Some((1, 2)));
    }

    #[test]
    fn a_negated_class_under_folding_leaves_out_both_cases() {
        let t = translate(b"[^a]", Syntax::Basic, true, 0).unwrap();
        let source = [b"(?i)".as_slice(), &t.source].concat();
        let re = RawRegex::new(&source).unwrap();
        assert!(re.find_at(b"A", 0).is_none());
        assert!(re.find_at(b"a", 0).is_none());
        assert!(re.find_at(b"b", 0).is_some());
        let t = translate(b"[[:upper:]]", Syntax::Basic, true, 0).unwrap();
        let source = [b"(?i)".as_slice(), &t.source].concat();
        assert!(RawRegex::new(&source).unwrap().find_at(b"a", 0).is_some(), "the case classes are alpha under -i");
    }

    #[test]
    fn plain_text_is_every_byte_as_it_is() {
        let text = b"a.b*[c]\\d(e)^$|+?{1}\t \xFF\xC3\xA9";
        let source = literal(text);
        let re = RawRegex::new(&source).unwrap();
        let m = re.find_at(text, 0).expect("the text finds itself");
        assert_eq!((m.start, m.end), (0, text.len()));
        assert!(re.find_at(b"a.b*[c]", 0).is_none());
    }

    #[test]
    fn a_complement_leaves_out_the_surrogates_and_what_it_was_given() {
        assert_eq!(complement(&[('\0', char::MAX)]), []);
        assert_eq!(
            complement(&[('\u{D7FF}', '\u{E000}')]),
            [('\0', '\u{D7FE}'), ('\u{E001}', char::MAX)]
        );
        assert_eq!(complement(&[]), [('\0', '\u{D7FF}'), ('\u{E000}', char::MAX)]);
    }
}
