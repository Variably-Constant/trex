//! YAML as YAML 1.2.2 lays it out: a reader of UTF-8 text that gives the
//! events the specification's own test suite names, each event and every
//! character of a scalar's value with the bytes from which it was read.
//!
//! The scanner turns the text into tokens: indicators, scalars, anchors,
//! aliases and tags, with the block structure's starts and ends made from
//! the indentation, and a key's indicator put back before a node once the
//! `:` after it is found. The parser turns the tokens into the events of
//! the stream: its documents, each document's mappings, sequences and
//! scalars, and its aliases. The scanner keeps no scalar's text. A scalar
//! keeps where it starts and what its reading needs, and its text is read
//! again from its bytes by the same rules each time it is needed.
//!
//! Where the stream's last line has no line break after it, a block scalar
//! reads that line as if one closed it, as the test suite does.
//!
//! The stream the events build is the cut's: each document a record, each
//! mapping an object and each sequence an array as JSON's are, each node of
//! a kind its tag names or, where none does, the core schema's, and each at
//! a path, a JSON Pointer led by its document's number from 0. A key is a
//! name, its text in the path, a collection key's flow text on one line. An
//! alias is a token of its own in its position, not the node its anchor
//! marks.

use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::BuildHasher;
use std::sync::Arc;

use crate::ast::UnitField;
use crate::custom::ShapeSet;
use crate::json::{Places, PlacesWriter, ValueKind};
use crate::lens::{CutInput, Cutting, Layout};
use crate::paths::{LabelTable, PathRef, Steps, StepsWriter};
use crate::lexer::{LexScratch, Standard};
use crate::fxhash::FxFinalBuild;
use crate::names::{NameStack, Names};
use crate::spill::{BLOCK, Placement, Queue, ReadError, SpillError, Stack, Store, Writer, sorted};
use crate::supertoken::{self, Layer, Role, SuperToken, Text, Texts, TextsBuilder, UnitsWriter, units_written, word_counts, words_written};
use crate::token::TokenKind;

/// A scalar's style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Plain,
    Single,
    Double,
    Literal,
    Folded,
}

impl Style {
    /// The style's indicator in the suite's event notation.
    #[must_use]
    pub fn indicator(self) -> char {
        match self {
            Style::Plain => ':',
            Style::Single => '\'',
            Style::Double => '"',
            Style::Literal => '|',
            Style::Folded => '>',
        }
    }
}

/// An anchor's or an alias's name, with its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Name {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// A tag with its bytes, as the directives resolve it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    pub start: usize,
    pub end: usize,
    /// The tag it names: `tag:yaml.org,2002:str` for `!!str`, `!local` for
    /// a local tag and `!` for the non-specific tag.
    pub resolved: String,
}

/// Text read with the bytes from which each of its bytes was read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Built {
    pub text: String,
    pub spans: Vec<(usize, usize)>,
}

impl Built {
    fn push(&mut self, c: char, span: (usize, usize)) {
        self.text.push(c);
        self.spans.extend(std::iter::repeat_n(span, c.len_utf8()));
    }
}

/// Where the reading of a scalar writes its text: each character with the
/// bytes of the stream from which it was read.
trait ScalarSink {
    /// Writes `c`, read from the bytes `span`.
    fn push(&mut self, c: char, span: (usize, usize));

    /// Writes the ASCII `bytes`, read from `from` on, each a character of
    /// one byte, as [`ScalarSink::push`] writes them one at a time.
    fn push_ascii(&mut self, bytes: &[u8], from: usize) {
        for (k, &b) in bytes.iter().enumerate() {
            self.push(char::from(b), (from + k, from + k + 1));
        }
    }
}

impl ScalarSink for Built {
    fn push(&mut self, c: char, span: (usize, usize)) {
        Built::push(self, c, span);
    }

    fn push_ascii(&mut self, bytes: &[u8], from: usize) {
        self.text.push_str(std::str::from_utf8(bytes).expect("ASCII bytes are UTF-8"));
        self.spans.extend((from..from + bytes.len()).map(|at| (at, at + 1)));
    }
}

/// Keeps a scalar's text alone.
impl ScalarSink for String {
    fn push(&mut self, c: char, _span: (usize, usize)) {
        String::push(self, c);
    }

    fn push_ascii(&mut self, bytes: &[u8], _from: usize) {
        self.push_str(std::str::from_utf8(bytes).expect("ASCII bytes are UTF-8"));
    }
}

/// A sink that keeps nothing, for a reading that finds only where a scalar
/// ends.
struct Unkept;

impl ScalarSink for Unkept {
    fn push(&mut self, _c: char, _span: (usize, usize)) {}

    fn push_ascii(&mut self, _bytes: &[u8], _from: usize) {}
}

/// What reading a scalar again from its bytes needs: its style, its first
/// byte and column, the indentation of the block it is in, and whether it is
/// inside a flow collection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ScalarStart {
    style: Style,
    at: usize,
    col: usize,
    indent: isize,
    flow: bool,
}

/// The line breaks of a run of empty lines, kept as the bytes that spell
/// them: from the first break's start to the last one's end, with only
/// blanks and breaks between.
#[derive(Clone, Copy, Debug, Default)]
struct Breaks {
    span: Option<(usize, usize)>,
    /// Whether the input's end closes the run's last line as a break would.
    closed_by_end: bool,
}

impl Breaks {
    /// Adds the break over `span`, after every break in the run.
    fn push(&mut self, span: (usize, usize)) {
        self.span = extended(self.span, span);
    }

    /// Adds a break of no bytes at the input's end, `at`, which closes the
    /// run's last line.
    fn close_at_end(&mut self, at: usize) {
        self.push((at, at));
        self.closed_by_end = true;
    }

    fn is_empty(&self) -> bool {
        self.span.is_none()
    }

    /// Writes each break as a line feed with the bytes that spell it.
    fn write(&self, b: &[u8], out: &mut impl ScalarSink) {
        let Some((from, to)) = self.span else { return };
        let mut at = from;
        while at < to {
            match b[at] {
                b'\r' if b.get(at + 1) == Some(&b'\n') => {
                    out.push('\n', (at, at + 2));
                    at += 2;
                }
                b'\r' | b'\n' => {
                    out.push('\n', (at, at + 1));
                    at += 1;
                }
                _ => at += 1,
            }
        }
        if self.closed_by_end {
            out.push('\n', (to, to));
        }
    }
}

/// The run `held` with the bytes `span`, which come after it, added.
fn extended(held: Option<(usize, usize)>, span: (usize, usize)) -> Option<(usize, usize)> {
    match held {
        Some((from, _)) => Some((from, span.1)),
        None => Some(span),
    }
}

/// Writes each blank of the run `blanks` as itself, with its byte.
fn write_blanks(b: &[u8], blanks: Option<(usize, usize)>, out: &mut impl ScalarSink) {
    if let Some((from, to)) = blanks {
        for (k, &c) in b[from..to].iter().enumerate() {
            out.push(char::from(c), (from + k, from + k + 1));
        }
    }
}

/// Writes what the line breaks between two lines of a plain or quoted
/// scalar make: a lone break, `leading`, folds to a space, and the breaks
/// of the empty lines after it are kept.
fn write_fold(b: &[u8], leading: Option<(usize, usize)>, trailing: &Breaks, out: &mut impl ScalarSink) {
    match leading {
        Some(span) if trailing.is_empty() => out.push(' ', span),
        _ => trailing.write(b, out),
    }
}

/// Reads the scalar `start` names in `b` again, by the rules that read it
/// first, writing its text to `out`. Gives the byte at which its bytes end.
fn read_scalar(b: &[u8], start: &ScalarStart, out: &mut impl ScalarSink) -> Result<usize, Refusal> {
    // The scanner reads one scalar and queues no token.
    let mut scanner = Scanner::new(b, &Placement::Measured, BLOCK);
    scanner.mark = Mark { at: start.at, line: 0, col: start.col };
    scanner.indent = start.indent;
    // The readers ask only whether a flow collection is open.
    if start.flow {
        scanner.flows.push(0).map_err(|why| spill_failure(start.at, &why))?;
    }
    let end = match start.style {
        Style::Plain => scanner.read_plain(out)?.0,
        Style::Single => scanner.read_quoted(true, out)?,
        Style::Double => scanner.read_quoted(false, out)?,
        Style::Literal => scanner.read_block(true, out)?,
        Style::Folded => scanner.read_block(false, out)?,
    };
    Ok(end.at)
}

/// What an event says. A scalar's `value` is its text, with the bytes from
/// which each of its bytes was read, in the events [`events`] gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventKind<V = Built> {
    StreamStart,
    StreamEnd,
    /// A document's start, `explicit` where `---` opens it.
    DocumentStart { explicit: bool },
    /// A document's end, `explicit` where `...` closes it.
    DocumentEnd { explicit: bool },
    MappingStart { flow: bool, anchor: Option<Name>, tag: Option<Tag> },
    MappingEnd,
    SequenceStart { flow: bool, anchor: Option<Name>, tag: Option<Tag> },
    SequenceEnd,
    Scalar { style: Style, anchor: Option<Name>, tag: Option<Tag>, value: V },
    Alias { name: Name },
}

/// One event, with the bytes from which it was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event<V = Built> {
    pub kind: EventKind<V>,
    pub start: usize,
    pub end: usize,
}

/// An event as the parser gives it. A scalar's value is where reading it
/// again starts, or none for an empty scalar, which has no bytes.
type Parsed = Event<Option<ScalarStart>>;

impl Parsed {
    /// The event with a scalar's text read again from `b`, the bytes from
    /// which it was read.
    fn read_value(self, b: &[u8]) -> Result<Event, Refusal> {
        let kind = match self.kind {
            EventKind::StreamStart => EventKind::StreamStart,
            EventKind::StreamEnd => EventKind::StreamEnd,
            EventKind::DocumentStart { explicit } => EventKind::DocumentStart { explicit },
            EventKind::DocumentEnd { explicit } => EventKind::DocumentEnd { explicit },
            EventKind::MappingStart { flow, anchor, tag } => EventKind::MappingStart { flow, anchor, tag },
            EventKind::MappingEnd => EventKind::MappingEnd,
            EventKind::SequenceStart { flow, anchor, tag } => EventKind::SequenceStart { flow, anchor, tag },
            EventKind::SequenceEnd => EventKind::SequenceEnd,
            EventKind::Scalar { style, anchor, tag, value } => {
                let mut built = Built::default();
                if let Some(start) = value {
                    read_scalar(b, &start, &mut built)?;
                }
                EventKind::Scalar { style, anchor, tag, value: built }
            }
            EventKind::Alias { name } => EventKind::Alias { name },
        };
        Ok(Event { kind, start: self.start, end: self.end })
    }
}

/// Where a refusal happens and what breaks there.
#[derive(Clone, Debug)]
struct Refusal {
    at: usize,
    what: String,
    /// The spill store's failure, where one stopped the read and the text
    /// itself breaks nothing.
    spilled: Option<SpillError>,
}

impl Refusal {
    fn message(&self) -> String {
        if self.spilled.is_some() { self.what.clone() } else { format!("{} at byte {}", self.what, self.at) }
    }

    /// The refusal as a caller of the reader reads it: what the system
    /// refused as a refusal, the words and the byte the reader had reached
    /// beside it, and the rest in words.
    fn read_error(self) -> ReadError {
        let words = format!("{} at byte {}", self.what, self.at);
        match self.spilled {
            Some(SpillError::Refused(refused)) => ReadError::Refused { refused, words },
            Some(failed @ (SpillError::Count { .. } | SpillError::Setting(_))) => ReadError::from(failed),
            None => ReadError::Invalid(words),
        }
    }
}

fn refusal(at: usize, what: &str) -> Refusal {
    Refusal { at, what: what.to_string(), spilled: None }
}

/// A spill store's failure, `failed`, while the scanner or the parser read
/// the byte `at`.
fn spill_failure(at: usize, failed: &SpillError) -> Refusal {
    Refusal { at, what: failed.to_string(), spilled: Some(failed.clone()) }
}

/// A position in the text: its byte, its line from 0 and its column, in
/// characters from the line's start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Mark {
    at: usize,
    line: usize,
    col: usize,
}

/// What a token is. A token keeps no text: an anchor's or an alias's name, a
/// tag and a directive's parameters are read again from the bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tok {
    StreamStart,
    StreamEnd,
    VersionDirective,
    /// A TAG directive: the bytes of its handle, and where its prefix
    /// starts. The prefix runs to the token's end.
    TagDirective { handle: (usize, usize), prefix: usize },
    /// A directive whose name YAML reserves, which a reader passes over.
    ReservedDirective,
    DocumentStart,
    DocumentEnd,
    BlockSequenceStart,
    BlockMappingStart,
    BlockEnd,
    FlowSequenceStart,
    FlowSequenceEnd,
    FlowMappingStart,
    FlowMappingEnd,
    BlockEntry,
    FlowEntry,
    Key,
    Value,
    /// An alias, its name the bytes after its `*`.
    Alias,
    /// An anchor, its name the bytes after its `&`.
    Anchor,
    /// A tag, in the form its bytes spell it.
    Tag(TagForm),
    /// A scalar, with what reading its text needs; the scanner keeps none of
    /// its text.
    Scalar(ScalarStart),
}

/// How a tag's bytes spell it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TagForm {
    /// `!<uri>`: no handle, and the URI between the brackets.
    Verbatim,
    /// `!` alone, the non-specific tag.
    NonSpecific,
    /// A handle, `!`, `!!` or `!name!`, and a suffix from `suffix` to the
    /// tag's end.
    Handle { suffix: usize },
}

/// A token: what it is, and its bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Token {
    tok: Tok,
    start: usize,
    end: usize,
}

/// A token as the scanner's queue keeps it: a plain record of numbers, so
/// blocks of them go to a spill file. `kind` names what the token is, `form`
/// a scalar's style or a tag's form, and `a`, `b` and `c` the numbers its
/// kind carries. `before` records the tokens a key's `:` puts ahead of it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct QueuedToken {
    pub(crate) start: u64,
    pub(crate) end: u64,
    pub(crate) a: u64,
    pub(crate) b: u64,
    pub(crate) c: i64,
    pub(crate) kind: u8,
    pub(crate) form: u8,
    pub(crate) flow: bool,
    pub(crate) before: u8,
}

/// The bit of [`QueuedToken::before`] for a block mapping that starts
/// ahead of the token.
const MAPPING_BEFORE: u8 = 1;
/// The bit of [`QueuedToken::before`] for a key that starts ahead of the
/// token, after any mapping.
const KEY_BEFORE: u8 = 2;

impl QueuedToken {
    /// The record of `token`, with nothing ahead of it.
    fn of(token: &Token) -> QueuedToken {
        let mut q = QueuedToken { start: token.start as u64, end: token.end as u64, a: 0, b: 0, c: 0, kind: 0, form: 0, flow: false, before: 0 };
        q.kind = match token.tok {
            Tok::StreamStart => 0,
            Tok::StreamEnd => 1,
            Tok::VersionDirective => 2,
            Tok::TagDirective { handle, prefix } => {
                (q.a, q.b, q.c) = (handle.0 as u64, handle.1 as u64, prefix as i64);
                3
            }
            Tok::ReservedDirective => 4,
            Tok::DocumentStart => 5,
            Tok::DocumentEnd => 6,
            Tok::BlockSequenceStart => 7,
            Tok::BlockMappingStart => 8,
            Tok::BlockEnd => 9,
            Tok::FlowSequenceStart => 10,
            Tok::FlowSequenceEnd => 11,
            Tok::FlowMappingStart => 12,
            Tok::FlowMappingEnd => 13,
            Tok::BlockEntry => 14,
            Tok::FlowEntry => 15,
            Tok::Key => 16,
            Tok::Value => 17,
            Tok::Alias => 18,
            Tok::Anchor => 19,
            Tok::Tag(form) => {
                q.form = match form {
                    TagForm::Verbatim => 0,
                    TagForm::NonSpecific => 1,
                    TagForm::Handle { suffix } => {
                        q.a = suffix as u64;
                        2
                    }
                };
                20
            }
            Tok::Scalar(from) => {
                (q.form, q.a, q.b, q.c, q.flow) = (style_code(Some(from.style)), from.at as u64, from.col as u64, from.indent as i64, from.flow);
                21
            }
        };
        q
    }

    /// The token in the record.
    ///
    /// # Panics
    ///
    /// A kind or a style that [`QueuedToken::of`] does not write.
    fn token(&self) -> Token {
        let tok = match self.kind {
            0 => Tok::StreamStart,
            1 => Tok::StreamEnd,
            2 => Tok::VersionDirective,
            3 => Tok::TagDirective { handle: (self.a as usize, self.b as usize), prefix: self.c as usize },
            4 => Tok::ReservedDirective,
            5 => Tok::DocumentStart,
            6 => Tok::DocumentEnd,
            7 => Tok::BlockSequenceStart,
            8 => Tok::BlockMappingStart,
            9 => Tok::BlockEnd,
            10 => Tok::FlowSequenceStart,
            11 => Tok::FlowSequenceEnd,
            12 => Tok::FlowMappingStart,
            13 => Tok::FlowMappingEnd,
            14 => Tok::BlockEntry,
            15 => Tok::FlowEntry,
            16 => Tok::Key,
            17 => Tok::Value,
            18 => Tok::Alias,
            19 => Tok::Anchor,
            20 => Tok::Tag(match self.form {
                0 => TagForm::Verbatim,
                1 => TagForm::NonSpecific,
                _ => TagForm::Handle { suffix: self.a as usize },
            }),
            21 => Tok::Scalar(ScalarStart { style: style_of(self.form).expect("a queued scalar's style"), at: self.a as usize, col: self.b as usize, indent: self.c as isize, flow: self.flow }),
            other => panic!("{other} is not a kind QueuedToken::of writes"),
        };
        Token { tok, start: self.start as usize, end: self.end as usize }
    }
}

/// A position where a key may have begun, before the `:` that makes it one is
/// found, as the scanner's stack of levels keeps it: a plain record, so
/// blocks of levels go to a spill file. Its mark is `at`, `line` and `col`.
/// `possible` says the key may still turn out to be one, and `expiring` that
/// it ends at its line's end or 1024 characters on, as a key outside a flow
/// mapping does.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SimpleKey {
    pub(crate) token_number: u64,
    pub(crate) at: u64,
    pub(crate) line: u64,
    pub(crate) col: u64,
    pub(crate) required: bool,
    /// Whether a tab came in the whitespace before it on its line.
    pub(crate) tab: bool,
    pub(crate) possible: bool,
    pub(crate) expiring: bool,
}

impl SimpleKey {
    /// Where the key may have begun.
    fn mark(&self) -> Mark {
        Mark { at: self.at as usize, line: self.line as usize, col: self.col as usize }
    }
}

/// The whitespace that opens a line: the spaces before anything else,
/// whether a tab comes in it, and the byte of the line's first other
/// character.
#[derive(Clone, Copy, Debug, Default)]
struct Lead {
    spaces: usize,
    tab: bool,
    end: usize,
}

fn is_blank(c: u8) -> bool {
    c == b' ' || c == b'\t'
}

fn is_break(c: u8) -> bool {
    c == b'\n' || c == b'\r'
}

fn is_flow_indicator(c: u8) -> bool {
    matches!(c, b',' | b'[' | b']' | b'{' | b'}')
}

fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'-'
}

/// The length in bytes of the UTF-8 character `first` opens.
fn char_len(first: u8) -> usize {
    match first {
        0x00..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        _ => 4,
    }
}

/// Whether `c` is a character YAML admits in its text.
fn is_printable(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{7E}' | '\u{85}' | '\u{A0}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
}

/// The value of `digits`, hex digits all; none where one is not.
fn hex_value(digits: &[u8]) -> Option<u32> {
    digits.iter().try_fold(0u32, |v, &c| char::from(c).to_digit(16).map(|d| v * 16 + d))
}

/// A byte as a refusal names it.
fn shown(c: u8) -> String {
    if c.is_ascii_graphic() { format!("`{}`", char::from(c)) } else { format!("byte {c:#04x}") }
}

struct Scanner<'a> {
    b: &'a [u8],
    mark: Mark,
    /// The tokens fetched and not yet taken, the oldest first, in memory or
    /// partly in the spill folder.
    tokens: Queue<QueuedToken>,
    /// The tokens already taken off the queue.
    parsed: usize,
    started: bool,
    ended: bool,
    indent: isize,
    /// The indentation of each block around the one at hand, innermost last.
    indents: Stack<i64>,
    /// Whether each open flow collection is a mapping, 1 for one, innermost
    /// last.
    flows: Stack<u8>,
    /// The key each flow level may have begun, the block context's first.
    simple_keys: Stack<SimpleKey>,
    /// The outermost level whose key is still possible, and the outermost
    /// whose key expires. An outer level's key was saved before an inner
    /// level opened, so the possible keys' tokens and marks come in the order
    /// of their levels, and the outermost expires first.
    first_possible: Option<usize>,
    first_expiring: Option<usize>,
    simple_key_allowed: bool,
    /// Whether the token before is a quoted scalar or a flow collection's
    /// end, a JSON-like node, after which a `:` in a flow collection is a
    /// value's indicator whatever follows it.
    adjacent: bool,
    /// Whether a tab came in the whitespace before the token being fetched.
    tab: bool,
    /// Whether whitespace or a line's start came before the byte at hand.
    spaced: bool,
    /// The whitespace that opens the line at hand.
    lead: Lead,
    /// The bytes of every comment, from `#` to the line's end.
    comments: Spans,
}

/// The bytes of each comment, or of each directive and document marker, that
/// a reading finds: counted, or written to a store made at their count.
enum Spans {
    Counting(usize),
    Writing(Writer<SpanRecord>),
}

impl Spans {
    fn push(&mut self, start: usize, end: usize) {
        match self {
            Spans::Counting(count) => *count += 1,
            Spans::Writing(writer) => {
                writer.push(SpanRecord { start, end });
            }
        }
    }

    fn len(&self) -> usize {
        match self {
            Spans::Counting(count) => *count,
            Spans::Writing(writer) => writer.len(),
        }
    }

    /// The store written.
    ///
    /// # Errors
    ///
    /// The spans were counted rather than written, or more or fewer were
    /// written than counted.
    fn finish(self) -> Result<Store<SpanRecord>, ReadError> {
        match self {
            Spans::Counting(_) => Err("a counting pass keeps no store".into()),
            Spans::Writing(writer) => Ok(writer.finish()?),
        }
    }
}

impl<'a> Scanner<'a> {
    /// A scanner of `b` whose structures go where `place` says, `block`
    /// records at a time.
    fn new(b: &'a [u8], place: &Placement, block: usize) -> Self {
        Scanner {
            b,
            mark: Mark::default(),
            tokens: Queue::with_block(place, block),
            parsed: 0,
            started: false,
            ended: false,
            indent: -1,
            indents: Stack::with_block(place, block),
            flows: Stack::with_block(place, block),
            simple_keys: Stack::with_block(place, block),
            first_possible: None,
            first_expiring: None,
            simple_key_allowed: false,
            adjacent: false,
            tab: false,
            spaced: true,
            lead: Lead::default(),
            comments: Spans::Counting(0),
        }
    }

    fn flow_level(&self) -> usize {
        self.flows.len()
    }

    /// The byte `k` past the one at hand; 0 marks the end, as no NUL is in
    /// a text YAML admits.
    fn byte(&self, k: usize) -> u8 {
        match self.b.get(self.mark.at + k) {
            Some(&c) => c,
            None => 0,
        }
    }

    fn at_end(&self) -> bool {
        self.mark.at >= self.b.len()
    }

    fn blankz(&self, k: usize) -> bool {
        self.mark.at + k >= self.b.len() || is_blank(self.byte(k)) || is_break(self.byte(k))
    }

    fn starts_with(&self, s: &[u8]) -> bool {
        self.b[self.mark.at..].starts_with(s)
    }

    /// Whether a document marker, `---` or `...`, opens the line at hand.
    fn at_document_marker(&self) -> bool {
        self.mark.col == 0 && (self.starts_with(b"---") || self.starts_with(b"...")) && self.blankz(3)
    }

    /// Moves past the character at hand, which is not a line break.
    fn advance(&mut self) {
        self.mark.at += char_len(self.byte(0));
        self.mark.col += 1;
    }

    /// Moves past the line break at hand, notes the whitespace that opens
    /// the next line, and gives the break's bytes.
    fn skip_break(&mut self) -> (usize, usize) {
        let start = self.mark.at;
        if self.byte(0) == b'\r' && self.byte(1) == b'\n' {
            self.mark.at += 2;
        } else {
            self.mark.at += 1;
        }
        self.mark.line += 1;
        self.mark.col = 0;
        self.note_line();
        (start, self.mark.at)
    }

    /// Notes the whitespace that opens the line starting at hand.
    fn note_line(&mut self) {
        let mut k = self.mark.at;
        while self.b.get(k) == Some(&b' ') {
            k += 1;
        }
        let spaces = k - self.mark.at;
        let mut tab = false;
        loop {
            match self.b.get(k) {
                Some(&b' ') => k += 1,
                Some(&b'\t') => {
                    tab = true;
                    k += 1;
                }
                _ => break,
            }
        }
        self.lead = Lead { spaces, tab, end: k };
    }

    /// The character at hand once it is one YAML admits, with its length in
    /// bytes.
    fn char_here(&self) -> Result<(char, usize), Refusal> {
        let at = self.mark.at;
        // A printable ASCII byte is a character on its own.
        if let Some(&c) = self.b.get(at)
            && (0x20..0x7F).contains(&c)
        {
            return Ok((char::from(c), 1));
        }
        let len = char_len(self.byte(0));
        let c = match self.b.get(at..at + len).map(std::str::from_utf8) {
            Some(Ok(s)) => s.chars().next(),
            Some(Err(e)) => return Err(refusal(at, &format!("bytes that are not UTF-8 ({e})"))),
            None => None,
        };
        let Some(c) = c else {
            return Err(refusal(at, "the input ends inside a character"));
        };
        if !is_printable(c) {
            return Err(refusal(at, &format!("U+{:04X}, a character YAML does not admit", c as u32)));
        }
        Ok((c, len))
    }

    /// The character at hand, written to `out` with its bytes.
    fn take_char(&mut self, out: &mut impl ScalarSink) -> Result<(), Refusal> {
        let (c, len) = self.char_here()?;
        out.push(c, (self.mark.at, self.mark.at + len));
        self.advance();
        Ok(())
    }

    /// Moves past the character at hand once it is one YAML admits.
    fn skip_char(&mut self) -> Result<(), Refusal> {
        self.char_here()?;
        self.advance();
        Ok(())
    }

    /// Takes the printable ASCII bytes at hand for which `takes` is true, one
    /// character and one column each, writing them to `out` as
    /// [`Scanner::take_char`] writes each: the run a loop taking one character
    /// at a time would take, stopping at the next byte it would look at.
    fn take_ascii(&mut self, out: &mut impl ScalarSink, takes: impl Fn(u8) -> bool) {
        let from = self.mark.at;
        let mut at = from;
        while let Some(&c) = self.b.get(at)
            && (0x20..0x7F).contains(&c)
            && takes(c)
        {
            at += 1;
        }
        if at > from {
            out.push_ascii(&self.b[from..at], from);
            self.mark.col += at - from;
            self.mark.at = at;
        }
    }

    /// Moves past the comment at hand, `#` to the line's end, and records
    /// its bytes.
    fn skip_comment(&mut self) -> Result<(), Refusal> {
        let start = self.mark.at;
        loop {
            self.take_ascii(&mut Unkept, |_| true);
            if is_break(self.byte(0)) || self.at_end() {
                break;
            }
            self.skip_char()?;
        }
        self.comments.push(start, self.mark.at);
        Ok(())
    }

    /// Adds the token `tok`, from `start` to the byte at hand.
    fn push(&mut self, tok: Tok, start: Mark) -> Result<(), Refusal> {
        self.queue(Token { tok, start: start.at, end: self.mark.at })
    }

    /// Adds `token` to the queue.
    fn queue(&mut self, token: Token) -> Result<(), Refusal> {
        let at = self.mark.at;
        self.tokens.push_back(QueuedToken::of(&token)).map_err(|why| spill_failure(at, &why))
    }

    /// Puts `bit`, a token a key's `:` adds, ahead of the queued token whose
    /// number is `number`.
    fn put_before(&mut self, number: usize, bit: u8) -> Result<(), Refusal> {
        let at = self.mark.at;
        self.tokens.update(number - self.parsed, |q| q.before |= bit).map_err(|why| spill_failure(at, &why))
    }

    /// The next token, taken off the queue. A block mapping's start and a
    /// key that a key's `:` put ahead of a token come before it.
    fn next(&mut self) -> Result<Token, Refusal> {
        let token = self.peek()?;
        let at = self.mark.at;
        let before = self.tokens.front().map_or(0, |q| q.before);
        if before == 0 {
            self.tokens.pop_front().map_err(|why| spill_failure(at, &why))?;
            self.parsed += 1;
        } else {
            let bit = if before & MAPPING_BEFORE != 0 { MAPPING_BEFORE } else { KEY_BEFORE };
            self.tokens.update(0, |q| q.before &= !bit).map_err(|why| spill_failure(at, &why))?;
        }
        Ok(token)
    }

    /// The next token, left on the queue.
    fn peek(&mut self) -> Result<Token, Refusal> {
        self.fetch_more()?;
        let Some(queued) = self.tokens.front() else {
            return Err(refusal(self.mark.at, "no token past the end of the stream"));
        };
        let token = queued.token();
        Ok(if queued.before & MAPPING_BEFORE != 0 {
            Token { tok: Tok::BlockMappingStart, start: token.start, end: token.start }
        } else if queued.before & KEY_BEFORE != 0 {
            Token { tok: Tok::Key, start: token.start, end: token.start }
        } else {
            token
        })
    }

    fn fetch_more(&mut self) -> Result<(), Refusal> {
        loop {
            let mut need = self.tokens.is_empty();
            if !need {
                self.stale_simple_keys()?;
                // A possible key at the queue's head is the outermost, whose
                // token comes first.
                need = match self.first_possible {
                    Some(level) => self.key_at(level)?.token_number == self.parsed as u64,
                    None => false,
                };
            }
            if !need || self.ended {
                return Ok(());
            }
            self.fetch_next()?;
        }
    }

    fn fetch_next(&mut self) -> Result<(), Refusal> {
        if !self.started {
            return self.fetch_stream_start();
        }
        self.scan_to_next_token()?;
        self.stale_simple_keys()?;
        self.unroll_indent(self.mark.col as isize)?;
        let adjacent = std::mem::replace(&mut self.adjacent, false);
        if self.at_end() {
            return self.fetch_stream_end();
        }
        let c = self.byte(0);
        if self.mark.col == 0 && c == b'%' {
            return self.fetch_directive();
        }
        if self.mark.col == 0 && self.starts_with(b"---") && self.blankz(3) {
            return self.fetch_document_indicator(Tok::DocumentStart);
        }
        if self.mark.col == 0 && self.starts_with(b"...") && self.blankz(3) {
            return self.fetch_document_indicator(Tok::DocumentEnd);
        }
        if c == b'#' {
            return Err(refusal(self.mark.at, "a comment with no whitespace before it"));
        }
        let flow = self.flow_level() > 0;
        match c {
            b'[' => self.fetch_flow_collection_start(false),
            b'{' => self.fetch_flow_collection_start(true),
            b']' => self.fetch_flow_collection_end(false),
            b'}' => self.fetch_flow_collection_end(true),
            b',' => self.fetch_flow_entry(),
            b'-' if self.blankz(1) => self.fetch_block_entry(),
            b'?' if self.blankz(1) || (flow && is_flow_indicator(self.byte(1))) => self.fetch_key(),
            b':' if self.value_here(adjacent) => self.fetch_value(),
            b'*' => self.fetch_anchor(true),
            b'&' => self.fetch_anchor(false),
            b'!' => self.fetch_tag(),
            b'|' if !flow => self.fetch_block_scalar(true),
            b'>' if !flow => self.fetch_block_scalar(false),
            b'\'' => self.fetch_flow_scalar(true),
            b'"' => self.fetch_flow_scalar(false),
            _ if self.plain_starts() => self.fetch_plain_scalar(),
            _ => Err(refusal(self.mark.at, &format!("{}, which cannot start a token", shown(c)))),
        }
    }

    /// Whether the `:` at hand is a value's indicator, `adjacent` where a
    /// JSON-like node comes before it.
    fn value_here(&self, adjacent: bool) -> bool {
        if self.blankz(1) {
            return true;
        }
        self.flow_level() > 0 && (adjacent || is_flow_indicator(self.byte(1)))
    }

    /// Whether a plain scalar starts at hand.
    fn plain_starts(&self) -> bool {
        let c = self.byte(0);
        let flow = self.flow_level() > 0;
        let indicator = matches!(c, b'-' | b'?' | b':' | b',' | b'[' | b']' | b'{' | b'}' | b'#' | b'&' | b'*' | b'!' | b'|' | b'>' | b'\'' | b'"' | b'%' | b'@' | b'`');
        if !indicator {
            return !self.blankz(0);
        }
        // `-`, `?` and `:` start one when a character safe in a plain
        // scalar follows.
        matches!(c, b'-' | b'?' | b':') && !self.blankz(1) && !(flow && is_flow_indicator(self.byte(1)))
    }

    /// Moves past whitespace, comments and line breaks to the next token,
    /// and refuses a token whose line's indentation YAML does not admit.
    fn scan_to_next_token(&mut self) -> Result<(), Refusal> {
        self.tab = false;
        loop {
            while is_blank(self.byte(0)) {
                if self.byte(0) == b'\t' {
                    self.tab = true;
                }
                self.advance();
                self.spaced = true;
            }
            if self.byte(0) == b'#' && self.spaced {
                self.skip_comment()?;
            }
            if is_break(self.byte(0)) {
                self.skip_break();
                self.spaced = true;
                self.tab = false;
                if self.flow_level() == 0 {
                    self.simple_key_allowed = true;
                }
                continue;
            }
            break;
        }
        if self.at_end() || self.mark.at != self.lead.end {
            return Ok(());
        }
        // The token opens its line: inside a flow collection the line is
        // indented past the block the collection is in, and in a block a
        // tab in the indentation comes only past the block's own.
        self.tab = self.lead.tab;
        let spaces = self.lead.spaces as isize;
        if self.flow_level() > 0 && self.indent >= 0 && spaces <= self.indent {
            return Err(refusal(self.mark.at, "a flow collection's line indented no further than its block"));
        }
        if self.flow_level() == 0 && self.lead.tab && spaces <= self.indent {
            return Err(refusal(self.mark.at, "a tab in a line's indentation"));
        }
        Ok(())
    }

    /// Ends the possible keys the scanner has passed: a key in a flow
    /// mapping may run over lines; any other key is on one line and at most
    /// 1024 characters long. The keys that end are the outermost of those
    /// that expire, so the check stops at the first that has not expired.
    fn stale_simple_keys(&mut self) -> Result<(), Refusal> {
        let line = self.mark.line;
        let at = self.mark.at;
        while let Some(level) = self.first_expiring {
            let key = self.key_at(level)?;
            if key.line as usize >= line && at - key.at as usize <= 1024 {
                break;
            }
            if key.required {
                return Err(refusal(key.at as usize, "a key with no `:` after it on its line"));
            }
            self.forget_key(level)?;
        }
        Ok(())
    }

    fn save_simple_key(&mut self) -> Result<(), Refusal> {
        let required = self.flow_level() == 0 && self.indent == self.mark.col as isize;
        if self.simple_key_allowed {
            self.remove_simple_key()?;
            let expiring = self.flows.last() != Some(&1);
            let key = SimpleKey {
                token_number: (self.parsed + self.tokens.len()) as u64,
                at: self.mark.at as u64,
                line: self.mark.line as u64,
                col: self.mark.col as u64,
                required,
                tab: self.tab,
                possible: true,
                expiring,
            };
            match self.simple_keys.last_mut() {
                Some(last) => *last = key,
                None => {
                    let at = self.mark.at;
                    self.simple_keys.push(key).map_err(|why| spill_failure(at, &why))?;
                }
            }
            let level = self.simple_keys.len() - 1;
            self.first_possible.get_or_insert(level);
            if expiring {
                self.first_expiring.get_or_insert(level);
            }
        }
        Ok(())
    }

    fn remove_simple_key(&mut self) -> Result<(), Refusal> {
        let Some(&key) = self.simple_keys.last() else { return Ok(()) };
        if key.possible && key.required {
            return Err(refusal(key.at as usize, "a key with no `:` after it"));
        }
        self.forget_key(self.simple_keys.len() - 1)
    }

    /// The key of `level`, from memory or from the spill file.
    fn key_at(&self, level: usize) -> Result<SimpleKey, Refusal> {
        self.simple_keys.get(level).map_err(|why| spill_failure(self.mark.at, &why))
    }

    /// The key of `level`, no longer possible. Where it was the outermost
    /// possible or expiring key, the next level up with such a key becomes
    /// the outermost.
    fn forget_key(&mut self, level: usize) -> Result<(), Refusal> {
        let mut key = self.key_at(level)?;
        if !key.possible && !key.expiring {
            return Ok(());
        }
        key.possible = false;
        key.expiring = false;
        let at = self.mark.at;
        self.simple_keys.set(level, key).map_err(|why| spill_failure(at, &why))?;
        if self.first_possible == Some(level) {
            self.first_possible = self.next_key(level, |k| k.possible)?;
        }
        if self.first_expiring == Some(level) {
            self.first_expiring = self.next_key(level, |k| k.expiring)?;
        }
        Ok(())
    }

    /// The first level past `level` whose key passes `test`. A key is saved
    /// only at the top level, and an outermost level is set there or moves
    /// up from where it is, so each open level is passed at most once.
    fn next_key(&self, level: usize, test: impl Fn(&SimpleKey) -> bool) -> Result<Option<usize>, Refusal> {
        for up in level + 1..self.simple_keys.len() {
            if test(&self.key_at(up)?) {
                return Ok(Some(up));
            }
        }
        Ok(None)
    }

    /// Opens a block collection at `column` where the block's indentation is
    /// less, its start `tok` at `mark`. Where `number` is given, the
    /// collection is a block mapping a key's `:` opens, and its start goes
    /// ahead of the queued token with that number, the key's first.
    fn roll_indent(&mut self, column: usize, number: Option<usize>, tok: Tok, mark: Mark, tab: bool) -> Result<(), Refusal> {
        if self.flow_level() > 0 {
            return Ok(());
        }
        if self.indent < column as isize {
            // A block collection's indentation is spaces.
            if tab {
                return Err(refusal(mark.at, "a tab in a block collection's indentation"));
            }
            let at = self.mark.at;
            self.indents.push(self.indent as i64).map_err(|why| spill_failure(at, &why))?;
            self.indent = column as isize;
            match number {
                Some(n) => self.put_before(n, MAPPING_BEFORE)?,
                None => self.queue(Token { tok, start: mark.at, end: mark.at })?,
            }
        }
        Ok(())
    }

    fn unroll_indent(&mut self, column: isize) -> Result<(), Refusal> {
        if self.flow_level() > 0 {
            return Ok(());
        }
        while self.indent > column {
            self.queue(Token { tok: Tok::BlockEnd, start: self.mark.at, end: self.mark.at })?;
            // The block context's base indentation is -1.
            let at = self.mark.at;
            self.indent = self.indents.pop().map_err(|why| spill_failure(at, &why))?.map_or(-1, |indent| indent as isize);
        }
        Ok(())
    }

    fn fetch_stream_start(&mut self) -> Result<(), Refusal> {
        self.started = true;
        self.indent = -1;
        self.simple_key_allowed = true;
        let mark = self.mark;
        self.simple_keys.push(SimpleKey::default()).map_err(|why| spill_failure(mark.at, &why))?;
        if self.starts_with("\u{FEFF}".as_bytes()) {
            self.mark.at += 3;
        }
        self.note_line();
        self.push(Tok::StreamStart, mark)
    }

    fn fetch_stream_end(&mut self) -> Result<(), Refusal> {
        if self.mark.col != 0 {
            self.mark.col = 0;
            self.mark.line += 1;
        }
        self.unroll_indent(-1)?;
        self.remove_simple_key()?;
        self.simple_key_allowed = false;
        let mark = self.mark;
        self.push(Tok::StreamEnd, mark)?;
        self.ended = true;
        Ok(())
    }

    fn fetch_directive(&mut self) -> Result<(), Refusal> {
        self.unroll_indent(-1)?;
        self.remove_simple_key()?;
        self.simple_key_allowed = false;
        let start = self.mark;
        self.advance();
        let name_start = self.mark.at;
        while !self.blankz(0) {
            self.skip_char()?;
        }
        let name = String::from_utf8_lossy(&self.b[name_start..self.mark.at]).into_owned();
        if name.is_empty() {
            return Err(refusal(name_start, "a directive's name expected"));
        }
        let tok = match name.as_str() {
            "YAML" => {
                self.skip_blanks();
                let major = self.scan_digits()?;
                if self.byte(0) != b'.' {
                    return Err(refusal(self.mark.at, "a `.` in the YAML directive's version expected"));
                }
                self.advance();
                self.scan_digits()?;
                if major != "1" {
                    return Err(refusal(start.at, &format!("the YAML version {major}.x, which is not YAML 1")));
                }
                if !self.blankz(0) {
                    return Err(refusal(self.mark.at, "whitespace after the YAML directive's version expected"));
                }
                Tok::VersionDirective
            }
            "TAG" => {
                self.skip_blanks();
                let handle_start = self.mark.at;
                self.scan_tag_handle(true)?;
                let handle = (handle_start, self.mark.at);
                if !is_blank(self.byte(0)) {
                    return Err(refusal(self.mark.at, "whitespace after the tag handle expected"));
                }
                self.skip_blanks();
                let prefix = self.mark.at;
                self.scan_tag_uri(true, "")?;
                if !self.blankz(0) {
                    return Err(refusal(self.mark.at, "whitespace after the tag prefix expected"));
                }
                Tok::TagDirective { handle, prefix }
            }
            // A reserved directive's parameters run to its line's end or to
            // its comment.
            _ => {
                while !is_break(self.byte(0)) && !self.at_end() && !(self.byte(0) == b'#' && is_blank(self.b[self.mark.at - 1])) {
                    self.skip_char()?;
                }
                Tok::ReservedDirective
            }
        };
        // The directive's bytes end at its last parameter, before the
        // whitespace and the comment after it.
        let mut end = self.mark;
        while end.at > start.at && is_blank(self.b[end.at - 1]) {
            end.at -= 1;
            end.col -= 1;
        }
        self.skip_blanks();
        if self.byte(0) == b'#' {
            self.skip_comment()?;
        }
        if !is_break(self.byte(0)) && !self.at_end() {
            return Err(refusal(self.mark.at, "a line break after the directive expected"));
        }
        self.queue(Token { tok, start: start.at, end: end.at })
    }

    fn skip_blanks(&mut self) {
        while is_blank(self.byte(0)) {
            self.advance();
        }
    }

    fn scan_digits(&mut self) -> Result<String, Refusal> {
        let start = self.mark.at;
        while self.byte(0).is_ascii_digit() {
            self.advance();
        }
        if start == self.mark.at {
            return Err(refusal(start, "a digit of the YAML directive's version expected"));
        }
        Ok(String::from_utf8_lossy(&self.b[start..self.mark.at]).into_owned())
    }

    /// A tag handle: `!`, `!!` or `!name!`. Where `directive` is false a
    /// `!` with a word and no closing `!` is a local tag's start, and gives
    /// the handle `!` with the word left for the suffix.
    fn scan_tag_handle(&mut self, directive: bool) -> Result<String, Refusal> {
        if self.byte(0) != b'!' {
            return Err(refusal(self.mark.at, "a tag handle's `!` expected"));
        }
        let start = self.mark.at;
        let mut k = 1;
        while is_word(self.byte(k)) {
            k += 1;
        }
        if self.byte(k) == b'!' {
            for _each in 0..=k {
                self.advance();
            }
        } else if directive && k > 1 {
            return Err(refusal(start, "a tag handle's closing `!` expected"));
        } else {
            self.advance();
        }
        Ok(String::from_utf8_lossy(&self.b[start..self.mark.at]).into_owned())
    }

    /// A tag's URI, its `%` escapes read; `head` is the start of the URI.
    fn scan_tag_uri(&mut self, directive: bool, head: &str) -> Result<String, Refusal> {
        let start = self.mark.at;
        let mut bytes: Vec<u8> = head.as_bytes().to_vec();
        loop {
            let c = self.byte(0);
            let uri = c.is_ascii_alphanumeric() || b"-;/?:@&=+$,_.!~*'()[]#%".contains(&c);
            // In a tag's suffix, `!` and the flow indicators end it.
            if !uri || self.at_end() || (!directive && (c == b'!' || is_flow_indicator(c))) {
                break;
            }
            if c == b'%' {
                let digits = match self.b.get(self.mark.at + 1..self.mark.at + 3) {
                    Some(d) => d,
                    None => return Err(refusal(self.mark.at, "a URI escape's two hex digits expected")),
                };
                let Some(value) = hex_value(digits) else {
                    return Err(refusal(self.mark.at, "a URI escape's two hex digits expected"));
                };
                bytes.push(value as u8);
                self.advance();
                self.advance();
                self.advance();
            } else {
                bytes.push(c);
                self.advance();
            }
        }
        if bytes.is_empty() {
            return Err(refusal(start, "a tag's URI expected"));
        }
        match String::from_utf8(bytes) {
            Ok(s) => Ok(s),
            Err(e) => Err(refusal(start, &format!("a tag's URI escapes that are not UTF-8 ({e})"))),
        }
    }

    fn fetch_document_indicator(&mut self, tok: Tok) -> Result<(), Refusal> {
        self.unroll_indent(-1)?;
        self.remove_simple_key()?;
        self.simple_key_allowed = false;
        let start = self.mark;
        self.advance();
        self.advance();
        self.advance();
        if tok == Tok::DocumentEnd {
            // Only a comment comes after `...` on its line.
            let mut k = 0;
            while is_blank(self.byte(k)) {
                k += 1;
            }
            let rest = self.mark.at + k;
            if rest < self.b.len() && !is_break(self.byte(k)) && !(k > 0 && self.byte(k) == b'#') {
                return Err(refusal(rest, "content after a document's end marker on its line"));
            }
        }
        self.push(tok, start)?;
        self.spaced = false;
        Ok(())
    }

    fn fetch_flow_collection_start(&mut self, mapping: bool) -> Result<(), Refusal> {
        self.save_simple_key()?;
        let at = self.mark.at;
        self.simple_keys.push(SimpleKey::default()).map_err(|why| spill_failure(at, &why))?;
        self.flows.push(u8::from(mapping)).map_err(|why| spill_failure(at, &why))?;
        self.simple_key_allowed = true;
        let start = self.mark;
        self.advance();
        self.spaced = false;
        self.push(if mapping { Tok::FlowMappingStart } else { Tok::FlowSequenceStart }, start)
    }

    fn fetch_flow_collection_end(&mut self, mapping: bool) -> Result<(), Refusal> {
        self.remove_simple_key()?;
        let at = self.mark.at;
        if self.flows.pop().map_err(|why| spill_failure(at, &why))?.is_some() {
            self.simple_keys.pop().map_err(|why| spill_failure(at, &why))?;
        }
        self.simple_key_allowed = false;
        let start = self.mark;
        self.advance();
        self.spaced = false;
        self.adjacent = true;
        self.push(if mapping { Tok::FlowMappingEnd } else { Tok::FlowSequenceEnd }, start)
    }

    fn fetch_flow_entry(&mut self) -> Result<(), Refusal> {
        self.remove_simple_key()?;
        self.simple_key_allowed = true;
        let start = self.mark;
        self.advance();
        self.spaced = false;
        self.push(Tok::FlowEntry, start)
    }

    fn fetch_block_entry(&mut self) -> Result<(), Refusal> {
        if self.flow_level() == 0 {
            if !self.simple_key_allowed {
                return Err(refusal(self.mark.at, "a sequence entry where none is allowed"));
            }
            let (col, mark, tab) = (self.mark.col, self.mark, self.tab);
            self.roll_indent(col, None, Tok::BlockSequenceStart, mark, tab)?;
        }
        self.remove_simple_key()?;
        self.simple_key_allowed = true;
        let start = self.mark;
        self.advance();
        self.spaced = false;
        self.push(Tok::BlockEntry, start)
    }

    fn fetch_key(&mut self) -> Result<(), Refusal> {
        if self.flow_level() == 0 {
            if !self.simple_key_allowed {
                return Err(refusal(self.mark.at, "a mapping key where none is allowed"));
            }
            let (col, mark, tab) = (self.mark.col, self.mark, self.tab);
            self.roll_indent(col, None, Tok::BlockMappingStart, mark, tab)?;
        }
        self.remove_simple_key()?;
        self.simple_key_allowed = self.flow_level() == 0;
        let start = self.mark;
        self.advance();
        self.spaced = false;
        self.push(Tok::Key, start)
    }

    fn fetch_value(&mut self) -> Result<(), Refusal> {
        let key = match self.simple_keys.last() {
            Some(&key) => key,
            None => return Err(refusal(self.mark.at, "a value's `:` before the stream's start")),
        };
        let level = self.simple_keys.len() - 1;
        if key.possible {
            // The key starts at its first token, whose start is the key's
            // mark, so a key and a block mapping go ahead of that token.
            let number = key.token_number as usize;
            self.put_before(number, KEY_BEFORE)?;
            self.roll_indent(key.col as usize, Some(number), Tok::BlockMappingStart, key.mark(), key.tab)?;
            self.forget_key(level)?;
            self.simple_key_allowed = false;
        } else {
            if self.flow_level() == 0 {
                if !self.simple_key_allowed {
                    return Err(refusal(self.mark.at, "a mapping value where none is allowed"));
                }
                let (col, mark, tab) = (self.mark.col, self.mark, self.tab);
                self.roll_indent(col, None, Tok::BlockMappingStart, mark, tab)?;
            }
            self.simple_key_allowed = self.flow_level() == 0;
        }
        let start = self.mark;
        self.advance();
        self.spaced = false;
        self.push(Tok::Value, start)
    }

    fn fetch_anchor(&mut self, alias: bool) -> Result<(), Refusal> {
        self.save_simple_key()?;
        self.simple_key_allowed = false;
        let start = self.mark;
        self.advance();
        let name_start = self.mark.at;
        while !self.blankz(0) && !is_flow_indicator(self.byte(0)) {
            self.skip_char()?;
        }
        if name_start == self.mark.at {
            return Err(refusal(start.at, if alias { "an alias with no name" } else { "an anchor with no name" }));
        }
        self.spaced = false;
        self.push(if alias { Tok::Alias } else { Tok::Anchor }, start)
    }

    fn fetch_tag(&mut self) -> Result<(), Refusal> {
        self.save_simple_key()?;
        self.simple_key_allowed = false;
        let start = self.mark;
        let form = if self.byte(1) == b'<' {
            self.advance();
            self.advance();
            self.scan_tag_uri(true, "")?;
            if self.byte(0) != b'>' {
                return Err(refusal(self.mark.at, "a verbatim tag's closing `>` expected"));
            }
            self.advance();
            TagForm::Verbatim
        } else {
            let handle = self.scan_tag_handle(false)?;
            // A local tag's handle is its `!`, and its suffix follows.
            let named = handle.len() > 1 && handle.ends_with('!');
            if !named && (self.blankz(0) || (self.flow_level() > 0 && is_flow_indicator(self.byte(0)))) {
                TagForm::NonSpecific
            } else {
                let suffix = self.mark.at;
                self.scan_tag_uri(false, "")?;
                TagForm::Handle { suffix }
            }
        };
        if !self.blankz(0) && !(self.flow_level() > 0 && is_flow_indicator(self.byte(0))) {
            return Err(refusal(self.mark.at, "whitespace after a tag expected"));
        }
        self.spaced = false;
        self.push(Tok::Tag(form), start)
    }

    /// What reading the scalar at hand again needs, `style` its style.
    fn scalar_start(&self, style: Style) -> ScalarStart {
        ScalarStart { style, at: self.mark.at, col: self.mark.col, indent: self.indent, flow: self.flow_level() > 0 }
    }

    fn fetch_block_scalar(&mut self, literal: bool) -> Result<(), Refusal> {
        self.remove_simple_key()?;
        self.simple_key_allowed = true;
        let start = self.mark;
        let from = self.scalar_start(if literal { Style::Literal } else { Style::Folded });
        let end = self.read_block(literal, &mut Unkept)?;
        self.spaced = true;
        self.queue(Token { tok: Tok::Scalar(from), start: start.at, end: end.at })
    }

    /// Reads the block scalar at hand, its header with it, and writes its
    /// text to `value`. `literal` says `|` opens it. Gives where it ends: at
    /// the last line break its text keeps, or else at its last content.
    fn read_block(&mut self, literal: bool, value: &mut impl ScalarSink) -> Result<Mark, Refusal> {
        self.advance();
        // The header: a chomping indicator and an indentation indicator, in
        // either order.
        let mut chomping = 0i8;
        let mut increment = 0usize;
        for _each in 0..2 {
            match self.byte(0) {
                b'+' if chomping == 0 => chomping = 1,
                b'-' if chomping == 0 => chomping = -1,
                b'0' => return Err(refusal(self.mark.at, "an indentation indicator of 0")),
                d @ b'1'..=b'9' if increment == 0 => increment = usize::from(d - b'0'),
                _ => break,
            }
            self.advance();
        }
        let header_spaced = is_blank(self.byte(0));
        self.skip_blanks();
        if self.byte(0) == b'#' {
            if !header_spaced {
                return Err(refusal(self.mark.at, "a comment with no whitespace before it"));
            }
            self.skip_comment()?;
        }
        if !is_break(self.byte(0)) && !self.at_end() {
            return Err(refusal(self.mark.at, "a line break after a block scalar's header expected"));
        }
        let mut end = self.mark;
        if is_break(self.byte(0)) {
            self.skip_break();
        }
        // The content's indentation is the parent's, -1 at a document's
        // level, and the indicator's, or the first content line's.
        let parent = self.indent;
        let floor = (parent + 1).max(0) as usize;
        let mut indent: Option<usize> = if increment > 0 { Some((parent + increment as isize).max(0) as usize) } else { None };
        // The line break after the last content line, and the breaks of the
        // empty lines after that.
        let mut leading_break: Option<(usize, usize)> = None;
        let mut trailing_breaks = Breaks::default();
        self.block_scalar_breaks(&mut indent, floor, &mut trailing_breaks)?;
        let indent = match indent {
            Some(i) => i,
            None => floor,
        };
        let mut leading_blank = false;
        while self.mark.col == indent && !self.at_end() && !self.at_document_marker() {
            let trailing_blank = is_blank(self.byte(0));
            match leading_break.take() {
                Some(span) if !literal && !leading_blank && !trailing_blank => {
                    if trailing_breaks.is_empty() {
                        value.push(' ', span);
                    }
                }
                Some(span) => value.push('\n', span),
                None => {}
            }
            trailing_breaks.write(self.b, value);
            trailing_breaks = Breaks::default();
            leading_blank = is_blank(self.byte(0));
            loop {
                self.take_ascii(value, |_| true);
                if is_break(self.byte(0)) || self.at_end() {
                    break;
                }
                self.take_char(value)?;
            }
            end = self.mark;
            if self.at_end() {
                // The stream's last line, read as if a line break closed it.
                leading_break = Some((self.mark.at, self.mark.at));
                break;
            }
            leading_break = Some(self.skip_break());
            let mut known = Some(indent);
            self.block_scalar_breaks(&mut known, floor, &mut trailing_breaks)?;
        }
        // The scalar's bytes run to the last line break its text keeps.
        let mut last = None;
        if chomping != -1
            && let Some(span) = leading_break
        {
            value.push('\n', span);
            last = Some(span.1);
        }
        if chomping == 1
            && let Some((_, to)) = trailing_breaks.span
        {
            trailing_breaks.write(self.b, value);
            last = Some(to);
        }
        if let Some(last) = last
            && last > end.at
        {
            end.at = last;
        }
        Ok(end)
    }

    /// The empty lines before a block scalar's next content line, pushed
    /// onto `breaks`; where `indent` is not yet known, the first content
    /// line's indentation gives it, and no empty line before that line may
    /// carry more spaces than it. A tab where the indentation's spaces are
    /// expected is refused.
    fn block_scalar_breaks(&mut self, indent: &mut Option<usize>, floor: usize, breaks: &mut Breaks) -> Result<(), Refusal> {
        let from = self.mark.at;
        let mut max_indent = 0usize;
        loop {
            let line_start = self.mark.col == 0;
            let limit = match *indent {
                Some(i) => i,
                None => usize::MAX,
            };
            while self.byte(0) == b' ' && self.mark.col < limit {
                self.advance();
            }
            max_indent = max_indent.max(self.mark.col);
            let needed = match *indent {
                Some(i) => i,
                None => floor,
            };
            if self.byte(0) == b'\t' && self.mark.col < needed {
                return Err(refusal(self.mark.at, "a tab where a block scalar's indentation is expected"));
            }
            if !is_break(self.byte(0)) {
                if self.at_end() && line_start && self.mark.col > 0 {
                    // The stream's last line, spaces only, read as if a line
                    // break closed it.
                    breaks.close_at_end(self.mark.at);
                }
                break;
            }
            breaks.push(self.skip_break());
        }
        if indent.is_none() {
            let content = !self.at_end() && !self.at_document_marker();
            if content {
                // The line at hand starts before its spaces, `col` bytes back.
                if let Some(at) = self.first_empty_past(from, self.mark.at - self.mark.col, self.mark.col) {
                    return Err(refusal(at, "an empty line before a block scalar's content with more spaces than its first line"));
                }
                *indent = Some(self.mark.col.max(floor));
            } else {
                *indent = Some(max_indent.max(floor));
            }
        }
        Ok(())
    }

    /// The line break of the first empty line from `from` to `to`, both
    /// lines' starts, whose spaces run past `col`.
    fn first_empty_past(&self, from: usize, to: usize, col: usize) -> Option<usize> {
        let mut at = from;
        while at < to {
            let spaces = self.b[at..to].iter().take_while(|&&c| c == b' ').count();
            let line_break = at + spaces;
            if spaces > col {
                return Some(line_break);
            }
            at = line_break + if self.b[line_break..].starts_with(b"\r\n") { 2 } else { 1 };
        }
        None
    }

    fn fetch_flow_scalar(&mut self, single: bool) -> Result<(), Refusal> {
        self.save_simple_key()?;
        self.simple_key_allowed = false;
        let start = self.mark;
        let from = self.scalar_start(if single { Style::Single } else { Style::Double });
        let end = self.read_quoted(single, &mut Unkept)?;
        self.spaced = false;
        self.adjacent = true;
        self.queue(Token { tok: Tok::Scalar(from), start: start.at, end: end.at })
    }

    /// Reads the quoted scalar at hand, its quotes with it, and writes its
    /// text to `value`. `single` says a single quote opens it. Gives where
    /// it ends.
    fn read_quoted(&mut self, single: bool, value: &mut impl ScalarSink) -> Result<Mark, Refusal> {
        let start = self.mark.at;
        let quote = if single { b'\'' } else { b'"' };
        self.advance();
        // The line break after the last content, the breaks of the empty
        // lines after that, and the blanks after the last content on its
        // line.
        let mut leading_break: Option<(usize, usize)> = None;
        let mut trailing_breaks = Breaks::default();
        let mut whitespaces: Option<(usize, usize)> = None;
        loop {
            if self.at_document_marker() {
                return Err(refusal(self.mark.at, "a document marker inside a quoted scalar"));
            }
            if self.at_end() {
                return Err(refusal(start, "a quoted scalar still open at the input's end, opened"));
            }
            let mut leading_blanks = false;
            while !self.blankz(0) {
                let c = self.byte(0);
                if single && c == b'\'' && self.byte(1) == b'\'' {
                    value.push('\'', (self.mark.at, self.mark.at + 2));
                    self.advance();
                    self.advance();
                } else if c == quote {
                    break;
                } else if !single && c == b'\\' && is_break(self.byte(1)) {
                    self.advance();
                    self.skip_break();
                    self.quoted_line_indent()?;
                    leading_blanks = true;
                    break;
                } else if !single && c == b'\\' {
                    self.escape(value)?;
                } else {
                    self.take_char(value)?;
                }
            }
            if self.byte(0) == quote {
                break;
            }
            while is_blank(self.byte(0)) || is_break(self.byte(0)) {
                if is_blank(self.byte(0)) {
                    if !leading_blanks {
                        let at = self.mark.at;
                        whitespaces = extended(whitespaces, (at, at + 1));
                    }
                    self.advance();
                } else {
                    let span = self.skip_break();
                    if leading_blanks {
                        trailing_breaks.push(span);
                    } else {
                        whitespaces = None;
                        leading_break = Some(span);
                        leading_blanks = true;
                    }
                    self.quoted_line_indent()?;
                }
            }
            if leading_blanks {
                write_fold(self.b, leading_break.take(), &trailing_breaks, value);
                trailing_breaks = Breaks::default();
            } else {
                write_blanks(self.b, whitespaces.take(), value);
            }
        }
        self.advance();
        Ok(self.mark)
    }

    /// Refuses a quoted scalar's line, just begun, that carries more than
    /// spaces but is indented no further than the block the scalar is in.
    fn quoted_line_indent(&self) -> Result<(), Refusal> {
        if self.indent < 0 {
            return Ok(());
        }
        let first = self.mark.at + self.lead.spaces;
        let empty = first >= self.b.len() || is_break(self.b[first]);
        if !empty && (self.lead.spaces as isize) <= self.indent {
            return Err(refusal(first, "a quoted scalar's line indented no further than its block"));
        }
        Ok(())
    }

    /// The escape at hand in a double-quoted scalar, pushed as the character
    /// it makes with the escape's bytes.
    fn escape(&mut self, value: &mut impl ScalarSink) -> Result<(), Refusal> {
        let start = self.mark.at;
        let simple = match self.byte(1) {
            b'0' => Some('\0'),
            b'a' => Some('\u{07}'),
            b'b' => Some('\u{08}'),
            b't' | b'\t' => Some('\t'),
            b'n' => Some('\n'),
            b'v' => Some('\u{0B}'),
            b'f' => Some('\u{0C}'),
            b'r' => Some('\r'),
            b'e' => Some('\u{1B}'),
            b' ' => Some(' '),
            b'"' => Some('"'),
            b'/' => Some('/'),
            b'\\' => Some('\\'),
            b'N' => Some('\u{85}'),
            b'_' => Some('\u{A0}'),
            b'L' => Some('\u{2028}'),
            b'P' => Some('\u{2029}'),
            _ => None,
        };
        if let Some(c) = simple {
            self.advance();
            self.advance();
            value.push(c, (start, self.mark.at));
            return Ok(());
        }
        let digits = match self.byte(1) {
            b'x' => 2,
            b'u' => 4,
            b'U' => 8,
            other => return Err(refusal(start, &format!("the escape \\{}, which YAML does not define", shown(other)))),
        };
        let code = match self.b.get(start + 2..start + 2 + digits).and_then(hex_value) {
            Some(code) => code,
            None => return Err(refusal(start, "an escape's hex digits expected")),
        };
        let Some(c) = char::from_u32(code) else {
            return Err(refusal(start, &format!("the escape of U+{code:04X}, which is not a character")));
        };
        for _each in 0..digits + 2 {
            self.advance();
        }
        value.push(c, (start, self.mark.at));
        Ok(())
    }

    fn fetch_plain_scalar(&mut self) -> Result<(), Refusal> {
        self.save_simple_key()?;
        self.simple_key_allowed = false;
        let start = self.mark;
        let from = self.scalar_start(Style::Plain);
        let (end, leading_blanks) = self.read_plain(&mut Unkept)?;
        if leading_blanks {
            self.simple_key_allowed = true;
        }
        self.spaced = true;
        self.queue(Token { tok: Tok::Scalar(from), start: start.at, end: end.at })
    }

    /// Reads the plain scalar at hand, writing its text to `value`. Gives
    /// where the scalar ends, and whether a line break came after its last
    /// content.
    fn read_plain(&mut self, value: &mut impl ScalarSink) -> Result<(Mark, bool), Refusal> {
        let mut end = self.mark;
        // The line break after the last content, the breaks of the empty
        // lines after that, and the blanks after the last content on its
        // line.
        let mut leading_break: Option<(usize, usize)> = None;
        let mut trailing_breaks = Breaks::default();
        let mut whitespaces: Option<(usize, usize)> = None;
        let mut leading_blanks = false;
        // Whether a line the scalar has run over has a tab before the
        // scalar's indentation is reached.
        let mut tab_in_indent = false;
        let indent = self.indent + 1;
        let flow = self.flow_level() > 0;
        loop {
            if self.at_document_marker() || self.byte(0) == b'#' {
                break;
            }
            while !self.blankz(0) {
                let c = self.byte(0);
                if c == b':' && (self.blankz(1) || (flow && is_flow_indicator(self.byte(1)))) {
                    break;
                }
                if flow && is_flow_indicator(c) {
                    break;
                }
                if leading_blanks {
                    // The scalar runs on to this line.
                    if tab_in_indent {
                        return Err(refusal(self.mark.at, "a tab in the indentation of a plain scalar's line"));
                    }
                    if flow && self.indent >= 0 && (self.lead.spaces as isize) <= self.indent {
                        return Err(refusal(self.mark.at, "a flow collection's line indented no further than its block"));
                    }
                    write_fold(self.b, leading_break.take(), &trailing_breaks, value);
                    trailing_breaks = Breaks::default();
                    leading_blanks = false;
                } else {
                    write_blanks(self.b, whitespaces.take(), value);
                }
                self.take_char(value)?;
                // The ASCII bytes after it that end no part of the scalar:
                // no blank, no `:`, and in a flow collection no flow
                // indicator.
                self.take_ascii(value, |c| c != b' ' && c != b':' && !(flow && is_flow_indicator(c)));
                end = self.mark;
            }
            if !(is_blank(self.byte(0)) || is_break(self.byte(0))) {
                break;
            }
            while is_blank(self.byte(0)) || is_break(self.byte(0)) {
                if is_blank(self.byte(0)) {
                    if !leading_blanks {
                        let at = self.mark.at;
                        whitespaces = extended(whitespaces, (at, at + 1));
                    }
                    self.advance();
                } else {
                    let span = self.skip_break();
                    if self.lead.tab && (self.lead.spaces as isize) < indent {
                        tab_in_indent = true;
                    }
                    if leading_blanks {
                        trailing_breaks.push(span);
                    } else {
                        whitespaces = None;
                        leading_break = Some(span);
                        leading_blanks = true;
                    }
                }
            }
            if !flow && (self.mark.col as isize) < indent {
                break;
            }
        }
        Ok((end, leading_blanks))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    StreamStart,
    ImplicitDocumentStart,
    DocumentStart,
    DocumentContent,
    DocumentEnd,
    BlockNode,
    BlockSequenceFirstEntry,
    BlockSequenceEntry,
    IndentlessSequenceEntry,
    BlockMappingFirstKey,
    BlockMappingKey,
    BlockMappingValue,
    FlowSequenceFirstEntry,
    FlowSequenceEntry,
    FlowSequenceEntryMappingKey,
    FlowSequenceEntryMappingValue,
    FlowSequenceEntryMappingEnd,
    FlowMappingFirstKey,
    FlowMappingKey,
    FlowMappingValue,
    FlowMappingEmptyValue,
    End,
}

impl State {
    /// Every state at the index of its code, `state as u8`, the code the
    /// parser's spilled stack of states keeps.
    const ALL: [State; 22] = [
        State::StreamStart,
        State::ImplicitDocumentStart,
        State::DocumentStart,
        State::DocumentContent,
        State::DocumentEnd,
        State::BlockNode,
        State::BlockSequenceFirstEntry,
        State::BlockSequenceEntry,
        State::IndentlessSequenceEntry,
        State::BlockMappingFirstKey,
        State::BlockMappingKey,
        State::BlockMappingValue,
        State::FlowSequenceFirstEntry,
        State::FlowSequenceEntry,
        State::FlowSequenceEntryMappingKey,
        State::FlowSequenceEntryMappingValue,
        State::FlowSequenceEntryMappingEnd,
        State::FlowMappingFirstKey,
        State::FlowMappingKey,
        State::FlowMappingValue,
        State::FlowMappingEmptyValue,
        State::End,
    ];
}

/// Whether `tok` is a directive's.
fn is_directive(tok: &Tok) -> bool {
    matches!(tok, Tok::VersionDirective | Tok::TagDirective { .. } | Tok::ReservedDirective)
}

/// A TAG directive as a record, so a document's handles can be sorted and
/// kept past memory: the hash of its handle's text, the directive's first
/// byte, the bytes of its handle, and the bytes of its prefix.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HandleRecord {
    pub(crate) hash: u64,
    pub(crate) at: u64,
    pub(crate) handle: u64,
    pub(crate) handle_end: u64,
    pub(crate) prefix: u64,
    pub(crate) prefix_end: u64,
}

struct Parser<'a> {
    scanner: Scanner<'a>,
    state: State,
    /// The states to return to, innermost last, each as its code.
    states: Stack<u8>,
    /// The tag handles the document's directives declare, sorted by the hash
    /// of their text and then by where they are.
    handles: Store<HandleRecord>,
    /// Whether the last document ended with `...`, after which a directive
    /// or a bare document may come.
    ended_explicitly: bool,
    /// Whether a document has been read.
    any_document: bool,
    /// The bytes of every directive and document marker, in order.
    markers: Spans,
    /// Where the parser's structures go, and how many records make a block.
    place: Placement,
    block: usize,
    hasher: FxFinalBuild,
}

impl<'a> Parser<'a> {
    /// A parser of `b` whose structures go where `place` says, `block`
    /// records at a time.
    fn new(b: &'a [u8], place: &Placement, block: usize) -> Self {
        Parser {
            scanner: Scanner::new(b, place, block),
            state: State::StreamStart,
            states: Stack::with_block(place, block),
            handles: Store::from(Vec::new()),
            ended_explicitly: false,
            any_document: false,
            markers: Spans::Counting(0),
            place: place.clone(),
            block,
            hasher: FxFinalBuild::default(),
        }
    }

    /// The next token, a directive or a document marker, taken with its
    /// bytes recorded.
    fn take_marker(&mut self) -> Result<Token, Refusal> {
        let t = self.scanner.next()?;
        self.markers.push(t.start, t.end);
        Ok(t)
    }

    /// The state to which the one being left returns; the end past the
    /// stream's.
    fn pop_state(&mut self) -> Result<State, Refusal> {
        let at = self.scanner.mark.at;
        Ok(match self.states.pop().map_err(|why| spill_failure(at, &why))? {
            Some(code) => State::ALL[usize::from(code)],
            None => State::End,
        })
    }

    /// Keeps `state` to return to.
    fn push_state(&mut self, state: State) -> Result<(), Refusal> {
        let at = self.scanner.mark.at;
        self.states.push(state as u8).map_err(|why| spill_failure(at, &why))
    }

    fn peek(&mut self) -> Result<Token, Refusal> {
        self.scanner.peek()
    }

    fn event(kind: EventKind<Option<ScalarStart>>, start: usize, end: usize) -> Parsed {
        Event { kind, start, end }
    }

    fn empty_scalar(at: usize) -> Parsed {
        Event { kind: EventKind::Scalar { style: Style::Plain, anchor: None, tag: None, value: None }, start: at, end: at }
    }

    fn next_event(&mut self) -> Result<Option<Parsed>, Refusal> {
        let event = match self.state {
            State::End => return Ok(None),
            State::StreamStart => {
                let t = self.scanner.next()?;
                if t.tok != Tok::StreamStart {
                    return Err(refusal(t.start, "the stream's start expected"));
                }
                self.state = State::ImplicitDocumentStart;
                Self::event(EventKind::StreamStart, t.start, t.end)
            }
            State::ImplicitDocumentStart => self.document_start(true)?,
            State::DocumentStart => self.document_start(false)?,
            State::DocumentContent => {
                let t = self.peek()?;
                if is_directive(&t.tok) || matches!(t.tok, Tok::DocumentStart | Tok::DocumentEnd | Tok::StreamEnd) {
                    self.state = self.pop_state()?;
                    Self::empty_scalar(t.start)
                } else {
                    self.node(true, false)?
                }
            }
            State::DocumentEnd => {
                let t = self.peek()?;
                let explicit = t.tok == Tok::DocumentEnd;
                let mut end = t.start;
                if explicit {
                    end = self.take_marker()?.end;
                }
                self.handles = Store::from(Vec::new());
                self.ended_explicitly = explicit;
                self.state = State::DocumentStart;
                Self::event(EventKind::DocumentEnd { explicit }, t.start, end)
            }
            State::BlockNode => self.node(true, false)?,
            State::BlockSequenceFirstEntry => {
                self.scanner.next()?;
                self.block_sequence_entry()?
            }
            State::BlockSequenceEntry => self.block_sequence_entry()?,
            State::IndentlessSequenceEntry => self.indentless_sequence_entry()?,
            State::BlockMappingFirstKey => {
                self.scanner.next()?;
                self.block_mapping_key()?
            }
            State::BlockMappingKey => self.block_mapping_key()?,
            State::BlockMappingValue => self.block_mapping_value()?,
            State::FlowSequenceFirstEntry => {
                self.scanner.next()?;
                self.flow_sequence_entry(true)?
            }
            State::FlowSequenceEntry => self.flow_sequence_entry(false)?,
            State::FlowSequenceEntryMappingKey => self.flow_sequence_entry_mapping_key()?,
            State::FlowSequenceEntryMappingValue => self.flow_sequence_entry_mapping_value()?,
            State::FlowSequenceEntryMappingEnd => {
                self.state = State::FlowSequenceEntry;
                let t = self.peek()?;
                Self::event(EventKind::MappingEnd, t.start, t.start)
            }
            State::FlowMappingFirstKey => {
                self.scanner.next()?;
                self.flow_mapping_key(true)?
            }
            State::FlowMappingKey => self.flow_mapping_key(false)?,
            State::FlowMappingValue => self.flow_mapping_value(false)?,
            State::FlowMappingEmptyValue => self.flow_mapping_value(true)?,
        };
        Ok(Some(event))
    }

    fn document_start(&mut self, implicit: bool) -> Result<Parsed, Refusal> {
        // A `...` with no document before it ends none.
        while self.peek()?.tok == Tok::DocumentEnd {
            self.take_marker()?;
            self.ended_explicitly = true;
        }
        let t = self.peek()?;
        let bare_allowed = implicit || self.ended_explicitly;
        if bare_allowed && !is_directive(&t.tok) && !matches!(t.tok, Tok::DocumentStart | Tok::StreamEnd) {
            self.handles = Store::from(Vec::new());
            self.push_state(State::DocumentEnd)?;
            self.state = State::BlockNode;
            self.any_document = true;
            self.ended_explicitly = false;
            return Ok(Self::event(EventKind::DocumentStart { explicit: false }, t.start, t.start));
        }
        if t.tok == Tok::StreamEnd {
            let t = self.scanner.next()?;
            self.state = State::End;
            return Ok(Self::event(EventKind::StreamEnd, t.start, t.end));
        }
        if is_directive(&t.tok) && self.any_document && !self.ended_explicitly {
            return Err(refusal(t.start, "a directive after a document that `...` does not end"));
        }
        self.directives()?;
        let d = self.take_marker()?;
        if d.tok != Tok::DocumentStart {
            return Err(refusal(d.start, "a document's start, `---`, expected"));
        }
        self.push_state(State::DocumentEnd)?;
        self.state = State::DocumentContent;
        self.any_document = true;
        self.ended_explicitly = false;
        Ok(Self::event(EventKind::DocumentStart { explicit: true }, t.start, d.end))
    }

    /// Reads the document's directives. Its TAG directives are kept on a
    /// stack as they are read, then sorted by the hash of their handle and by
    /// where they are. A handle declared again is refused before any refusal
    /// that a later directive meets, since a reading in order finds it first.
    fn directives(&mut self) -> Result<(), Refusal> {
        self.handles = Store::from(Vec::new());
        let mut tags: Stack<HandleRecord> = Stack::with_block(&self.place, self.block);
        let read = self.read_directives(&mut tags);
        if let Err(failed) = &read
            && failed.spilled.is_some()
        {
            return read;
        }
        self.handles = self.sorted_handles(&tags)?;
        read
    }

    /// Reads the directives at hand, each TAG directive onto `tags`, up to
    /// the first token that is not a directive.
    fn read_directives(&mut self, tags: &mut Stack<HandleRecord>) -> Result<(), Refusal> {
        let mut version = false;
        loop {
            let t = self.peek()?;
            match t.tok {
                Tok::VersionDirective => {
                    if version {
                        return Err(refusal(t.start, "a second YAML directive"));
                    }
                    version = true;
                }
                Tok::TagDirective { handle, prefix } => {
                    let hash = self.hasher.hash_one(text_at(self.scanner.b, handle.0, handle.1));
                    let record = HandleRecord { hash, at: t.start as u64, handle: handle.0 as u64, handle_end: handle.1 as u64, prefix: prefix as u64, prefix_end: t.end as u64 };
                    tags.push(record).map_err(|why| spill_failure(t.start, &why))?;
                }
                Tok::ReservedDirective => {}
                _ => return Ok(()),
            }
            self.take_marker()?;
        }
    }

    /// The TAG directives in `tags`, sorted by the hash of their handle
    /// and then by where they are. Where a handle is declared twice, the
    /// earliest directive that declares a handle again is refused.
    fn sorted_handles(&self, tags: &Stack<HandleRecord>) -> Result<Store<HandleRecord>, Refusal> {
        let b = self.scanner.b;
        let at = self.scanner.mark.at;
        let count = tags.len();
        let records = (0..count).step_by(BLOCK).flat_map(|from| match tags.range(from, BLOCK.min(count - from)) {
            Ok(chunk) => chunk.into_iter().map(Ok).collect::<Vec<_>>(),
            Err(why) => vec![Err(why)],
        });
        let handles = sorted(count, records, &self.place, |h| (h.hash, h.at)).map_err(|why| spill_failure(at, &why))?;
        let text = |h: &HandleRecord| text_at(b, h.handle as usize, h.handle_end as usize);
        // Among the directives of one hash, in the order in which they come, the
        // first whose handle an earlier one declares; the earliest of those.
        let mut repeat: Option<usize> = None;
        let mut texts: Vec<&str> = Vec::new();
        for (k, h) in handles.iter().enumerate() {
            if k == 0 || handles[k - 1].hash != h.hash {
                texts.clear();
            }
            let handle = text(h);
            if texts.contains(&handle) {
                if repeat.is_none_or(|r| h.at < handles[r].at) {
                    repeat = Some(k);
                }
            } else {
                texts.push(handle);
            }
        }
        if let Some(r) = repeat {
            return Err(refusal(handles[r].at as usize, &format!("a second TAG directive for {}", text(&handles[r]))));
        }
        Ok(handles)
    }

    /// The prefix the document's directives give `handle`, found by its
    /// hash among the sorted handles.
    fn prefix_of(&self, handle: &str) -> Option<Cow<'a, str>> {
        let b = self.scanner.b;
        let hash = self.hasher.hash_one(handle);
        let first = self.handles.partition_point(|h| h.hash < hash);
        let found = self.handles[first..].iter().take_while(|h| h.hash == hash).find(|h| text_at(b, h.handle as usize, h.handle_end as usize) == handle)?;
        Some(uri_text(&b[found.prefix as usize..found.prefix_end as usize]))
    }

    /// The tag `form` spells over the bytes `start..end`, as the document's
    /// directives resolve it.
    fn resolve(&self, form: TagForm, start: usize, end: usize) -> Result<String, Refusal> {
        let b = self.scanner.b;
        let (handle, suffix) = match form {
            TagForm::Verbatim => ("", uri_text(&b[start + 2..end - 1])),
            TagForm::NonSpecific => ("", Cow::Borrowed("!")),
            TagForm::Handle { suffix } => (text_at(b, start, suffix), uri_text(&b[suffix..end])),
        };
        if handle.is_empty() {
            return Ok(suffix.into_owned());
        }
        if let Some(prefix) = self.prefix_of(handle) {
            return Ok(format!("{prefix}{suffix}"));
        }
        match handle {
            "!" => Ok(format!("!{suffix}")),
            "!!" => Ok(format!("tag:yaml.org,2002:{suffix}")),
            other => Err(refusal(start, &format!("the tag handle {other}, which no TAG directive declares"))),
        }
    }

    fn node(&mut self, block: bool, indentless: bool) -> Result<Parsed, Refusal> {
        let first = self.peek()?;
        if first.tok == Tok::Alias {
            self.scanner.next()?;
            self.state = self.pop_state()?;
            let name = name_at(self.scanner.b, first.start + 1, first.end);
            return Ok(Self::event(EventKind::Alias { name }, first.start, first.end));
        }
        // Where the properties end, the position of a node they leave empty.
        let mut end = first.start;
        let mut anchor: Option<Name> = None;
        let mut tag: Option<Tag> = None;
        for _each in 0..2 {
            let t = self.peek()?;
            match t.tok {
                Tok::Anchor if anchor.is_none() => {
                    anchor = Some(name_at(self.scanner.b, t.start + 1, t.end));
                }
                Tok::Tag(form) if tag.is_none() => {
                    let resolved = self.resolve(form, t.start, t.end)?;
                    tag = Some(Tag { start: t.start, end: t.end, resolved });
                }
                _ => break,
            }
            end = t.end;
            self.scanner.next()?;
        }
        // A node's event spans its content, its properties having their own
        // bytes; a block collection's end is its last node's.
        let t = self.peek()?;
        if indentless && t.tok == Tok::BlockEntry {
            self.state = State::IndentlessSequenceEntry;
            return Ok(Self::event(EventKind::SequenceStart { flow: false, anchor, tag }, t.start, t.start));
        }
        match t.tok {
            Tok::Scalar(from) => {
                self.scanner.next()?;
                self.state = self.pop_state()?;
                Ok(Self::event(EventKind::Scalar { style: from.style, anchor, tag, value: Some(from) }, t.start, t.end))
            }
            Tok::FlowSequenceStart => {
                self.state = State::FlowSequenceFirstEntry;
                Ok(Self::event(EventKind::SequenceStart { flow: true, anchor, tag }, t.start, t.end))
            }
            Tok::FlowMappingStart => {
                self.state = State::FlowMappingFirstKey;
                Ok(Self::event(EventKind::MappingStart { flow: true, anchor, tag }, t.start, t.end))
            }
            Tok::BlockSequenceStart if block => {
                self.state = State::BlockSequenceFirstEntry;
                Ok(Self::event(EventKind::SequenceStart { flow: false, anchor, tag }, t.start, t.start))
            }
            Tok::BlockMappingStart if block => {
                self.state = State::BlockMappingFirstKey;
                Ok(Self::event(EventKind::MappingStart { flow: false, anchor, tag }, t.start, t.start))
            }
            _ if anchor.is_some() || tag.is_some() => {
                self.state = self.pop_state()?;
                Ok(Self::event(EventKind::Scalar { style: Style::Plain, anchor, tag, value: None }, end, end))
            }
            _ => Err(refusal(t.start, "a node's content expected")),
        }
    }

    fn block_sequence_entry(&mut self) -> Result<Parsed, Refusal> {
        let t = self.peek()?;
        match t.tok {
            Tok::BlockEntry => {
                self.scanner.next()?;
                if matches!(self.peek()?.tok, Tok::BlockEntry | Tok::BlockEnd) {
                    self.state = State::BlockSequenceEntry;
                    return Ok(Self::empty_scalar(t.end));
                }
                self.push_state(State::BlockSequenceEntry)?;
                self.node(true, false)
            }
            Tok::BlockEnd => {
                self.scanner.next()?;
                self.state = self.pop_state()?;
                Ok(Self::event(EventKind::SequenceEnd, t.start, t.end))
            }
            _ => Err(refusal(t.start, "a sequence entry's `-` expected")),
        }
    }

    fn indentless_sequence_entry(&mut self) -> Result<Parsed, Refusal> {
        let t = self.peek()?;
        if t.tok == Tok::BlockEntry {
            self.scanner.next()?;
            if matches!(self.peek()?.tok, Tok::BlockEntry | Tok::Key | Tok::Value | Tok::BlockEnd) {
                self.state = State::IndentlessSequenceEntry;
                return Ok(Self::empty_scalar(t.end));
            }
            self.push_state(State::IndentlessSequenceEntry)?;
            return self.node(true, false);
        }
        self.state = self.pop_state()?;
        Ok(Self::event(EventKind::SequenceEnd, t.start, t.start))
    }

    fn block_mapping_key(&mut self) -> Result<Parsed, Refusal> {
        let t = self.peek()?;
        match t.tok {
            Tok::Key => {
                self.scanner.next()?;
                if matches!(self.peek()?.tok, Tok::Key | Tok::Value | Tok::BlockEnd) {
                    self.state = State::BlockMappingValue;
                    return Ok(Self::empty_scalar(t.end));
                }
                self.push_state(State::BlockMappingValue)?;
                self.node(true, true)
            }
            Tok::BlockEnd => {
                self.scanner.next()?;
                self.state = self.pop_state()?;
                Ok(Self::event(EventKind::MappingEnd, t.start, t.end))
            }
            // A value with no key before it has an empty key.
            Tok::Value => {
                self.state = State::BlockMappingValue;
                Ok(Self::empty_scalar(t.start))
            }
            _ => Err(refusal(t.start, "a mapping's key expected")),
        }
    }

    fn block_mapping_value(&mut self) -> Result<Parsed, Refusal> {
        let t = self.peek()?;
        if t.tok == Tok::Value {
            self.scanner.next()?;
            if matches!(self.peek()?.tok, Tok::Key | Tok::Value | Tok::BlockEnd) {
                self.state = State::BlockMappingKey;
                return Ok(Self::empty_scalar(t.end));
            }
            self.push_state(State::BlockMappingKey)?;
            return self.node(true, true);
        }
        self.state = State::BlockMappingKey;
        Ok(Self::empty_scalar(t.start))
    }

    fn flow_sequence_entry(&mut self, first: bool) -> Result<Parsed, Refusal> {
        let mut t = self.peek()?;
        if t.tok != Tok::FlowSequenceEnd {
            if !first {
                if t.tok != Tok::FlowEntry {
                    return Err(refusal(t.start, "a `,` or a `]` expected"));
                }
                self.scanner.next()?;
                t = self.peek()?;
            }
            if t.tok == Tok::Key {
                self.state = State::FlowSequenceEntryMappingKey;
                self.scanner.next()?;
                return Ok(Self::event(EventKind::MappingStart { flow: true, anchor: None, tag: None }, t.start, t.end));
            }
            // A pair whose key is empty.
            if t.tok == Tok::Value {
                self.state = State::FlowSequenceEntryMappingKey;
                return Ok(Self::event(EventKind::MappingStart { flow: true, anchor: None, tag: None }, t.start, t.start));
            }
            if t.tok != Tok::FlowSequenceEnd {
                self.push_state(State::FlowSequenceEntry)?;
                return self.node(false, false);
            }
        }
        self.scanner.next()?;
        self.state = self.pop_state()?;
        Ok(Self::event(EventKind::SequenceEnd, t.start, t.end))
    }

    fn flow_sequence_entry_mapping_key(&mut self) -> Result<Parsed, Refusal> {
        let t = self.peek()?;
        if !matches!(t.tok, Tok::Value | Tok::FlowEntry | Tok::FlowSequenceEnd) {
            self.push_state(State::FlowSequenceEntryMappingValue)?;
            return self.node(false, false);
        }
        self.state = State::FlowSequenceEntryMappingValue;
        Ok(Self::empty_scalar(t.start))
    }

    fn flow_sequence_entry_mapping_value(&mut self) -> Result<Parsed, Refusal> {
        let t = self.peek()?;
        if t.tok == Tok::Value {
            self.scanner.next()?;
            let next = self.peek()?;
            if !matches!(next.tok, Tok::FlowEntry | Tok::FlowSequenceEnd) {
                self.push_state(State::FlowSequenceEntryMappingEnd)?;
                return self.node(false, false);
            }
            self.state = State::FlowSequenceEntryMappingEnd;
            return Ok(Self::empty_scalar(next.start));
        }
        self.state = State::FlowSequenceEntryMappingEnd;
        Ok(Self::empty_scalar(t.start))
    }

    fn flow_mapping_key(&mut self, first: bool) -> Result<Parsed, Refusal> {
        let mut t = self.peek()?;
        if t.tok != Tok::FlowMappingEnd {
            if !first {
                if t.tok != Tok::FlowEntry {
                    return Err(refusal(t.start, "a `,` or a `}` expected"));
                }
                self.scanner.next()?;
                t = self.peek()?;
            }
            if t.tok == Tok::Key {
                self.scanner.next()?;
                let next = self.peek()?;
                if !matches!(next.tok, Tok::Value | Tok::FlowEntry | Tok::FlowMappingEnd) {
                    self.push_state(State::FlowMappingValue)?;
                    return self.node(false, false);
                }
                self.state = State::FlowMappingValue;
                return Ok(Self::empty_scalar(next.start));
            }
            // An entry whose key is empty.
            if t.tok == Tok::Value {
                self.state = State::FlowMappingValue;
                return Ok(Self::empty_scalar(t.start));
            }
            if t.tok != Tok::FlowMappingEnd {
                self.push_state(State::FlowMappingEmptyValue)?;
                return self.node(false, false);
            }
        }
        self.scanner.next()?;
        self.state = self.pop_state()?;
        Ok(Self::event(EventKind::MappingEnd, t.start, t.end))
    }

    fn flow_mapping_value(&mut self, empty: bool) -> Result<Parsed, Refusal> {
        let t = self.peek()?;
        if empty {
            self.state = State::FlowMappingKey;
            return Ok(Self::empty_scalar(t.start));
        }
        if t.tok == Tok::Value {
            self.scanner.next()?;
            let next = self.peek()?;
            if !matches!(next.tok, Tok::FlowEntry | Tok::FlowMappingEnd) {
                self.push_state(State::FlowMappingKey)?;
                return self.node(false, false);
            }
            self.state = State::FlowMappingKey;
            return Ok(Self::empty_scalar(next.start));
        }
        self.state = State::FlowMappingKey;
        Ok(Self::empty_scalar(t.start))
    }
}

/// Refuses bytes that are not UTF-8, or that contain a NUL, which no YAML
/// text contains.
fn check_text(b: &[u8]) -> Result<(), Refusal> {
    if let Err(e) = crate::utf8_simd::from_utf8(b) {
        return Err(refusal(e.valid_up_to(), "bytes that are not UTF-8"));
    }
    if let Some(at) = b.iter().position(|&c| c == 0) {
        return Err(refusal(at, "U+0000, a character YAML does not admit"));
    }
    Ok(())
}

/// The events of the YAML stream `b`, UTF-8 text, as the YAML test suite
/// names them, each scalar's text read again from its bytes; [`parse`] gives
/// its comments too.
///
/// # Errors
///
/// Bytes that are not UTF-8, or text YAML 1.2.2 refuses, with the byte where
/// it breaks, as [`ReadError::Invalid`]; a spill file the system would not
/// make, write or read, as [`ReadError::Refused`].
pub fn events(b: &[u8]) -> Result<Vec<Event>, ReadError> {
    check_text(b).map_err(Refusal::read_error)?;
    let mut parser = Parser::new(b, &Placement::Measured, BLOCK);
    let mut events = Vec::new();
    while let Some(event) = parser.next_event().map_err(Refusal::read_error)? {
        events.push(event.read_value(b).map_err(Refusal::read_error)?);
    }
    Ok(events)
}

/// What a node is: a mapping is an object and a sequence an array, as JSON
/// names them. A scalar is the kind its tag names, or, where no tag names
/// one, the kind the core schema reads a plain scalar as, and a string where
/// it is quoted or a block. An alias refers to the node its anchor marks.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Object,
    Array,
    String,
    Number,
    Bool,
    Null,
    Alias,
}

impl Kind {
    /// The kind's name, as a listing and a unit body spell it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Kind::Object => "object",
            Kind::Array => "array",
            Kind::String => "string",
            Kind::Number => "number",
            Kind::Bool => "boolean",
            Kind::Null => "null",
            Kind::Alias => "alias",
        }
    }

    fn is_collection(self) -> bool {
        matches!(self, Kind::Object | Kind::Array)
    }
}

/// The prefix the `!!` handle stands for.
const CORE: &str = "tag:yaml.org,2002:";

/// The kind a scalar's tag names: the core schema's string, integer, float,
/// boolean and null tags, and the non-specific `!`, a string; none for any
/// other tag, after which the scalar reads by the core schema.
fn tag_kind(tag: &str) -> Option<Kind> {
    if tag == "!" {
        return Some(Kind::String);
    }
    match tag.strip_prefix(CORE) {
        Some("str") => Some(Kind::String),
        Some("int" | "float") => Some(Kind::Number),
        Some("bool") => Some(Kind::Bool),
        Some("null") => Some(Kind::Null),
        _ => None,
    }
}

/// The kind the core schema (YAML 1.2.2, 10.3.2) reads a plain scalar's text
/// as: null, a boolean, an integer in decimal, octal or hex, a float with its
/// infinities and not-a-number, and otherwise a string.
fn core_kind(text: &str) -> Kind {
    match text {
        "" | "~" | "null" | "Null" | "NULL" => Kind::Null,
        "true" | "True" | "TRUE" | "false" | "False" | "FALSE" => Kind::Bool,
        _ if is_core_number(text) => Kind::Number,
        _ => Kind::String,
    }
}

/// How many ASCII digits open `b`.
fn digit_run(b: &[u8]) -> usize {
    b.iter().take_while(|c| c.is_ascii_digit()).count()
}

/// Whether the core schema reads `text` as an integer or a float.
fn is_core_number(text: &str) -> bool {
    if let Some(digits) = text.strip_prefix("0o") {
        return !digits.is_empty() && digits.bytes().all(|c| matches!(c, b'0'..=b'7'));
    }
    if let Some(digits) = text.strip_prefix("0x") {
        return !digits.is_empty() && digits.bytes().all(|c| c.is_ascii_hexdigit());
    }
    if matches!(text, ".nan" | ".NaN" | ".NAN") {
        return true;
    }
    let unsigned = match text.strip_prefix(['-', '+']) {
        Some(rest) => rest,
        None => text,
    };
    if matches!(unsigned, ".inf" | ".Inf" | ".INF") {
        return true;
    }
    let b = unsigned.as_bytes();
    let whole = digit_run(b);
    let mut at = whole;
    let mut fraction = 0;
    if b.get(at) == Some(&b'.') {
        fraction = digit_run(&b[at + 1..]);
        at += 1 + fraction;
    }
    if whole == 0 && fraction == 0 {
        return false;
    }
    if matches!(b.get(at), Some(b'e' | b'E')) {
        at += 1;
        if matches!(b.get(at), Some(b'-' | b'+')) {
            at += 1;
        }
        let power = digit_run(&b[at..]);
        if power == 0 {
            return false;
        }
        at += power;
    }
    at == b.len()
}

/// Where a node is in its parent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// A document's root.
    Root,
    /// A mapping entry's key.
    Key,
    /// A mapping entry's value, the node `key` its key.
    Value { key: usize },
    /// A sequence's item, at its index from 0.
    Item { index: usize },
}

/// No collection, as the parent of a document's root.
pub(crate) const NO_PARENT: usize = usize::MAX;

/// A node's slot as its record keeps it. A value's key and an item's index
/// are kept beside it.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SlotKind {
    Root,
    Key,
    Value,
    Item,
}

/// A scalar's style as a node's record keeps it: 0 for no scalar, else the
/// style's position among the styles, from 1.
fn style_code(style: Option<Style>) -> u8 {
    match style {
        None => 0,
        Some(Style::Plain) => 1,
        Some(Style::Single) => 2,
        Some(Style::Double) => 3,
        Some(Style::Literal) => 4,
        Some(Style::Folded) => 5,
    }
}

/// The style a record's code names, as [`style_code`] writes it.
fn style_of(code: u8) -> Option<Style> {
    match code {
        1 => Some(Style::Plain),
        2 => Some(Style::Single),
        3 => Some(Style::Double),
        4 => Some(Style::Literal),
        5 => Some(Style::Folded),
        _ => None,
    }
}

/// One node as the reader keeps it, in stream order. Its fields have a fixed
/// layout in memory, so a store of nodes can go to a spill file. A scalar's
/// text is read again from its bytes, as are its anchor's name and an
/// alias's. A tag, as the directives resolve it, is a span of the bytes or of
/// the stream's table.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NodeRecord {
    /// Its bytes and its tail, as [`Node::start`] and [`Node::tail`] give
    /// them.
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) tail: usize,
    /// The collection containing it, or [`NO_PARENT`].
    pub(crate) parent: usize,
    /// A value's key, or an item's index among its sequence's items.
    pub(crate) slot_at: usize,
    pub(crate) document: usize,
    pub(crate) len: usize,
    pub(crate) keys: usize,
    /// The bytes of its anchor's name, both 0 where it has none.
    pub(crate) anchor_start: usize,
    pub(crate) anchor_end: usize,
    /// The bytes of its tag, and where the tag's resolved text is kept.
    pub(crate) tag_start: usize,
    pub(crate) tag_end: usize,
    pub(crate) tag: Text,
    /// A scalar's column at its first byte and the indentation of the block
    /// it is in, which reading its text again needs.
    pub(crate) col: usize,
    pub(crate) indent: isize,
    pub(crate) depth: u32,
    pub(crate) kind: Kind,
    pub(crate) slot: SlotKind,
    /// A scalar's style, as [`style_code`] writes it.
    pub(crate) style: u8,
    /// Whether it is inside a flow collection.
    pub(crate) flow: bool,
    /// Whether it is a key or inside one.
    pub(crate) in_key: bool,
}

impl NodeRecord {
    /// A node of `kind` over `start..end`, with nothing else known of it yet.
    fn new(kind: Kind, start: usize, end: usize) -> NodeRecord {
        NodeRecord {
            start,
            end,
            tail: 0,
            parent: NO_PARENT,
            slot_at: 0,
            document: 0,
            len: 0,
            keys: 0,
            anchor_start: 0,
            anchor_end: 0,
            tag_start: 0,
            tag_end: 0,
            tag: Text::default(),
            col: 0,
            indent: 0,
            depth: 0,
            kind,
            slot: SlotKind::Root,
            style: 0,
            flow: false,
            in_key: false,
        }
    }

    /// What reading a scalar's text again needs. An empty scalar, which has
    /// no bytes, and any other node have none.
    fn scalar_start(&self) -> Option<ScalarStart> {
        let style = style_of(self.style)?;
        (self.start < self.end).then_some(ScalarStart { style, at: self.start, col: self.col, indent: self.indent, flow: self.flow })
    }
}

/// The name whose bytes are `input[start..end]`.
///
/// # Panics
///
/// The bytes are not whole characters of UTF-8 text.
fn name_at(input: &[u8], start: usize, end: usize) -> Name {
    let text = std::str::from_utf8(&input[start..end]).expect("a name is whole characters of the text");
    Name { start, end, text: text.to_string() }
}

/// The text of the bytes `start..end` of `input`.
///
/// # Panics
///
/// The bytes are not whole characters of UTF-8 text.
fn text_at(input: &[u8], start: usize, end: usize) -> &str {
    std::str::from_utf8(&input[start..end]).expect("a tag handle is whole characters of the text")
}

/// The text of a tag's URI, `bytes`, each `%` escape read. The scanner
/// checked the URI as it read the tag, so every `%` has two hex digits after
/// it and the escapes make whole characters.
fn uri_text(bytes: &[u8]) -> Cow<'_, str> {
    if !bytes.contains(&b'%') {
        return String::from_utf8_lossy(bytes);
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut k = 0;
    while k < bytes.len() {
        if bytes[k] == b'%'
            && let Some(value) = bytes.get(k + 1..k + 3).and_then(hex_value)
        {
            out.push(value as u8);
            k += 3;
        } else {
            out.push(bytes[k]);
            k += 1;
        }
    }
    Cow::Owned(String::from_utf8_lossy(&out).into_owned())
}

/// The text of the scalar `kept`, read again from `input`, the bytes from
/// which it was read. The text is borrowed where the bytes contain it
/// unchanged. A plain scalar on one line does, and so does a quoted one with
/// no escape, doubled quote or line break. An empty scalar's text is empty.
///
/// # Panics
///
/// `input` is not the bytes from which the scalar was read.
fn scalar_text<'a>(input: &'a [u8], kept: &NodeRecord) -> Cow<'a, str> {
    let Some(start) = kept.scalar_start() else { return Cow::Borrowed("") };
    let bytes = &input[kept.start..kept.end];
    let as_written = match start.style {
        Style::Plain => (!bytes.iter().any(|&c| is_break(c))).then_some(bytes),
        Style::Single => Some(&bytes[1..bytes.len() - 1]).filter(|inner| !inner.iter().any(|&c| c == b'\'' || is_break(c))),
        Style::Double => Some(&bytes[1..bytes.len() - 1]).filter(|inner| !inner.iter().any(|&c| c == b'\\' || is_break(c))),
        Style::Literal | Style::Folded => None,
    };
    if let Some(text) = as_written {
        return Cow::Borrowed(std::str::from_utf8(text).expect("a scalar is whole characters of the text"));
    }
    let mut text = String::new();
    read_scalar(input, &start, &mut text).expect("a scalar reads again from its own bytes");
    Cow::Owned(text)
}

/// One node as read, in stream order, each after the collection it is in: a
/// view of the node the reader kept, with its texts read from the bytes from
/// which the stream was read.
#[derive(Clone, Copy)]
pub struct Node<'a> {
    stream: &'a Stream,
    input: &'a [u8],
    k: usize,
}

impl<'a> Node<'a> {
    fn kept(&self) -> &'a NodeRecord {
        &self.stream.records[self.k]
    }

    /// What the node is.
    #[must_use]
    pub fn kind(&self) -> Kind {
        self.kept().kind
    }

    /// The node's own bytes, without its properties: a scalar's with its
    /// quotes or its block header, a flow collection's from its opening
    /// bracket to its closing one, a block collection's from its first node
    /// to its last, an alias's `*name`. An empty scalar has none, at the
    /// position where it would be.
    #[must_use]
    pub fn start(&self) -> usize {
        self.kept().start
    }

    /// Where its bytes end, as [`Node::start`] says.
    #[must_use]
    pub fn end(&self) -> usize {
        self.kept().end
    }

    /// A block mapping's or sequence's bytes after its end to the end of the
    /// line on which it ends: its trailing spaces and comment. Any other node has
    /// none, a bracket, a quote or its own text ending it.
    #[must_use]
    pub fn tail(&self) -> usize {
        self.kept().tail
    }

    /// The collection it is in; a document's root is in none.
    #[must_use]
    pub fn parent(&self) -> Option<usize> {
        let parent = self.kept().parent;
        (parent != NO_PARENT).then_some(parent)
    }

    /// Where it is in its parent.
    #[must_use]
    pub fn slot(&self) -> Slot {
        let kept = self.kept();
        match kept.slot {
            SlotKind::Root => Slot::Root,
            SlotKind::Key => Slot::Key,
            SlotKind::Value => Slot::Value { key: kept.slot_at },
            SlotKind::Item => Slot::Item { index: kept.slot_at },
        }
    }

    /// The collections above it; a document's root is at 0.
    #[must_use]
    pub fn depth(&self) -> u32 {
        self.kept().depth
    }

    /// The document it is in, from 0.
    #[must_use]
    pub fn document(&self) -> usize {
        self.kept().document
    }

    /// Its anchor's name, with the name's bytes.
    ///
    /// # Panics
    ///
    /// The bytes are not the ones from which the stream was read.
    #[must_use]
    pub fn anchor(&self) -> Option<Name> {
        let kept = self.kept();
        (kept.anchor_end > 0).then(|| name_at(self.input, kept.anchor_start, kept.anchor_end))
    }

    /// Its tag as the directives resolve it, with the tag's bytes.
    #[must_use]
    pub fn tag(&self) -> Option<Tag> {
        let kept = self.kept();
        let resolved = kept.tag.read(&self.stream.table, self.input)?;
        Some(Tag { start: kept.tag_start, end: kept.tag_end, resolved: resolved.to_string() })
    }

    /// The anchor an alias names, with the name's bytes after its `*`.
    ///
    /// # Panics
    ///
    /// The bytes are not the ones from which the stream was read.
    #[must_use]
    pub fn alias(&self) -> Option<Name> {
        let kept = self.kept();
        (kept.kind == Kind::Alias).then(|| name_at(self.input, kept.start + 1, kept.end))
    }

    /// A scalar's style.
    #[must_use]
    pub fn style(&self) -> Option<Style> {
        style_of(self.kept().style)
    }

    /// A scalar's text, its lines folded and its escapes undone, read again
    /// from its bytes; none for any other node. It is borrowed where the
    /// bytes contain it unchanged.
    ///
    /// # Panics
    ///
    /// The bytes are not the ones from which the stream was read.
    #[must_use]
    pub fn text(&self) -> Option<Cow<'a, str>> {
        let kept = self.kept();
        style_of(kept.style).map(|_| scalar_text(self.input, kept))
    }

    /// A scalar's text with the bytes from which each of its bytes was read,
    /// read again as [`Node::text`] reads it; empty for any other node.
    ///
    /// # Panics
    ///
    /// The bytes are not the ones from which the stream was read.
    #[must_use]
    pub fn value(&self) -> Built {
        let mut value = Built::default();
        if let Some(start) = self.kept().scalar_start() {
            read_scalar(self.input, &start, &mut value).expect("a scalar reads again from its own bytes");
        }
        value
    }

    /// A collection's entries or items.
    #[must_use]
    pub fn len(&self) -> usize {
        self.kept().len
    }

    /// Whether it has no entry or item, as a scalar and an empty
    /// collection do.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.kept().len == 0
    }

    /// The distinct keys among a mapping's.
    #[must_use]
    pub fn keys(&self) -> usize {
        self.kept().keys
    }
}

/// The node's kind, bytes, slot and text.
impl std::fmt::Debug for Node<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Node")
            .field("kind", &self.kind())
            .field("start", &self.start())
            .field("end", &self.end())
            .field("slot", &self.slot())
            .field("text", &self.text())
            .finish()
    }
}

/// One document of a stream: its root, its bytes from its first directive
/// or its `---`, or its root where it has neither, to its `...` or its
/// root's end, its tail, the bytes after that to the end of the line on
/// which it ends, and the line on which it starts, from 1. Its fields have a
/// fixed layout in memory, so a store of documents can go to a spill file.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Document {
    pub root: usize,
    pub start: usize,
    pub end: usize,
    pub tail: usize,
    pub line: u64,
}

/// The bytes of a comment, a directive or a document marker, as a store
/// keeps them.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SpanRecord {
    pub(crate) start: usize,
    pub(crate) end: usize,
}

/// A YAML stream as read. Its nodes, documents, comments, markers and table
/// are each in memory, or in a spill file when the memory available had no
/// room for them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stream {
    /// Every node, in stream order; [`Stream::node`] reads one.
    pub(crate) records: Store<NodeRecord>,
    pub(crate) documents: Store<Document>,
    /// The bytes of every comment, from `#` to the line's end.
    pub(crate) comments: Store<SpanRecord>,
    /// The bytes of every directive and document marker.
    pub(crate) markers: Store<SpanRecord>,
    /// The resolved text of each tag the bytes do not spell. A tag is kept
    /// once while the memory available has room, and after that at each use.
    pub(crate) table: Store<u8>,
    /// How deep the collections nest, a root collection counting one.
    pub depth: u32,
}

/// The bytes after `end` to the end of the line containing the byte before
/// it, without its line break, where they are blanks and at most a comment; none
/// where `end` ends its line or anything else follows it there. A line ends
/// at a line feed, a carriage return, or both together.
fn tail_after(b: &[u8], end: usize) -> usize {
    if end == 0 || is_break(b[end - 1]) {
        return 0;
    }
    let stop = match b[end..].iter().position(|&c| is_break(c)) {
        Some(k) => end + k,
        None => b.len(),
    };
    let first = b[end..stop].iter().position(|&c| c != b' ' && c != b'\t');
    match first.map(|at| b[end + at]) {
        None | Some(b'#') => stop - end,
        Some(_) => 0,
    }
}

/// A collection the builder has opened and not yet closed: its node and
/// first byte, how many nodes it has so far, a mapping's key waiting for
/// its value, the end of the last node in it, and its depth. It says whether
/// it is a mapping, whether a closing bracket ends it, whether it is a block
/// collection, whether it is a key, and whether it is a key or inside one.
struct Open {
    node: usize,
    start: usize,
    count: usize,
    key: Option<usize>,
    end: usize,
    depth: u32,
    object: bool,
    bracketed: bool,
    block: bool,
    is_key: bool,
    in_key: bool,
    /// The different key texts of a mapping read so far, each with the node
    /// of the first key written that way, in memory or past it on the
    /// builder's stack of names. The counting pass keeps no text.
    keys: Names,
}

/// A collection on the builder's stack that went to the spill folder. Its
/// keys go to a second file before it, each as the node of the first key
/// written that way.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OpenRecord {
    pub(crate) node: u64,
    pub(crate) start: u64,
    pub(crate) count: u64,
    /// A mapping's key waiting for its value, or `u64::MAX`.
    pub(crate) key: u64,
    pub(crate) end: u64,
    /// How many keys it has in the second file.
    pub(crate) keys: u64,
    /// Where its keys past memory start on the builder's stack of names, or
    /// `u64::MAX`.
    pub(crate) run: u64,
    pub(crate) depth: u32,
    pub(crate) object: bool,
    pub(crate) bracketed: bool,
    pub(crate) block: bool,
    pub(crate) is_key: bool,
    pub(crate) in_key: bool,
    /// Whether its new keys go past memory.
    pub(crate) full: bool,
}

/// The collections the builder has opened and not closed, the outermost
/// first. The newest are kept in memory. Each time those in memory fill
/// another block, the memory available is read. Where it has no room for
/// another block, every collection in memory but the newest block goes to
/// the spill folder. They come back a block at a time as the collections
/// close.
struct OpenStack {
    /// The collections in memory, the newest last. While the files hold a
    /// collection, at least one collection is here.
    top: Vec<Open>,
    /// The collections that went to the spill folder.
    filed: Stack<OpenRecord>,
    /// The keys of those collections, each as the node of its first key.
    keys: Stack<u64>,
    /// Where the files go, and how the memory available is read.
    place: Placement,
    /// How many collections make a block.
    block: usize,
}

impl OpenStack {
    /// An empty stack whose older collections go where `place` says,
    /// `block` collections at a time.
    fn new(place: &Placement, block: usize) -> OpenStack {
        OpenStack { top: Vec::new(), filed: Stack::with_block(place, block), keys: Stack::with_block(place, block), place: place.clone(), block }
    }

    /// The newest collection, to change.
    fn last_mut(&mut self) -> Option<&mut Open> {
        self.top.last_mut()
    }

    /// Opens `open` as the newest collection.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` has a value it does not take, or a file could not be
    /// made, reserved or written.
    fn push(&mut self, open: Open) -> Result<(), SpillError> {
        self.top.push(open);
        if self.top.len() >= 2 * self.block && self.top.len().is_multiple_of(self.block) && !self.room()? {
            self.spill()?;
        }
        Ok(())
    }

    /// Closes the newest collection and gives it back. Where that empties
    /// the memory and the files hold a collection, their newest block comes
    /// back. `key_of` reads the text of a key, so each key's text is read
    /// again from its node.
    ///
    /// # Errors
    ///
    /// A file could not be read.
    fn pop(&mut self, key_of: impl Fn(usize) -> String) -> Result<Option<Open>, SpillError> {
        let popped = self.top.pop();
        if self.top.is_empty() && !self.filed.is_empty() {
            let mut back = Vec::with_capacity(self.block);
            while back.len() < self.block {
                let Some(record) = self.filed.pop()? else { break };
                let mut kept = HashMap::with_capacity(record.keys as usize);
                for _ in 0..record.keys {
                    let first = self.keys.pop()?.expect("a collection's key") as usize;
                    kept.insert(key_of(first), first);
                }
                let keys = Names { kept, full: record.full, run: (record.run != u64::MAX).then_some(record.run as usize) };
                back.push(Open {
                    node: record.node as usize,
                    start: record.start as usize,
                    count: record.count as usize,
                    key: (record.key != u64::MAX).then_some(record.key as usize),
                    end: record.end as usize,
                    depth: record.depth,
                    object: record.object,
                    bracketed: record.bracketed,
                    block: record.block,
                    is_key: record.is_key,
                    in_key: record.in_key,
                    keys,
                });
            }
            back.reverse();
            self.top = back;
        }
        Ok(popped)
    }

    /// Whether the memory available has room for another block of
    /// collections, each as large as those of the newest block.
    fn room(&self) -> Result<bool, SpillError> {
        let newest = &self.top[self.top.len() - self.block..];
        let block: usize = newest.iter().map(open_bytes).sum();
        self.place.holds(block as u64)
    }

    /// Writes every collection in memory but the newest block to the files,
    /// the oldest first.
    fn spill(&mut self) -> Result<(), SpillError> {
        let out = self.top.len() - self.block;
        for open in self.top.drain(..out) {
            for &first in open.keys.kept.values() {
                self.keys.push(first as u64)?;
            }
            self.filed.push(OpenRecord {
                node: open.node as u64,
                start: open.start as u64,
                count: open.count as u64,
                key: open.key.map_or(u64::MAX, |key| key as u64),
                end: open.end as u64,
                keys: open.keys.kept.len() as u64,
                run: open.keys.run.map_or(u64::MAX, |run| run as u64),
                depth: open.depth,
                object: open.object,
                bracketed: open.bracketed,
                block: open.block,
                is_key: open.is_key,
                in_key: open.in_key,
                full: open.keys.full,
            })?;
        }
        Ok(())
    }
}

/// The bytes an open collection takes in memory: its slot on the stack, its
/// map's slots, and its keys' text.
fn open_bytes(open: &Open) -> usize {
    size_of::<Open>() + open.keys.bytes()
}

/// How many nodes and documents a reading has made.
#[derive(Clone, Copy, Debug, Default)]
struct Counts {
    nodes: usize,
    documents: usize,
}

/// The pass a builder runs over a stream. The counting pass counts the
/// nodes and the documents it makes, and keeps none of them. It counts the
/// table's bytes with a table of tags, from which the writing pass writes.
/// The writing pass writes them into stores made at those counts.
enum Pass {
    Counting(Counts, LabelTable),
    Writing(Box<Writers>),
}

/// The writers of the stores the writing pass fills, and the table of tags
/// the counting pass made.
struct Writers {
    nodes: Writer<NodeRecord>,
    documents: Writer<Document>,
    table: Writer<u8>,
    tags: LabelTable,
}

impl Pass {
    /// A counting pass whose table of tags grows while the memory `place`
    /// reads has room.
    fn counting(place: &Placement) -> Pass {
        Pass::Counting(Counts::default(), LabelTable::new(place))
    }

    /// The writing pass after this counting pass. Its writers are made at the
    /// counts, each in memory or in the spill folder as `place` decides for
    /// its size, and it writes the table from this pass's table of tags.
    ///
    /// # Errors
    ///
    /// The pass is not a counting pass, `TREX_SPILL` has a value it does not
    /// take, or a spill file could not be made.
    fn writing(self, place: &Placement) -> Result<Pass, ReadError> {
        let Pass::Counting(counts, tags) = self else { return Err("a writing pass follows only a counting pass".into()) };
        Ok(Pass::Writing(Box::new(Writers {
            nodes: Writer::placed(counts.nodes, place)?,
            documents: Writer::placed(counts.documents, place)?,
            table: Writer::placed(tags.bytes() as usize, place)?,
            tags,
        })))
    }

    /// How many nodes the pass has made so far.
    fn nodes(&self) -> usize {
        match self {
            Pass::Counting(counts, _) => counts.nodes,
            Pass::Writing(w) => w.nodes.len(),
        }
    }

    /// Whether the pass keeps what it reads, and so each mapping's keys.
    fn writes(&self) -> bool {
        matches!(self, Pass::Writing(_))
    }

    /// Keeps `node` after the others and returns its index.
    fn node(&mut self, node: NodeRecord) -> usize {
        match self {
            Pass::Counting(counts, _) => {
                counts.nodes += 1;
                counts.nodes - 1
            }
            Pass::Writing(w) => w.nodes.push(node),
        }
    }

    /// Changes the node at `k`, which the counting pass does not keep.
    fn change(&mut self, k: usize, change: impl FnOnce(&mut NodeRecord)) {
        match self {
            Pass::Counting(..) => {}
            Pass::Writing(w) => w.nodes.update(k, change),
        }
    }

    /// Keeps `document` after the others.
    fn document(&mut self, document: Document) {
        match self {
            Pass::Counting(counts, _) => counts.documents += 1,
            Pass::Writing(w) => {
                w.documents.push(document);
            }
        }
    }

    /// Where the tag text `text` starts in the table. The counting pass
    /// counts it and gives 0, as it keeps no node. The writing pass writes it
    /// the first time where the table of tags keeps it, and at each use
    /// where it does not.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` has a value it does not take.
    fn table(&mut self, text: &str) -> Result<usize, SpillError> {
        match self {
            Pass::Counting(_, tags) => {
                tags.count(text)?;
                Ok(0)
            }
            Pass::Writing(w) => {
                let Writers { table, tags, .. } = &mut **w;
                Ok(tags.write(text, table) as usize)
            }
        }
    }

    /// The text of the key `k`, read again from `b` and from the nodes the
    /// pass has written. The counting pass keeps no node, so it gives none.
    fn key_text(&self, b: &[u8], k: usize) -> String {
        match self {
            Pass::Counting(..) => String::new(),
            Pass::Writing(w) => key_text(|i| *w.nodes.get(i).expect("a key's nodes are written"), w.nodes.len(), b, k),
        }
    }

    /// The stores the writing pass filled.
    ///
    /// # Errors
    ///
    /// The pass counted rather than wrote, or more or fewer records were
    /// written than counted.
    fn finish(self) -> Result<Stores, ReadError> {
        match self {
            Pass::Counting(..) => Err("a counting pass keeps no store".into()),
            Pass::Writing(w) => {
                let Writers { nodes, documents, table, .. } = *w;
                Ok(Stores { nodes: nodes.finish()?, documents: documents.finish()?, table: table.finish()? })
            }
        }
    }
}

/// The stores a writing pass filled: the nodes, the documents and the table.
struct Stores {
    nodes: Store<NodeRecord>,
    documents: Store<Document>,
    table: Store<u8>,
}

/// A reading of a YAML stream in one pass, which counts or writes the nodes
/// and documents its events build.
struct Builder<'a> {
    b: &'a [u8],
    kept: Pass,
    open: OpenStack,
    /// The mappings' keys that went past memory, each open mapping's the
    /// newest run.
    names: NameStack,
    /// The document being read: its number from 0, its first byte, its root,
    /// and where its root ends.
    document: usize,
    start: usize,
    root: Option<usize>,
    root_end: usize,
    /// How deep the collections nest so far, a root collection counting one.
    deepest: u32,
    /// A byte and the line containing it, from 1, where counting lines goes on.
    line: (usize, u64),
}

impl<'a> Builder<'a> {
    /// A builder of the stream `b` that runs the pass `kept`, its open
    /// collections and the keys past memory going where `place` says,
    /// `block` at a time.
    fn new(b: &'a [u8], kept: Pass, place: &Placement, block: usize) -> Builder<'a> {
        Builder {
            b,
            kept,
            open: OpenStack::new(place, block),
            names: NameStack::new(place, block),
            document: 0,
            start: 0,
            root: None,
            root_end: 0,
            deepest: 0,
            line: (0, 1),
        }
    }

    /// Builds what `event` adds to the stream.
    ///
    /// # Errors
    ///
    /// A store could not be made, written or read.
    fn event(&mut self, event: Parsed) -> Result<(), SpillError> {
        // A flow sequence's single pair is a flow mapping no bracket closes.
        let opening = matches!(self.b.get(event.start), Some(b'{' | b'['));
        match event.kind {
            EventKind::StreamStart | EventKind::StreamEnd => {}
            EventKind::DocumentStart { .. } => {
                self.start = event.start;
                self.root = None;
            }
            EventKind::DocumentEnd { explicit } => {
                if let Some(root) = self.root {
                    let end = if explicit { event.end.max(self.root_end) } else { self.root_end };
                    let end = end.max(self.start);
                    let line = self.line_of(self.start);
                    let tail = tail_after(self.b, end);
                    self.kept.document(Document { root, start: self.start, end, tail, line });
                }
                self.document += 1;
            }
            EventKind::MappingStart { flow, anchor, tag } => self.open(Kind::Object, event.start, flow, opening, anchor, tag)?,
            EventKind::SequenceStart { flow, anchor, tag } => self.open(Kind::Array, event.start, flow, opening, anchor, tag)?,
            EventKind::MappingEnd | EventKind::SequenceEnd => self.close(event.end)?,
            EventKind::Scalar { style, anchor, tag, value } => {
                let kind = match (tag.as_ref().and_then(|t| tag_kind(&t.resolved)), style) {
                    (Some(kind), _) => kind,
                    // A plain scalar's text is its bytes unless a line break
                    // folds into it. A fold leaves a space or a line feed,
                    // and the core schema reads a text containing either as a
                    // string. So the bytes give the kind the text gives.
                    (None, Style::Plain) => core_kind(std::str::from_utf8(&self.b[event.start..event.end]).expect("a scalar is whole characters of the text")),
                    (None, Style::Single | Style::Double | Style::Literal | Style::Folded) => Kind::String,
                };
                let mut node = NodeRecord::new(kind, event.start, event.end);
                self.properties(&mut node, anchor, tag)?;
                node.style = style_code(Some(style));
                if let Some(from) = value {
                    node.col = from.col;
                    node.indent = from.indent;
                    node.flow = from.flow;
                }
                self.add(&mut node)?;
            }
            EventKind::Alias { .. } => {
                self.add(&mut NodeRecord::new(Kind::Alias, event.start, event.end))?;
            }
        }
        Ok(())
    }

    /// Writes a node's anchor and tag into its record.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` has a value it does not take.
    fn properties(&mut self, node: &mut NodeRecord, anchor: Option<Name>, tag: Option<Tag>) -> Result<(), SpillError> {
        if let Some(anchor) = anchor {
            node.anchor_start = anchor.start;
            node.anchor_end = anchor.end;
        }
        if let Some(tag) = tag {
            node.tag_start = tag.start;
            node.tag_end = tag.end;
            node.tag = self.tag_text(&tag)?;
        }
        Ok(())
    }

    /// Where a tag's resolved text is kept: the span of the bytes that spell
    /// it, where the tag is written that way, or else its position in the
    /// table.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` has a value it does not take.
    fn tag_text(&mut self, tag: &Tag) -> Result<Text, SpillError> {
        let text = tag.resolved.as_str();
        if self.b.get(tag.start..tag.start + text.len()) == Some(text.as_bytes()) {
            return Ok(Text { start: tag.start as u64, len: text.len() as u64, from: Text::BYTES });
        }
        let at = self.kept.table(text)?;
        Ok(Text { start: at as u64, len: text.len() as u64, from: Text::TABLE })
    }

    /// Adds `node` where the open collection's next node goes, filling in
    /// its slot, and gives its index. A scalar or an alias that is a
    /// mapping's key has its text kept among the mapping's keys; a
    /// collection key's is kept as it closes.
    ///
    /// # Errors
    ///
    /// The stack of names past memory could not go to the spill folder.
    fn add(&mut self, node: &mut NodeRecord) -> Result<usize, SpillError> {
        let at = self.kept.nodes();
        node.document = self.document;
        match self.open.last_mut() {
            None => {
                node.slot = SlotKind::Root;
                self.root = Some(at);
                self.root_end = node.end;
            }
            Some(top) => {
                node.parent = top.node;
                node.depth = top.depth + 1;
                if top.object {
                    match top.key.take() {
                        Some(key) => {
                            node.slot = SlotKind::Value;
                            node.slot_at = key;
                            top.count += 1;
                        }
                        None => {
                            node.slot = SlotKind::Key;
                            top.key = Some(at);
                        }
                    }
                } else {
                    node.slot = SlotKind::Item;
                    node.slot_at = top.count;
                    top.count += 1;
                }
                node.in_key = top.in_key || node.slot == SlotKind::Key;
                top.end = top.end.max(node.end);
            }
        }
        let k = self.kept.node(*node);
        if node.slot == SlotKind::Key && !node.kind.is_collection() && self.kept.writes() {
            let text = self.kept.key_text(self.b, k);
            self.open.last_mut().expect("a key is in a mapping").keys.add(&text, k, &mut self.names)?;
        }
        Ok(k)
    }

    /// Opens a mapping or a sequence of `kind` at `start`. `flow` says it is
    /// a flow collection, and `opening` says its first byte is a bracket, so
    /// a closing bracket ends it.
    ///
    /// # Errors
    ///
    /// The stack of open collections could not go to the spill folder.
    fn open(&mut self, kind: Kind, start: usize, flow: bool, opening: bool, anchor: Option<Name>, tag: Option<Tag>) -> Result<(), SpillError> {
        let mut node = NodeRecord::new(kind, start, start);
        self.properties(&mut node, anchor, tag)?;
        let k = self.add(&mut node)?;
        self.deepest = self.deepest.max(node.depth + 1);
        self.open.push(Open {
            node: k,
            start,
            count: 0,
            key: None,
            end: start,
            depth: node.depth,
            object: kind == Kind::Object,
            bracketed: flow && opening,
            block: !flow,
            is_key: node.slot == SlotKind::Key,
            in_key: node.in_key,
            keys: Names::default(),
        })
    }

    /// Closes the collection open last: a bracketed one at its closing
    /// bracket's end, `end`, any other at its last node's. A block
    /// collection's tail runs to the end of the line on which it ends.
    ///
    /// # Errors
    ///
    /// A file of the stack of open collections could not be read.
    fn close(&mut self, end: usize) -> Result<(), SpillError> {
        let (kept, b) = (&self.kept, self.b);
        let Some(top) = self.open.pop(|first| kept.key_text(b, first))? else { return Ok(()) };
        let closed = if top.bracketed { end } else { top.end.max(top.start) };
        let tail = if top.block { tail_after(self.b, closed) } else { 0 };
        let len = top.count;
        let keys = top.keys.close(&mut self.names, |first| Ok::<_, SpillError>(kept.key_text(b, first)))?;
        self.kept.change(top.node, |node| {
            node.len = len;
            node.keys = keys;
            node.end = closed;
            node.tail = tail;
        });
        match self.open.last_mut() {
            Some(parent) => parent.end = parent.end.max(closed),
            None => self.root_end = closed,
        }
        if top.is_key && self.kept.writes() {
            let text = self.kept.key_text(self.b, top.node);
            self.open.last_mut().expect("a key is in a mapping").keys.add(&text, top.node, &mut self.names)?;
        }
        Ok(())
    }

    /// The line, from 1, containing byte `at`. Each call gives a byte no
    /// earlier than the call before.
    fn line_of(&mut self, at: usize) -> u64 {
        let (mut from, mut line) = self.line;
        while from < at {
            let len = match self.b[from] {
                b'\r' if self.b.get(from + 1) == Some(&b'\n') => 2,
                b'\r' | b'\n' => 1,
                _ => {
                    from += 1;
                    continue;
                }
            };
            if from + len > at {
                break;
            }
            from += len;
            line += 1;
        }
        self.line = (from, line);
        line
    }
}

/// Reads `b`, UTF-8 text with no NUL, into `builder`, the parser's comments
/// going to `comments` and its directives and markers to `markers`. Gives
/// them back, with the refusal that stopped the read where one did. The
/// parser's structures go where `place` says, `block` records at a time.
///
/// # Errors
///
/// A store or a spill file could not be made, written or read.
fn read_into(b: &[u8], builder: &mut Builder<'_>, comments: Spans, markers: Spans, place: &Placement, block: usize) -> Result<(Spans, Spans, Option<Refusal>), ReadError> {
    let mut parser = Parser::new(b, place, block);
    parser.scanner.comments = comments;
    parser.markers = markers;
    let refused = loop {
        match parser.next_event() {
            Ok(Some(event)) => builder.event(event)?,
            Ok(None) => break None,
            Err(failed) if failed.spilled.is_some() => return Err(failed.read_error()),
            Err(refusal) => break Some(refusal),
        }
    };
    Ok((parser.scanner.comments, parser.markers, refused))
}

/// The stream `b`, UTF-8 text with no NUL, reads as. Where `partial` is
/// true, a refusal stops the read short, and the stream read before it comes
/// back with the refusal; otherwise a refusal is an error. The stream is
/// read twice. The counting pass keeps nothing but its table of tags. The
/// writing pass writes each structure into a store made at the count the
/// first pass gave, placed by `place`. The open collections go to the spill
/// folder `block` at a time.
///
/// The inner error is text YAML 1.2.2 refuses, where `partial` is false.
///
/// # Errors
///
/// A store that could not be made, written or read, or a setting or a count
/// of the spill store, which says nothing about the bytes.
fn read_stream(b: &[u8], place: &Placement, block: usize, partial: bool) -> Result<Result<(Stream, Option<Refusal>), ReadError>, ReadError> {
    // The rest of the counting builder is dropped before the stores are
    // made.
    let (counted, comments, markers) = {
        let mut counting = Builder::new(b, Pass::counting(place), place, block);
        let (comments, markers, refused) = read_into(b, &mut counting, Spans::Counting(0), Spans::Counting(0), place, block)?;
        if !partial && let Some(refusal) = refused {
            return Ok(Err(refusal.read_error()));
        }
        (counting.kept, comments.len(), markers.len())
    };
    let mut writing = Builder::new(b, counted.writing(place)?, place, block);
    let comments = Spans::Writing(Writer::placed(comments, place)?);
    let markers = Spans::Writing(Writer::placed(markers, place)?);
    let (comments, markers, refused) = read_into(b, &mut writing, comments, markers, place, block)?;
    let depth = writing.deepest;
    let Stores { nodes, documents, table } = writing.kept.finish()?;
    Ok(Ok((Stream { records: nodes, documents, comments: comments.finish()?, markers: markers.finish()?, table, depth }, refused)))
}

/// The YAML stream `b` reads as: its nodes, documents, comments, directives
/// and markers, each kept in memory when it fits the memory available and in
/// the spill folder otherwise.
///
/// # Errors
///
/// Bytes that are not UTF-8, or text YAML 1.2.2 refuses, with the byte where
/// it breaks, as [`ReadError::Invalid`]; a store the system would not make,
/// write or read, as [`ReadError::Refused`].
pub fn parse(b: &[u8]) -> Result<Stream, ReadError> {
    parse_with(b, &Placement::Measured)
}

/// [`parse`], with each structure placed by `place`.
///
/// # Errors
///
/// What [`parse`] refuses.
pub(crate) fn parse_with(b: &[u8], place: &Placement) -> Result<Stream, ReadError> {
    parse_in_blocks(b, place, BLOCK)
}

/// [`parse_with`], with the open collections going to the spill folder
/// `block` at a time.
fn parse_in_blocks(b: &[u8], place: &Placement, block: usize) -> Result<Stream, ReadError> {
    parse_kept_separate(b, place, block)?
}

/// [`parse_in_blocks`]'s reading, with what the bytes refuse kept separate
/// from a failure of the spill store: the inner error says the bytes are not
/// a YAML stream, and the outer one that the reading could not be made, which
/// says nothing about the bytes.
///
/// # Errors
///
/// A setting the spill store does not take, a count it did not meet, or what
/// the system refused it, as [`parse`] says each.
fn parse_kept_separate(b: &[u8], place: &Placement, block: usize) -> Result<Result<Stream, ReadError>, ReadError> {
    if let Err(refusal) = check_text(b) {
        return Ok(Err(refusal.read_error()));
    }
    Ok(read_stream(b, place, block, false)?.map(|(stream, _refused)| stream))
}

/// What stops a read short.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    /// A byte that is not UTF-8, or a NUL, ends the text.
    Cut,
    /// The text breaks YAML.
    Broken,
}

/// How far a read of `bytes` gets: every byte where the stream reads whole,
/// else the end of the last whole document's tail before the first fault, 0
/// where none is whole. Where the text breaks YAML, a document whose end the
/// parser reached is whole; where a byte that is not UTF-8 or a NUL ends the
/// text, the last document read is whole only where `...` closes it.
///
/// # Errors
///
/// A store the system would not make, write or read, as
/// [`ReadError::Refused`], or `TREX_SPILL` having a value it does not take,
/// as [`ReadError::Invalid`].
pub fn extent(bytes: &[u8]) -> Result<usize, ReadError> {
    let limit = match crate::utf8_simd::from_utf8(bytes) {
        Ok(_text) => bytes.len(),
        Err(e) => e.valid_up_to(),
    };
    let limit = match bytes[..limit].iter().position(|&c| c == 0) {
        Some(at) => at,
        None => limit,
    };
    let (stream, refused) = read_stream(&bytes[..limit], &Placement::Measured, BLOCK, true)??;
    let fault = match refused {
        Some(_broken) => Some(Fault::Broken),
        None => (limit < bytes.len()).then_some(Fault::Cut),
    };
    let last = |documents: &[Document]| documents.last().map_or(0, |d| d.end + d.tail);
    let closed = |end: usize| stream.markers.iter().any(|m| m.end == end && bytes[m.start..m.end] == *b"...");
    Ok(match fault {
        None => bytes.len(),
        Some(Fault::Broken) => last(&stream.documents[..]),
        Some(Fault::Cut) => match stream.documents.split_last() {
            Some((doc, _)) if closed(doc.end) => doc.end + doc.tail,
            Some((_, rest)) => last(rest),
            None => 0,
        },
    })
}

/// The bits of what `bytes` decode to as a YAML stream: its events written
/// as one byte sequence, each event a code byte, then a scalar's text or an
/// anchor's, an alias's or a tag's name closed by a zero byte, an anchor and
/// a tag each before its node's event, coded by seam's adaptive PPM coder at
/// order 8. The sequence is counted first, then written to a store made at
/// its count.
///
/// # Errors
///
/// Bytes that are not a YAML stream, as [`ReadError::Invalid`], or a store the
/// system would not make or write, as [`ReadError::Refused`].
pub fn bits(bytes: &[u8]) -> Result<f64, ReadError> {
    check_text(bytes).map_err(Refusal::read_error)?;
    let mut count = 0usize;
    event_bytes(bytes, |part| count += part.len()).map_err(Refusal::read_error)?;
    let mut out = Writer::<u8>::placed(count, &Placement::Measured)?;
    event_bytes(bytes, |part| {
        for &byte in part {
            out.push(byte);
        }
    })
    .map_err(Refusal::read_error)?;
    let out = out.finish()?;
    Ok(crate::seam::ppm_byte_bits(&out, 8, false))
}

/// Gives `emit` the byte sequence [`bits`] codes for the events of `b`,
/// UTF-8 text with no NUL, a part at a time, each scalar's text read again
/// from its bytes.
fn event_bytes(b: &[u8], mut emit: impl FnMut(&[u8])) -> Result<(), Refusal> {
    let mut parser = Parser::new(b, &Placement::Measured, BLOCK);
    let mut text = String::new();
    while let Some(event) = parser.next_event()? {
        match event.kind {
            EventKind::StreamStart => emit(&[1]),
            EventKind::StreamEnd => emit(&[2]),
            EventKind::DocumentStart { explicit } => emit(&[if explicit { 4 } else { 3 }]),
            EventKind::DocumentEnd { explicit } => emit(&[if explicit { 6 } else { 5 }]),
            EventKind::MappingStart { flow, anchor, tag } => {
                emit_properties(&mut emit, anchor.as_ref(), tag.as_ref());
                emit(&[if flow { 8 } else { 7 }]);
            }
            EventKind::MappingEnd => emit(&[9]),
            EventKind::SequenceStart { flow, anchor, tag } => {
                emit_properties(&mut emit, anchor.as_ref(), tag.as_ref());
                emit(&[if flow { 11 } else { 10 }]);
            }
            EventKind::SequenceEnd => emit(&[12]),
            EventKind::Scalar { style, anchor, tag, value } => {
                emit_properties(&mut emit, anchor.as_ref(), tag.as_ref());
                let code = match style {
                    Style::Plain => 13,
                    Style::Single => 14,
                    Style::Double => 15,
                    Style::Literal => 16,
                    Style::Folded => 17,
                };
                text.clear();
                if let Some(start) = value {
                    read_scalar(b, &start, &mut text)?;
                }
                emit_named(&mut emit, code, &text);
            }
            EventKind::Alias { name } => emit_named(&mut emit, 18, &name.text),
        }
    }
    Ok(())
}

/// Gives `emit` a code byte, then `text`, then a zero byte.
fn emit_named(emit: &mut impl FnMut(&[u8]), code: u8, text: &str) {
    emit(&[code]);
    emit(text.as_bytes());
    emit(&[0]);
}

/// Gives `emit` a node's anchor and its tag, each as [`emit_named`] gives a
/// name.
fn emit_properties(emit: &mut impl FnMut(&[u8]), anchor: Option<&Name>, tag: Option<&Tag>) {
    if let Some(anchor) = anchor {
        emit_named(emit, 19, &anchor.text);
    }
    if let Some(tag) = tag {
        emit_named(emit, 20, &tag.resolved);
    }
}

/// The axis readings over `bytes` as text: the eight axes' bundle folded
/// over the standard cut's tokens, with every axis's field built of the
/// readings the bundle takes.
#[must_use]
pub fn profile(bytes: &[u8]) -> crate::profile::Profile {
    use crate::spectral::{Needs, SpectralConfig};
    let toks = crate::lattice::whole_lex(bytes);
    let needs = Needs { entropy: true, period: true, ..Needs::none() };
    let spectral = crate::spectral::analyze_needing(bytes, &SpectralConfig::default(), needs);
    let stress = crate::stress::analyze_across_cores(&toks, bytes);
    let echo = crate::echo::analyze_across_cores(&toks, bytes);
    let observation = crate::observation::analyze_across_cores(bytes);
    let seam = crate::seam::analyze_across_cores(bytes);
    let flow = crate::flow::analyze_across_cores(&toks, bytes);
    let ctx = crate::profile::AxisCtx {
        spectral: Some(&spectral),
        stress: Some((&stress, &toks)),
        echo: Some(&echo),
        observation: Some(&observation),
        seam: Some(&seam),
        flow: Some((&flow, &toks)),
        ..crate::profile::AxisCtx::new(bytes)
    };
    crate::profile::fold_tokens(0, &toks, &ctx)
}

/// The names of a profile's readings, in the order [`readings`] gives them.
pub const READINGS: [&str; 20] = [
    "magnitude_mean",
    "magnitude_spread",
    "stress_depth",
    "shape_distinct",
    "spectral_entropy",
    "echo_novel",
    "echo_recurring",
    "observation_causal",
    "observation_anticausal",
    "observation_centered",
    "observation_disagreement",
    "observation_revision",
    "seam_forward",
    "seam_backward",
    "seam_strength",
    "seam_cuts",
    "seam_asymmetry",
    "flow_slope",
    "flow_drift",
    "flow_volatility",
];

/// The readings of `p`, each a mean or a share over its tokens, in the order
/// of [`READINGS`].
#[must_use]
pub fn readings(p: &crate::profile::Profile) -> [f32; 20] {
    let tokens = p.echo.count.max(1) as f32;
    let mut classes = p.shape.silhouette.clone();
    classes.sort_unstable();
    classes.dedup();
    [
        p.magnitude.mean(),
        p.magnitude.std_dev(),
        p.stress.mean_depth(),
        classes.len() as f32 / p.shape.silhouette.len().max(1) as f32,
        p.spectral.mean_entropy(),
        p.echo.novel as f32 / tokens,
        p.echo.echoed as f32 / tokens,
        p.observation.mean_causal(),
        p.observation.mean_anticausal(),
        p.observation.mean_centered(),
        p.observation.mean_disagreement(),
        p.observation.revision(),
        p.seam.mean_fwd(),
        p.seam.mean_bwd(),
        p.seam.mean_strength(),
        p.seam.cut_density(),
        p.seam.asymmetry(),
        p.flow.mean_slope(),
        p.flow.drift(),
        p.flow.volatility(),
    ]
}

/// The least and the greatest of each reading real YAML gives, over the YAML
/// test suite's valid tests and the corpus's YAML streams, in the order of
/// [`READINGS`].
pub const RANGE: [(f32, f32); 20] = [
    (0.0, 2.0437315),
    (0.0, 14.234406),
    (0.0, 2.0294118),
    (0.00019299952, 1.0),
    (0.0, 0.82372266),
    (0.0, 0.5),
    (0.0, 0.35714287),
    (0.0, 0.7635973),
    (0.0, 0.77047086),
    (0.0, 0.8405952),
    (0.0, 0.6841655),
    (-0.2518362, 0.25088477),
    (0.0, 1.7591603),
    (0.0, 1.8809842),
    (0.0, 3.3480108),
    (1.0, 1.0),
    (-0.9246587, 0.72957397),
    (-2.0437315, 0.79248124),
    (-0.75, 0.8333333),
    (0.0, 1.0),
];

/// Whether `bytes` read inside YAML's profile: every reading of their
/// profile inside its range.
#[must_use]
pub fn in_profile(bytes: &[u8]) -> bool {
    readings(&profile(bytes)).iter().zip(RANGE).all(|(&r, (low, high))| r >= low && r <= high)
}

/// A JSON Pointer's token for `text`: `~` and `/` escaped as RFC 6901 writes
/// them.
fn pointer_token(text: &str) -> String {
    text.replace('~', "~0").replace('/', "~1")
}

/// A scalar's text as flow style writes it on one line: as it is where every
/// character is a letter, a digit, a space between others or one of
/// `._-+/~()$^=;@`, and otherwise quoted as JSON writes a string.
fn flow_scalar(text: &str) -> String {
    let plain = !text.is_empty() && !text.starts_with(' ') && !text.ends_with(' ') && text.chars().all(|c| c.is_alphanumeric() || " ._-+/~()$^=;@".contains(c));
    if plain { text.to_string() } else { crate::json::literal(text) }
}

/// Where a node's bytes begin with its properties: its anchor's `&` or its
/// tag, where one comes before its content.
fn lead(node: &NodeRecord) -> usize {
    let mut at = node.start;
    if node.anchor_end > 0 {
        at = at.min(node.anchor_start - 1);
    }
    if node.tag.from != Text::NONE {
        at = at.min(node.tag_start);
    }
    at
}

/// An alias as written, `*name`: its own bytes in `b`, the bytes from which
/// the stream was read.
///
/// # Panics
///
/// `b` is not the bytes from which the alias was read.
fn alias_text<'a>(b: &'a [u8], alias: &NodeRecord) -> &'a str {
    std::str::from_utf8(&b[alias.start..alias.end]).expect("an alias is whole characters of the text")
}

/// The text of the key `k` as written in a path and in its member's name: a
/// scalar's text, an alias as `*name`, a collection as its flow text on one
/// line. `node` reads the record of each of the `len` nodes, and `b` is the
/// bytes from which the stream was read.
fn key_text(node: impl Fn(usize) -> NodeRecord, len: usize, b: &[u8], k: usize) -> String {
    let key = node(k);
    match key.kind {
        Kind::Object | Kind::Array => flow_text(&node, len, b, k),
        Kind::Alias => alias_text(b, &key).to_string(),
        Kind::String | Kind::Number | Kind::Bool | Kind::Null => scalar_text(b, &key).into_owned(),
    }
}

/// The node `k` written in flow style on one line: a mapping as
/// `{key: value, ...}`, a sequence as `[item, ...]`, an alias as `*name`,
/// and a scalar by [`flow_scalar`]. The node and the nodes inside it are
/// written in one pass in stream order, the collections open around each
/// kept on a stack, so a node nested to any depth is written without growing
/// the call stack. `node`, `len` and `b` are as [`key_text`] takes them.
fn flow_text(node: &impl Fn(usize) -> NodeRecord, len: usize, b: &[u8], k: usize) -> String {
    let depth = node(k).depth;
    let mut out = String::new();
    // The collections open around the node being written, innermost last,
    // each with its depth, whether it is a mapping, and how many of its own
    // nodes are written.
    let mut open: Vec<(u32, bool, usize)> = Vec::new();
    for i in k..len {
        let n = node(i);
        if i > k && n.depth <= depth {
            break;
        }
        while let Some(&(at, object, _)) = open.last()
            && at >= n.depth
        {
            out.push(if object { '}' } else { ']' });
            open.pop();
        }
        if let Some((_, object, written)) = open.last_mut() {
            if *object && *written % 2 == 1 {
                out.push_str(": ");
            } else if *written > 0 {
                out.push_str(", ");
            }
            *written += 1;
        }
        match n.kind {
            Kind::Object => {
                out.push('{');
                open.push((n.depth, true, 0));
            }
            Kind::Array => {
                out.push('[');
                open.push((n.depth, false, 0));
            }
            Kind::Alias => out.push_str(alias_text(b, &n)),
            Kind::String | Kind::Number | Kind::Bool | Kind::Null => out.push_str(&flow_scalar(&scalar_text(b, &n))),
        }
    }
    while let Some((_, object, _)) = open.pop() {
        out.push(if object { '}' } else { ']' });
    }
    out
}

/// A node's step in the stream's paths: a label under its parent's entry,
/// or no label, so that its path is its parent's.
enum PathStep {
    Labeled(usize, String),
    Bare(usize),
}

impl Stream {
    /// How many nodes the stream has.
    #[must_use]
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Whether the stream has no node.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Node `k`, its texts read from `input`, the bytes from which the stream
    /// was read.
    #[must_use]
    pub fn node<'a>(&'a self, k: usize, input: &'a [u8]) -> Node<'a> {
        Node { stream: self, input, k }
    }

    /// Every node in stream order, as [`Stream::node`] reads each.
    pub fn nodes<'a>(&'a self, input: &'a [u8]) -> impl ExactSizeIterator<Item = Node<'a>> + 'a {
        (0..self.len()).map(move |k| self.node(k, input))
    }

    /// Every document, in order.
    pub fn documents(&self) -> impl ExactSizeIterator<Item = Document> + '_ {
        self.documents.iter().copied()
    }

    /// The bytes of every comment, in order, from `#` to the line's end.
    pub fn comments(&self) -> impl ExactSizeIterator<Item = (usize, usize)> + '_ {
        self.comments.iter().map(|c| (c.start, c.end))
    }

    /// The bytes of every directive and document marker, in order.
    pub fn markers(&self) -> impl ExactSizeIterator<Item = (usize, usize)> + '_ {
        self.markers.iter().map(|m| (m.start, m.end))
    }

    /// The nodes directly in the collection `k`, in order.
    #[cfg(test)]
    fn children(&self, k: usize) -> Vec<usize> {
        let depth = self.records[k].depth;
        (k + 1..self.len()).take_while(|&i| self.records[i].depth > depth).filter(|&i| self.records[i].parent == k).collect()
    }

    /// The text of a key as written in a path and in its member's name: a
    /// scalar's text, an alias as `*name`, a collection as its flow text on
    /// one line. `input` is the bytes from which the stream was read.
    #[must_use]
    pub fn key_text(&self, k: usize, input: &[u8]) -> String {
        key_text(|i| self.records[i], self.len(), input, k)
    }

    /// The steps of every node's path: a JSON Pointer (RFC 6901) led by its
    /// document's number from 0, a mapping's value under its key's text and a
    /// sequence's item under its index from 0; a key, and every node inside a
    /// key, at its entry's path. Node `k`'s path is `Steps::path(&steps, k +
    /// 1)`. The steps are counted first and written to stores that can spill,
    /// and each label is kept once while the memory available has room.
    /// `input` is the bytes from which the stream was read.
    ///
    /// # Errors
    ///
    /// A store the system would not make, write or read, as
    /// [`ReadError::Refused`], or `TREX_SPILL` having a value it does not
    /// take, as [`ReadError::Invalid`].
    pub fn steps(&self, input: &[u8]) -> Result<Arc<Steps>, ReadError> {
        Ok(self.steps_with(input, &Placement::Measured)?)
    }

    /// [`Stream::steps`], with each store placed by `place`.
    ///
    /// # Errors
    ///
    /// A store could not be made, written or read.
    pub(crate) fn steps_with(&self, input: &[u8], place: &Placement) -> Result<Arc<Steps>, SpillError> {
        let mut labels = LabelTable::new(place);
        self.walk_steps(input, |step| match step {
            PathStep::Labeled(_, label) => labels.count(&label),
            PathStep::Bare(_) => Ok(()),
        })?;
        let mut writer = StepsWriter::new(self.len(), labels, place)?;
        self.walk_steps(input, |step| {
            match step {
                PathStep::Labeled(parent, label) => {
                    writer.push(parent, &label, 0);
                }
                PathStep::Bare(parent) => {
                    writer.bare(parent);
                }
            }
            Ok(())
        })?;
        Ok(Arc::new(writer.finish()?))
    }

    /// Gives `step` each node's step in stream order, node `k`'s the entry
    /// `k + 1` of the steps. A document's root is labeled with the document's
    /// number, a key with its text as a pointer's token, and an item with its
    /// index. A value takes its key's path, and a node inside a key takes
    /// the key's.
    fn walk_steps(&self, input: &[u8], mut step: impl FnMut(PathStep) -> Result<(), SpillError>) -> Result<(), SpillError> {
        for (k, node) in self.records.iter().enumerate() {
            let made = match (node.slot, node.parent) {
                (SlotKind::Root, _) => PathStep::Labeled(Steps::ROOT, node.document.to_string()),
                (_, parent) if self.records[parent].in_key => PathStep::Bare(parent + 1),
                (SlotKind::Key, parent) => PathStep::Labeled(parent + 1, pointer_token(&self.key_text(k, input))),
                (SlotKind::Value, _) => PathStep::Bare(node.slot_at + 1),
                (SlotKind::Item, parent) => PathStep::Labeled(parent + 1, node.slot_at.to_string()),
            };
            step(made)?;
        }
        Ok(())
    }

    /// The node at whose path each comment is: the innermost mapping or
    /// sequence around it, or else the root of the document it is in, each
    /// to the end of its tail. One outside every document is at the root of
    /// the document after it, or of the last where none comes after; none,
    /// [`NO_OWNER`], where the stream has no document. They are written into
    /// a store of one entry per comment, and the collections around a comment
    /// wait on a stack that spills, each placed by `place`.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` has a value it does not take, or a store could not be
    /// made, written or read.
    fn comment_owners(&self, place: &Placement) -> Result<Store<u64>, SpillError> {
        let reach = |k: u64| self.records[k as usize].end + self.records[k as usize].tail;
        let mut owners: Writer<u64> = Writer::placed(self.comments.len(), place)?;
        // The collections around the position at hand, innermost last.
        let mut around: Stack<u64> = Stack::new(place);
        let mut next = 0;
        for comment in self.comments.iter() {
            let at = comment.start;
            while next < self.len() {
                let node = &self.records[next];
                if node.kind.is_collection() {
                    if node.start > at {
                        break;
                    }
                    while around.last().is_some_and(|&top| reach(top) <= node.start) {
                        around.pop()?;
                    }
                    around.push(next as u64)?;
                }
                next += 1;
            }
            while around.last().is_some_and(|&top| reach(top) <= at) {
                around.pop()?;
            }
            let owner = match around.last() {
                Some(&k) => k,
                None => match self.documents.iter().find(|d| at < d.end + d.tail).or(self.documents.last()) {
                    Some(d) => d.root as u64,
                    None => NO_OWNER,
                },
            };
            owners.push(owner);
        }
        owners.finish()
    }
}

/// What a head token reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Of {
    /// A node's content: a key's, a scalar's or an alias's.
    Node(usize),
    /// The anchor on a node.
    Anchor(usize),
    /// The tag on a node.
    Tag(usize),
    /// The comment at this position among the stream's comments.
    Comment(usize),
}

/// What the cut makes, in the order of the bytes.
#[derive(Clone, Copy, Debug)]
enum Piece {
    /// A head token of `kind` over `start..end`, reading `of`.
    Head { kind: TokenKind, start: usize, end: usize, of: Of },
    /// A directive or a document marker, which the standard cut reads.
    Markup { start: usize, end: usize },
}

impl Piece {
    fn start(&self) -> usize {
        match self {
            Piece::Head { start, .. } | Piece::Markup { start, .. } => *start,
        }
    }
}

/// The heads node `k` makes, in the order of their bytes: its anchor and its
/// tag, in whichever order they are written, then its content where it has
/// bytes. A key's scalar and every scalar inside a key is a name. A
/// collection's content makes no head, and neither does an empty scalar,
/// which has no bytes.
fn node_heads(k: usize, node: &NodeRecord) -> [Option<Piece>; 3] {
    let anchor = (node.anchor_end > 0).then(|| Piece::Head { kind: TokenKind::Json(ValueKind::Anchor), start: node.anchor_start - 1, end: node.anchor_end, of: Of::Anchor(k) });
    let tag = (node.tag.from != Text::NONE).then_some(Piece::Head { kind: TokenKind::Json(ValueKind::Tag), start: node.tag_start, end: node.tag_end, of: Of::Tag(k) });
    let kind = match node.kind {
        Kind::Object | Kind::Array => None,
        Kind::Alias => Some(TokenKind::Json(ValueKind::Alias)),
        Kind::String | Kind::Number | Kind::Bool | Kind::Null if node.in_key => Some(TokenKind::Json(ValueKind::Name)),
        Kind::String => Some(TokenKind::Json(ValueKind::Str)),
        Kind::Number => Some(TokenKind::Number),
        Kind::Bool => Some(TokenKind::Json(ValueKind::Bool)),
        Kind::Null => Some(TokenKind::Json(ValueKind::Null)),
    };
    let content = kind.filter(|_| node.start < node.end).map(|kind| Piece::Head { kind, start: node.start, end: node.end, of: Of::Node(k) });
    match (anchor, tag) {
        (Some(anchor), Some(tag)) if tag.start() < anchor.start() => [Some(tag), Some(anchor), content],
        (anchor, tag) => [anchor, tag, content],
    }
}

/// The cut's pieces of a stream in the order of their bytes, none of them
/// kept: the nodes' heads, which come in the order of their bytes, merged
/// with the comments and the markers, which come in theirs.
struct Pieces<'s> {
    stream: &'s Stream,
    /// The next node to make heads, and the heads of the node before it,
    /// from `head` on not yet given.
    node: usize,
    heads: [Option<Piece>; 3],
    head: usize,
    /// The next comment and the next marker to give.
    comment: usize,
    marker: usize,
}

impl<'s> Pieces<'s> {
    fn new(stream: &'s Stream) -> Pieces<'s> {
        Pieces { stream, node: 0, heads: [None; 3], head: 3, comment: 0, marker: 0 }
    }

    /// The next node's head not yet given, left to give.
    fn next_head(&mut self) -> Option<Piece> {
        loop {
            while self.head < 3 {
                if let Some(piece) = self.heads[self.head] {
                    return Some(piece);
                }
                self.head += 1;
            }
            if self.node >= self.stream.len() {
                return None;
            }
            self.heads = node_heads(self.node, &self.stream.records[self.node]);
            self.head = 0;
            self.node += 1;
        }
    }
}

impl Iterator for Pieces<'_> {
    type Item = Piece;

    /// The piece that starts first among the next head, comment and marker.
    fn next(&mut self) -> Option<Piece> {
        let head = self.next_head();
        let comment = self.stream.comments.get(self.comment).map(|c| Piece::Head { kind: TokenKind::Json(ValueKind::Comment), start: c.start, end: c.end, of: Of::Comment(self.comment) });
        let marker = self.stream.markers.get(self.marker).map(|m| Piece::Markup { start: m.start, end: m.end });
        let first = [head, comment, marker].into_iter().enumerate().filter_map(|(from, piece)| piece.map(|piece| (from, piece))).min_by_key(|&(from, piece)| (piece.start(), from))?;
        match first.0 {
            0 => self.head += 1,
            1 => self.comment += 1,
            _ => self.marker += 1,
        }
        Some(first.1)
    }
}

/// What a reading carries of the stream it cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct YamlLayout {
    /// The first document's root kind; null where the stream has no
    /// document.
    pub root: Kind,
    /// How deep the collections nest.
    pub depth: u32,
    /// The documents.
    pub documents: u32,
}

impl YamlLayout {
    fn of(stream: &Stream) -> YamlLayout {
        let root = match stream.documents.first() {
            Some(doc) => stream.records[doc.root].kind,
            None => Kind::Null,
        };
        YamlLayout { root, depth: stream.depth, documents: stream.documents.len() as u32 }
    }
}

/// How a stream shows itself YAML to detection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    /// A document's root is a block mapping or sequence, every mapping's
    /// keys are unique and some value is written: the root at this node.
    Structure(usize),
    /// A `%YAML` directive.
    Directive,
    /// A comment that names YAML, at this position among the stream's comments.
    Comment(usize),
}

/// Whether a comment's text names YAML: the YAML language server's
/// `yaml-language-server:` modeline, or an editor's modeline naming yaml.
fn names_yaml(comment: &[u8]) -> bool {
    let text = String::from_utf8_lossy(comment).to_lowercase();
    text.contains("yaml-language-server:") || text.contains("mode: yaml") || text.contains("ft=yaml") || text.contains("filetype=yaml")
}

/// Whether a stream's collections are written as YAML writes them and not as
/// prose is. A sentence with a colon in it reads as a mapping of one entry
/// whose key and value are words with spaces between them, and a list of
/// sentences as a sequence of such words. So the collections show YAML where
/// a key with no space in it has a value that is a collection, a quoted or
/// block scalar, or a scalar with no space in it; where two keys have no
/// space in them; or where a sequence has such an item.
fn written_as_yaml(stream: &Stream, bytes: &[u8]) -> bool {
    let words = |n: &NodeRecord| style_of(n.style) == Some(Style::Plain) && bytes[n.start..n.end].iter().any(u8::is_ascii_whitespace);
    let valued = |n: &NodeRecord| n.kind.is_collection() || !words(n);
    let mut bare_keys = 0;
    for n in stream.records.iter() {
        match n.slot {
            SlotKind::Value => {
                let key = stream.records[n.slot_at];
                if key.kind.is_collection() || words(&key) {
                    continue;
                }
                bare_keys += 1;
                if valued(n) || bare_keys == 2 {
                    return true;
                }
            }
            SlotKind::Item if valued(n) => return true,
            SlotKind::Root | SlotKind::Key | SlotKind::Item => {}
        }
    }
    false
}

/// The stream `bytes` read as and how it shows itself YAML, where detection
/// names it YAML: it reads whole, a document's root is a block mapping or
/// sequence, every mapping's keys are unique, as YAML 1.2.2 requires, some
/// value is written, and the collections are written as YAML writes them,
/// not as a sentence with a colon in it reads; or it
/// declares itself YAML by a `%YAML` directive or a comment naming it. Bytes
/// a JSON or an XML reading takes are theirs, which the caller weighs first.
///
/// # Errors
///
/// A failure of the spill store, which says nothing about the bytes: a setting it
/// does not take, a count it did not meet, or what the system refused it, the
/// memory for a store or a spill file it would not make, write or read. The
/// bytes may be YAML all the same.
pub fn detected(bytes: &[u8]) -> Result<Option<(Stream, Shown)>, ReadError> {
    let stream = match parse_kept_separate(bytes, &Placement::Measured, BLOCK)? {
        Ok(stream) => stream,
        Err(why) => {
            crate::trace::event(format_args!("yaml: the bytes refused as a YAML stream: {why}"));
            return Ok(None);
        }
    };
    let block_root = stream.documents.iter().map(|d| d.root).find(|&root| stream.records[root].kind.is_collection() && !matches!(bytes.get(stream.records[root].start), Some(b'{' | b'[')));
    let unique = stream.records.iter().all(|n| n.kind != Kind::Object || n.keys == n.len);
    let written = stream.records.iter().any(|n| matches!(n.slot, SlotKind::Value | SlotKind::Item) && n.start < n.end);
    if let Some(root) = block_root
        && unique
        && written
        && written_as_yaml(&stream, bytes)
    {
        return Ok(Some((stream, Shown::Structure(root))));
    }
    if stream.markers.iter().any(|m| bytes[m.start..].starts_with(b"%YAML")) {
        return Ok(Some((stream, Shown::Directive)));
    }
    Ok(stream.comments.iter().position(|c| names_yaml(&bytes[c.start..c.end])).map(|at| (stream, Shown::Comment(at))))
}

/// The layout detection gives `bytes` where it names them YAML
/// ([`detected`]), JSON and XML being weighed before.
///
/// # Errors
///
/// A failure of the spill store, which says nothing about the bytes, as
/// [`detected`] says it.
pub fn layout(bytes: &[u8]) -> Result<Option<YamlLayout>, ReadError> {
    Ok(detected(bytes)?.map(|(stream, _)| YamlLayout::of(&stream)))
}

/// The fold of a mapping or a sequence: its entries or items, the distinct
/// keys among a mapping's, its depth, its own bytes and its tail, its path,
/// and its tag and its anchor where it has them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CollectionFold<'a> {
    pub len: usize,
    pub keys: usize,
    pub depth: u32,
    pub bytes: usize,
    pub tail: usize,
    pub path: PathRef<'a>,
    pub tag: Option<&'a str>,
    pub anchor: Option<&'a str>,
}

/// The fold of a mapping's entry: its key's text, its value's kind, its
/// depth, its bytes from the key to the value's end and its value's tail,
/// its path, its value's tag where it has one, and the anchor its value has
/// or, for an alias, the anchor it names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemberFold<'a> {
    pub name: &'a str,
    pub kind: Kind,
    pub depth: u32,
    pub bytes: usize,
    pub tail: usize,
    pub path: PathRef<'a>,
    pub tag: Option<&'a str>,
    pub anchor: Option<&'a str>,
}

/// The fold of a document: the line on which it starts, its root's kind, entries
/// or items and distinct keys, its own bytes and its tail, and its path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordFold<'a> {
    pub line: u64,
    pub kind: Kind,
    pub len: usize,
    pub keys: usize,
    pub bytes: usize,
    pub tail: usize,
    pub path: PathRef<'a>,
}

/// What a unit of the cut folds to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fold<'a> {
    Object(CollectionFold<'a>),
    Array(CollectionFold<'a>),
    Member(MemberFold<'a>),
    Record(RecordFold<'a>),
}

/// A mapping's or a sequence's fold as its store keeps it. Its fields have a
/// fixed layout in memory, its tag and anchor are [`Text`]s, and its path is
/// kept as the number of its node in the tree of steps.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CollectionRecord {
    pub(crate) tag: Text,
    pub(crate) anchor: Text,
    pub(crate) len: u64,
    pub(crate) keys: u64,
    pub(crate) bytes: u64,
    pub(crate) tail: u64,
    pub(crate) path: u64,
    pub(crate) depth: u32,
    /// Whether the collection is a mapping; else it is a sequence.
    pub(crate) object: bool,
}

/// An entry's fold as its store keeps it. Its fields have a fixed layout in
/// memory, its name, tag and anchor are [`Text`]s, and its path is kept as
/// the number of its node in the tree of steps.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MemberRecord {
    pub(crate) name: Text,
    pub(crate) tag: Text,
    pub(crate) anchor: Text,
    pub(crate) bytes: u64,
    pub(crate) tail: u64,
    pub(crate) path: u64,
    pub(crate) depth: u32,
    pub(crate) kind: Kind,
}

/// A document's fold as its store keeps it. Its fields have a fixed layout in
/// memory, and its path is kept as the number of its node in the tree of
/// steps.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DocumentRecord {
    pub(crate) len: u64,
    pub(crate) keys: u64,
    pub(crate) bytes: u64,
    pub(crate) tail: u64,
    pub(crate) path: u64,
    pub(crate) line: u64,
    pub(crate) kind: Kind,
}

/// The folds of the partition of the YAML cut, or of one of its layers, with
/// the text table and the tree of steps that contain the texts and paths they
/// name. The partition and each layer contain one kind of unit, so each keeps
/// one kind of record.
#[derive(Clone, Debug)]
pub struct Folds {
    kept: Kept,
    texts: Texts,
    steps: Arc<Steps>,
}

/// The records of one kind of fold.
#[derive(Clone, Debug)]
enum Kept {
    Collections(Store<CollectionRecord>),
    Members(Store<MemberRecord>),
    Documents(Store<DocumentRecord>),
}

impl Folds {
    /// The folds `kept`, with the text table and the tree of steps they
    /// name.
    fn of(kept: Kept, texts: &Texts, steps: &Arc<Steps>) -> supertoken::Folds {
        supertoken::Folds::Yaml(Folds { kept, texts: texts.clone(), steps: Arc::clone(steps) })
    }

    /// How many folds there are, one for each unit.
    #[must_use]
    pub fn len(&self) -> usize {
        match &self.kept {
            Kept::Collections(store) => store.len(),
            Kept::Members(store) => store.len(),
            Kept::Documents(store) => store.len(),
        }
    }

    /// Whether there is no fold.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The fold of unit `k`, with its texts read from `bytes`, which must be
    /// the bytes the cut read. `None` past the last fold.
    #[must_use]
    pub fn get<'a>(&'a self, k: usize, bytes: &'a [u8]) -> Option<Fold<'a>> {
        let text = |text: &Text| self.texts.get(text, bytes);
        let path = |node: u64| self.steps.path_ref(node as usize);
        Some(match &self.kept {
            Kept::Collections(store) => {
                let record = store.get(k)?;
                let fold = CollectionFold {
                    len: record.len as usize,
                    keys: record.keys as usize,
                    depth: record.depth,
                    bytes: record.bytes as usize,
                    tail: record.tail as usize,
                    path: path(record.path),
                    tag: text(&record.tag),
                    anchor: text(&record.anchor),
                };
                if record.object { Fold::Object(fold) } else { Fold::Array(fold) }
            }
            Kept::Members(store) => {
                let record = store.get(k)?;
                Fold::Member(MemberFold {
                    name: text(&record.name).expect("an entry has a name"),
                    kind: record.kind,
                    depth: record.depth,
                    bytes: record.bytes as usize,
                    tail: record.tail as usize,
                    path: path(record.path),
                    tag: text(&record.tag),
                    anchor: text(&record.anchor),
                })
            }
            Kept::Documents(store) => {
                let record = store.get(k)?;
                Fold::Record(RecordFold {
                    line: record.line,
                    kind: record.kind,
                    len: record.len as usize,
                    keys: record.keys as usize,
                    bytes: record.bytes as usize,
                    tail: record.tail as usize,
                    path: path(record.path),
                })
            }
        })
    }
}

impl<'a> Fold<'a> {
    /// The fold's value for `field`, where the unit has it.
    #[must_use]
    pub fn field(&self, field: &UnitField) -> Option<f64> {
        let v = match (self, field) {
            (Fold::Object(c) | Fold::Array(c), UnitField::Len) => c.len as f64,
            (Fold::Object(c), UnitField::Keys) => c.keys as f64,
            (Fold::Object(c) | Fold::Array(c), UnitField::Depth) => f64::from(c.depth),
            (Fold::Object(c) | Fold::Array(c), UnitField::Bytes) => c.bytes as f64,
            (Fold::Member(m), UnitField::Depth) => f64::from(m.depth),
            (Fold::Member(m), UnitField::Bytes) => m.bytes as f64,
            (Fold::Member(m), UnitField::Len) => m.name.chars().count() as f64,
            (Fold::Record(r), UnitField::Line) => r.line as f64,
            (Fold::Record(r), UnitField::Len) => r.len as f64,
            (Fold::Record(r), UnitField::Keys) => r.keys as f64,
            (Fold::Record(r), UnitField::Bytes) => r.bytes as f64,
            (Fold::Object(c) | Fold::Array(c), UnitField::Tail) => c.tail as f64,
            (Fold::Member(m), UnitField::Tail) => m.tail as f64,
            (Fold::Record(r), UnitField::Tail) => r.tail as f64,
            _ => return None,
        };
        Some(v)
    }

    /// The fold's path.
    #[must_use]
    pub fn path(&self) -> PathRef<'a> {
        match self {
            Fold::Object(c) | Fold::Array(c) => c.path,
            Fold::Member(m) => m.path,
            Fold::Record(r) => r.path,
        }
    }

    /// A member's key text; a collection and a document have none.
    #[must_use]
    pub fn name(&self) -> Option<&'a str> {
        match self {
            Fold::Member(m) => Some(m.name),
            Fold::Object(_) | Fold::Array(_) | Fold::Record(_) => None,
        }
    }

    /// The kind the fold names: a member's value's, a document's root's, a
    /// collection's own.
    #[must_use]
    pub fn kind(&self) -> Kind {
        match self {
            Fold::Object(_) => Kind::Object,
            Fold::Array(_) => Kind::Array,
            Fold::Member(m) => m.kind,
            Fold::Record(r) => r.kind,
        }
    }

    /// The tag a collection or a member's value has.
    #[must_use]
    pub fn tag(&self) -> Option<&'a str> {
        match self {
            Fold::Object(c) | Fold::Array(c) => c.tag,
            Fold::Member(m) => m.tag,
            Fold::Record(_) => None,
        }
    }

    /// The anchor a collection or a member's value has, or that an alias
    /// value names.
    #[must_use]
    pub fn anchor(&self) -> Option<&'a str> {
        match self {
            Fold::Object(c) | Fold::Array(c) => c.anchor,
            Fold::Member(m) => m.anchor,
            Fold::Record(_) => None,
        }
    }
}

/// What a listing shows of a unit's fold, as `name=value` pairs: the path, a
/// member's name and its value's type, a document's line and root type, the
/// entries and the distinct keys, the tag and the anchor where there is one,
/// the depth, the bytes, and the tail where it is not 0.
#[must_use]
pub fn fold_pairs(fold: &Fold<'_>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let pair = |name: &str, value: String| (name.to_string(), value);
    let props = |out: &mut Vec<(String, String)>, tag: Option<&str>, anchor: Option<&str>| {
        if let Some(tag) = tag {
            out.push(pair("tag", tag.to_string()));
        }
        if let Some(anchor) = anchor {
            out.push(pair("anchor", anchor.to_string()));
        }
    };
    let sized = |out: &mut Vec<(String, String)>, bytes: usize, tail: usize| {
        out.push(pair("bytes", bytes.to_string()));
        if tail > 0 {
            out.push(pair("tail", tail.to_string()));
        }
    };
    match fold {
        Fold::Object(c) => {
            out.push(pair("path", c.path.text()));
            out.push(pair("len", c.len.to_string()));
            out.push(pair("keys", c.keys.to_string()));
            props(&mut out, fold.tag(), fold.anchor());
            out.push(pair("depth", c.depth.to_string()));
            sized(&mut out, c.bytes, c.tail);
        }
        Fold::Array(c) => {
            out.push(pair("path", c.path.text()));
            out.push(pair("len", c.len.to_string()));
            props(&mut out, fold.tag(), fold.anchor());
            out.push(pair("depth", c.depth.to_string()));
            sized(&mut out, c.bytes, c.tail);
        }
        Fold::Member(m) => {
            out.push(pair("path", m.path.text()));
            out.push(pair("name", m.name.to_string()));
            out.push(pair("type", m.kind.name().to_string()));
            props(&mut out, fold.tag(), fold.anchor());
            out.push(pair("depth", m.depth.to_string()));
            sized(&mut out, m.bytes, m.tail);
        }
        Fold::Record(r) => {
            out.push(pair("line", r.line.to_string()));
            out.push(pair("path", r.path.text()));
            out.push(pair("type", r.kind.name().to_string()));
            out.push(pair("len", r.len.to_string()));
            out.push(pair("keys", r.keys.to_string()));
            sized(&mut out, r.bytes, r.tail);
        }
    }
    out
}

/// The cut over a YAML stream.
///
/// # Errors
///
/// Bytes that are not a YAML stream, or a store the system would not make,
/// write or read, as [`parse`] says them.
pub fn cut(input: &CutInput) -> Result<Cutting, ReadError> {
    cut_as(input.bytes, input.shapes)
}

/// The cut over `bytes` read as a YAML stream: a token for each key, value,
/// anchor, alias, tag and comment, a key a name, a string's and a comment's
/// head followed by the standard cut's tokens over its text, and the
/// standard cut's over the directives and the document markers; the
/// documents as the partition, each a record; the mappings, the sequences,
/// the entries and the text's own groupings as layers.
///
/// # Errors
///
/// Bytes that are not a YAML stream, or a store the system would not make,
/// write or read, as [`parse`] says them.
pub fn cut_as(bytes: &[u8], shapes: &ShapeSet) -> Result<Cutting, ReadError> {
    cut_with(bytes, shapes, &Placement::Measured)
}

/// [`cut_as`], with `place` deciding where each structure is kept.
///
/// # Errors
///
/// What [`cut_as`] refuses.
pub(crate) fn cut_with(bytes: &[u8], shapes: &ShapeSet, place: &Placement) -> Result<Cutting, ReadError> {
    let stream = parse_with(bytes, place)?;
    cut_stream(bytes, shapes, &stream, place)
}

/// The tag node `k` has, as its directives resolve it, read from `bytes`,
/// the bytes from which the stream was read.
fn tag_of(stream: &Stream, bytes: &[u8], k: usize) -> Option<String> {
    stream.records[k].tag.read(&stream.table, bytes).map(str::to_string)
}

/// Where the tag of `node` is kept in the cut's table, as its directives
/// resolve it. It is the span of the bytes that spell it where the tag is
/// written that way, or else its copy. A node with no tag has no text.
fn tag_text(texts: &mut TextsBuilder, bytes: &[u8], stream: &Stream, node: &NodeRecord) -> Text {
    let resolved = node.tag.read(&stream.table, bytes);
    texts.optional(bytes, resolved.map(|_| node.tag_start), resolved)
}

/// Where the name of an anchor or an alias is kept: the span of the bytes
/// that spell it, `start..end`. Where there is no name, there is no text.
fn anchor_text(name: Option<(usize, usize)>) -> Text {
    match name {
        Some((start, end)) => Text { start: start as u64, len: (end - start) as u64, from: Text::BYTES },
        None => Text::default(),
    }
}

/// The bytes of the name of an anchor `node` has.
fn anchor_span(node: &NodeRecord) -> Option<(usize, usize)> {
    (node.anchor_end > 0).then_some((node.anchor_start, node.anchor_end))
}

/// The cut over a stream already read. Each structure it makes is counted
/// first, then written into a store made at its count, in memory or in the
/// spill folder as `place` decides for its size.
///
/// # Errors
///
/// `TREX_SPILL` has a value it does not take, a store could not be made,
/// written or read, or a scalar does not read again from `bytes`.
fn cut_stream(bytes: &[u8], shapes: &ShapeSet, stream: &Stream, place: &Placement) -> Result<Cutting, ReadError> {
    let steps = stream.steps_with(bytes, place)?;
    let mut texts = TextsBuilder::default();
    let CutFolds { documents, objects, arrays, members } = cut_folds(bytes, stream, &mut texts, place)?;
    let (tokens, text) = cut_tokens(bytes, shapes, stream, place)?;
    let texts = texts.finish();
    let layers = vec![
        Layer::new("objects", objects.0, Folds::of(Kept::Collections(objects.1), &texts, &steps)),
        Layer::new("arrays", arrays.0, Folds::of(Kept::Collections(arrays.1), &texts, &steps)),
        Layer::new("members", members.0, Folds::of(Kept::Members(members.1), &texts, &steps)),
        Layer::new("text", text, supertoken::Folds::None),
    ];
    Ok(Cutting {
        tokens: crate::repeats::Grammar::flat(tokens),
        supertokens: documents.0,
        folds: Folds::of(Kept::Documents(documents.1), &texts, &steps),
        layers,
        layout: Some(Layout::Yaml(YamlLayout::of(stream))),
        axes: None,
        notes: Vec::new(),
    })
}

/// What the cut folds: the units of its partition, the documents, and of
/// its mappings, sequences and entries, each with its folds.
struct CutFolds {
    documents: (Store<SuperToken>, Store<DocumentRecord>),
    objects: (Store<SuperToken>, Store<CollectionRecord>),
    arrays: (Store<SuperToken>, Store<CollectionRecord>),
    members: (Store<SuperToken>, Store<MemberRecord>),
}

/// The fold of an entry whose slot is reserved until its value is read.
const HELD: MemberRecord = MemberRecord {
    name: Text { start: 0, len: 0, from: Text::NONE },
    tag: Text { start: 0, len: 0, from: Text::NONE },
    anchor: Text { start: 0, len: 0, from: Text::NONE },
    bytes: 0,
    tail: 0,
    path: 0,
    depth: 0,
    kind: Kind::Null,
};

/// An entry whose slot is reserved until its value is read: the node of its
/// key, a mapping or a sequence, and the index of its unit.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HeldEntry {
    pub(crate) key: u64,
    pub(crate) at: u64,
}

/// The bytes of the entry whose value is `value`: from the first byte of its
/// key, the key's properties among them, to the later of the key's end and
/// the value's, with the value's tail where the value ends the entry. None
/// where those bytes are empty.
fn entry_span(stream: &Stream, value: &NodeRecord) -> Option<(usize, usize, usize)> {
    let key = &stream.records[value.slot_at];
    let start = lead(key);
    let end = value.end.max(key.end);
    let tail = if value.end >= key.end { value.tail } else { 0 };
    (start < end).then_some((start, end, tail))
}

/// Keeps the bytes of the first character from which a scalar's text is read.
struct FirstSpan(Option<(usize, usize)>);

impl ScalarSink for FirstSpan {
    fn push(&mut self, _c: char, span: (usize, usize)) {
        self.0.get_or_insert(span);
    }
}

/// The first byte from which the text of the scalar `node` was read, read again
/// from `bytes`; none for an empty text and for any other node.
///
/// # Errors
///
/// The scalar does not read again from `bytes`.
fn first_byte(bytes: &[u8], node: &NodeRecord) -> Result<Option<usize>, String> {
    let Some(start) = node.scalar_start() else { return Ok(None) };
    let mut first = FirstSpan(None);
    read_scalar(bytes, &start, &mut first).map_err(|r| r.message())?;
    Ok(first.0.map(|span| span.0))
}

/// The cut's units of its documents, mappings, sequences and entries, with
/// their folds. They are counted first, then written into stores made at
/// those counts. Node `k`'s path is node `k + 1` of the stream's steps. An
/// entry whose key is a collection has its slot reserved when the key starts,
/// before the entries inside the key, so the entries come in the order of
/// their bytes. It is written when its value is read. The reserved entries are
/// on a stack that goes to the spill folder a block at a time when the
/// memory available has no room.
///
/// # Errors
///
/// `TREX_SPILL` has a value it does not take, a spill file could not be
/// made, written or read, or a scalar does not read again from `bytes`.
fn cut_folds(bytes: &[u8], stream: &Stream, texts: &mut TextsBuilder, place: &Placement) -> Result<CutFolds, ReadError> {
    let (mut objects, mut arrays, mut members) = (0usize, 0usize, 0usize);
    for node in stream.records.iter() {
        match node.kind {
            Kind::Object => objects += 1,
            Kind::Array => arrays += 1,
            Kind::String | Kind::Number | Kind::Bool | Kind::Null | Kind::Alias => {}
        }
        members += usize::from(node.slot == SlotKind::Value && entry_span(stream, node).is_some());
    }
    let mut document_units: UnitsWriter<DocumentRecord> = UnitsWriter::new(stream.documents.len(), place)?;
    for doc in stream.documents.iter() {
        let root = &stream.records[doc.root];
        let record = DocumentRecord { len: root.len as u64, keys: root.keys as u64, bytes: (doc.end - doc.start) as u64, tail: doc.tail as u64, path: (doc.root + 1) as u64, line: doc.line, kind: root.kind };
        document_units.push(SuperToken { start: doc.start, end: doc.end + doc.tail, depth: 0, role: Role::Record }, record);
    }
    let mut object_units: UnitsWriter<CollectionRecord> = UnitsWriter::new(objects, place)?;
    let mut array_units: UnitsWriter<CollectionRecord> = UnitsWriter::new(arrays, place)?;
    let mut member_units: UnitsWriter<MemberRecord> = UnitsWriter::new(members, place)?;
    // The entries whose slots are reserved, the innermost key last.
    let mut held: Stack<HeldEntry> = Stack::new(place);
    for (k, node) in stream.records.iter().enumerate() {
        if node.kind.is_collection() {
            let object = node.kind == Kind::Object;
            let record = CollectionRecord {
                tag: tag_text(texts, bytes, stream, node),
                anchor: anchor_text(anchor_span(node)),
                len: node.len as u64,
                keys: node.keys as u64,
                bytes: (node.end - node.start) as u64,
                tail: node.tail as u64,
                path: (k + 1) as u64,
                depth: node.depth,
                object,
            };
            let unit = SuperToken { start: node.start, end: node.end + node.tail, depth: u64::from(node.depth), role: if object { Role::Object } else { Role::Array } };
            if object {
                object_units.push(unit, record);
            } else {
                array_units.push(unit, record);
            }
            if node.slot == SlotKind::Key {
                let start = lead(node);
                let at = member_units.push(SuperToken { start, end: start, depth: u64::from(node.depth), role: Role::Member }, HELD);
                held.push(HeldEntry { key: k as u64, at: at as u64 })?;
            }
        }
        if node.slot != SlotKind::Value {
            continue;
        }
        let Some((start, end, tail)) = entry_span(stream, node) else { continue };
        let key = node.slot_at;
        let anchor = match node.kind {
            Kind::Alias => Some((node.start + 1, node.end)),
            _ => anchor_span(node),
        };
        // A key's text starts at the first byte from which it was read. Where
        // the key is written as it reads, its text is a span of the bytes
        // from there.
        let first = first_byte(bytes, &stream.records[key])?;
        let name = texts.optional(bytes, first, Some(stream.key_text(key, bytes).as_str()));
        let record = MemberRecord {
            name,
            tag: tag_text(texts, bytes, stream, node),
            anchor: anchor_text(anchor),
            bytes: (end - start) as u64,
            tail: tail as u64,
            path: (k + 1) as u64,
            depth: node.depth,
            kind: node.kind,
        };
        let unit = SuperToken { start, end: end + tail, depth: u64::from(node.depth), role: Role::Member };
        match held.last() {
            Some(&HeldEntry { key: held_key, at }) if held_key == key as u64 => {
                held.pop()?;
                member_units.set(at as usize, unit, record);
            }
            _ => {
                member_units.push(unit, record);
            }
        }
    }
    Ok(CutFolds { documents: document_units.finish()?, objects: object_units.finish()?, arrays: array_units.finish()?, members: member_units.finish()? })
}

/// Writes the tokens lexed from a scalar's text, each placed on the bytes
/// that spell it, as the scalar's characters are read again. A token runs
/// from the start of its first byte's character to the end of its last
/// byte's. Each token asks for two offsets of the text in turn: its first
/// byte, then the byte before its end, which for an empty token is one
/// character back. An offset past the text takes the scalar's own start or
/// end.
struct ScalarTokens<'a> {
    /// The tokens as they were lexed from the text.
    sub: &'a [crate::token::Token],
    /// How many tokens were written before these, past which their mates
    /// count.
    base: usize,
    tokens: &'a mut Writer<crate::token::Token>,
    /// How many offsets are answered, two for each token, and the start
    /// found for the token being placed.
    asked: usize,
    from: usize,
    /// Where in the text the last character read starts, and where the next
    /// one starts.
    start: usize,
    next: usize,
    /// The bytes of the last character read, and of the one before it.
    current: Option<(usize, usize)>,
    previous: Option<(usize, usize)>,
    /// The scalar's own bytes.
    value: (usize, usize),
}

impl<'a> ScalarTokens<'a> {
    fn new(sub: &'a [crate::token::Token], base: usize, tokens: &'a mut Writer<crate::token::Token>, value: (usize, usize)) -> ScalarTokens<'a> {
        ScalarTokens { sub, base, tokens, asked: 0, from: 0, start: 0, next: 0, current: None, previous: None, value }
    }

    /// The bytes of the character read that contains offset `x`, as
    /// [`supertoken::Placer`] finds them: the last character, or the one
    /// before it for an offset before the last. None for an offset not read.
    fn read_at(&self, x: usize) -> Option<(usize, usize)> {
        if x >= self.next {
            None
        } else if x >= self.start {
            self.current
        } else {
            self.previous
        }
    }

    /// The offset the next question asks for; none once every token is
    /// placed.
    fn asked_offset(&self) -> Option<usize> {
        let token = self.sub.get(self.asked / 2)?;
        Some(if self.asked.is_multiple_of(2) { token.start() } else { token.end().saturating_sub(1) })
    }

    /// Answers the next question with the bytes of the character containing
    /// its offset, none past the text.
    fn answer(&mut self, span: Option<(usize, usize)>) {
        if self.asked.is_multiple_of(2) {
            self.from = span.map_or(self.value.0, |span| span.0);
        } else {
            let to = span.map_or(self.value.1, |span| span.1);
            let lexed = &self.sub[self.asked / 2];
            let mut placed = crate::token::Token::new(lexed.kind, self.from, to.max(self.from));
            if let Some(mate) = lexed.mate() {
                placed.set_mate(Some(mate + self.base));
            }
            self.tokens.push(placed);
        }
        self.asked += 1;
    }

    /// Answers every question left, once every character is read.
    fn finish(mut self) {
        while let Some(x) = self.asked_offset() {
            self.answer(self.read_at(x));
        }
    }
}

impl ScalarSink for ScalarTokens<'_> {
    fn push(&mut self, c: char, span: (usize, usize)) {
        (self.previous, self.current) = (self.current, Some(span));
        self.start = self.next;
        self.next += c.len_utf8();
        while let Some(x) = self.asked_offset()
            && x < self.next
        {
            self.answer(self.read_at(x));
        }
    }
}

/// Where the cut writes its tokens and the units of its text layer, with
/// what lexing a text needs: the shapes, the placement of each store, and
/// one scratch for every text of the cut.
struct Written<'a> {
    tokens: Writer<crate::token::Token>,
    text: Writer<SuperToken>,
    shapes: &'a ShapeSet,
    place: &'a Placement,
    scratch: LexScratch,
}

impl Written<'_> {
    /// The standard cut's tokens over the text of the comment `start..end`
    /// after its `#`.
    fn comment(&mut self, bytes: &[u8], start: usize, end: usize) -> Result<(), SpillError> {
        if end > start + 1 {
            words_written(&mut self.tokens, &mut self.text, &bytes[start + 1..end], self.shapes, self.place, &mut self.scratch, |s, e| (start + 1 + s, start + 1 + e))?;
        }
        Ok(())
    }

    /// The standard cut's tokens over the bytes `start..end` of a directive
    /// or a marker.
    fn markup(&mut self, bytes: &[u8], start: usize, end: usize) -> Result<(), SpillError> {
        words_written(&mut self.tokens, &mut self.text, &bytes[start..end], self.shapes, self.place, &mut self.scratch, |s, e| (start + s, start + e))
    }

    /// The standard cut's tokens over the text of the scalar `node`, each
    /// placed on the bytes from which it was read as the scalar is read
    /// again from `bytes`.
    fn scalar(&mut self, bytes: &[u8], node: &NodeRecord) -> Result<(), ReadError> {
        let Some(start) = node.scalar_start() else { return Ok(()) };
        let value = scalar_text(bytes, node);
        if value.is_empty() {
            return Ok(());
        }
        let base = self.tokens.len();
        let sub = self.scratch.lex::<Standard>(value.as_bytes(), self.shapes, self.place)?;
        let mut placer = ScalarTokens::new(sub, base, &mut self.tokens, (node.start, node.end));
        read_scalar(bytes, &start, &mut placer).map_err(Refusal::read_error)?;
        placer.finish();
        units_written(&mut self.text, &self.tokens, sub, value.as_bytes(), base);
        Ok(())
    }
}

/// The cut's tokens and the units of its text layer, in the order of their
/// bytes. They are counted first, then written into stores made at those
/// counts. A head is a key, a value, an anchor, an alias, a tag or a
/// comment. A string's head is followed by the standard cut's tokens over
/// its text, each placed on the bytes from which it was read, and a comment's by
/// the standard cut's tokens over its text after its `#`. The directives and
/// markers are the standard cut's tokens over their bytes. A comment in a
/// block scalar's header comes before the scalar's words. Every text is
/// lexed into one scratch for the whole cut.
///
/// # Errors
///
/// `TREX_SPILL` has a value it does not take, a spill file could not be
/// made, or a scalar does not read again from `bytes`.
fn cut_tokens(bytes: &[u8], shapes: &ShapeSet, stream: &Stream, place: &Placement) -> Result<(Store<crate::token::Token>, Store<SuperToken>), ReadError> {
    let mut scratch = LexScratch::default();
    let (mut tokens, mut units) = (0usize, 0usize);
    for piece in Pieces::new(stream) {
        let (t, u) = match piece {
            Piece::Head { kind, start, end, of } => {
                let (t, u) = match of {
                    Of::Node(k) if kind == TokenKind::Json(ValueKind::Str) => {
                        let value = scalar_text(bytes, &stream.records[k]);
                        if value.is_empty() { (0, 0) } else { word_counts(value.as_bytes(), shapes, place, &mut scratch)? }
                    }
                    Of::Comment(_) if end > start + 1 => word_counts(&bytes[start + 1..end], shapes, place, &mut scratch)?,
                    Of::Node(_) | Of::Anchor(_) | Of::Tag(_) | Of::Comment(_) => (0, 0),
                };
                (t + 1, u)
            }
            Piece::Markup { start, end } => word_counts(&bytes[start..end], shapes, place, &mut scratch)?,
        };
        tokens += t;
        units += u;
    }
    let mut out = Written { tokens: Writer::placed(tokens, place)?, text: Writer::placed(units, place)?, shapes, place, scratch };
    let mut pieces = Pieces::new(stream).peekable();
    while let Some(piece) = pieces.next() {
        match piece {
            Piece::Head { kind, start, end, of } => {
                out.tokens.push(crate::token::Token::new(kind, start, end));
                match of {
                    Of::Node(k) if kind == TokenKind::Json(ValueKind::Str) => {
                        // A comment in a block scalar's header comes before
                        // the scalar's words, which follow the header.
                        while let Some(&Piece::Head { kind: comment, start: s, end: e, of: Of::Comment(_) }) = pieces.peek()
                            && s < end
                        {
                            pieces.next();
                            out.tokens.push(crate::token::Token::new(comment, s, e));
                            out.comment(bytes, s, e)?;
                        }
                        out.scalar(bytes, &stream.records[k])?;
                    }
                    Of::Comment(_) => out.comment(bytes, start, end)?,
                    Of::Node(_) | Of::Anchor(_) | Of::Tag(_) => {}
                }
            }
            Piece::Markup { start, end } => out.markup(bytes, start, end)?,
        }
    }
    let Written { tokens, text, .. } = out;
    Ok((tokens.finish()?, text.finish()?))
}

/// The heads around a token's position: one head's bytes and the node at
/// whose path it is.
struct Around {
    start: usize,
    end: usize,
    at: Option<usize>,
}

/// What a token of the cut reads: for a head, its kind and what it reads;
/// and the node at whose path it is, a token of the standard cut its head's,
/// none for a directive's or a marker's.
#[derive(Clone, Copy, Debug)]
struct Owner {
    head: Option<(TokenKind, Of)>,
    at: Option<usize>,
}

/// The node at which a comment outside every document is, where the stream
/// has no document.
const NO_OWNER: u64 = u64::MAX;

/// Gives `each` what each of `tokens` reads, in order, in `stream`. A head
/// is at the path of the node it reads, a comment at that of the collection
/// around it or of its document.
///
/// # Errors
///
/// Tokens other than the yaml cut's tokens of the stream's bytes;
/// `TREX_SPILL` has a value it does not take, or a store could not be
/// made, written or read.
fn owners(tokens: &[crate::token::Token], stream: &Stream, place: &Placement, mut each: impl FnMut(Owner)) -> Result<(), ReadError> {
    let comment_owners = stream.comment_owners(place)?;
    let mut heads = Pieces::new(stream)
        .filter_map(|piece| match piece {
            Piece::Head { kind, start, end, of } => {
                let at = match of {
                    Of::Node(k) | Of::Anchor(k) | Of::Tag(k) => Some(k),
                    Of::Comment(i) => match comment_owners[i] {
                        NO_OWNER => None,
                        k => Some(k as usize),
                    },
                };
                Some((kind, start, end, of, at))
            }
            Piece::Markup { .. } => None,
        })
        .peekable();
    // The heads around the token at hand, innermost last: a block scalar's
    // and a comment in its header at most.
    let mut around: Vec<Around> = Vec::new();
    for t in tokens {
        while around.last().is_some_and(|head| head.end <= t.start()) {
            around.pop();
        }
        if let Some(&(kind, start, end, of, at)) = heads.peek()
            && kind == t.kind
            && start == t.start()
            && end == t.end()
        {
            heads.next();
            around.push(Around { start, end, at });
            each(Owner { head: Some((kind, of)), at });
            continue;
        }
        if let TokenKind::Json(kind) = t.kind {
            return Err(format!("the {} token at byte {} is not one the yaml cut of these bytes makes", kind.name(), t.start()).into());
        }
        let at = around.last().filter(|head| t.start() >= head.start && t.end() <= head.end).and_then(|head| head.at);
        each(Owner { head: None, at });
    }
    Ok(())
}

/// The place of each of `tokens` in the stream in `bytes`: the path of the
/// node it reads, a key and every token of a key at its entry's path, an
/// anchor and a tag at their node's, a comment at the path of the mapping or
/// the sequence around it or else of its document, and a token inside a
/// string or a comment at its head's; none for a directive's or a marker's.
///
/// # Errors
///
/// Bytes that are not a YAML stream, tokens other than the yaml cut's tokens of
/// those bytes, or `TREX_SPILL` having a value it does not take, as
/// [`ReadError::Invalid`]; a store the system would not make, write or read,
/// as [`ReadError::Refused`].
pub fn places(tokens: &[crate::token::Token], bytes: &[u8]) -> Result<Places, ReadError> {
    places_with(tokens, bytes, &Placement::Measured)
}

/// [`places`], with `place` deciding where each store is kept.
///
/// # Errors
///
/// What [`places`] reports.
pub(crate) fn places_with(tokens: &[crate::token::Token], bytes: &[u8], place: &Placement) -> Result<Places, ReadError> {
    let stream = parse_with(bytes, place)?;
    let steps = stream.steps_with(bytes, place)?;
    let mut out = PlacesWriter::new(tokens.len(), false, place)?;
    owners(tokens, &stream, place, |owner| out.push(owner.at.map(|k| (k + 1, 0))))?;
    Ok(out.finish(steps)?)
}

/// A token whose value is none of what it reads.
const HEAD_NONE: u8 = 0;
/// A head whose value is the name the alias it reads names.
const HEAD_ALIAS: u8 = 1;
/// A head whose value is the text of the key or the scalar it reads.
const HEAD_TEXT: u8 = 2;
/// A head whose value is the name of the anchor it reads.
const HEAD_ANCHOR: u8 = 3;
/// A head whose value is the tag it reads, as the directives resolve it.
const HEAD_TAG: u8 = 4;
/// A head whose value is the text of the comment it reads.
const HEAD_COMMENT: u8 = 5;

/// What a token of a YAML reading reads for its value: a node's number, or
/// a comment's among the stream's comments, and how the value is read from
/// it. Its fields have a fixed layout in memory, so a store of them can go
/// to a spill file.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HeadAt {
    pub(crate) index: u64,
    pub(crate) read: u8,
}

impl HeadAt {
    /// What `owner` reads for its value.
    fn of(owner: Owner) -> HeadAt {
        let (index, read) = match owner.head {
            Some((TokenKind::Json(ValueKind::Alias), Of::Node(k))) => (k, HEAD_ALIAS),
            Some((TokenKind::Json(ValueKind::Name | ValueKind::Str | ValueKind::Bool), Of::Node(k))) => (k, HEAD_TEXT),
            Some((_, Of::Anchor(k))) => (k, HEAD_ANCHOR),
            Some((_, Of::Tag(k))) => (k, HEAD_TAG),
            Some((_, Of::Comment(i))) => (i, HEAD_COMMENT),
            Some((_, Of::Node(_))) | None => (0, HEAD_NONE),
        };
        HeadAt { index: index as u64, read }
    }
}

/// What each token of a YAML reading is worth, by its position in the stream: a
/// key's or a scalar's text, its lines folded and its escapes undone, an
/// anchor's and an alias's name, a tag as its directives resolve it and a
/// comment's text after its `#`. Only a head has one; a null and a number
/// have their bytes. The stream is kept with what each token reads, in a
/// store of one entry per token, and a value is read back from the bytes when
/// it is asked for.
#[derive(Clone, Debug)]
pub struct Values {
    stream: Stream,
    heads: Store<HeadAt>,
}

impl Values {
    /// The value of the token at `index`, where it is a head with one, read
    /// from `input`, the bytes from which the stream was read.
    #[must_use]
    pub fn get<'a>(&'a self, index: usize, input: &'a [u8]) -> Option<Cow<'a, str>> {
        let head = self.heads.get(index)?;
        let k = head.index as usize;
        match head.read {
            HEAD_ALIAS => self.stream.node(k, input).alias().map(|a| Cow::Owned(a.text)),
            HEAD_TEXT => self.stream.node(k, input).text(),
            HEAD_ANCHOR => self.stream.node(k, input).anchor().map(|a| Cow::Owned(a.text)),
            HEAD_TAG => tag_of(&self.stream, input, k).map(Cow::Owned),
            HEAD_COMMENT => {
                let comment = self.stream.comments[k];
                Some(String::from_utf8_lossy(&input[comment.start + 1..comment.end]))
            }
            _ => None,
        }
    }
}

/// The value of each of `tokens` in the stream in `bytes`.
///
/// # Errors
///
/// Bytes that are not a YAML stream, tokens other than the yaml cut's tokens of
/// those bytes, or `TREX_SPILL` having a value it does not take, as
/// [`ReadError::Invalid`]; a store the system would not make, write or read,
/// as [`ReadError::Refused`].
pub fn values(tokens: &[crate::token::Token], bytes: &[u8]) -> Result<Values, ReadError> {
    values_with(tokens, bytes, &Placement::Measured)
}

/// [`values`], with `place` deciding where each store is kept.
///
/// # Errors
///
/// What [`values`] reports.
pub(crate) fn values_with(tokens: &[crate::token::Token], bytes: &[u8], place: &Placement) -> Result<Values, ReadError> {
    let stream = parse_with(bytes, place)?;
    let mut heads: Writer<HeadAt> = Writer::placed(tokens.len(), place)?;
    owners(tokens, &stream, place, |owner| {
        heads.push(HeadAt::of(owner));
    })?;
    Ok(Values { stream, heads: heads.finish()? })
}

/// One event in the YAML test suite's notation.
#[must_use]
pub fn event_line(event: &Event) -> String {
    fn props(anchor: Option<&Name>, tag: Option<&Tag>) -> String {
        let mut out = String::new();
        if let Some(a) = anchor {
            out.push_str(" &");
            out.push_str(&a.text);
        }
        if let Some(t) = tag {
            out.push_str(" <");
            out.push_str(&t.resolved);
            out.push('>');
        }
        out
    }
    match &event.kind {
        EventKind::StreamStart => "+STR".to_string(),
        EventKind::StreamEnd => "-STR".to_string(),
        EventKind::DocumentStart { explicit } => if *explicit { "+DOC ---" } else { "+DOC" }.to_string(),
        EventKind::DocumentEnd { explicit } => if *explicit { "-DOC ..." } else { "-DOC" }.to_string(),
        EventKind::MappingStart { flow, anchor, tag } => format!("+MAP{}{}", if *flow { " {}" } else { "" }, props(anchor.as_ref(), tag.as_ref())),
        EventKind::MappingEnd => "-MAP".to_string(),
        EventKind::SequenceStart { flow, anchor, tag } => format!("+SEQ{}{}", if *flow { " []" } else { "" }, props(anchor.as_ref(), tag.as_ref())),
        EventKind::SequenceEnd => "-SEQ".to_string(),
        EventKind::Scalar { style, anchor, tag, value } => {
            let text = value.text.replace('\\', "\\\\").replace('\u{08}', "\\b").replace('\n', "\\n").replace('\r', "\\r").replace('\t', "\\t");
            format!("=VAL{} {}{text}", props(anchor.as_ref(), tag.as_ref()), style.indicator())
        }
        EventKind::Alias { name } => format!("=ALI *{}", name.text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::supertoken::UnitFold;

    /// One round of where the scanner of the stream `TREX_YAML_FIXTURE` names
    /// spends its time, for a runner that calls it once a round and reads the
    /// box's load around each call: the scanner's tokens alone and the whole
    /// parse, ten times each, and a copy of the stream's bytes ten times as
    /// the control, in an order the round `TREX_ROUND` names rotates. Each arm
    /// prints its milliseconds.
    #[test]
    #[ignore = "a timing round over a fixture named by TREX_YAML_FIXTURE and TREX_ROUND"]
    fn where_the_scanner_spends_its_time() {
        let path = std::env::var("TREX_YAML_FIXTURE").expect("TREX_YAML_FIXTURE names the YAML stream to time");
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let bytes = std::fs::read(&path).expect("the fixture reads");
        let place = Placement::Measured;
        let scan = || {
            let mut scanner = Scanner::new(&bytes, &place, BLOCK);
            loop {
                let token = scanner.next().map_err(|r| r.message()).expect("scans");
                if token.tok == Tok::StreamEnd {
                    break;
                }
            }
        };
        // An arm: its label, and what it runs.
        type Arm<'a> = (&'static str, Box<dyn Fn() + 'a>);
        let arms: [Arm<'_>; 3] = [
            ("scanner tokens", Box::new(|| {
                for _ in 0..10 {
                    scan();
                }
            })),
            ("parse", Box::new(|| {
                for _ in 0..10 {
                    drop(std::hint::black_box(parse_with(&bytes, &place).expect("parses")));
                }
            })),
            ("copy", Box::new(|| {
                for _ in 0..10 {
                    drop(std::hint::black_box(bytes.clone()));
                }
            })),
        ];
        for k in 0..arms.len() {
            let (label, arm) = &arms[(round + k) % arms.len()];
            let clock = std::time::Instant::now();
            arm();
            println!("arm\t{label}\t{:.3}", clock.elapsed().as_secs_f64() * 1e3);
        }
    }

    /// Where the `yaml` cut of the file `TREX_YAML_FIXTURE` names spends its
    /// time: the parse, the steps, the folds, the tokens, one pass of the
    /// standard lex over every scalar, comment and markup piece, and the
    /// whole cut. Ignored: it reads a file and prints, and asserts nothing.
    #[test]
    #[ignore = "a timing over a fixture named by TREX_YAML_FIXTURE"]
    fn where_a_cut_spends_its_time() {
        let path = std::env::var("TREX_YAML_FIXTURE").expect("TREX_YAML_FIXTURE names the YAML stream to time");
        let bytes = std::fs::read(&path).expect("the fixture reads");
        let shapes = ShapeSet::new();
        let place = Placement::Measured;
        let stream = parse_with(&bytes, &place).expect("parses");
        let time = |label: &str, mut f: Box<dyn FnMut()>| {
            let mut best = f64::MAX;
            for _ in 0..5 {
                let clock = std::time::Instant::now();
                f();
                best = best.min(clock.elapsed().as_secs_f64() * 1e3);
            }
            println!("{label}\t{best:.3} ms");
        };
        time("parse_with", Box::new(|| {
            std::hint::black_box(parse_with(&bytes, &place).expect("parses"));
        }));
        time("steps_with", Box::new(|| {
            std::hint::black_box(stream.steps_with(&bytes, &place).expect("steps"));
        }));
        time("cut_folds", Box::new(|| {
            let mut texts = TextsBuilder::default();
            std::hint::black_box(cut_folds(&bytes, &stream, &mut texts, &place).expect("folds"));
        }));
        time("cut_tokens", Box::new(|| {
            std::hint::black_box(cut_tokens(&bytes, &shapes, &stream, &place).expect("tokens"));
        }));
        time("one lex of every scalar, comment and markup piece", Box::new(|| {
            let mut scratch = LexScratch::default();
            let mut n = 0usize;
            for piece in Pieces::new(&stream) {
                match piece {
                    Piece::Head { kind, start, end, of } => match of {
                        Of::Node(k) if kind == TokenKind::Json(ValueKind::Str) => {
                            let value = scalar_text(&bytes, &stream.records[k]);
                            n += scratch.lex::<Standard>(value.as_bytes(), &shapes, &place).expect("lexes").len();
                        }
                        Of::Comment(_) if end > start + 1 => n += scratch.lex::<Standard>(&bytes[start + 1..end], &shapes, &place).expect("lexes").len(),
                        Of::Node(_) | Of::Anchor(_) | Of::Tag(_) | Of::Comment(_) => {}
                    },
                    Piece::Markup { start, end } => n += scratch.lex::<Standard>(&bytes[start..end], &shapes, &place).expect("lexes").len(),
                }
            }
            std::hint::black_box(n);
        }));
        time("lex of the whole input", Box::new(|| {
            std::hint::black_box(crate::lexer::lex_stored_as::<Standard>(&bytes, &shapes, &place).expect("lexes"));
        }));
        time("cut_stream (the lens's cut)", Box::new(|| {
            std::hint::black_box(cut_stream(&bytes, &shapes, &stream, &place).expect("cuts"));
        }));
        println!("{} bytes, {} nodes, {} threads", bytes.len(), stream.records.len(), std::thread::available_parallelism().map_or(1, std::num::NonZero::get));
    }

    /// Where one reading of the stream `TREX_YAML_FIXTURE` names spends its
    /// time, each arm the best of five: the text check, the scanner's tokens
    /// alone, the parser's events alone, the counting pass, the writing pass
    /// and the whole parse; then the parser's events over streams of the
    /// fixture's size made of one shape each, so the cost of a plain scalar's
    /// byte, of a mapping's entry, of a sequence's item, of a flow
    /// collection, of a quoted scalar, of a comment and of a block scalar's
    /// line is read on its own; and the cost every reading has, from small
    /// streams read 20,000 times. Ignored: it reads a file and prints, and
    /// asserts nothing.
    #[test]
    #[ignore = "a timing over a fixture named by TREX_YAML_FIXTURE"]
    fn where_a_pass_spends_its_time() {
        let path = std::env::var("TREX_YAML_FIXTURE").expect("TREX_YAML_FIXTURE names the YAML stream to time");
        let bytes = std::fs::read(&path).expect("the fixture reads");
        let place = Placement::Measured;
        let best = |mut f: Box<dyn FnMut() + '_>| {
            let mut best = f64::MAX;
            for _ in 0..5 {
                let clock = std::time::Instant::now();
                f();
                best = best.min(clock.elapsed().as_secs_f64() * 1e3);
            }
            best
        };
        let report = |label: &str, ms: f64, bytes: usize, units: usize| {
            let per_unit = if units == 0 { 0.0 } else { ms * 1e6 / units as f64 };
            println!("{label}\t{ms:.3} ms\t{:.2} ns/byte\t{per_unit:.0} ns/unit\t{bytes} bytes\t{units} units", ms * 1e6 / bytes as f64);
        };
        let tokens = |b: &[u8]| -> usize {
            let mut scanner = Scanner::new(b, &place, BLOCK);
            let mut count = 0;
            loop {
                let token = scanner.next().map_err(|r| r.message()).expect("scans");
                count += 1;
                if token.tok == Tok::StreamEnd {
                    return count;
                }
            }
        };
        let events = |b: &[u8]| -> usize {
            let mut parser = Parser::new(b, &place, BLOCK);
            let mut count = 0;
            while let Some(event) = parser.next_event().map_err(|r| r.message()).expect("parses") {
                std::hint::black_box(&event);
                count += 1;
            }
            count
        };
        let counted = |b: &[u8]| -> (Pass, usize, usize) {
            let mut counting = Builder::new(b, Pass::counting(&place), &place, BLOCK);
            let (comments, markers, refused) = read_into(b, &mut counting, Spans::Counting(0), Spans::Counting(0), &place, BLOCK).expect("reads");
            assert!(refused.is_none(), "the stream reads whole");
            (counting.kept, comments.len(), markers.len())
        };
        let n = bytes.len();
        let mut units = 0;
        report("check_text", best(Box::new(|| check_text(&bytes).map_err(|r| r.message()).expect("text"))), n, 0);
        report("the scanner's tokens", best(Box::new(|| units = tokens(&bytes))), n, units);
        report("the parser's events", best(Box::new(|| units = events(&bytes))), n, units);
        report(
            "counting pass",
            best(Box::new(|| {
                std::hint::black_box(counted(&bytes).1);
            })),
            n,
            units,
        );
        let mut writing = f64::MAX;
        for _ in 0..5 {
            let (kept, comments, markers) = counted(&bytes);
            let clock = std::time::Instant::now();
            let mut builder = Builder::new(&bytes, kept.writing(&place).expect("stores"), &place, BLOCK);
            let comments = Spans::Writing(Writer::placed(comments, &place).expect("comments"));
            let markers = Spans::Writing(Writer::placed(markers, &place).expect("markers"));
            let (comments, markers, refused) = read_into(&bytes, &mut builder, comments, markers, &place, BLOCK).expect("reads");
            assert!(refused.is_none(), "the stream reads whole");
            std::hint::black_box((builder.kept.finish().expect("stores").nodes.len(), comments.finish().expect("comments").len(), markers.finish().expect("markers").len()));
            writing = writing.min(clock.elapsed().as_secs_f64() * 1e3);
        }
        report("writing pass", writing, n, units);
        report(
            "parse_with",
            best(Box::new(|| {
                std::hint::black_box(parse_with(&bytes, &place).expect("parses"));
            })),
            n,
            units,
        );
        // Streams of the fixture's size, each of one shape, its k-th piece
        // made by `piece`.
        let shaped = |label: &str, head: &str, piece: &dyn Fn(usize) -> String| {
            let mut text = head.to_string();
            let mut k = 0;
            while text.len() < n {
                text.push_str(&piece(k));
                k += 1;
            }
            let mut units = 0;
            let ms = best(Box::new(|| units = events(text.as_bytes())));
            report(label, ms, text.len(), units);
        };
        shaped("one plain scalar of x", "", &|_| "x".repeat(64));
        shaped("mapping entries k: value", "", &|k| format!("k{k}: value\n"));
        shaped("sequence items - item", "", &|_| "- item\n".to_string());
        shaped("nested mappings two deep", "", &|k| format!("k{k}:\n  a: 1\n  b: 2\n"));
        shaped("flow sequences - [a, b, c]", "", &|_| "- [a, b, c]\n".to_string());
        shaped("double-quoted values", "", &|k| format!("k{k}: \"a quoted value\"\n"));
        shaped("comments", "a: 1\n", &|_| "# a comment on its own line\n".to_string());
        shaped("a literal block scalar's lines", "|\n", &|_| "  a line of the block scalar\n".to_string());
        // What a reading costs whatever the stream's size, from a small
        // stream read 20,000 times. Each arm's time is that of the 20,000
        // readings.
        let fixed = |label: &str, doc: &[u8]| {
            let mut made = 0usize;
            let ms = best(Box::new(|| {
                for _ in 0..20_000 {
                    made += match std::hint::black_box(parse_with(doc, &place)) {
                        Ok(stream) => stream.records.len(),
                        Err(ReadError::Invalid(why)) => why.len(),
                        Err(ReadError::Refused { words, .. }) => panic!("{words}"),
                    };
                }
            }));
            std::hint::black_box(made);
            report(label, ms, doc.len() * 20_000, 0);
        };
        fixed("20,000 readings of a refused a: b: c", b"a: b: c\n");
        fixed("20,000 readings of a: 1", b"a: 1\n");
        fixed("20,000 readings of {a: [1, 2]} with a comment", b"# c\n{a: [1, 2]}\n");
        println!("{n} bytes, {} threads", std::thread::available_parallelism().map_or(1, std::num::NonZero::get));
    }

    /// The corpus directory, and every YAML stream under it by path, those
    /// named `.yaml` or `.yml`, in order.
    fn corpus_yaml_streams() -> (std::path::PathBuf, Vec<std::path::PathBuf>) {
        let root = crate::oracle::corpus_dir();
        let mut paths = Vec::new();
        let mut pending = vec![root.clone()];
        while let Some(dir) = pending.pop() {
            let entries = std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
            for entry in entries {
                let path = entry.expect("an entry of the corpus").path();
                if path.is_dir() {
                    pending.push(path);
                } else if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("yaml") || ext.eq_ignore_ascii_case("yml")) {
                    paths.push(path);
                }
            }
        }
        paths.sort();
        (root, paths)
    }

    /// Every YAML stream under the corpus directory, read, as one line each:
    /// its path under the corpus, a hash of the stream its reading gives or
    /// the refusal, and how far [`extent`] reads it or why it could not. The
    /// hash covers every field of every node, document, comment and marker,
    /// the table and the depth. Two runs over the same reader print the same
    /// lines, so a change to the reader is checked by comparing a run before
    /// it with a run after. Ignored: it reads the corpus and prints, and
    /// asserts nothing.
    #[test]
    #[ignore = "a listing of every YAML stream of the corpus, hashed"]
    fn every_yaml_stream_of_the_corpus_as_a_hash_of_its_reading() {
        use std::hash::{Hash, Hasher};
        let (root, paths) = corpus_yaml_streams();
        for path in &paths {
            let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let read = match parse_with(&bytes, &Placement::Measured) {
                Ok(stream) => {
                    let mut hasher = std::hash::DefaultHasher::new();
                    format!("{} {} {} {} {} {}", stream.depth, stream.records.len(), stream.documents.len(), stream.comments.len(), stream.markers.len(), stream.table.len()).hash(&mut hasher);
                    for record in stream.records.iter() {
                        format!("{record:?}").hash(&mut hasher);
                    }
                    for document in stream.documents.iter() {
                        format!("{document:?}").hash(&mut hasher);
                    }
                    for span in stream.comments.iter().chain(stream.markers.iter()) {
                        format!("{span:?}").hash(&mut hasher);
                    }
                    for b in stream.table.iter() {
                        b.hash(&mut hasher);
                    }
                    format!("{:016x}", hasher.finish())
                }
                Err(why) => format!("refused: {why}"),
            };
            let reach = match extent(&bytes) {
                Ok(reach) => reach.to_string(),
                Err(why) => format!("no extent: {why}"),
            };
            let name = path.strip_prefix(&root).unwrap_or(path).to_string_lossy().replace('\\', "/");
            println!("{name}\t{read}\t{reach}");
        }
        println!("{} streams", paths.len());
    }

    /// The time [`parse_with`] takes over each YAML stream under the corpus
    /// directory, one line each: its path under the corpus, its bytes, and
    /// the best time of one reading in nanoseconds, a refusal's time
    /// included. A small stream is read many times in a round, so a round
    /// takes about a millisecond, and the best of five rounds is kept.
    /// Ignored: it reads the corpus and prints, and asserts nothing.
    #[test]
    #[ignore = "a timing of every YAML stream of the corpus"]
    fn every_yaml_stream_of_the_corpus_timed() {
        let (root, paths) = corpus_yaml_streams();
        let place = Placement::Measured;
        let mut total = 0.0;
        for path in &paths {
            let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let name = path.strip_prefix(&root).unwrap_or(path).to_string_lossy().replace('\\', "/");
            let mut made = 0usize;
            let mut once = || {
                made += match std::hint::black_box(parse_with(&bytes, &place)) {
                    Ok(stream) => stream.records.len(),
                    Err(ReadError::Invalid(why)) => why.len(),
                    Err(ReadError::Refused { words, .. }) => panic!("{name}: {words}"),
                };
            };
            let clock = std::time::Instant::now();
            once();
            let reps = (1e-3 / clock.elapsed().as_secs_f64().max(1e-7)).clamp(1.0, 10_000.0) as usize;
            let mut best = f64::MAX;
            for _ in 0..5 {
                let clock = std::time::Instant::now();
                for _ in 0..reps {
                    once();
                }
                best = best.min(clock.elapsed().as_secs_f64() / reps as f64);
            }
            std::hint::black_box(made);
            total += best;
            println!("{name}\t{}\t{:.0}", bytes.len(), best * 1e9);
        }
        println!("{} streams, {:.3} ms in all", paths.len(), total * 1e3);
    }

    /// The path of every node of `stream`, read from `b`, written out, in
    /// the stream's order.
    fn paths_of(stream: &Stream, b: &[u8]) -> Vec<String> {
        let steps = stream.steps(b).expect("the steps are written");
        (0..stream.len()).map(|k| Steps::path(&steps, k + 1).text()).collect()
    }

    fn lines(b: &[u8]) -> Result<Vec<String>, ReadError> {
        events(b).map(|events| events.iter().map(event_line).collect())
    }

    #[test]
    fn a_stream_reads_to_its_events() {
        assert_eq!(
            lines(b"key: [a, 'b']\n").expect("reads"),
            ["+STR", "+DOC", "+MAP", "=VAL :key", "+SEQ []", "=VAL :a", "=VAL 'b", "-SEQ", "-MAP", "-DOC", "-STR"]
        );
        assert!(lines(b"a: 1\n- b\n").is_err(), "a sequence entry where the mapping's next key belongs");
        assert!(lines(b"a: 1\n%b: 2\n").is_err(), "a directive inside a document");
    }

    /// Every test of the YAML test suite gives the events its test.event
    /// names, and every test it marks an error is refused.
    #[test]
    fn every_test_of_the_suite_gives_its_events() {
        let base = crate::oracle::source_dir("yaml-test-suite");
        let mut tests: Vec<std::path::PathBuf> = Vec::new();
        let mut dirs = vec![base.clone()];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", dir.display())) {
                let path = entry.expect("a directory entry").path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.file_name().is_some_and(|n| n == "in.yaml") {
                    tests.push(dir.clone());
                }
            }
        }
        tests.sort();
        let mut problems: Vec<String> = Vec::new();
        let mut read = 0usize;
        let mut refused = 0usize;
        for test in &tests {
            let name = test.strip_prefix(&base).expect("under the suite").to_string_lossy().replace('\\', "/");
            let title = std::fs::read_to_string(test.join("===")).unwrap_or_else(|e| panic!("{name}: {e}"));
            let input = std::fs::read(test.join("in.yaml")).unwrap_or_else(|e| panic!("{name}: {e}"));
            let error = test.join("error").exists();
            match (lines(&input), error) {
                (Err(ReadError::Invalid(_refused)), true) => refused += 1,
                (Err(ReadError::Refused { words, .. }), _) => problems.push(format!("{name} ({}): the system refused the reading: {words}", title.trim())),
                (Ok(_read), true) => problems.push(format!("{name} ({}): reads an error test", title.trim())),
                (Err(ReadError::Invalid(why)), false) => problems.push(format!("{name} ({}): refuses a valid test: {why}", title.trim())),
                (Ok(got), false) => {
                    let want: Vec<String> = std::fs::read_to_string(test.join("test.event")).unwrap_or_else(|e| panic!("{name}: {e}")).lines().map(str::to_string).collect();
                    match (0..got.len().max(want.len())).find(|&k| got.get(k) != want.get(k)) {
                        None => read += 1,
                        Some(k) => problems.push(format!("{name} ({}): event {k} is {:?} where the suite gives {:?}", title.trim(), got.get(k), want.get(k))),
                    }
                }
            }
        }
        assert!(problems.is_empty(), "{} of {} tests differ from the suite ({read} read the same, {refused} refused):\n{}", problems.len(), tests.len(), problems.join("\n"));
        assert_eq!(tests.len(), 402, "the suite's tests");
    }

    /// Every scalar of the suite's valid tests and the corpus's YAML streams
    /// reads again from its record to the end the scanner found, and its
    /// text, borrowed where its bytes hold it as they are, is the text read
    /// again.
    #[test]
    fn every_scalar_reads_again_to_its_end_and_its_text() {
        let base = crate::oracle::source_dir("yaml-test-suite");
        let mut inputs: Vec<(String, Vec<u8>)> = Vec::new();
        let mut dirs = vec![base.clone()];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", dir.display())) {
                let path = entry.expect("a directory entry").path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.file_name().is_some_and(|n| n == "in.yaml") && !dir.join("error").exists() {
                    let name = dir.strip_prefix(&base).expect("under the suite").to_string_lossy().replace('\\', "/");
                    inputs.push((name, std::fs::read(&path).expect("reads")));
                }
            }
        }
        for source in ["loghub", "small", "schemastore"] {
            for dump in crate::oracle::dumps_of(source, |format| format == "yaml") {
                inputs.push((format!("{source} {}", dump.name), dump.data()));
            }
        }
        let mut problems: Vec<String> = Vec::new();
        let mut scalars = 0usize;
        let mut borrowed = 0usize;
        for (name, b) in &inputs {
            let stream = parse(b).unwrap_or_else(|why| panic!("{name}: {why}"));
            for k in 0..stream.len() {
                let kept = stream.records[k];
                let Some(start) = kept.scalar_start() else { continue };
                scalars += 1;
                let text = stream.node(k, b).text().expect("a scalar has a text");
                borrowed += usize::from(matches!(text, Cow::Borrowed(_)));
                let mut again = String::new();
                match read_scalar(b, &start, &mut again) {
                    Ok(end) if end == kept.end && text == again => {}
                    Ok(end) => problems.push(format!("{name}: the scalar at byte {} reads again as {again:?} to byte {end}, its text {text:?} to byte {}", kept.start, kept.end)),
                    Err(why) => problems.push(format!("{name}: the scalar at byte {} is refused when read again: {}", kept.start, why.message())),
                }
            }
        }
        assert!(problems.is_empty(), "{} of {scalars} scalars read again otherwise:\n{}", problems.len(), problems.join("\n"));
        assert_eq!((inputs.len(), scalars, borrowed), (1243, 85_109, 84_771), "the inputs, the scalars read, and the texts borrowed from the bytes");
    }

    /// Each character of a scalar comes with the bytes that spell it: a line
    /// break folded to a space with the break's, an escape and a doubled
    /// quote with all of theirs, a kept CRLF break with both, and a break
    /// the input's end makes with none, at the end.
    #[test]
    fn a_scalars_characters_come_with_the_bytes_that_spell_them() {
        let read = |b: &[u8]| -> Vec<(char, (usize, usize))> {
            let mut scanner = Scanner::new(b, &Placement::Measured, BLOCK);
            loop {
                let token = scanner.next().expect("scans");
                if let Tok::Scalar(from) = token.tok {
                    let mut again = Built::default();
                    assert_eq!(read_scalar(b, &from, &mut again).expect("reads again"), token.end);
                    let mut at = 0;
                    return again
                        .text
                        .chars()
                        .map(|c| {
                            let span = again.spans[at];
                            at += c.len_utf8();
                            (c, span)
                        })
                        .collect();
                }
            }
        };
        assert_eq!(read(b"a\r\n b"), [('a', (0, 1)), (' ', (1, 3)), ('b', (4, 5))]);
        assert_eq!(read(b"\"a\\tb\\\n  c\""), [('a', (1, 2)), ('\t', (2, 4)), ('b', (4, 5)), ('c', (9, 10))]);
        assert_eq!(read(b"'it''s\n\n  x'"), [('i', (1, 2)), ('t', (2, 3)), ('\'', (3, 5)), ('s', (5, 6)), ('\n', (7, 8)), ('x', (10, 11))]);
        assert_eq!(read(b"|+\r\n a\r\n\r\n"), [('a', (5, 6)), ('\n', (6, 8)), ('\n', (8, 10))]);
        assert_eq!(read(b">\n a\n b"), [('a', (3, 4)), (' ', (4, 5)), ('b', (6, 7)), ('\n', (7, 7))]);
        assert_eq!(read(b"|+\n  a\n "), [('a', (5, 6)), ('\n', (6, 7)), ('\n', (8, 8))]);
    }

    fn shown(cutting: &Cutting, bytes: &[u8]) -> Vec<String> {
        cutting.flat_tokens().iter().filter(|t| t.kind != TokenKind::Whitespace).map(|t| format!("{} {}", t.kind.name(), String::from_utf8_lossy(&bytes[t.start()..t.end()]))).collect()
    }

    /// The YAML fold `fold` is.
    fn as_yaml(fold: UnitFold<'_>) -> Fold<'_> {
        match fold {
            UnitFold::Yaml(fold) => fold,
            other => panic!("{other:?} is not a YAML fold"),
        }
    }

    /// The YAML fold of unit `k` of `folds`, with its texts read from
    /// `bytes`.
    fn yaml_fold<'a>(folds: &'a supertoken::Folds, k: usize, bytes: &'a [u8]) -> Fold<'a> {
        as_yaml(folds.get(k, bytes).expect("a fold for the unit"))
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(a, b)| ((*a).to_string(), (*b).to_string())).collect()
    }

    fn placed(tokens: &[crate::token::Token], bytes: &[u8]) -> Vec<String> {
        let at = places(tokens, bytes).expect("places");
        (0..at.len()).map(|i| at.get(i).map_or(String::new(), |p| p.path.text())).collect()
    }

    /// The spans `pattern` matches over `bytes` read through the yaml lens.
    fn spans(bytes: &[u8], pattern: &str) -> Vec<(usize, usize)> {
        let reading = crate::lens::read(bytes, &crate::lens::parse("yaml").expect("a lens")).expect("reads");
        let parsed = crate::parse(pattern).expect(pattern);
        crate::engine::scan_reading(&parsed, &reading).expect(pattern).into_iter().map(|s| (s.start as usize, s.end as usize)).collect()
    }

    #[test]
    fn the_cut_gives_one_token_a_key_or_a_value_with_the_text_cut_inside_strings() {
        let b = b"user:\n  name: alice smith\n  tags: [a, \"b c\"]\n  age: 30\n  ok: true\n  x: ~\n  e:\n";
        let cutting = cut_as(b, &ShapeSet::new()).expect("cuts");
        assert_eq!(
            shown(&cutting, b),
            [
                "name user", "name name", "string alice smith", "word alice", "word smith", "name tags", "string a", "word a", "string \"b c\"", "word b", "word c", "name age",
                "number 30", "name ok", "boolean true", "name x", "null ~", "name e",
            ],
            "an empty value has no bytes, so no token"
        );
        assert_eq!(
            placed(cutting.flat_tokens(), b),
            [
                "/0/user", "/0/user/name", "/0/user/name", "/0/user/name", "/0/user/name", "/0/user/name", "/0/user/tags", "/0/user/tags/0", "/0/user/tags/0",
                "/0/user/tags/1", "/0/user/tags/1", "/0/user/tags/1", "/0/user/tags/1", "/0/user/age", "/0/user/age", "/0/user/ok", "/0/user/ok", "/0/user/x",
                "/0/user/x", "/0/user/e",
            ],
            "a key and its value at the entry's path, the words inside a string at the string's"
        );
        // The document is the partition; the mappings, the sequences, the
        // entries and the text's groupings are the layers.
        assert_eq!(cutting.supertokens.iter().map(|u| u.role).collect::<Vec<_>>(), [Role::Record]);
        assert_eq!(fold_pairs(&yaml_fold(&cutting.folds, 0, b)), pairs(&[("line", "1"), ("path", "/0"), ("type", "object"), ("len", "1"), ("keys", "1"), ("bytes", "77")]));
        let names: Vec<(&str, usize)> = cutting.layers.iter().take(3).map(|l| (l.name.as_ref(), l.units.len())).collect();
        assert_eq!(names, [("objects", 2), ("arrays", 1), ("members", 7)]);
        assert_eq!(cutting.layers[3].name, "text");
        assert_eq!(fold_pairs(&yaml_fold(&cutting.layers[0].folds, 1, b)), pairs(&[("path", "/0/user"), ("len", "6"), ("keys", "6"), ("depth", "1"), ("bytes", "69")]));
        assert_eq!(fold_pairs(&yaml_fold(&cutting.layers[1].folds, 0, b)), pairs(&[("path", "/0/user/tags"), ("len", "2"), ("depth", "2"), ("bytes", "10")]));
        assert_eq!(fold_pairs(&yaml_fold(&cutting.layers[2].folds, 1, b)), pairs(&[("path", "/0/user/name"), ("name", "name"), ("type", "string"), ("depth", "2"), ("bytes", "17")]));
        assert_eq!(fold_pairs(&yaml_fold(&cutting.layers[2].folds, 6, b)), pairs(&[("path", "/0/user/e"), ("name", "e"), ("type", "null"), ("depth", "2"), ("bytes", "2")]));
        // A plain key is the span of the bytes that spell it.
        let supertoken::Folds::Yaml(Folds { kept: Kept::Members(records), .. }) = &cutting.layers[2].folds else { panic!("the entries' folds") };
        assert!(records.iter().all(|r| r.name.from == Text::BYTES), "{records:?}");
        assert_eq!(cutting.layout, Some(Layout::Yaml(YamlLayout { root: Kind::Object, depth: 3, documents: 1 })));
        // A head's value is its text; a number and a null carry their bytes.
        let worth = values(cutting.flat_tokens(), b).expect("values");
        assert_eq!(
            [worth.get(0, b).as_deref(), worth.get(2, b).as_deref(), worth.get(9, b).as_deref(), worth.get(14, b).as_deref(), worth.get(16, b).as_deref(), worth.get(18, b).as_deref()],
            [Some("user"), Some("alice smith"), Some("b c"), None, Some("true"), None]
        );
        assert_eq!(cut_as(b"a: [1\n", &ShapeSet::new()).expect_err("an open sequence"), "a `,` or a `]` expected at byte 6".into());
    }

    #[test]
    fn documents_anchors_aliases_tags_and_comments_take_their_places() {
        let b = b"# lead\n--- &r\na: &x 1   # one\nb: *x\nc: !!str 123\nd: !!int \"42\"\n? [k, {j: 2}]\n: v\n...\n--- !e\n- x\n";
        let cutting = cut_as(b, &ShapeSet::new()).expect("cuts");
        let at = places(cutting.flat_tokens(), b).expect("places");
        let listed: Vec<String> = cutting
            .flat_tokens()
            .iter()
            .enumerate()
            .map(|(i, t)| (t, at.get(i)))
            .filter(|(t, place)| t.kind != TokenKind::Whitespace && place.is_some())
            .map(|(t, place)| format!("{} {} @{}", t.kind.name(), String::from_utf8_lossy(&b[t.start()..t.end()]), place.map_or(String::new(), |p| p.path.text())))
            .collect();
        assert_eq!(
            listed,
            [
                "comment # lead @/0",
                "word lead @/0",
                "anchor &r @/0",
                "name a @/0/a",
                "anchor &x @/0/a",
                "number 1 @/0/a",
                "comment # one @/0",
                "word one @/0",
                "name b @/0/b",
                "alias *x @/0/b",
                "name c @/0/c",
                "tag !!str @/0/c",
                "string 123 @/0/c",
                "number 123 @/0/c",
                "name d @/0/d",
                "tag !!int @/0/d",
                "number \"42\" @/0/d",
                "name k @/0/[k, {j: 2}]",
                "name j @/0/[k, {j: 2}]",
                "name 2 @/0/[k, {j: 2}]",
                "string v @/0/[k, {j: 2}]",
                "word v @/0/[k, {j: 2}]",
                "tag !e @/1",
                "string x @/1/0",
                "word x @/1/0",
            ],
            "a tag's type wins, a key's every scalar is a name, and a comment is at the collection around it or its document"
        );
        // The markers and their tokens have no place.
        let markers = [(7, 10), (81, 84), (85, 88)];
        assert!(cutting.flat_tokens().iter().enumerate().filter(|&(i, _)| at.get(i).is_none()).all(|(_, t)| markers.iter().any(|&(s, e)| t.start() >= s && t.end() <= e)));
        assert_eq!(cut_as(b, &ShapeSet::new()).expect("cuts").supertokens.len(), 2);
        let records: Vec<Vec<(String, String)>> = cutting.folds.iter(b).map(|f| fold_pairs(&as_yaml(f))).collect();
        assert_eq!(
            records,
            [
                pairs(&[("line", "2"), ("path", "/0"), ("type", "object"), ("len", "5"), ("keys", "5"), ("bytes", "77")]),
                pairs(&[("line", "10"), ("path", "/1"), ("type", "array"), ("len", "1"), ("keys", "0"), ("bytes", "10")]),
            ]
        );
        // An entry's name, its value's kind, its tag, its anchor and its path.
        type Entry<'a> = (String, &'a str, Option<String>, Option<String>, String);
        let members: Vec<Entry> = cutting.layers[2]
            .folds
            .iter(b)
            .map(|f| {
                let fold = as_yaml(f);
                (fold.name().map_or(String::new(), str::to_string), fold.kind().name(), fold.tag().map(str::to_string), fold.anchor().map(str::to_string), fold.path().to_string())
            })
            .collect();
        let s = |text: &str| Some(text.to_string());
        assert_eq!(
            members,
            [
                ("a".to_string(), "number", None, s("x"), "/0/a".to_string()),
                ("b".to_string(), "alias", None, s("x"), "/0/b".to_string()),
                ("c".to_string(), "string", s("tag:yaml.org,2002:str"), None, "/0/c".to_string()),
                ("d".to_string(), "number", s("tag:yaml.org,2002:int"), None, "/0/d".to_string()),
                ("[k, {j: 2}]".to_string(), "string", None, None, "/0/[k, {j: 2}]".to_string()),
                ("j".to_string(), "number", None, None, "/0/[k, {j: 2}]".to_string()),
            ],
            "an alias's entry names the anchor, in stream order with the entries inside its key after it"
        );
        assert_eq!(yaml_fold(&cutting.layers[0].folds, 0, b).anchor(), Some("r"));
        assert_eq!(yaml_fold(&cutting.layers[1].folds, 1, b).tag(), Some("!e"));
        // An anchor and a tag written as they read are spans of the bytes; a
        // tag the directives resolve is copied into the table once.
        let supertoken::Folds::Yaml(Folds { kept: Kept::Members(entries), texts, .. }) = &cutting.layers[2].folds else { panic!("the entries' folds") };
        assert_eq!((entries[0].anchor.from, entries[1].anchor.from, entries[2].tag.from), (Text::BYTES, Text::BYTES, Text::TABLE));
        assert_eq!(texts.table().windows(18).filter(|w| *w == b"tag:yaml.org,2002:").count(), 2, "str and int, once each");
        // The values the heads stand for.
        let worth = values(cutting.flat_tokens(), b).expect("values");
        let of = |text: &str| -> Option<String> {
            let k = cutting.flat_tokens().iter().position(|t| &b[t.start()..t.end()] == text.as_bytes()).expect(text);
            worth.get(k, b).map(Cow::into_owned)
        };
        assert_eq!([of("&r"), of("*x"), of("!!str"), of("!e"), of("# one"), of("123"), of("\"42\"")], [s("r"), s("x"), s("tag:yaml.org,2002:str"), s("!e"), s(" one"), s("123"), None]);
        let foreign = [crate::token::Token::new(TokenKind::Json(ValueKind::Endtag), 0, 1)];
        assert_eq!(places(&foreign, b"a: 1\n").expect_err("an end tag"), "the endtag token at byte 0 is not one the yaml cut of these bytes makes".into());
        // The places, the comments' owners and the values in the spill
        // folder are those in memory.
        let toks = cutting.flat_tokens();
        let folder = std::env::temp_dir().join(format!("trex-yaml-places-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        let spill = Placement::Spill(folder.clone());
        let (spilled_at, spilled_worth) = (places_with(toks, b, &spill).expect("places spilled"), values_with(toks, b, &spill).expect("values spilled"));
        assert!(std::fs::read_dir(&folder).expect("the folder reads").next().is_some(), "the places and the values are spilled");
        for i in 0..toks.len() {
            assert_eq!((spilled_at.get(i), spilled_worth.get(i, b)), (at.get(i), worth.get(i, b)), "token {i}");
        }
        drop((spilled_at, spilled_worth));
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    #[test]
    fn plain_scalars_take_the_core_schemas_kinds_and_a_tag_its_own() {
        for (text, kind) in [
            ("", Kind::Null),
            ("~", Kind::Null),
            ("null", Kind::Null),
            ("Null", Kind::Null),
            ("NULL", Kind::Null),
            ("nUll", Kind::String),
            ("true", Kind::Bool),
            ("False", Kind::Bool),
            ("TRUE", Kind::Bool),
            ("yes", Kind::String),
            ("1", Kind::Number),
            ("-1", Kind::Number),
            ("+1", Kind::Number),
            ("0o17", Kind::Number),
            ("0o8", Kind::String),
            ("0x1F", Kind::Number),
            ("0x", Kind::String),
            ("1.5", Kind::Number),
            (".5", Kind::Number),
            ("1.", Kind::Number),
            ("1e3", Kind::Number),
            ("-1.5E-3", Kind::Number),
            ("1e", Kind::String),
            (".", Kind::String),
            (".inf", Kind::Number),
            ("-.Inf", Kind::Number),
            (".nan", Kind::Number),
            ("+.nan", Kind::String),
            ("1_000", Kind::String),
            ("1.2.3", Kind::String),
        ] {
            assert_eq!(core_kind(text), kind, "{text:?}");
        }
        let b = b"- !!str 123\n- !!int \"42\"\n- '1'\n- !foo 1\n- !foo '1'\n- ! 1\n- !!null ''\n- !!bool true\n- |\n  1\n";
        let stream = parse(b).expect("reads");
        let kinds: Vec<Kind> = stream.nodes(b).skip(1).map(|n| n.kind()).collect();
        assert_eq!(kinds, [Kind::String, Kind::Number, Kind::String, Kind::Number, Kind::String, Kind::String, Kind::Null, Kind::Bool, Kind::String]);
    }

    #[test]
    fn a_key_is_its_text_a_collection_key_its_flow_text() {
        let b = b"a/b: 1\n~x: 2\n[1, {p: q}]: 3\n? - y\n  - z w\n: 4\n*r : 5\n[a b, \"c,d\", \"\"]: 6\na/b: 7\n";
        let stream = parse(b).expect("reads");
        let paths = paths_of(&stream, b);
        let under: Vec<&str> = stream.nodes(b).zip(&paths).filter(|(n, _)| n.parent() == Some(0) && matches!(n.slot(), Slot::Value { .. })).map(|(_, p)| p.as_str()).collect();
        assert_eq!(under, ["/0/a~1b", "/0/~0x", "/0/[1, {p: q}]", "/0/[y, z w]", "/0/*r", "/0/[a b, \"c,d\", \"\"]", "/0/a~1b"]);
        assert_eq!((stream.node(0, b).len(), stream.node(0, b).keys()), (7, 6), "a key written twice counts once among the keys");
        // Every node inside a key is at its entry's path.
        assert_eq!(paths[stream.nodes(b).position(|n| n.text().as_deref() == Some("q")).expect("q")], "/0/[1, {p: q}]");
        let two_b = b"a: 1\n---\nb: 2\n";
        let two = parse(two_b).expect("reads");
        let two_paths = paths_of(&two, two_b);
        assert_eq!((two_paths[2].as_str(), two_paths[5].as_str()), ("/0/a", "/1/b"));
        assert_eq!(two.documents().map(|d| d.line).collect::<Vec<_>>(), [1, 2]);
    }

    #[test]
    fn nesting_of_any_depth_is_read_without_growing_the_call_stack() {
        // Flow sequences and mappings nested that deep read whole.
        let (open, close) = ("[".repeat(100_000), "]".repeat(100_000));
        assert_eq!(parse(format!("{open}{close}").as_bytes()).expect("reads").depth, 100_000);
        let mappings = format!("{}1{}", "{a: ".repeat(100_000), "}".repeat(100_000));
        assert_eq!(parse(mappings.as_bytes()).expect("reads").depth, 100_000);
        // A key nested that deep is written as its flow text.
        let deep = format!("? {open}a{close}\n: 1\n");
        let stream = parse(deep.as_bytes()).expect("reads");
        let key = stream.nodes(deep.as_bytes()).position(|n| n.slot() == Slot::Key).expect("a key");
        assert_eq!(stream.key_text(key, deep.as_bytes()), format!("{open}a{close}"));
        // Sequences no bracket closes, refused by message.
        assert_eq!(parse(open.as_bytes()).expect_err("unclosed"), "a node's content expected at byte 100000".into());
    }

    #[test]
    fn a_comment_is_at_the_collection_around_it_or_its_document() {
        let b = b"# before\n---\na: 1\n# inside\n...\n# between\n---\n[x, # in flow\n y]\n# after\n";
        let cutting = cut_as(b, &ShapeSet::new()).expect("cuts");
        let at = placed(cutting.flat_tokens(), b);
        let comments: Vec<&str> = cutting.flat_tokens().iter().zip(&at).filter(|(t, _)| t.kind == TokenKind::Json(ValueKind::Comment)).map(|(_, p)| p.as_str()).collect();
        assert_eq!(comments, ["/0", "/0", "/1", "/1", "/1"]);
        // A comment in a block scalar's header is the mapping's, and comes
        // before the scalar's words.
        let h = b"k: | # head\n  text\n";
        let header = cut_as(h, &ShapeSet::new()).expect("cuts");
        assert_eq!(shown(&header, h), ["name k", "string | # head\n  text\n", "comment # head", "word head", "word text"]);
        assert_eq!(placed(header.flat_tokens(), h), ["/0/k", "/0/k", "/0", "/0", "/0", "/0/k", "/0/k"]);
        // The text layer lists their groupings in the order of their bytes.
        let h = b"k: | # head words\n  text more\n";
        let header = cut_as(h, &ShapeSet::new()).expect("cuts");
        let text = header.layers.iter().find(|l| l.name == "text").expect("the text layer");
        assert_eq!(text.units.iter().map(|u| (u.start, u.end)).collect::<Vec<_>>(), [(7, 17), (20, 29)]);
    }

    /// A scalar's words are placed on the bytes that spell them as the
    /// scalar is read again: across a folded line break, an escape and an
    /// escaped line break, and on a block scalar's lines.
    #[test]
    fn a_scalars_words_are_placed_on_the_bytes_that_spell_them() {
        let words = |b: &[u8]| -> Vec<(usize, usize)> {
            let cutting = cut_as(b, &ShapeSet::new()).expect("cuts");
            cutting.flat_tokens().iter().filter(|t| t.kind == TokenKind::Word).map(|t| (t.start(), t.end())).collect()
        };
        assert_eq!(words(b"k: one\n  two\n"), [(3, 6), (9, 12)]);
        assert_eq!(words(b"k: \"ab\\tc d\\\n  ef\"\n"), [(4, 6), (8, 9), (10, 17)], "the last word runs over the escaped line break");
        assert_eq!(words(b"k: |\n  x y\n  z\n"), [(7, 8), (9, 10), (13, 14)]);
    }

    /// An entry whose key is a mapping or a sequence comes before the
    /// entries inside its key, for a key inside a key too.
    #[test]
    fn an_entry_comes_before_the_entries_inside_its_key() {
        let b = b"{[{[a]: 1}]: 2}\n";
        let cutting = cut_as(b, &ShapeSet::new()).expect("cuts");
        let members = cutting.layers.iter().find(|l| l.name == "members").expect("the members layer");
        assert_eq!(members.units.iter().map(|u| (u.start, u.end)).collect::<Vec<_>>(), [(1, 14), (3, 9)]);
    }

    #[test]
    fn a_cut_made_in_the_spill_folder_is_the_cut_made_in_memory() {
        let folder = std::env::temp_dir().join(format!("trex-yaml-cut-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        let b: &[u8] = b"%YAML 1.2\n--- # one\na: &x \"q\\tr s\"\nb: *x\n? [k, {j: 2}]\n: |\n  line one\nc: !!str >\n  folded\n  text\n...\n---\n- plain\n  words # end\n";
        let shapes = ShapeSet::new();
        let spilled = cut_with(b, &shapes, &Placement::Spill(folder.clone())).expect("cuts spilled");
        let in_memory = cut_with(b, &shapes, &Placement::Measured).expect("cuts in memory");
        assert!(spilled.tokens.is_spilled() && spilled.supertokens.is_spilled(), "the tokens and the partition are spilled");
        assert_eq!(spilled.tokens.as_flat(), in_memory.tokens.as_flat());
        assert_eq!(spilled.supertokens, in_memory.supertokens);
        for (a, c) in spilled.layers.iter().zip(&in_memory.layers) {
            assert_eq!((&a.name, &a.units), (&c.name, &c.units));
        }
        let folds = |cut: &Cutting| -> Vec<Vec<(String, String)>> {
            let mut out = Vec::new();
            for (folds, len) in std::iter::once((&cut.folds, cut.supertokens.len())).chain(cut.layers.iter().map(|layer| (&layer.folds, layer.units.len()))) {
                if let supertoken::Folds::Yaml(_) = folds {
                    out.extend((0..len).map(|k| fold_pairs(&yaml_fold(folds, k, b))));
                }
            }
            out
        };
        assert_eq!(folds(&spilled), folds(&in_memory));
        drop(spilled);
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    /// A block mapping, a block sequence and a document reach the end of the
    /// line they end on, the rest of it their tail, so a comment after their
    /// last node is in them; a flow collection ends at its bracket.
    #[test]
    fn a_block_unit_reaches_the_end_of_its_last_line_and_a_comment_after_it_is_in_it() {
        let b = b"a: 1 # one\n---\nb:\n  c: 2 # two\nd: [3]  \n";
        let stream = parse(b).expect("reads");
        let documents: Vec<(usize, usize, usize)> = stream.documents().map(|d| (d.start, d.end, d.tail)).collect();
        assert_eq!(documents, [(0, 4, 6), (11, 37, 2)]);
        let collections: Vec<(usize, usize, usize)> = stream.nodes(b).filter(|n| n.kind().is_collection()).map(|n| (n.start(), n.end(), n.tail())).collect();
        assert_eq!(collections, [(0, 4, 6), (15, 37, 2), (20, 24, 6), (34, 37, 0)]);
        let cutting = cut_as(b, &ShapeSet::new()).expect("cuts");
        let at = placed(cutting.flat_tokens(), b);
        let comments: Vec<&str> = cutting.flat_tokens().iter().zip(&at).filter(|(t, _)| t.kind == TokenKind::Json(ValueKind::Comment)).map(|(_, p)| p.as_str()).collect();
        assert_eq!(comments, ["/0", "/1/b"]);
        let records: Vec<(usize, usize)> = cutting.supertokens.iter().map(|u| (u.start, u.end)).collect();
        assert_eq!(records, [(0, 10), (11, 39)]);
        assert_eq!(
            fold_pairs(&yaml_fold(&cutting.folds, 1, b)),
            pairs(&[("line", "2"), ("path", "/1"), ("type", "object"), ("len", "2"), ("keys", "2"), ("bytes", "26"), ("tail", "2")])
        );
        let members = cutting.layers.iter().find(|l| l.name == "members").expect("members");
        let entries: Vec<(usize, usize)> = members.units.iter().map(|u| (u.start, u.end)).collect();
        assert_eq!(entries, [(0, 4), (15, 30), (20, 24), (31, 37)], "an entry reaches its value's tail");
        assert_eq!(fold_pairs(&yaml_fold(&members.folds, 1, b)), pairs(&[("path", "/1/b"), ("name", "b"), ("type", "object"), ("depth", "1"), ("bytes", "9"), ("tail", "6")]));
        assert_eq!(fold_pairs(&yaml_fold(&members.folds, 2, b)), pairs(&[("path", "/1/b/c"), ("name", "c"), ("type", "number"), ("depth", "2"), ("bytes", "4")]));
        assert_eq!(spans(b, r"\{object}{tail=6}"), [(0, 10), (20, 30)]);
        assert_eq!(spans(b, r"\{member}{tail>0}"), [(15, 30)]);
        assert_eq!(spans(b, r"\{array}{tail=0}"), [(35, 36)]);
        // A line that goes on past a blank with anything but a comment gives
        // no tail.
        assert_eq!(tail_after(b"a: 1 x\n", 4), 0);
        assert_eq!(tail_after(b"a: 1\r\n", 4), 0);
        assert_eq!(tail_after(b"a: 1 #c", 4), 3);
        assert_eq!(tail_after(b"a: 1\n# c", 5), 0, "a node that ends its line has no tail");
    }

    #[test]
    fn a_stream_reads_to_its_nodes_and_documents() {
        let b = b"--- !t\na: {b: 1}\nc:\n  - d\n...\n";
        let stream = parse(b).expect("reads");
        let nodes: Vec<(Kind, usize, usize, Slot, u32)> = stream.nodes(b).map(|n| (n.kind(), n.start(), n.end(), n.slot(), n.depth())).collect();
        assert_eq!(
            nodes,
            [
                (Kind::Object, 7, 25, Slot::Root, 0),
                (Kind::String, 7, 8, Slot::Key, 1),
                (Kind::Object, 10, 16, Slot::Value { key: 1 }, 1),
                (Kind::String, 11, 12, Slot::Key, 2),
                (Kind::Number, 14, 15, Slot::Value { key: 3 }, 2),
                (Kind::String, 17, 18, Slot::Key, 1),
                (Kind::Array, 22, 25, Slot::Value { key: 5 }, 1),
                (Kind::String, 24, 25, Slot::Item { index: 0 }, 2),
            ],
            "a block collection ends at its last node, a flow one at its closing bracket"
        );
        assert_eq!(stream.documents().collect::<Vec<_>>(), [Document { root: 0, start: 0, end: 29, tail: 0, line: 1 }]);
        assert_eq!((stream.depth, stream.node(0, b).tag().map(|t| t.resolved)), (2, Some("!t".to_string())));
        let node = |k: usize| stream.node(k, b);
        assert_eq!((node(0).len(), node(0).keys(), node(2).len(), node(6).len()), (2, 2, 1, 1));
    }

    #[test]
    fn a_stream_read_in_the_spill_folder_is_the_stream_read_in_memory() {
        let folder = std::env::temp_dir().join(format!("trex-yaml-read-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        let place = Placement::Spill(folder.clone());
        // Two documents with a directive, a comment, an anchor and its alias,
        // tags the directives resolve, a collection key and every style.
        let b: &[u8] = b"%TAG !e! tag:example.com,2000:\n--- # one\na: &x \"q\\tr\"\nb: *x\nc: !e!t 'it''s'\n? [k, {j: 2}]\n: |\n  line\n...\n---\n- !!str >\n  folded\n  text\n- plain\n  words\n";
        let spilled = parse_with(b, &place).expect("reads spilled");
        let in_memory = parse_with(b, &Placement::Measured).expect("reads in memory");
        let stores = [spilled.records.is_spilled(), spilled.documents.is_spilled(), spilled.comments.is_spilled(), spilled.markers.is_spilled(), spilled.table.is_spilled()];
        assert_eq!(stores, [true; 5], "the nodes, documents, comments, markers and table are spilled");
        assert_eq!(spilled, in_memory);
        let texts: Vec<String> = spilled.nodes(b).filter_map(|n| n.text().map(Cow::into_owned)).collect();
        assert_eq!(texts, ["a", "q\tr", "b", "c", "it's", "k", "j", "2", "line\n", "folded text\n", "plain words"]);
        let tags: Vec<String> = spilled.nodes(b).filter_map(|n| n.tag().map(|t| t.resolved)).collect();
        assert_eq!(tags, ["tag:example.com,2000:t", "tag:yaml.org,2002:str"]);
        let names: Vec<Option<String>> = spilled.nodes(b).filter(|n| n.anchor().is_some() || n.alias().is_some()).map(|n| n.anchor().or(n.alias()).map(|name| name.text)).collect();
        assert_eq!(names, [Some("x".to_string()), Some("x".to_string())]);
        drop(spilled);
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    /// A document's TAG directives are sorted by the hash of their handle
    /// and found by it, in memory and in the spill folder in blocks of two.
    /// The table keeps a tag the bytes do not spell once while the memory
    /// has room, and copies it at each use where it has none. A handle
    /// declared again is refused at the earliest repeat, before any later
    /// refusal.
    #[test]
    fn tag_handles_are_found_by_their_hash_and_the_table_keeps_a_tag_once_while_memory_has_room() {
        let folder = std::env::temp_dir().join(format!("trex-yaml-tags-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        let b: &[u8] = b"%TAG !a! tag:a.org,1:\n%TAG !b! tag:b.org,2:%7E\n%TAG !! tag:core.org,3:\n%TAG ! tag:local.org,4:\n%TAG !long-name! tag:long.org,5:\n---\n- !a!x 1\n- !b!y 2\n- !!z 3\n- !w 4\n- !long-name!v 5\n- !<tag:as.is> 6\n- !a!x 7\n...\n%TAG !a! tag:other.org,6:\n--- !a!x 8\n";
        let want = ["tag:a.org,1:x", "tag:b.org,2:~y", "tag:core.org,3:z", "tag:local.org,4:w", "tag:long.org,5:v", "tag:as.is", "tag:a.org,1:x", "tag:other.org,6:x"];
        let refusals: [(&[u8], &str); 3] = [
            (b"%TAG !a! x:\n%TAG !b! y:\n%TAG !a! z:\n%TAG !b! w:\n--- 1\n", "a second TAG directive for !a! at byte 24"),
            (b"%TAG !a! x:\n%TAG !a! y:\n%YAML 1.2\n%YAML 1.2\n--- 1\n", "a second TAG directive for !a! at byte 12"),
            (b"%YAML 1.2\n%YAML 1.2\n%TAG !a! x:\n%TAG !a! y:\n--- 1\n", "a second YAML directive at byte 10"),
        ];
        let mut tables = Vec::new();
        for (place, block) in [(Placement::Measured, BLOCK), (Placement::Spill(folder.clone()), 2)] {
            let stream = parse_in_blocks(b, &place, block).expect("reads");
            let tags: Vec<String> = stream.nodes(b).filter_map(|n| n.tag().map(|t| t.resolved)).collect();
            assert_eq!(tags, want);
            tables.push(stream.table.len());
            for (refused, why) in refusals {
                assert_eq!(parse_in_blocks(refused, &place, block).expect_err("refused"), why.into());
            }
        }
        assert_eq!(tables, [102, 115], "the tags once each, then the tags at each use");
        assert_eq!(parse(b"--- !c!x 1\n").expect_err("an undeclared handle"), "the tag handle !c!, which no TAG directive declares at byte 4".into());
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    #[test]
    fn open_collections_sent_to_the_spill_folder_come_back_with_their_keys() {
        let folder = std::env::temp_dir().join(format!("trex-yaml-open-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        // Blocks of two collections in the spill folder, where the memory has
        // no room, so nine collections send all but the newest block to the
        // files.
        let mut stack = OpenStack::new(&Placement::Spill(folder.clone()), 2);
        let keys_of = |node: usize| HashMap::from([(format!("k{node}"), node + 1), (format!("k{}", node + 100), node + 101)]);
        let open = |node: usize| Open {
            node,
            start: node * 10,
            count: node + 2,
            key: node.is_multiple_of(2).then_some(node + 1),
            end: node * 10 + 5,
            depth: node as u32,
            object: node.is_multiple_of(2),
            bracketed: node.is_multiple_of(3),
            block: !node.is_multiple_of(3),
            is_key: node.is_multiple_of(4),
            in_key: node % 4 != 1,
            keys: Names { kept: keys_of(node), full: node.is_multiple_of(3), run: node.is_multiple_of(2).then_some(node * 7) },
        };
        for node in 0..9 {
            stack.push(open(node)).expect("pushed");
        }
        assert!(!stack.filed.is_empty(), "collections went to the files");
        // Key k's text is "k" and k - 1.
        let key_of = |key: usize| format!("k{}", key - 1);
        let fields = |o: &Open| ((o.node, o.start, o.count, o.key, o.end, o.depth), (o.object, o.bracketed, o.block, o.is_key, o.in_key), (o.keys.kept.clone(), o.keys.full, o.keys.run));
        for node in (0..9).rev() {
            let back = stack.pop(key_of).expect("read back").expect("a collection");
            assert_eq!(fields(&back), fields(&open(node)));
        }
        assert!(stack.pop(key_of).expect("read back").is_none());
        drop(stack);
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "the files go with the stack: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    #[test]
    fn a_stream_whose_open_collections_go_to_the_spill_folder_reads_as_in_memory() {
        let folder = std::env::temp_dir().join(format!("trex-yaml-deep-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        // Thirty mappings, each with x, a and b, the next mapping under n,
        // then x and b again and y, so each has seven entries and five keys.
        // In blocks of two with no room in memory, a mapping keeps x and a,
        // and its other keys go on the stack of names before and after the
        // mappings inside it. Each mapping's keys come back from the files
        // before its second x is read.
        let mut text = String::new();
        for _ in 0..30 {
            text.push_str("{x: 1, a: 0, b: 0, n: ");
        }
        text.push_str("[]");
        for _ in 0..30 {
            text.push_str(", x: 2, b: 1, y: [3]}");
        }
        let b = text.as_bytes();
        let spilled = parse_in_blocks(b, &Placement::Spill(folder.clone()), 2).expect("reads spilled");
        let in_memory = parse_in_blocks(b, &Placement::Measured, BLOCK).expect("reads in memory");
        assert_eq!(spilled, in_memory);
        let mappings: Vec<(usize, usize)> = in_memory.nodes(b).filter(|n| n.kind() == Kind::Object).map(|n| (n.len(), n.keys())).collect();
        assert_eq!(mappings, vec![(7, 5); 30]);
        drop(spilled);
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    #[test]
    fn a_stream_whose_scanner_spills_its_queue_and_levels_reads_as_in_memory() {
        let folder = std::env::temp_dir().join(format!("trex-yaml-queue-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        // The flow mapping that opens the first line may be a key of a block
        // mapping, so every token of the line waits in the queue until the
        // line ends. The keys inside it are found while their first tokens
        // are in the spill file. The second document nests block mappings
        // deeper than two blocks of levels.
        let b: &[u8] = b"{[a, b, c, d, e, f, g, h, i, j, k, l]: {[m, n, o, p, [q, r, s, t]]: u}, v: w}\n---\na:\n  b:\n    c:\n      d:\n        e:\n          f: [1, {g: h}, \"i\"]\n";
        let spilled = parse_in_blocks(b, &Placement::Spill(folder.clone()), 2).expect("reads spilled");
        let in_memory = parse_in_blocks(b, &Placement::Measured, BLOCK).expect("reads in memory");
        assert_eq!(spilled, in_memory);
        let keys: Vec<String> = in_memory.nodes(b).filter(|n| n.slot() == Slot::Key).map(|n| String::from_utf8_lossy(&b[n.start()..n.end()]).into_owned()).collect();
        assert_eq!(keys, ["[a, b, c, d, e, f, g, h, i, j, k, l]", "[m, n, o, p, [q, r, s, t]]", "v", "a", "b", "c", "d", "e", "f", "g"]);
        // A queue that held eight tokens in blocks of two, with no room in
        // memory, sent its middle blocks to its file.
        let mut scanner = Scanner::new(b, &Placement::Spill(folder.clone()), 2);
        let mut most = 0;
        while scanner.next().expect("scans").tok != Tok::StreamEnd {
            most = most.max(scanner.tokens.len());
        }
        assert!(most >= 8, "{most} tokens at most in the queue");
        drop(scanner);
        drop(spilled);
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    #[test]
    fn each_parser_state_is_at_the_index_of_its_code() {
        assert!(State::ALL.iter().enumerate().all(|(code, &state)| state as usize == code));
    }

    /// The node to which an alias at `k` refers: the last node before it in
    /// its document with the anchor it names. `b` is the bytes from which the
    /// stream was read.
    fn anchored(stream: &Stream, b: &[u8], k: usize) -> Option<usize> {
        let node = stream.node(k, b);
        let name = node.alias()?;
        (0..k).rev().find(|&i| stream.node(i, b).document() == node.document() && stream.node(i, b).anchor().is_some_and(|a| a.text == name.text))
    }

    /// The key at `k` as a loader takes it: an alias's node's text, else the
    /// key's own.
    fn loaded_key(stream: &Stream, b: &[u8], k: usize) -> String {
        match (stream.node(k, b).kind(), anchored(stream, b, k)) {
            (Kind::Alias, Some(target)) => stream.key_text(target, b),
            _ => stream.key_text(k, b),
        }
    }

    /// The lines a suite test's JSON dump writes of what the node at `k`
    /// loads as, at `path`: an alias as the node its anchor marks, a
    /// mapping's entries by their distinct keys in the order of the keys, a
    /// key keeping the last value it is given.
    fn load(stream: &Stream, b: &[u8], k: usize, path: &str, out: &mut Vec<String>, depth: usize) {
        let node = stream.node(k, b);
        let here = crate::oracle::py_string(path);
        match node.kind() {
            Kind::Alias => match anchored(stream, b, k) {
                Some(target) if depth < 64 => load(stream, b, target, path, out, depth + 1),
                _ => out.push(format!("alias\t{here}\tunresolved")),
            },
            Kind::Object => {
                let mut keys: Vec<(String, usize)> = Vec::new();
                for pair in stream.children(k).chunks(2) {
                    let [key, value] = pair else { panic!("a mapping's nodes come in pairs, its key and its value") };
                    let text = loaded_key(stream, b, *key);
                    match keys.iter_mut().find(|(seen, _)| *seen == text) {
                        Some(entry) => entry.1 = *value,
                        None => keys.push((text, *value)),
                    }
                }
                out.push(format!("node\t{here}\tkind=object\tlen={}", keys.len()));
                keys.sort_by(|a, b| a.0.cmp(&b.0));
                for (text, value) in keys {
                    load(stream, b, value, &format!("{path}/{}", pointer_token(&text)), out, depth);
                }
            }
            Kind::Array => {
                let items = stream.children(k);
                out.push(format!("node\t{here}\tkind=array\tlen={}", items.len()));
                for (place, item) in items.into_iter().enumerate() {
                    load(stream, b, item, &format!("{path}/{place}"), out, depth);
                }
            }
            Kind::String => out.push(format!("node\t{here}\tkind=string\ttext={}", crate::oracle::py_string(&node.text().expect("a string has a text")))),
            Kind::Number | Kind::Bool | Kind::Null => out.push(format!("node\t{here}\tkind={}", node.kind().name())),
        }
    }

    /// Every test of the YAML test suite that has an in.json and is not an
    /// error test loads as that JSON says, document for document: each
    /// value's kind by the core schema or its tag, each string's text, each
    /// collection's size.
    #[test]
    fn every_suite_stream_loads_as_its_json() {
        let base = crate::oracle::source_dir("yaml-test-suite");
        let dumps = crate::oracle::dumps("yaml-test-suite");
        let mut problems: Vec<String> = Vec::new();
        for dump in &dumps {
            let dir = dump.file.parent().expect("a test's directory");
            let name = dir.strip_prefix(&base).expect("under the suite").to_string_lossy().replace('\\', "/");
            let data = dump.data();
            let stream = match parse(&data) {
                Ok(stream) => stream,
                Err(why) => {
                    problems.push(format!("{name}: refused: {why}"));
                    continue;
                }
            };
            if dump.count("documents") != Some(stream.documents().len()) {
                problems.push(format!("{name}: {} documents where the JSON has {:?}", stream.documents().len(), dump.count("documents")));
                continue;
            }
            let mut got: Vec<String> = Vec::new();
            for (number, doc) in stream.documents().enumerate() {
                load(&stream, &data, doc.root, &format!("/{number}"), &mut got, 0);
            }
            if let Some(k) = (0..got.len().max(dump.lines.len())).find(|&k| got.get(k) != dump.lines.get(k)) {
                problems.push(format!("{name}: line {k} is {:?} where the JSON gives {:?}", got.get(k), dump.lines.get(k)));
            }
        }
        assert!(problems.is_empty(), "{} of {} tests load otherwise:\n{}", problems.len(), dumps.len(), problems.join("\n"));
        assert_eq!(dumps.len(), 279, "the suite's tests with an in.json and no error file");
    }

    /// The lines a PyYAML dump writes of `stream`: each node in stream order
    /// at its path, a key as its text before its value, an alias as the name
    /// it gives, and nothing inside a key apart from the key.
    fn read_lines(stream: &Stream, b: &[u8]) -> Vec<String> {
        let paths = paths_of(stream, b);
        let mut out = Vec::new();
        for (k, node) in stream.nodes(b).enumerate() {
            if node.parent().is_some_and(|p| stream.records[p].in_key) {
                continue;
            }
            let here = crate::oracle::py_string(&paths[k]);
            if node.slot() == Slot::Key {
                out.push(format!("key\t{here}\tkind={}\ttext={}", node.kind().name(), crate::oracle::py_string(&stream.key_text(k, b))));
                continue;
            }
            let mut line = match node.kind() {
                Kind::Alias => {
                    let name = node.alias().expect("an alias names an anchor");
                    out.push(format!("alias\t{here}\tname={}", crate::oracle::py_string(&name.text)));
                    continue;
                }
                Kind::Object | Kind::Array => format!("node\t{here}\tkind={}\tlen={}", node.kind().name(), node.len()),
                Kind::String | Kind::Number | Kind::Bool | Kind::Null => format!("node\t{here}\tkind={}\ttext={}", node.kind().name(), crate::oracle::py_string(&node.text().expect("a scalar has a text"))),
            };
            if let Some(anchor) = node.anchor() {
                line.push_str(&format!("\tanchor={}", crate::oracle::py_string(&anchor.text)));
            }
            if let Some(tag) = node.tag() {
                line.push_str(&format!("\ttag={}", crate::oracle::py_string(&tag.resolved)));
            }
            out.push(line);
        }
        out
    }

    /// Every YAML stream of the corpus reads as PyYAML reads it, node for
    /// node, but where YAML 1.1's rules, by which PyYAML reads, type a
    /// scalar otherwise than the core schema does: each such line is pinned
    /// by its cause.
    #[test]
    fn the_corpus_streams_read_as_pyyaml_reads_them() {
        // The booleans YAML 1.1 adds to the core schema's.
        let older = ["yes", "Yes", "YES", "no", "No", "NO", "on", "On", "ON", "off", "Off", "OFF"];
        let mut causes: std::collections::BTreeMap<&str, Vec<String>> = std::collections::BTreeMap::new();
        let mut problems: Vec<String> = Vec::new();
        let mut read = 0usize;
        for source in ["loghub", "small", "schemastore"] {
            for dump in crate::oracle::dumps_of(source, |format| format == "yaml") {
                let name = format!("{source} {}", dump.name);
                let data = dump.data();
                let stream = match (parse(&data), &dump.error) {
                    (Ok(stream), None) => stream,
                    (Ok(_read), Some(why)) => {
                        problems.push(format!("{name}: reads where PyYAML refuses: {why}"));
                        continue;
                    }
                    (Err(why), _) => {
                        problems.push(format!("{name}: refused: {why}"));
                        continue;
                    }
                };
                assert_eq!(dump.count("documents"), Some(stream.documents().len()), "{name}");
                let got = read_lines(&stream, &data);
                if got.len() != dump.lines.len() {
                    problems.push(format!("{name}: {} lines where PyYAML gives {}", got.len(), dump.lines.len()));
                    continue;
                }
                for (ours, theirs) in got.iter().zip(&dump.lines) {
                    if ours == theirs {
                        continue;
                    }
                    let text = ours.split('\t').find_map(|f| f.strip_prefix("text=")).map_or("", |t| t.trim_matches('"'));
                    let swapped = |from: &str, to: &str| ours.replacen(&format!("\tkind={from}\t"), &format!("\tkind={to}\t"), 1) == *theirs;
                    let exponent = text.find(['e', 'E']);
                    let dated = text.len() >= 10 && text.as_bytes()[4] == b'-' && text.as_bytes()[7] == b'-' && text[..4].bytes().all(|c| c.is_ascii_digit());
                    let cause = if older.contains(&text) && swapped("string", "boolean") {
                        Some("PyYAML reads YAML 1.1's yes, no, on and off as booleans, which the core schema reads as strings")
                    } else if swapped("number", "string") && exponent.is_some_and(|e| !text[..e].contains('.') || !text[e + 1..].starts_with(['+', '-'])) {
                        Some("YAML 1.1 reads a float written with no point or with no sign to its exponent as a string, which the core schema reads as a number")
                    } else if swapped("string", "other") && dated {
                        Some("PyYAML reads YAML 1.1's timestamps, which the core schema reads as strings")
                    } else if swapped("string", "other") && text == "<<" {
                        Some("PyYAML reads YAML 1.1's merge key, <<, which the core schema reads as a string")
                    } else if swapped("string", "number") && text.contains('_') && text.bytes().all(|c| c.is_ascii_digit() || c == b'_') {
                        Some("PyYAML reads digits grouped by underscores as YAML 1.1's integers, which the core schema reads as strings")
                    } else {
                        None
                    };
                    match cause {
                        Some(cause) => causes.entry(cause).or_default().push(format!("{name}: {ours}")),
                        None => problems.push(format!("{name}: {ours:?} where PyYAML gives {theirs:?}")),
                    }
                }
                read += 1;
            }
        }
        assert!(problems.is_empty(), "{} streams read otherwise:\n{}", problems.len(), problems.join("\n"));
        assert_eq!(read, 935, "the corpus's YAML streams: loghub's workflow, small's two files and SchemaStore's 932");
        let pinned: Vec<(&str, usize)> = causes.iter().map(|(cause, lines)| (*cause, lines.len())).collect();
        assert_eq!(
            pinned,
            [
                ("PyYAML reads YAML 1.1's merge key, <<, which the core schema reads as a string", 1),
                ("PyYAML reads YAML 1.1's timestamps, which the core schema reads as strings", 2),
                ("PyYAML reads YAML 1.1's yes, no, on and off as booleans, which the core schema reads as strings", 80),
                ("PyYAML reads digits grouped by underscores as YAML 1.1's integers, which the core schema reads as strings", 1),
                ("YAML 1.1 reads a float written with no point or with no sign to its exponent as a string, which the core schema reads as a number", 7),
            ],
            "{causes:#?}"
        );
    }

    /// Detection names a stream YAML by its structure or its own
    /// declaration, and passes over a key with nothing written, a key written
    /// twice, text with no block collection, and prose whose colons and
    /// dashes read as a mapping or a sequence of words.
    #[test]
    fn detection_names_yaml_by_its_structure_or_its_declaration() {
        let shown = |b: &[u8]| match detected(b) {
            Ok(found) => found.map(|(_, shown)| shown),
            Err(refused) => panic!("{refused}"),
        };
        assert_eq!(shown(b"language: c"), Some(Shown::Structure(0)));
        assert_eq!(shown(b"- a\n- b\n"), Some(Shown::Structure(0)));
        assert_eq!(shown(b"title: My Post\nauthor: Someone Else\n"), Some(Shown::Structure(0)), "two keys with no space in them");
        assert_eq!(shown(b"description: |\n  A tool that\n  reads text.\n"), Some(Shown::Structure(0)), "a block scalar");
        assert_eq!(shown(b"motto: \"we keep the old rules\"\n"), Some(Shown::Structure(0)), "a quoted value");
        assert_eq!(shown(b"steps:\n  - Gather the data first.\n  - Then clean it.\n"), Some(Shown::Structure(0)), "a key whose value is a sequence");
        for prose in [
            &b"The answer is simple: we keep the old rules and add one more."[..],
            b"Here is the thing: nobody noticed it until much later, when the logs were read again.\n",
            b"Note: this passage only looks like a mapping.\n",
            b"- The first point is that the model writes in short bursts.\n- The second is that it explains each one.\n",
        ] {
            assert_eq!(shown(prose), None, "{:?}", String::from_utf8_lossy(prose));
        }
        assert_eq!(shown(b"# yaml-language-server: $schema=x.json\n"), Some(Shown::Comment(0)));
        assert_eq!(shown(b"%YAML 1.2\n---\n"), Some(Shown::Directive));
        assert_eq!(shown(b"# -*- mode: yaml -*-\nplain\n"), Some(Shown::Comment(0)));
        for refused in [&b"x:"[..], b"dn: ", b"?", b"0 1 2: 0;\n0: 1;\n0: 2;\n", b"hello world\n", b"[1, 2]", b"a: [1"] {
            assert_eq!(shown(refused), None, "{:?}", String::from_utf8_lossy(refused));
        }
        let found = crate::detect::detect(b"name: build\non:\n  push:\n    branches: [main]\n");
        assert_eq!(found.types[0].name, "yaml");
        assert_eq!(found.types[0].fields.iter().map(|f| f.name).collect::<Vec<_>>(), ["root", "documents", "depth"]);
    }

    #[test]
    fn extent_reaches_the_last_whole_document_and_bits_price_the_events() {
        let extent = |b: &[u8]| extent(b).expect("the stores are made");
        assert_eq!(extent(b"a: 1\n"), 5);
        assert_eq!(extent(b"a: 1\n---\nb: [\n"), 4, "a document a fault breaks is not whole");
        assert_eq!(extent(b"a: 1\n...\nb: 2\xff"), 8, "a document a bad byte cuts short is not whole");
        assert_eq!(extent(b"a: 1\n...\n\xff"), 8, "a document that `...` closes is whole");
        assert_eq!(extent(b"a: 1 # c\n---\nb: [\n"), 8, "a whole document's tail is read");
        assert_eq!(extent(b"[1, 2"), 0);
        let config = b"name: build\non:\n  push:\n    branches: [main, dev]\njobs:\n  test:\n    runs-on: ubuntu-latest\n";
        let priced = bits(config).expect("reads");
        assert!(priced > 0.0 && priced < config.len() as f64 * 8.0, "{priced} bits for {} bytes", config.len());
        assert!(bits(b"a: [1").is_err());
    }

    /// Every real YAML stream, the suite's valid tests and the corpus's,
    /// gives each profile reading inside YAML's range, and the range is the
    /// least and the greatest they give.
    #[test]
    fn real_yaml_gives_its_profile_range() {
        let mut inputs: Vec<Vec<u8>> = Vec::new();
        let mut dirs = vec![crate::oracle::source_dir("yaml-test-suite")];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", dir.display())) {
                let path = entry.expect("a directory entry").path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.file_name().is_some_and(|n| n == "in.yaml") && !dir.join("error").exists() {
                    inputs.push(std::fs::read(&path).expect("reads"));
                }
            }
        }
        for source in ["loghub", "small", "schemastore"] {
            inputs.extend(crate::oracle::dumps_of(source, |format| format == "yaml").into_iter().map(|d| d.data()));
        }
        inputs.retain(|b| !b.is_empty());
        let (mut low, mut high) = ([f32::INFINITY; 20], [f32::NEG_INFINITY; 20]);
        for input in &inputs {
            let read = readings(&profile(input));
            assert!(read.iter().all(|r| !r.is_nan()), "a reading that is not a number: {read:?}");
            for k in 0..20 {
                low[k] = low[k].min(read[k]);
                high[k] = high[k].max(read[k]);
            }
        }
        let measured: Vec<(f32, f32)> = low.into_iter().zip(high).collect();
        assert_eq!(measured, RANGE, "the profile range of {} real YAML streams", inputs.len());
    }

    #[test]
    fn patterns_read_keys_values_anchors_aliases_tags_and_units() {
        let b = b"a: &x 1\nb: *x\nc: !!str 123\n# note\nd:\n  e: [1, 2]\nf: !local {x: 1}\n";
        assert_eq!(spans(b, r"\{anchor}"), [(3, 5)]);
        assert_eq!(spans(b, r"\{alias}{=x}"), [(11, 13)]);
        assert_eq!(spans(b, r"\{tag}{:*str}"), [(17, 22)]);
        assert_eq!(spans(b, r"\{comment}{:*note*}"), [(27, 33)]);
        assert_eq!(spans(b, r"\{name}{=e}"), [(39, 40)]);
        assert_eq!(spans(b, r"\{string}{=123}"), [(23, 26)]);
        // Units by their folds; a match spans the unit's tokens.
        assert_eq!(spans(b, r"\{member}{type=alias}"), [(8, 13)]);
        assert_eq!(spans(b, r"\{member}{anchor=x}"), [(0, 7), (8, 13)]);
        assert_eq!(spans(b, r"\{member}{path=/0/d/e}"), [(39, 47)]);
        assert_eq!(spans(b, r"\{object}{tag=!local}"), [(60, 64)]);
        assert_eq!(spans(b, r"\{array}{len=2}"), [(43, 47)]);
        assert_eq!(spans(b, r"\{record}{keys=5}"), [(0, 64)]);
    }

    /// A YAML stream for whose stores the system refuses the memory is read
    /// as that refusal, by parse and by the layout detection that reads it,
    /// never as bytes of another kind; once the memory is given it reads.
    #[test]
    fn a_stream_whose_memory_the_system_refuses_is_read_as_refused() {
        use crate::spill::{Ceiling, Refused};
        let text: Vec<u8> = (0..1000).flat_map(|k| format!("k{k}: {k}\n").into_bytes()).collect();
        let ceiling = Ceiling::vectors(16);
        let parsed = parse(&text);
        let detected = layout(&text);
        drop(ceiling);
        match parsed {
            Ok(_) => panic!("the stream read whole under a ceiling of 16 bytes"),
            Err(ReadError::Refused { refused: Refused::Memory { bytes }, .. }) => assert!(bytes > 16, "{bytes} bytes"),
            Err(other) => panic!("not refused by the system: {other}"),
        }
        match detected {
            Ok(found) => panic!("detection said {found:?} under a ceiling of 16 bytes"),
            Err(why) => assert!(matches!(&why, ReadError::Refused { refused: Refused::Memory { bytes }, .. } if *bytes > 16), "{why}"),
        }
        parse(&text).expect("reads once the memory is given");
        assert!(layout(&text).expect("detection reads").is_some(), "detection names the yaml cut");
    }
}
