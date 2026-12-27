//! JSON as RFC 8259 lays it out, and JSON Lines, each line one JSON text: a
//! reader that keeps every value's position in the bytes, and the cut over what
//! it read. A token is one scalar value or a member's name: a string's head
//! token spans the quoted literal and carries its text with the escapes undone,
//! the standard cut's tokens following over that text, each mapped to the
//! bytes that spell it; a number is a token of the number kind; `true`,
//! `false` and `null` are tokens of their own kinds. The members, objects and
//! arrays are supertokens with their folds, in layers over the partition,
//! which is the root container of a JSON text and the records of a JSON Lines
//! file. A line of a JSON Lines file that is not a JSON text is a record of its
//! own, of kind text, the standard cut's tokens over its bytes. Every token
//! has a path, a JSON Pointer (RFC 6901), a record's led by its line number.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::ast::UnitField;
use crate::custom::ShapeSet;
use crate::lens::{CutInput, Cutting, Layout};
use crate::lexer::{Standard, TextTokens};
use crate::names::{NameStack, Names};
use crate::paths::{LabelTable, Path, PathRef, Steps, StepsWriter};
use crate::spill::{BLOCK, Placement, ReadError, SpillError, Stack, Store, Writer};
use crate::supertoken::{
    self, CutValues, Layer, Role, SuperToken, Text, Texts, TextsBuilder, TokenSink, UnitCount, UnitSink, UnitsWriter, cut_across_cores, placed_token, units_as,
    units_written,
};
use crate::token::{Token, TokenKind};

/// The kinds of token the structured-data cuts make beside the number kind:
/// a name, a string, `true` or `false`, `null`, XML's and YAML's comments,
/// XML's end tags and references, and YAML's anchors, aliases and tags.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ValueKind {
    /// An object member's name, the quoted literal before its colon; a
    /// table's header field; an XML element's or attribute's name, or a
    /// processing instruction's target; a YAML key.
    Name,
    /// A string value's head, the quoted literal.
    Str,
    /// `true` or `false`.
    Bool,
    /// `null`.
    Null,
    /// An XML or a YAML comment's head, the comment whole.
    Comment,
    /// An XML end tag's name, mated to its start tag's name.
    Endtag,
    /// A YAML anchor, `&name`, before the node it marks.
    Anchor,
    /// A YAML alias, `*name`, in the place of the node its anchor marks.
    Alias,
    /// A YAML tag, `!!str` or `!local`, before the node it types.
    Tag,
    /// An XML reference to an entity kept as written, `&name;`, in the place
    /// of the entity's text.
    Reference,
}

impl ValueKind {
    /// Every kind, in code order.
    pub const ALL: [ValueKind; 10] = [
        ValueKind::Name,
        ValueKind::Str,
        ValueKind::Bool,
        ValueKind::Null,
        ValueKind::Comment,
        ValueKind::Endtag,
        ValueKind::Anchor,
        ValueKind::Alias,
        ValueKind::Tag,
        ValueKind::Reference,
    ];

    /// A small code for the kind, for the token kind's own code.
    #[must_use]
    pub fn code(self) -> u8 {
        ValueKind::ALL.iter().position(|&k| k == self).map_or(0, |p| p as u8)
    }

    /// The kind of `code`, where one has it.
    #[must_use]
    pub fn from_code(code: u8) -> Option<ValueKind> {
        ValueKind::ALL.get(usize::from(code)).copied()
    }

    /// The kind's name, as a pattern writes it and a listing shows it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            ValueKind::Name => "name",
            ValueKind::Str => "string",
            ValueKind::Bool => "boolean",
            ValueKind::Null => "null",
            ValueKind::Comment => "comment",
            ValueKind::Endtag => "endtag",
            ValueKind::Anchor => "anchor",
            ValueKind::Alias => "alias",
            ValueKind::Tag => "tag",
            ValueKind::Reference => "reference",
        }
    }

    /// The kind written as `name`.
    #[must_use]
    pub fn parse(name: &str) -> Option<ValueKind> {
        ValueKind::ALL.iter().copied().find(|k| k.name() == name)
    }
}

/// What a value is, or a record of a JSON Lines file that is not a JSON text.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Object,
    Array,
    String,
    Number,
    Bool,
    Null,
    /// A line of a JSON Lines file that is not a JSON text, read as text.
    Text,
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
            Kind::Text => "text",
        }
    }

    fn is_container(self) -> bool {
        matches!(self, Kind::Object | Kind::Array)
    }
}

/// No container, as the parent of a record's root.
pub(crate) const NO_PARENT: usize = usize::MAX;

/// One value as the reader keeps it, or the text node of a line that is not a
/// JSON text. Its layout is fixed, so the records can be written to a spill
/// file. A string's text and a member's name are read back from the bytes of
/// their literals.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NodeRecord {
    /// The value's own bytes.
    pub(crate) start: usize,
    pub(crate) end: usize,
    /// The container holding it, or [`NO_PARENT`].
    pub(crate) parent: usize,
    /// The bytes of the literal of the member name under which it is, its quotes
    /// among them. Both are `start` for a value under no name.
    pub(crate) name_start: usize,
    pub(crate) name_end: usize,
    pub(crate) index: usize,
    pub(crate) len: usize,
    pub(crate) keys: usize,
    pub(crate) record: u64,
    pub(crate) depth: u32,
    pub(crate) kind: Kind,
}

/// One value as read, in document order: a view of the value the reader
/// kept, with its texts read from the bytes from which the document was read.
#[derive(Clone, Copy)]
pub struct Node<'a> {
    doc: &'a Document,
    input: &'a [u8],
    k: usize,
}

impl<'a> Node<'a> {
    fn kept(&self) -> &'a NodeRecord {
        &self.doc.records[self.k]
    }

    /// What the value is.
    #[must_use]
    pub fn kind(&self) -> Kind {
        self.kept().kind
    }

    /// The value's own bytes: a container from its opening bracket to its
    /// closing one, a string with its quotes.
    #[must_use]
    pub fn start(&self) -> usize {
        self.kept().start
    }

    /// Where its bytes end, as [`Node::start`] says.
    #[must_use]
    pub fn end(&self) -> usize {
        self.kept().end
    }

    /// The container holding it.
    #[must_use]
    pub fn parent(&self) -> Option<usize> {
        let parent = self.kept().parent;
        (parent != NO_PARENT).then_some(parent)
    }

    /// The containers above it; a record's root is at 0.
    #[must_use]
    pub fn depth(&self) -> u32 {
        self.kept().depth
    }

    /// The member name under which a value in an object is, with its escapes
    /// undone.
    #[must_use]
    pub fn name(&self) -> Option<Cow<'a, str>> {
        self.name_span().map(|(start, end)| literal_text(self.input, start, end))
    }

    /// The bytes of that name's literal, its quotes among them.
    #[must_use]
    pub fn name_span(&self) -> Option<(usize, usize)> {
        let kept = self.kept();
        (kept.name_end > kept.name_start).then_some((kept.name_start, kept.name_end))
    }

    /// Its position among its container's values, from 0.
    #[must_use]
    pub fn index(&self) -> usize {
        self.kept().index
    }

    /// A string's text with the escapes undone.
    #[must_use]
    pub fn text(&self) -> Option<Cow<'a, str>> {
        let kept = self.kept();
        (kept.kind == Kind::String).then(|| literal_text(self.input, kept.start, kept.end))
    }

    /// The bytes of [`Node::text`].
    pub(crate) fn text_bytes(&self) -> Option<Cow<'a, [u8]>> {
        let kept = self.kept();
        (kept.kind == Kind::String).then(|| literal_bytes(self.input, kept.start, kept.end))
    }

    /// A container's values.
    #[must_use]
    pub fn len(&self) -> usize {
        self.kept().len
    }

    /// Whether it holds no value, as a scalar and an empty container do.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.kept().len == 0
    }

    /// The different names among an object's members.
    #[must_use]
    pub fn keys(&self) -> usize {
        self.kept().keys
    }

    /// The record in which it is, from 1: the line of a JSON Lines file, 1 for
    /// a JSON text.
    #[must_use]
    pub fn record(&self) -> u64 {
        self.kept().record
    }
}

/// The value's kind, bytes, name and text.
impl std::fmt::Debug for Node<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Node")
            .field("kind", &self.kind())
            .field("start", &self.start())
            .field("end", &self.end())
            .field("name", &self.name())
            .field("text", &self.text())
            .finish()
    }
}

/// A line of a JSON Lines file that is not a JSON text: its number from 1, and
/// where and how the grammar breaks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BadLine {
    pub line: u64,
    pub why: String,
}

/// A JSON text, or a JSON Lines file, as read. Its values and its records'
/// roots are each in memory, or in a spill file when the memory available
/// had no room for them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    /// Every value, in document order, each after its container, and the
    /// text node of each line that is not a JSON text; [`Document::node`] reads
    /// one.
    pub(crate) records: Store<NodeRecord>,
    /// The root of each record, in order: its value, or its text node.
    pub(crate) roots: Store<u64>,
    /// How deep the containers nest, the root container counting one.
    pub depth: u32,
    /// Whether the document is a JSON Lines file.
    pub lines: bool,
}

/// The offset past the whitespace from `i`: space, tab, line feed and
/// carriage return, which are all the whitespace JSON has.
fn space(b: &[u8], mut i: usize) -> usize {
    while matches!(b.get(i), Some(b' ' | b'\t' | b'\n' | b'\r')) {
        i += 1;
    }
    i
}

fn refusal(at: usize, what: &str) -> ReadError {
    ReadError::Invalid(format!("{what} at byte {at}"))
}

/// What the system refused the reader's working stacks, its open
/// containers and their names, while it read the byte `at`, with words
/// saying so; another spill error in those words.
fn stacks_refused(at: usize, failed: SpillError) -> ReadError {
    let words = format!("the reader's working stacks could not be kept in the spill folder: {failed} at byte {at}");
    match failed {
        SpillError::Refused(refused) => ReadError::Refused { refused, words },
        SpillError::Count { .. } | SpillError::Setting(_) => ReadError::Invalid(words),
    }
}

/// Where the first backslash of `b[at..to]` is, and `to` where there is none.
fn next_escape(b: &[u8], at: usize, to: usize) -> usize {
    crate::byte_simd::find(&b[at..to], b"\\").map_or(to, |k| at + k)
}

/// A stretch of a string literal and of the text it spells: a run of bytes the
/// literal writes as themselves, or one escape and the character it spells.
#[derive(Clone, Copy)]
struct Stretch {
    /// Where the stretch starts in the text, and how many bytes of it it is.
    text: usize,
    len: usize,
    /// Where the bytes that spell it start, and how many they are.
    at: usize,
    spelled: usize,
    escape: bool,
}

impl Stretch {
    /// The bytes that spell the character containing byte `x` of the text: all of
    /// an escape's, or the character's own.
    fn span(&self, b: &[u8], x: usize) -> (usize, usize) {
        if self.escape {
            return (self.at, self.at + self.spelled);
        }
        let mut from = self.at + (x - self.text);
        while b[from] & 0xC0 == 0x80 {
            from -= 1;
        }
        let len = match b[from] {
            0x00..=0x7F => 1,
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            _ => 4,
        };
        (from, from + len)
    }
}

/// Where in the file each byte of a string literal's text came from, found by
/// reading the literal forward, a stretch at a time, as their offsets are asked
/// for. A character the literal writes as itself came from its own bytes, and
/// one an escape spells from all the escape's: the two of a short escape, the
/// six of a `\u` escape, or the twelve of a surrogate pair. An offset asked for
/// may be at most one character before the one asked for last, as an empty
/// token's end is.
struct LiteralPlacer<'a> {
    b: &'a [u8],
    /// Where the closing quote is.
    end: usize,
    /// The stretch read last, and the one before it.
    current: Stretch,
    previous: Stretch,
}

impl LiteralPlacer<'_> {
    /// A placer over the literal at `start..end`, its quotes among those bytes.
    fn new(b: &[u8], start: usize, end: usize) -> LiteralPlacer<'_> {
        let none = Stretch { text: 0, len: 0, at: start + 1, spelled: 0, escape: false };
        LiteralPlacer { b, end: end - 1, current: none, previous: none }
    }

    /// The bytes of the file from which the byte at offset `x` of the text came;
    /// `None` past the text's end.
    fn span(&mut self, x: usize) -> Option<(usize, usize)> {
        while x >= self.current.text + self.current.len {
            let (text, at) = (self.current.text + self.current.len, self.current.at + self.current.spelled);
            if at >= self.end {
                return None;
            }
            let next = if self.b[at] == b'\\' {
                let (c, spelled) = escaped(self.b, at);
                Stretch { text, len: c.len_utf8(), at, spelled, escape: true }
            } else {
                let run = next_escape(self.b, at, self.end) - at;
                Stretch { text, len: run, at, spelled: run, escape: false }
            };
            (self.previous, self.current) = (self.current, next);
        }
        let stretch = if x >= self.current.text { self.current } else { self.previous };
        Some(stretch.span(self.b, x))
    }

    /// The bytes of the file from which the text's bytes `s..e` came, as
    /// [`supertoken::Placer::place`] gives them: the literal's start or its end
    /// where there is no such byte, never ending before they start.
    fn place(&mut self, s: usize, e: usize, literal_start: usize, literal_end: usize) -> (usize, usize) {
        let from = self.span(s).map_or(literal_start, |span| span.0);
        let to = self.span(e.saturating_sub(1)).map_or(literal_end, |span| span.1);
        (from, to.max(from))
    }
}

/// The character the escape at `j` spells and how many bytes it takes. The
/// reader read the escape, so it is one JSON defines. A high surrogate with
/// a low one in the escape after it is a pair, and a surrogate in no pair
/// reads as U+FFFD.
fn escaped(b: &[u8], j: usize) -> (char, usize) {
    match b[j + 1] {
        b'"' => ('"', 2),
        b'\\' => ('\\', 2),
        b'/' => ('/', 2),
        b'b' => ('\u{8}', 2),
        b'f' => ('\u{c}', 2),
        b'n' => ('\n', 2),
        b'r' => ('\r', 2),
        b't' => ('\t', 2),
        _ => {
            let unit = hex4(b, j + 2).expect("the reader read four hex digits");
            if (0xD800..0xDC00).contains(&unit) {
                if b.get(j + 6) == Some(&b'\\')
                    && b.get(j + 7) == Some(&b'u')
                    && let Some(low) = hex4(b, j + 8)
                    && (0xDC00..0xE000).contains(&low)
                {
                    let scalar = 0x10000 + ((u32::from(unit) - 0xD800) << 10) + (u32::from(low) - 0xDC00);
                    (char::from_u32(scalar).expect("a surrogate pair names a character"), 12)
                } else {
                    ('\u{FFFD}', 6)
                }
            } else if (0xDC00..0xE000).contains(&unit) {
                ('\u{FFFD}', 6)
            } else {
                (char::from_u32(u32::from(unit)).expect("a code unit outside the surrogates names a character"), 6)
            }
        }
    }
}

/// The offset past the string literal opening at `i`, which is checked as
/// JSON reads a string: its escapes, no control character, and UTF-8.
/// Nothing of its text is kept. An escape always spells whole characters, so
/// the bytes between escapes are checked as UTF-8 run by run. That check is
/// reported only once the literal is read to its closing quote.
fn literal_end(b: &[u8], i: usize) -> Result<usize, ReadError> {
    if b.get(i) != Some(&b'"') {
        return Err(refusal(i, "a string expected"));
    }
    let mut j = i + 1;
    let mut run = j;
    let mut broken: Option<usize> = None;
    loop {
        let Some(&c) = b.get(j) else {
            return Err(refusal(i, "a string still open at the input's end, opened"));
        };
        match c {
            b'"' => break,
            b'\\' => {
                let Some(&e) = b.get(j + 1) else {
                    return Err(refusal(j, "an escape the input ends inside"));
                };
                let len = match e {
                    b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => 2,
                    b'u' => {
                        let unit = hex4(b, j + 2).ok_or_else(|| refusal(j, "a \\u escape with fewer than four hex digits"))?;
                        let pair = (0xD800..0xDC00).contains(&unit)
                            && b.get(j + 6) == Some(&b'\\')
                            && b.get(j + 7) == Some(&b'u')
                            && hex4(b, j + 8).is_some_and(|low| (0xDC00..0xE000).contains(&low));
                        if pair { 12 } else { 6 }
                    }
                    _ => return Err(refusal(j, "an escape JSON does not define")),
                };
                broken = broken.or_else(|| first_non_utf8(b, run, j));
                j += len;
                run = j;
            }
            c if c < 0x20 => return Err(refusal(j, "a control character inside a string, which JSON escapes")),
            _ => j += 1,
        }
    }
    match broken.or_else(|| first_non_utf8(b, run, j)) {
        Some(at) => Err(refusal(at, "bytes inside a string that are not UTF-8")),
        None => Ok(j + 1),
    }
}

/// The first byte of `b[from..to]` that starts no UTF-8 character, where
/// one does.
fn first_non_utf8(b: &[u8], from: usize, to: usize) -> Option<usize> {
    crate::utf8_simd::from_utf8(&b[from..to]).err().map(|e| from + e.valid_up_to())
}

/// The bytes of the text of the string literal at `start..end`, which the
/// reader read, with its escapes undone: UTF-8, as the reader read the literal.
/// They are borrowed from the bytes where the literal holds no escape.
fn literal_bytes(b: &[u8], start: usize, end: usize) -> Cow<'_, [u8]> {
    let (mut at, to) = (start + 1, end - 1);
    let mut escape = next_escape(b, at, to);
    if escape == to {
        return Cow::Borrowed(&b[at..to]);
    }
    // An escape takes more bytes than the character it spells.
    let mut text = Vec::with_capacity(to - at);
    while escape < to {
        text.extend_from_slice(&b[at..escape]);
        let (c, spelled) = escaped(b, escape);
        text.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
        at = escape + spelled;
        escape = next_escape(b, at, to);
    }
    text.extend_from_slice(&b[at..to]);
    Cow::Owned(text)
}

/// The text of the string literal at `start..end`, which the reader read,
/// with its escapes undone. It is borrowed from the bytes where the literal
/// holds no escape.
fn literal_text(b: &[u8], start: usize, end: usize) -> Cow<'_, str> {
    const READ: &str = "the reader read the literal as UTF-8";
    match literal_bytes(b, start, end) {
        Cow::Borrowed(text) => Cow::Borrowed(std::str::from_utf8(text).expect(READ)),
        Cow::Owned(text) => Cow::Owned(String::from_utf8(text).expect(READ)),
    }
}

/// Four hex digits at `at` as a code unit.
fn hex4(b: &[u8], at: usize) -> Option<u16> {
    let digits = b.get(at..at + 4)?;
    let mut v: u16 = 0;
    for &d in digits {
        let n = (d as char).to_digit(16)?;
        v = (v << 4) | n as u16;
    }
    Some(v)
}

/// The offset past the digits from `j`.
fn digits(b: &[u8], mut j: usize) -> usize {
    while b.get(j).is_some_and(u8::is_ascii_digit) {
        j += 1;
    }
    j
}

/// The offset past the number opening at `i`, under RFC 8259's grammar: an
/// optional minus, an integer part with no leading zero, an optional
/// fraction with a digit, an optional exponent with a digit.
fn number(b: &[u8], i: usize) -> Result<usize, ReadError> {
    let mut j = i + usize::from(b.get(i) == Some(&b'-'));
    j = match b.get(j) {
        Some(b'0') => j + 1,
        Some(b'1'..=b'9') => digits(b, j),
        _ => return Err(refusal(j, "a digit expected in a number")),
    };
    if b.get(j) == Some(&b'.') {
        let k = digits(b, j + 1);
        if k == j + 1 {
            return Err(refusal(j + 1, "a digit expected after the point of a number"));
        }
        j = k;
    }
    if matches!(b.get(j), Some(b'e' | b'E')) {
        j += 1 + usize::from(matches!(b.get(j + 1), Some(b'+' | b'-')));
        let k = digits(b, j);
        if k == j {
            return Err(refusal(j, "a digit expected in the exponent of a number"));
        }
        j = k;
    }
    Ok(j)
}

/// A member's name and its colon at `j`: the bytes of the name's literal,
/// its quotes among them, and the offset past the colon.
fn member_name(b: &[u8], j: usize) -> Result<((usize, usize), usize), ReadError> {
    if b.get(j) != Some(&b'"') {
        return Err(refusal(j, "a member name expected"));
    }
    let end = literal_end(b, j)?;
    let k = space(b, end);
    if b.get(k) != Some(&b':') {
        return Err(refusal(k, "a colon expected after a member name"));
    }
    Ok(((j, end), k + 1))
}

/// A container the reader has opened and not yet closed.
struct Open {
    node: usize,
    kind: Kind,
    /// Where its opening bracket is.
    start: usize,
    /// The values read so far.
    len: usize,
    /// The bytes of the name read for the member whose value comes next.
    pending: Option<(usize, usize)>,
    /// Each different member name read so far, with the node of the first
    /// member under it, in memory or past it on the reader's stack of names.
    /// The counting pass keeps no name.
    names: Names,
}

/// A container on the reader's stack that went to the spill folder. Its
/// names go to a second file before it, each as the node of the first
/// member under it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OpenRecord {
    pub(crate) node: u64,
    pub(crate) start: u64,
    pub(crate) len: u64,
    /// How many names it has in the second file.
    pub(crate) names: u64,
    /// Where its names past memory start on the reader's stack of names, or
    /// `u64::MAX`.
    pub(crate) run: u64,
    pub(crate) kind: Kind,
    /// Whether its new names go past memory.
    pub(crate) full: bool,
}

/// The containers the reader has opened and not closed, the outermost
/// first. The newest are kept in memory. Each time those in memory fill
/// another block, the memory available is read. Where it has no room for
/// another block, every container in memory but the newest block moves to
/// `filed`, a stack that writes them to its spill file as its own blocks
/// fill and keeps its newest block in memory. They come back a block at a
/// time as the containers close.
struct OpenStack {
    /// The containers in memory, the newest last. While `filed` holds a
    /// container, at least one container is here.
    top: Vec<Open>,
    /// The containers moved out of `top`: in its spill file, but for the
    /// newest block of them, which it keeps in memory.
    filed: Stack<OpenRecord>,
    /// The names of those containers, each as its first member's node.
    names: Stack<u64>,
    /// Where the files go, and how the memory available is read.
    place: Placement,
    /// How many containers make a block.
    block: usize,
}

impl OpenStack {
    /// An empty stack whose older containers go where `place` says, `block`
    /// containers at a time.
    fn new(place: &Placement, block: usize) -> OpenStack {
        OpenStack { top: Vec::new(), filed: Stack::with_block(place, block), names: Stack::with_block(place, block), place: place.clone(), block }
    }

    /// How many containers are open.
    fn len(&self) -> usize {
        self.filed.len() + self.top.len()
    }

    /// The newest container.
    fn last(&self) -> Option<&Open> {
        self.top.last()
    }

    /// The newest container, to change.
    fn last_mut(&mut self) -> Option<&mut Open> {
        self.top.last_mut()
    }

    /// Opens `open` as the newest container.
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

    /// Closes the newest container and gives it back. Where that empties the
    /// memory and the files hold a container, their newest block comes back.
    /// `name_of` reads a member's name, so each name is read again from its
    /// first member.
    ///
    /// # Errors
    ///
    /// A file could not be read.
    fn pop(&mut self, name_of: impl Fn(usize) -> String) -> Result<Option<Open>, SpillError> {
        let popped = self.top.pop();
        if self.top.is_empty() && !self.filed.is_empty() {
            let mut back = Vec::with_capacity(self.block);
            while back.len() < self.block {
                let Some(record) = self.filed.pop()? else { break };
                let mut kept = HashMap::with_capacity(record.names as usize);
                for _ in 0..record.names {
                    let first = self.names.pop()?.expect("a container's name") as usize;
                    kept.insert(name_of(first), first);
                }
                let names = Names { kept, full: record.full, run: (record.run != u64::MAX).then_some(record.run as usize) };
                back.push(Open { node: record.node as usize, kind: record.kind, start: record.start as usize, len: record.len as usize, pending: None, names });
            }
            back.reverse();
            self.top = back;
        }
        Ok(popped)
    }

    /// Whether the memory available has room for another block of
    /// containers, each as large as those of the newest block.
    fn room(&self) -> Result<bool, SpillError> {
        let newest = &self.top[self.top.len() - self.block..];
        let block: usize = newest.iter().map(open_bytes).sum();
        self.place.holds(block as u64)
    }

    /// Moves every container in memory but the newest block to `filed`, the
    /// oldest first, and their names to `names`. Only the newest container
    /// has a pending name.
    fn spill(&mut self) -> Result<(), SpillError> {
        let out = self.top.len() - self.block;
        for open in self.top.drain(..out) {
            for &first in open.names.kept.values() {
                self.names.push(first as u64)?;
            }
            self.filed.push(OpenRecord {
                node: open.node as u64,
                start: open.start as u64,
                len: open.len as u64,
                names: open.names.kept.len() as u64,
                run: open.names.run.map_or(u64::MAX, |run| run as u64),
                kind: open.kind,
                full: open.names.full,
            })?;
        }
        Ok(())
    }
}

/// The bytes an open container takes in memory: its slot on the stack, its
/// map's slots, and its names' text.
fn open_bytes(open: &Open) -> usize {
    size_of::<Open>() + open.names.bytes()
}

/// How many values and records' roots a reading has made.
#[derive(Clone, Copy, Debug, Default)]
struct Counts {
    nodes: usize,
    roots: usize,
}

/// The pass a reader runs over a JSON text or a JSON Lines file. The
/// counting pass counts the values and the records' roots it makes, and
/// keeps none of them. The writing pass writes them into stores made at
/// those counts.
enum Pass {
    Counting(Counts),
    Writing(Box<Writers>),
}

/// The writers of the stores the writing pass fills.
struct Writers {
    nodes: Writer<NodeRecord>,
    roots: Writer<u64>,
}

impl Pass {
    /// The writing pass, its writers made at `counts`, each in memory or in
    /// the spill folder as `place` decides for its size.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` has a value it does not take, or a spill file could not
    /// be made.
    fn writing(counts: Counts, place: &Placement) -> Result<Pass, SpillError> {
        Ok(Pass::Writing(Box::new(Writers { nodes: Writer::placed(counts.nodes, place)?, roots: Writer::placed(counts.roots, place)? })))
    }

    /// How many values and roots the pass has made so far.
    fn counts(&self) -> Counts {
        match self {
            Pass::Counting(counts) => *counts,
            Pass::Writing(w) => Counts { nodes: w.nodes.len(), roots: w.roots.len() },
        }
    }

    /// Whether the pass keeps what it reads, and so each object's names.
    fn writes(&self) -> bool {
        matches!(self, Pass::Writing(_))
    }

    /// Keeps `node` after the others and returns its index.
    fn node(&mut self, node: NodeRecord) -> usize {
        match self {
            Pass::Counting(counts) => {
                counts.nodes += 1;
                counts.nodes - 1
            }
            Pass::Writing(w) => w.nodes.push(node),
        }
    }

    /// Changes the node at `k`, which the counting pass does not keep.
    fn change(&mut self, k: usize, change: impl FnOnce(&mut NodeRecord)) {
        match self {
            Pass::Counting(_) => {}
            Pass::Writing(w) => w.nodes.update(k, change),
        }
    }

    /// Takes back every node from `len` on.
    fn truncate(&mut self, len: usize) {
        match self {
            Pass::Counting(counts) => counts.nodes = counts.nodes.min(len),
            Pass::Writing(w) => w.nodes.truncate(len),
        }
    }

    /// Keeps node `k` as the next record's root.
    fn root(&mut self, k: usize) {
        match self {
            Pass::Counting(counts) => counts.roots += 1,
            Pass::Writing(w) => {
                w.roots.push(k as u64);
            }
        }
    }

    /// The name of the member that node `k` is, read again from `b`. The
    /// counting pass keeps no node, so it gives none.
    fn name_of(&self, k: usize, b: &[u8]) -> String {
        match self {
            Pass::Counting(_) => String::new(),
            Pass::Writing(w) => {
                let node = w.nodes.get(k).expect("a member's node is written");
                literal_text(b, node.name_start, node.name_end).into_owned()
            }
        }
    }

    /// The stores the writing pass filled.
    ///
    /// # Errors
    ///
    /// The pass counted rather than wrote, or more or fewer records were
    /// written than counted.
    fn finish(self) -> Result<(Store<NodeRecord>, Store<u64>), ReadError> {
        match self {
            Pass::Counting(_) => Err("a counting pass keeps no store".into()),
            Pass::Writing(w) => {
                let Writers { nodes, roots } = *w;
                Ok((nodes.finish()?, roots.finish()?))
            }
        }
    }
}

/// A reading of a JSON text or a JSON Lines file in one pass, which counts
/// or writes what it reads.
struct Reader<'a> {
    b: &'a [u8],
    kept: Pass,
    /// Where the open containers go once the memory available has no room
    /// for them.
    place: Placement,
    /// How many open containers go to the spill folder at a time.
    block: usize,
    /// How deep the containers of the records read so far nest, the root
    /// container counting one.
    deepest: u32,
    /// Whether the spill store stopped the reading, a failure that says
    /// nothing about the bytes, as against the bytes breaking the grammar.
    store_failed: bool,
}

impl<'a> Reader<'a> {
    /// A reader of `b` that runs the pass `kept`, its open containers going
    /// where `place` says, `block` at a time.
    fn new(b: &'a [u8], kept: Pass, place: &Placement, block: usize) -> Reader<'a> {
        Reader { b, kept, place: place.clone(), block, deepest: 0, store_failed: false }
    }

    /// Reads the bytes as one JSON text, or as a JSON Lines file where
    /// `lines`.
    fn read(&mut self, lines: bool) -> Result<(), ReadError> {
        if lines { self.read_lines() } else { self.read_text() }
    }

    /// Reads the bytes as one JSON text: one value, whitespace around it,
    /// nothing else.
    fn read_text(&mut self) -> Result<(), ReadError> {
        let b = self.b;
        if b.starts_with(b"\xEF\xBB\xBF") {
            return Err("a byte order mark, which does not open a JSON text".into());
        }
        let start = space(b, 0);
        if start == b.len() {
            return Err("no value: the input is empty or whitespace alone".into());
        }
        let mut deepest = 0;
        let end = self.value(b, start, 1, &mut deepest)?;
        let after = space(b, end);
        if after != b.len() {
            return Err(refusal(after, "bytes after the value"));
        }
        self.deepest = deepest;
        self.kept.root(0);
        Ok(())
    }

    /// Reads the bytes as a JSON Lines file: each line one JSON text, a blank
    /// line nothing, and a line that is not a JSON text a record of its own, a
    /// text node over the line without the whitespace around it. The nodes
    /// read from such a line before it broke are taken back. What the system
    /// refused while a line was read stops the reading.
    fn read_lines(&mut self) -> Result<(), ReadError> {
        let b = self.b;
        if b.starts_with(b"\xEF\xBB\xBF") {
            return Err("a byte order mark, which does not open a JSON Lines file".into());
        }
        if let Err(e) = crate::utf8_simd::from_utf8(b) {
            return Err(format!("bytes that are not UTF-8 at byte {}, where a JSON Lines file is UTF-8", e.valid_up_to()).into());
        }
        let (mut at, mut line) = (0usize, 0u64);
        let mut read = false;
        let mut first_bad: Option<BadLine> = None;
        while at < b.len() {
            line += 1;
            let line_end = b[at..].iter().position(|&c| c == b'\n').map_or(b.len(), |p| at + p);
            let text = &b[..line_end];
            let start = space(text, at);
            if start < line_end {
                let root = self.kept.counts().nodes;
                let mut deepest = 0;
                match self.line_value(text, start, line, &mut deepest) {
                    Ok(()) => {
                        self.deepest = self.deepest.max(deepest);
                        read = true;
                    }
                    Err(refused @ ReadError::Refused { .. }) => return Err(refused),
                    Err(ReadError::Invalid(why)) => {
                        self.kept.truncate(root);
                        let mut end = line_end;
                        while end > start && matches!(b[end - 1], b' ' | b'\t' | b'\r') {
                            end -= 1;
                        }
                        self.kept.node(NodeRecord { start, end, parent: NO_PARENT, name_start: start, name_end: start, index: 0, len: 0, keys: 0, record: line, depth: 0, kind: Kind::Text });
                        first_bad.get_or_insert(BadLine { line, why });
                    }
                }
                self.kept.root(root);
            }
            at = line_end + 1;
        }
        if !read {
            return Err(ReadError::Invalid(match first_bad {
                Some(first) => format!("no line is a JSON text; line {}: {}", first.line, first.why),
                None => "no value: every line is empty or whitespace alone".to_string(),
            }));
        }
        Ok(())
    }

    /// Reads line `line`'s value at `start` of `text`, the bytes up to the
    /// line's end. After the value the line has whitespace alone.
    fn line_value(&mut self, text: &[u8], start: usize, line: u64, deepest: &mut u32) -> Result<(), ReadError> {
        let end = self.value(text, start, line, deepest)?;
        match space(text, end) {
            after if after == text.len() => Ok(()),
            after => Err(refusal(after, "bytes after the value")),
        }
    }

    /// Reads the value at `start` of `text`, the bytes up to the end of its
    /// record, as part of record `record`; the offset past it. Containers
    /// are kept on a stack, so nesting of any depth reads. `deepest` takes
    /// how deep the containers nest, the root container counting one.
    fn value(&mut self, text: &[u8], start: usize, record: u64, deepest: &mut u32) -> Result<usize, ReadError> {
        let b = text;
        let mut stack = OpenStack::new(&self.place, self.block);
        // The objects' names that went past memory, each open object's the
        // newest run.
        let mut names = NameStack::new(&self.place, self.block);
        let mut i = space(b, start);
        loop {
            let depth = stack.len() as u32;
            let k = self.kept.counts().nodes;
            let writes = self.kept.writes();
            let (parent, name, index) = match stack.last_mut() {
                Some(open) => {
                    let index = open.len;
                    open.len += 1;
                    let name = open.pending.take();
                    if writes && let Some((name_start, name_end)) = name {
                        open.names.add(&literal_text(self.b, name_start, name_end), k, &mut names).map_err(|failed| {
                            self.store_failed = true;
                            stacks_refused(i, failed)
                        })?;
                    }
                    (open.node, name, index)
                }
                None => (NO_PARENT, None, 0),
            };
            let at = i;
            let (name_start, name_end) = name.unwrap_or((at, at));
            let mut node = NodeRecord { start: at, end: at, parent, name_start, name_end, index, len: 0, keys: 0, record, depth, kind: Kind::Null };
            match b.get(i) {
                None => {
                    return Err(match stack.last() {
                        Some(open) => ReadError::Invalid(format!("the input ends inside the {} opened at byte {}", open.kind.name(), open.start)),
                        None => refusal(i, "a value expected where the input ends"),
                    });
                }
                Some(b'{') => {
                    node.kind = Kind::Object;
                    *deepest = (*deepest).max(depth + 1);
                    let here = self.kept.node(node);
                    let j = space(b, i + 1);
                    if b.get(j) == Some(&b'}') {
                        self.kept.change(here, |n| n.end = j + 1);
                        i = j + 1;
                    } else {
                        let (name, after) = member_name(b, j)?;
                        stack.push(Open { node: here, kind: Kind::Object, start: at, len: 0, pending: Some(name), names: Names::default() }).map_err(|failed| {
                            self.store_failed = true;
                            stacks_refused(at, failed)
                        })?;
                        i = space(b, after);
                        continue;
                    }
                }
                Some(b'[') => {
                    node.kind = Kind::Array;
                    *deepest = (*deepest).max(depth + 1);
                    let here = self.kept.node(node);
                    let j = space(b, i + 1);
                    if b.get(j) == Some(&b']') {
                        self.kept.change(here, |n| n.end = j + 1);
                        i = j + 1;
                    } else {
                        stack.push(Open { node: here, kind: Kind::Array, start: at, len: 0, pending: None, names: Names::default() }).map_err(|failed| {
                            self.store_failed = true;
                            stacks_refused(at, failed)
                        })?;
                        i = j;
                        continue;
                    }
                }
                Some(b'"') => {
                    let end = literal_end(b, i)?;
                    node.kind = Kind::String;
                    node.end = end;
                    self.kept.node(node);
                    i = end;
                }
                Some(b't') if b[i..].starts_with(b"true") => {
                    node.kind = Kind::Bool;
                    node.end = i + 4;
                    self.kept.node(node);
                    i += 4;
                }
                Some(b'f') if b[i..].starts_with(b"false") => {
                    node.kind = Kind::Bool;
                    node.end = i + 5;
                    self.kept.node(node);
                    i += 5;
                }
                Some(b'n') if b[i..].starts_with(b"null") => {
                    node.kind = Kind::Null;
                    node.end = i + 4;
                    self.kept.node(node);
                    i += 4;
                }
                Some(b'-' | b'0'..=b'9') => {
                    let end = number(b, i)?;
                    node.kind = Kind::Number;
                    node.end = end;
                    self.kept.node(node);
                    i = end;
                }
                Some(_) => return Err(refusal(i, "a value expected")),
            }
            // A value ended at `i`: a comma brings the next of its container,
            // a closing bracket ends the container, and the loop climbs out.
            loop {
                let Some(open) = stack.last_mut() else {
                    return Ok(i);
                };
                i = space(b, i);
                match (open.kind, b.get(i)) {
                    (Kind::Object, Some(b',')) => {
                        let (name, after) = member_name(b, space(b, i + 1))?;
                        open.pending = Some(name);
                        i = space(b, after);
                        break;
                    }
                    (Kind::Array, Some(b',')) => {
                        i = space(b, i + 1);
                        break;
                    }
                    (Kind::Object, Some(b'}')) | (Kind::Array, Some(b']')) => {
                        let (kept, input) = (&self.kept, self.b);
                        let done = stack.pop(|first| kept.name_of(first, input)).map_err(|failed| {
                            self.store_failed = true;
                            stacks_refused(i, failed)
                        })?.unwrap_or_else(|| unreachable!("the stack top was just read"));
                        let len = done.len;
                        let keys = done.names.close(&mut names, |first| Ok::<_, SpillError>(kept.name_of(first, input))).map_err(|failed| {
                            self.store_failed = true;
                            stacks_refused(i, failed)
                        })?;
                        self.kept.change(done.node, |n| {
                            n.end = i + 1;
                            n.len = len;
                            n.keys = keys;
                        });
                        i += 1;
                    }
                    (kind, None) => {
                        return Err(ReadError::Invalid(format!("the input ends inside the {} opened at byte {}", kind.name(), open.start)));
                    }
                    (Kind::Object, Some(_)) => return Err(refusal(i, "a comma or a closing brace expected after a member")),
                    (Kind::Array, Some(_)) => return Err(refusal(i, "a comma or a closing bracket expected after a value")),
                    (_, _) => unreachable!("only containers are open"),
                }
            }
        }
    }
}

/// The JSON text `b`: one value, whitespace around it, nothing else. Its
/// values are kept in memory when they fit the memory available, and in the
/// spill folder otherwise.
///
/// # Errors
///
/// Bytes that are not a JSON text, naming the first byte that breaks the
/// grammar and what was expected there; a byte order mark, which does not open
/// a JSON text (the `text` lens takes one off first); each as
/// [`ReadError::Invalid`]. A spill file the system would not make, write or
/// read is [`ReadError::Refused`].
pub fn parse(b: &[u8]) -> Result<Document, ReadError> {
    parse_with(b, false, &Placement::Measured)
}

/// The JSON Lines file `b`: each line one JSON text, a blank line nothing,
/// and a line that is not a JSON text a record of its own, a text node over the
/// line without the whitespace around it. [`Document::bad`] says where and
/// how the grammar breaks in each such line. The values are kept as
/// [`parse`] keeps them.
///
/// # Errors
///
/// A byte order mark; bytes that are not UTF-8; no line that is a JSON text,
/// the first line named where some line has more than whitespace; each as
/// [`ReadError::Invalid`]. A spill file the system would not make, write or
/// read is [`ReadError::Refused`].
pub fn parse_lines(b: &[u8]) -> Result<Document, ReadError> {
    parse_with(b, true, &Placement::Measured)
}

/// [`parse`], or [`parse_lines`] where `lines`, with each structure placed by
/// `place`. The bytes are read twice. The counting pass keeps nothing, and it
/// refuses what the reading refuses. The writing pass writes each structure
/// into a store made at the count the first pass gave.
///
/// # Errors
///
/// What [`parse`] or [`parse_lines`] refuses.
pub(crate) fn parse_with(b: &[u8], lines: bool, place: &Placement) -> Result<Document, ReadError> {
    parse_in_blocks(b, lines, place, BLOCK)
}

/// [`parse_with`], with the open containers going to the spill folder
/// `block` at a time.
fn parse_in_blocks(b: &[u8], lines: bool, place: &Placement, block: usize) -> Result<Document, ReadError> {
    parse_kept_separate(b, lines, place, block)?
}

/// [`parse_in_blocks`]'s reading, with what the bytes refuse kept separate from a
/// failure of the spill store: the inner error says the bytes are not a JSON
/// text, or not a JSON Lines file, and the outer one that the reading could not
/// be made, which says nothing about the bytes.
///
/// # Errors
///
/// A setting the spill store does not take, a count it did not meet, or what
/// the system refused it, as [`parse`] says each.
fn parse_kept_separate(b: &[u8], lines: bool, place: &Placement, block: usize) -> Result<Result<Document, ReadError>, ReadError> {
    let apart = |refused: ReadError, store_failed: bool| {
        if store_failed || matches!(refused, ReadError::Refused { .. }) { Err(refused) } else { Ok(Err(refused)) }
    };
    // The counting reader is dropped before the stores are made.
    let counts = {
        let mut counting = Reader::new(b, Pass::Counting(Counts::default()), place, block);
        if let Err(refused) = counting.read(lines) {
            return apart(refused, counting.store_failed);
        }
        counting.kept.counts()
    };
    let mut writing = Reader::new(b, Pass::writing(counts, place)?, place, block);
    if let Err(refused) = writing.read(lines) {
        return apart(refused, writing.store_failed);
    }
    let depth = writing.deepest;
    let (records, roots) = writing.kept.finish()?;
    Ok(Ok(Document { records, roots, depth, lines }))
}

impl Document {
    /// How many values the document has, with a text node for each line
    /// that is not a JSON text.
    #[must_use]
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Whether the document has no value.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Value `k`, its texts read from `input`, the bytes from which the
    /// document was read.
    #[must_use]
    pub fn node<'a>(&'a self, k: usize, input: &'a [u8]) -> Node<'a> {
        Node { doc: self, input, k }
    }

    /// Every value in document order, as [`Document::node`] reads each.
    pub fn nodes<'a>(&'a self, input: &'a [u8]) -> impl ExactSizeIterator<Item = Node<'a>> + 'a {
        (0..self.len()).map(move |k| self.node(k, input))
    }

    /// The root of each record, in order: its value, or its text node.
    pub fn roots(&self) -> impl ExactSizeIterator<Item = usize> + '_ {
        self.roots.iter().map(|&root| root as usize)
    }

    /// Each line that is not a JSON text, in order, with where and how the
    /// grammar breaks. Each such line is read again from `input` to find
    /// why.
    ///
    /// # Panics
    ///
    /// `input` is not the bytes from which the document was read, so such a
    /// line reads as a JSON text.
    pub fn bad<'a>(&'a self, input: &'a [u8]) -> impl Iterator<Item = BadLine> + 'a {
        self.roots().map(|root| &self.records[root]).filter(|node| node.kind == Kind::Text).map(move |node| {
            let line_end = input[node.start..].iter().position(|&c| c == b'\n').map_or(input.len(), |p| node.start + p);
            let mut reader = Reader::new(input, Pass::Counting(Counts::default()), &Placement::Measured, BLOCK);
            let mut deepest = 0;
            let why = reader.line_value(&input[..line_end], node.start, node.record, &mut deepest).expect_err("a line the reader refused is refused again");
            BadLine { line: node.record, why: why.into() }
        })
    }

    /// The steps of every value's path, a JSON Pointer from its record's
    /// root, led by the record's line in a JSON Lines file. A JSON text's
    /// root has the empty pointer. A member's step is its name, an item's its
    /// position in its array. `input` is the bytes from which the document was
    /// read.
    /// Value `k`'s path is `Steps::path(&steps, k + 1)`, since node 0 of the
    /// steps is the root. The steps are counted first and written into stores
    /// that can spill.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` has a value it does not take, as
    /// [`ReadError::Invalid`], or a spill file the system would not make, as
    /// [`ReadError::Refused`].
    pub fn steps(&self, input: &[u8]) -> Result<Arc<Steps>, ReadError> {
        self.steps_with(input, &Placement::Measured)
    }

    /// [`Document::steps`], with `place` deciding where the stores are kept.
    pub(crate) fn steps_with(&self, input: &[u8], place: &Placement) -> Result<Arc<Steps>, ReadError> {
        let mut label = String::new();
        let mut table = LabelTable::new(place);
        for k in 0..self.len() {
            if self.label_into(k, input, &mut label) {
                table.count(&label)?;
            }
        }
        let mut steps = StepsWriter::new(self.len(), table, place)?;
        for k in 0..self.len() {
            let parent = self.records[k].parent;
            let above = if parent == NO_PARENT { Steps::ROOT } else { parent + 1 };
            if self.label_into(k, input, &mut label) {
                steps.push(above, &label, 0);
            } else {
                steps.bare(above);
            }
        }
        Ok(Arc::new(steps.finish()?))
    }

    /// Writes value `k`'s step into `out`, in place of what it had, and says
    /// whether it has one. A JSON Lines record's root has its line, a member
    /// its name with `~` and `/` escaped as RFC 6901 writes them, and an item
    /// its position in its array. A JSON text's root has no step.
    fn label_into(&self, k: usize, input: &[u8], out: &mut String) -> bool {
        use std::fmt::Write;
        out.clear();
        let node = &self.records[k];
        if node.parent == NO_PARENT {
            if self.lines {
                write!(out, "{}", node.record).expect("a String takes any text");
            }
            return self.lines;
        }
        if node.name_end > node.name_start {
            for c in literal_text(input, node.name_start, node.name_end).chars() {
                match c {
                    '~' => out.push_str("~0"),
                    '/' => out.push_str("~1"),
                    c => out.push(c),
                }
            }
            return true;
        }
        if self.records[node.parent].kind == Kind::Array {
            write!(out, "{}", node.index).expect("a String takes any text");
            return true;
        }
        false
    }

    /// The root of the first record that is a JSON text.
    fn first_root(&self) -> Option<&NodeRecord> {
        self.roots().map(|root| &self.records[root]).find(|node| node.kind != Kind::Text)
    }

    /// The keys of the record whose root is `root`, in the order they come:
    /// an object's different member names, read from `input`, an array's
    /// positions. A scalar or a text record has none.
    fn keys_of(&self, root: usize, input: &[u8]) -> Vec<Key> {
        let node = &self.records[root];
        if !node.kind.is_container() {
            return Vec::new();
        }
        let mut keys: Vec<Key> = Vec::new();
        let mut seen: HashSet<Key> = HashSet::new();
        let inside = self.records[root + 1..].iter().take_while(|n| n.record == node.record && n.depth > node.depth);
        for child in inside.filter(|n| n.parent == root) {
            let key = if child.name_end > child.name_start {
                Key::Name(literal_text(input, child.name_start, child.name_end).into_owned())
            } else {
                Key::Position(child.index)
            };
            if seen.insert(key.clone()) {
                keys.push(key);
            }
        }
        keys
    }
}

/// A key of a JSON Lines record: an object's member name, or an array's
/// position.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Name(String),
    Position(usize),
}

impl Key {
    /// The key as evidence shows it: a name as written, a position in
    /// brackets.
    #[must_use]
    pub fn shown(&self) -> String {
        match self {
            Key::Name(name) => name.clone(),
            Key::Position(index) => format!("[{index}]"),
        }
    }
}

/// What detection weighs of a JSON Lines reading: the template, the keys
/// more than half its JSON records have; its non-blank lines, every record
/// the reading makes; the records that are JSON texts with a key of the
/// template; and how many have none, with the first one's line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinesTemplate {
    /// The template's keys, in the order the records first give them.
    pub keys: Vec<Key>,
    pub lines: usize,
    pub on: usize,
    pub off: usize,
    pub first_off: Option<u64>,
}

impl LinesTemplate {
    /// Whether the reading is JSON Lines: two records or more with a key of
    /// the template, and nine in ten of the non-blank lines.
    #[must_use]
    pub fn holds(&self) -> bool {
        self.on >= 2 && self.on * 10 >= self.lines * 9
    }
}

/// The JSON Lines reading of `bytes` and its template, where the lines are
/// JSON Lines by it ([`LinesTemplate::holds`]). A record with a key opens an
/// object or an array, so bytes where fewer than nine in ten non-blank lines
/// open one are passed over before any line is parsed.
///
/// # Errors
///
/// A failure of the spill store, which says nothing about the bytes: a setting it
/// does not take, a count it did not meet, or what the system refused it, the
/// memory for a store or a spill file it would not make, write or read. The
/// bytes may be JSON Lines all the same.
pub fn lines_reading(bytes: &[u8]) -> Result<Option<(Document, LinesTemplate)>, ReadError> {
    let (mut lines, mut opens) = (0usize, 0usize);
    for line in bytes.split(|&c| c == b'\n') {
        match line.get(space(line, 0)) {
            Some(b'{' | b'[') => {
                lines += 1;
                opens += 1;
            }
            Some(_) => lines += 1,
            None => {}
        }
    }
    if opens < 2 || opens * 10 < lines * 9 {
        return Ok(None);
    }
    let doc = match parse_kept_separate(bytes, true, &Placement::Measured, BLOCK)? {
        Ok(doc) => doc,
        Err(why) => {
            crate::trace::event(format_args!("json: the lines refused as JSON Lines: {why}"));
            return Ok(None);
        }
    };
    let found = template(&doc, bytes);
    Ok(found.holds().then_some((doc, found)))
}

/// The template of the JSON Lines reading `doc`, its names read from
/// `input`, the bytes from which it was read. The records are read twice: once
/// to count how many have each key, and once to find which have a key of the
/// template.
#[must_use]
pub fn template(doc: &Document, input: &[u8]) -> LinesTemplate {
    let json = || doc.roots().filter(|&root| doc.records[root].kind != Kind::Text);
    let mut order: Vec<Key> = Vec::new();
    let mut counts: HashMap<Key, usize> = HashMap::new();
    for root in json() {
        for key in doc.keys_of(root, input) {
            match counts.get_mut(&key) {
                Some(count) => *count += 1,
                None => {
                    counts.insert(key.clone(), 1);
                    order.push(key);
                }
            }
        }
    }
    let records = json().count();
    let keys: Vec<Key> = order.into_iter().filter(|k| counts.get(k).is_some_and(|&n| n * 2 > records)).collect();
    let (mut on, mut off, mut first_off) = (0, 0, None);
    for root in json() {
        if doc.keys_of(root, input).iter().any(|k| keys.contains(k)) {
            on += 1;
        } else {
            off += 1;
            first_off.get_or_insert(doc.records[root].record);
        }
    }
    LinesTemplate { lines: doc.roots().len(), on, off, first_off, keys }
}

/// What a reading carries of the document it cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JsonLayout {
    /// The root kind of the first record that is a JSON text.
    pub root: Kind,
    /// How deep the containers nest.
    pub depth: u32,
    /// The records, 1 for a JSON text; a JSON Lines file's text records
    /// among them.
    pub records: u32,
    /// Whether the reading is a JSON Lines file.
    pub lines: bool,
}

impl JsonLayout {
    fn of(doc: &Document) -> JsonLayout {
        JsonLayout { root: doc.first_root().map_or(Kind::Null, |n| n.kind), depth: doc.depth, records: doc.roots.len() as u32, lines: doc.lines }
    }
}

/// The layout detection gives `bytes` where they are a JSON text whose root
/// is an object or an array, or text whose lines read as JSON Lines by
/// their [`template`].
///
/// # Errors
///
/// A failure of the spill store, which says nothing about the bytes, as
/// [`lines_reading`] says it.
pub fn layout(bytes: &[u8]) -> Result<Option<JsonLayout>, ReadError> {
    let Some(&first) = bytes.get(space(bytes, 0)) else {
        return Ok(None);
    };
    if matches!(first, b'{' | b'[') {
        match parse_kept_separate(bytes, false, &Placement::Measured, BLOCK)? {
            Ok(doc) => return Ok(Some(JsonLayout::of(&doc))),
            Err(why) => crate::trace::event(format_args!("json: the bytes refused as one JSON text, so their lines are tried: {why}")),
        }
    }
    if !crate::detect::is_text(bytes) {
        return Ok(None);
    }
    Ok(lines_reading(bytes)?.map(|(doc, _)| JsonLayout::of(&doc)))
}

/// The fold of an object or an array: its values, the distinct names among
/// an object's, its depth, its bytes and its path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContainerFold<'a> {
    pub len: usize,
    pub keys: usize,
    pub depth: u32,
    pub bytes: usize,
    pub path: PathRef<'a>,
}

/// The fold of a member: its name, the kind of its value, its depth, its
/// bytes from the name to the value's end, and its path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemberFold<'a> {
    pub name: &'a str,
    pub kind: Kind,
    pub depth: u32,
    pub bytes: usize,
    pub path: PathRef<'a>,
}

/// The fold of a record of a JSON Lines file: its line, its root's kind and
/// values, its bytes and its path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordFold<'a> {
    pub line: u64,
    pub kind: Kind,
    pub len: usize,
    pub bytes: usize,
    pub path: PathRef<'a>,
}

/// What a unit of the cut folds to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fold<'a> {
    Object(ContainerFold<'a>),
    Array(ContainerFold<'a>),
    Member(MemberFold<'a>),
    Record(RecordFold<'a>),
}

/// An object's or an array's fold as its store keeps it. Its fields have
/// fixed positions in memory, and its path is kept as the number of its node in
/// the tree of steps.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ContainerRecord {
    pub(crate) len: u64,
    pub(crate) keys: u64,
    pub(crate) bytes: u64,
    pub(crate) path: u64,
    pub(crate) depth: u32,
    /// Whether the container is an object; else it is an array.
    pub(crate) object: bool,
}

/// A member's fold as its store keeps it. Its fields have fixed positions in
/// memory, its name is a [`Text`], and its path is kept as the number of its
/// node in the tree of steps.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MemberRecord {
    pub(crate) name: Text,
    pub(crate) bytes: u64,
    pub(crate) path: u64,
    pub(crate) depth: u32,
    pub(crate) kind: Kind,
}

/// The fold of a record of a JSON Lines file, or of a table's row, as its
/// store keeps it. Its fields have fixed positions in memory, and its path is
/// kept as the number of its node in the tree of steps.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LineRecord {
    pub(crate) len: u64,
    pub(crate) bytes: u64,
    pub(crate) path: u64,
    pub(crate) line: u64,
    pub(crate) kind: Kind,
}

/// The folds of the partition of a JSON cut, or of one of its layers, with
/// the text table and the tree of steps that keep the texts and paths they
/// name. The partition and each layer have one kind of unit, so each keeps
/// one kind of record. The CSV and TSV cuts keep their folds this way too.
#[derive(Clone, Debug)]
pub struct Folds {
    kept: Kept,
    texts: Texts,
    steps: Arc<Steps>,
}

/// The records of one kind of fold.
#[derive(Clone, Debug)]
enum Kept {
    Containers(Store<ContainerRecord>),
    Members(Store<MemberRecord>),
    Lines(Store<LineRecord>),
}

impl Folds {
    /// The folds of objects and arrays.
    pub(crate) fn containers(records: impl Into<Store<ContainerRecord>>, texts: &Texts, steps: &Arc<Steps>) -> supertoken::Folds {
        supertoken::Folds::Json(Folds { kept: Kept::Containers(records.into()), texts: texts.clone(), steps: Arc::clone(steps) })
    }

    /// The folds of members.
    pub(crate) fn members(records: impl Into<Store<MemberRecord>>, texts: &Texts, steps: &Arc<Steps>) -> supertoken::Folds {
        supertoken::Folds::Json(Folds { kept: Kept::Members(records.into()), texts: texts.clone(), steps: Arc::clone(steps) })
    }

    /// The folds of the records of a JSON Lines file, or of a table's rows.
    pub(crate) fn lines(records: impl Into<Store<LineRecord>>, texts: &Texts, steps: &Arc<Steps>) -> supertoken::Folds {
        supertoken::Folds::Json(Folds { kept: Kept::Lines(records.into()), texts: texts.clone(), steps: Arc::clone(steps) })
    }

    /// How many folds there are, one for each unit.
    #[must_use]
    pub fn len(&self) -> usize {
        match &self.kept {
            Kept::Containers(store) => store.len(),
            Kept::Members(store) => store.len(),
            Kept::Lines(store) => store.len(),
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
        let path = |node: u64| self.steps.path_ref(node as usize);
        Some(match &self.kept {
            Kept::Containers(store) => {
                let record = store.get(k)?;
                let fold = ContainerFold { len: record.len as usize, keys: record.keys as usize, depth: record.depth, bytes: record.bytes as usize, path: path(record.path) };
                if record.object { Fold::Object(fold) } else { Fold::Array(fold) }
            }
            Kept::Members(store) => {
                let record = store.get(k)?;
                Fold::Member(MemberFold {
                    name: self.texts.get(&record.name, bytes).expect("a member has a name"),
                    kind: record.kind,
                    depth: record.depth,
                    bytes: record.bytes as usize,
                    path: path(record.path),
                })
            }
            Kept::Lines(store) => {
                let record = store.get(k)?;
                Fold::Record(RecordFold { line: record.line, kind: record.kind, len: record.len as usize, bytes: record.bytes as usize, path: path(record.path) })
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
            (Fold::Record(r), UnitField::Bytes) => r.bytes as f64,
            // A bracket, a quote or a line's end closes each of these units,
            // so none has a tail.
            (_, UnitField::Tail) => 0.0,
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

    /// The kind the fold names: a member's value's, a record's root's, a
    /// container's own.
    #[must_use]
    pub fn kind(&self) -> Kind {
        match self {
            Fold::Object(_) => Kind::Object,
            Fold::Array(_) => Kind::Array,
            Fold::Member(m) => m.kind,
            Fold::Record(r) => r.kind,
        }
    }
}

/// What a listing shows of a unit's fold, as `name=value` pairs: the path,
/// a member's name and its value's type, a record's line and root type, the
/// values and the distinct names, the depth and the bytes.
#[must_use]
pub fn fold_pairs(fold: &Fold<'_>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::with_capacity(5);
    each_fold_pair(fold, &mut |name, value| out.push((name.to_string(), value.to_string())));
    out
}

/// Gives `pair` the name and the value of each pair of [`fold_pairs`], in order.
#[doc(hidden)]
pub fn each_fold_pair(fold: &Fold<'_>, pair: &mut dyn FnMut(&str, std::fmt::Arguments<'_>)) {
    match fold {
        Fold::Object(c) => {
            pair("path", format_args!("{}", c.path.text()));
            pair("len", format_args!("{}", c.len));
            pair("keys", format_args!("{}", c.keys));
            pair("depth", format_args!("{}", c.depth));
            pair("bytes", format_args!("{}", c.bytes));
        }
        Fold::Array(c) => {
            pair("path", format_args!("{}", c.path.text()));
            pair("len", format_args!("{}", c.len));
            pair("depth", format_args!("{}", c.depth));
            pair("bytes", format_args!("{}", c.bytes));
        }
        Fold::Member(m) => {
            pair("path", format_args!("{}", m.path.text()));
            pair("name", format_args!("{}", m.name));
            pair("type", format_args!("{}", m.kind.name()));
            pair("depth", format_args!("{}", m.depth));
            pair("bytes", format_args!("{}", m.bytes));
        }
        Fold::Record(r) => {
            pair("line", format_args!("{}", r.line));
            pair("path", format_args!("{}", r.path.text()));
            pair("type", format_args!("{}", r.kind.name()));
            pair("len", format_args!("{}", r.len));
            pair("bytes", format_args!("{}", r.bytes));
        }
    }
}

/// The text of a quoted literal with its escapes undone, for a token's
/// value.
///
/// # Errors
///
/// Bytes that are not a string literal, or that run on past one.
pub fn unescape(literal: &[u8]) -> Result<String, String> {
    let end = literal_end(literal, 0)?;
    if end != literal.len() {
        return Err(refusal(end, "bytes after the string").into());
    }
    Ok(literal_text(literal, 0, end).into_owned())
}

/// `text` as a JSON string literal, which [`unescape`] reads back: quoted,
/// with the quote, the backslash and every control character escaped.
#[must_use]
pub fn literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    // The bytes escaped are characters of one byte each, so the runs between them
    // are whole characters.
    let mut run = 0;
    for (at, byte) in text.bytes().enumerate() {
        let escape = match byte {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            0x00..=0x1F => "\\u",
            _ => continue,
        };
        out.push_str(&text[run..at]);
        out.push_str(escape);
        if escape == "\\u" {
            std::fmt::Write::write_fmt(&mut out, format_args!("{byte:04x}")).expect("a String takes every write");
        }
        run = at + 1;
    }
    out.push_str(&text[run..]);
    out.push('"');
    out
}

/// The cut over a JSON text.
///
/// # Errors
///
/// Bytes that are not a JSON text, or a spill file the system would not make,
/// write or read, as [`parse`] says them.
pub fn cut(input: &CutInput) -> Result<Cutting, ReadError> {
    cut_as(input.bytes, input.shapes, false)
}

/// The cut over a JSON Lines file.
///
/// # Errors
///
/// Bytes that are not a JSON Lines file, or a spill file the system would not
/// make, write or read, as [`parse_lines`] says them.
pub fn cut_lines(input: &CutInput) -> Result<Cutting, ReadError> {
    cut_as(input.bytes, input.shapes, true)
}

/// The cut over `bytes` read as a JSON text, or as a JSON Lines file where
/// `lines`: one token per value or member's name, a string's head followed by
/// the standard cut's tokens over its text, and the standard cut's tokens
/// over a line that is not a JSON text; the root container, or each record, as
/// the partition; the objects, the arrays, the members and the standard
/// cut's own groupings inside the strings and the text records as layers.
///
/// # Errors
///
/// Bytes that are not a JSON text, or not a JSON Lines file, or a spill file the
/// system would not make, write or read, as [`parse`] says them.
pub fn cut_as(bytes: &[u8], shapes: &ShapeSet, lines: bool) -> Result<Cutting, ReadError> {
    cut_with(bytes, shapes, lines, &Placement::Measured)
}

/// [`cut_as`], with `place` deciding where each structure is kept.
///
/// # Errors
///
/// What [`cut_as`] refuses.
pub(crate) fn cut_with(bytes: &[u8], shapes: &ShapeSet, lines: bool, place: &Placement) -> Result<Cutting, ReadError> {
    let doc = parse_with(bytes, lines, place)?;
    cut_document(bytes, shapes, &doc, place)
}

/// The cut over a document already read. Each structure it makes is counted
/// first, then written into a store made at its count, in memory or in the
/// spill folder as `place` decides for its size.
///
/// # Errors
///
/// `TREX_SPILL` has a value it does not take, or a spill file could not be
/// made.
fn cut_document(bytes: &[u8], shapes: &ShapeSet, doc: &Document, place: &Placement) -> Result<Cutting, ReadError> {
    let steps = doc.steps_with(bytes, place)?;
    let mut texts = TextsBuilder::default();
    let CutFolds { partition, objects, arrays, members } = cut_folds(bytes, doc, &mut texts, place)?;
    let strings = string_tokens(bytes, doc, shapes, place)?;
    let (tokens, text) = cut_tokens(bytes, doc, &strings, place)?;
    let texts = texts.finish();
    let layers = vec![
        Layer::new("objects", objects.0, Folds::containers(objects.1, &texts, &steps)),
        Layer::new("arrays", arrays.0, Folds::containers(arrays.1, &texts, &steps)),
        Layer::new("members", members.0, Folds::members(members.1, &texts, &steps)),
        Layer::new("text", text, supertoken::Folds::None),
    ];
    let (units, folds) = match partition {
        Partition::Roots(units, records) => (units, Folds::containers(records, &texts, &steps)),
        Partition::Lines(units, records) => (units, Folds::lines(records, &texts, &steps)),
    };
    Ok(Cutting { tokens: crate::repeats::Grammar::flat(tokens), supertokens: units, folds, layers, layout: Some(Layout::Json(JsonLayout::of(doc))), axes: None, notes: Vec::new() })
}

/// What the cut folds: the units of its partition and of its objects,
/// arrays and members, each with its folds.
struct CutFolds {
    partition: Partition,
    objects: (Store<SuperToken>, Store<ContainerRecord>),
    arrays: (Store<SuperToken>, Store<ContainerRecord>),
    members: (Store<SuperToken>, Store<MemberRecord>),
}

/// The partition's units with their folds: a JSON text's root container,
/// or a JSON Lines file's records.
enum Partition {
    Roots(Store<SuperToken>, Store<ContainerRecord>),
    Lines(Store<SuperToken>, Store<LineRecord>),
}

/// The cut's units of its partition and of its objects, arrays and members,
/// with their folds. They are counted first, then written into stores made
/// at those counts. Value `k`'s path is node `k + 1` of the document's
/// steps, since node 0 of the steps is the root.
///
/// # Errors
///
/// `TREX_SPILL` has a value it does not take, or a spill file could not be
/// made.
fn cut_folds(bytes: &[u8], doc: &Document, texts: &mut TextsBuilder, place: &Placement) -> Result<CutFolds, SpillError> {
    let (mut roots, mut objects, mut arrays, mut members) = (0usize, 0usize, 0usize, 0usize);
    for node in doc.records.iter() {
        members += usize::from(node.name_end > node.name_start);
        match node.kind {
            Kind::Object | Kind::Array if !doc.lines && node.parent == NO_PARENT => roots += 1,
            Kind::Object => objects += 1,
            Kind::Array => arrays += 1,
            Kind::String | Kind::Number | Kind::Bool | Kind::Null | Kind::Text => {}
        }
    }
    let mut root_units: UnitsWriter<ContainerRecord> = UnitsWriter::new(roots, place)?;
    let mut object_units: UnitsWriter<ContainerRecord> = UnitsWriter::new(objects, place)?;
    let mut array_units: UnitsWriter<ContainerRecord> = UnitsWriter::new(arrays, place)?;
    let mut member_units: UnitsWriter<MemberRecord> = UnitsWriter::new(members, place)?;
    for (k, node) in doc.nodes(bytes).enumerate() {
        let path = (k + 1) as u64;
        let (start, end, depth, kind) = (node.start(), node.end(), node.depth(), node.kind());
        if let (Some((name_start, _)), Some(name)) = (node.name_span(), node.name()) {
            // The name's text starts after the literal's opening quote.
            let record = MemberRecord { name: texts.text(bytes, name_start + 1, &name), bytes: (end - name_start) as u64, path, depth, kind };
            member_units.push(SuperToken { start: name_start, end, depth: u64::from(depth), role: Role::Member }, record);
        }
        if kind == Kind::Object || kind == Kind::Array {
            let object = kind == Kind::Object;
            let record = ContainerRecord { len: node.len() as u64, keys: node.keys() as u64, bytes: (end - start) as u64, path, depth, object };
            let unit = SuperToken { start, end, depth: u64::from(depth), role: if object { Role::Object } else { Role::Array } };
            if !doc.lines && node.parent().is_none() {
                root_units.push(unit, record);
            } else if object {
                object_units.push(unit, record);
            } else {
                array_units.push(unit, record);
            }
        }
    }
    let partition = if doc.lines {
        let mut records: UnitsWriter<LineRecord> = UnitsWriter::new(doc.roots().len(), place)?;
        for r in doc.roots() {
            let root = doc.node(r, bytes);
            records.push(
                SuperToken { start: root.start(), end: root.end(), depth: 0, role: Role::Record },
                LineRecord { len: root.len() as u64, bytes: (root.end() - root.start()) as u64, path: (r + 1) as u64, line: root.record(), kind: root.kind() },
            );
        }
        let (units, folds) = records.finish()?;
        Partition::Lines(units, folds)
    } else {
        let (units, folds) = root_units.finish()?;
        Partition::Roots(units, folds)
    };
    Ok(CutFolds { partition, objects: object_units.finish()?, arrays: array_units.finish()?, members: member_units.finish()? })
}

/// The standard cut's tokens over every string's text and over every line
/// that is not a JSON text, lexed once across the cores, value `k`'s at `k`; a
/// value of another kind has none. A string's tokens' spans are in its text
/// with the escapes undone, as [`Node::text`] gives it, and a text line's in
/// the line's bytes.
///
/// # Errors
///
/// `TREX_SPILL` has a value it does not take, or a store could not be made
/// or written.
fn string_tokens(bytes: &[u8], doc: &Document, shapes: &ShapeSet, place: &Placement) -> Result<TextTokens, SpillError> {
    // A document of numbers alone has nothing to lex, and no store to make.
    if doc.records.iter().all(|record| !matches!(record.kind, Kind::String | Kind::Text)) {
        return Ok(TextTokens::none());
    }
    TextTokens::of(
        doc.len(),
        |k| {
            let node = doc.node(k, bytes);
            match node.kind() {
                Kind::String => node.text_bytes(),
                Kind::Text => Some(Cow::Borrowed(&bytes[node.start()..node.end()])),
                Kind::Object | Kind::Array | Kind::Number | Kind::Bool | Kind::Null => None,
            }
        },
        shapes,
        place,
    )
}

/// The cut's tokens and the units of its text layer. They are counted first,
/// then written into stores made at those counts. A token is one value or a
/// member's name. A string's head is followed by `strings`'s tokens over its
/// text, each placed on the literal bytes that spell it, and a line that is
/// not a JSON text is `strings`'s tokens over its bytes; the text's groupings
/// are read from those tokens.
///
/// # Errors
///
/// `TREX_SPILL` has a value it does not take, or a spill file could not be
/// made.
fn cut_tokens(bytes: &[u8], doc: &Document, strings: &TextTokens, place: &Placement) -> Result<(Store<Token>, Store<SuperToken>), SpillError> {
    cut_across_cores(&Values { bytes, doc, strings }, place)
}

/// A document's values as its cut writes them: the bytes, the document read
/// from them, and the tokens of each string's text.
struct Values<'a> {
    bytes: &'a [u8],
    doc: &'a Document,
    strings: &'a TextTokens,
}

impl CutValues for Values<'_> {
    fn len(&self) -> usize {
        self.doc.len()
    }

    fn count(&self, k: usize) -> (usize, usize) {
        let node = self.doc.node(k, self.bytes);
        let name = usize::from(node.name_span().is_some());
        let (tokens, units) = match node.kind() {
            Kind::Object | Kind::Array => (0, 0),
            Kind::String | Kind::Text => {
                let toks = self.strings.get(k);
                let head = usize::from(node.kind() == Kind::String);
                if toks.is_empty() {
                    (head, 0)
                } else {
                    let text = match node.kind() {
                        Kind::String => node.text_bytes().expect("a string has a text"),
                        _ => Cow::Borrowed(&self.bytes[node.start()..node.end()]),
                    };
                    let mut count = UnitCount::default();
                    units_as::<Standard, _>(toks, &text, &mut count);
                    (head + toks.len(), count.0)
                }
            }
            Kind::Number | Kind::Bool | Kind::Null => (1, 0),
        };
        (name + tokens, units)
    }

    fn write<T: TokenSink, U: UnitSink>(&self, k: usize, tokens: &mut T, text: &mut U) {
        let node = self.doc.node(k, self.bytes);
        let (start, end) = (node.start(), node.end());
        if let Some((name_start, name_end)) = node.name_span() {
            tokens.token(Token::new(TokenKind::Json(ValueKind::Name), name_start, name_end));
        }
        match node.kind() {
            Kind::Object | Kind::Array => {}
            Kind::String => {
                tokens.token(Token::new(TokenKind::Json(ValueKind::Str), start, end));
                let toks = self.strings.get(k);
                if !toks.is_empty() {
                    let value = node.text_bytes().expect("a string has a text");
                    let mut placer = LiteralPlacer::new(self.bytes, start, end);
                    let base = tokens.written();
                    for t in toks {
                        tokens.token(placed_token(t, base, &mut |s, e| placer.place(s, e, start, end)));
                    }
                    units_written(text, tokens, toks, &value, base);
                }
            }
            Kind::Number => tokens.token(Token::new(TokenKind::Number, start, end)),
            Kind::Bool => tokens.token(Token::new(TokenKind::Json(ValueKind::Bool), start, end)),
            Kind::Null => tokens.token(Token::new(TokenKind::Json(ValueKind::Null), start, end)),
            Kind::Text => {
                let toks = self.strings.get(k);
                let base = tokens.written();
                for t in toks {
                    tokens.token(placed_token(t, base, &mut |s, e| (start + s, start + e)));
                }
                units_written(text, tokens, toks, &self.bytes[start..end], base);
            }
        }
    }
}

/// What a listing says about a token's place: its path, written out when read,
/// and its record's line in a JSON Lines file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub path: Path,
    pub line: Option<u64>,
}

/// The node with which a token at no place is written.
const NO_NODE: u64 = u64::MAX;

/// The place of each token of a JSON, CSV, TSV, XML or YAML reading: the
/// node of its path among the steps and, where the reading is of lines,
/// its record's line, each kept in a store of one entry per token, in memory
/// or in a spill file.
#[derive(Clone, Debug)]
pub struct Places {
    steps: Arc<Steps>,
    nodes: Store<u64>,
    lines: Option<Store<u64>>,
}

impl Places {
    /// How many tokens the places are for.
    #[must_use]
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Whether the places are for no token.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// The place of the token at `index`, where it has one.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<Place> {
        let node = *self.nodes.get(index)?;
        (node != NO_NODE).then(|| Place { path: Steps::path(&self.steps, node as usize), line: self.lines.as_ref().and_then(|lines| lines.get(index).copied()) })
    }

    /// The path of [`Places::get`]'s place, borrowed from the steps, which a
    /// listing across the cores reads without counting another holder of them.
    #[doc(hidden)]
    #[must_use]
    pub fn path(&self, index: usize) -> Option<PathRef<'_>> {
        let node = *self.nodes.get(index)?;
        (node != NO_NODE).then(|| self.steps.path_ref(node as usize))
    }

    /// Whether the places are in spill files.
    #[cfg(test)]
    pub(crate) fn is_spilled(&self) -> bool {
        self.nodes.is_spilled() && self.lines.as_ref().is_none_or(Store::is_spilled)
    }
}

/// The places of a reading's tokens as they are written, one per token in
/// order, into stores made at the tokens' count.
pub(crate) struct PlacesWriter {
    nodes: Writer<u64>,
    lines: Option<Writer<u64>>,
}

impl PlacesWriter {
    /// A writer of `tokens` places, each with a line where `lines`, its
    /// stores placed by `place`.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` has a value it does not take, or a store could not be
    /// made.
    pub(crate) fn new(tokens: usize, lines: bool, place: &Placement) -> Result<PlacesWriter, SpillError> {
        let lines = if lines { Some(Writer::placed(tokens, place)?) } else { None };
        Ok(PlacesWriter { nodes: Writer::placed(tokens, place)?, lines })
    }

    /// Writes the next token's place: the node of its path among the steps
    /// with its line, or none.
    pub(crate) fn push(&mut self, at: Option<(usize, u64)>) {
        let (node, line) = match at {
            Some((node, line)) => (node as u64, line),
            None => (NO_NODE, 0),
        };
        self.nodes.push(node);
        if let Some(lines) = &mut self.lines {
            lines.push(line);
        }
    }

    /// The places written, their paths read from `steps`.
    ///
    /// # Errors
    ///
    /// A store could not be written.
    pub(crate) fn finish(self, steps: Arc<Steps>) -> Result<Places, SpillError> {
        let lines = match self.lines {
            Some(lines) => Some(lines.finish()?),
            None => None,
        };
        Ok(Places { steps, nodes: self.nodes.finish()?, lines })
    }
}

/// The place of each of `tokens` in the document in `bytes`, read as a
/// JSON text, or as a JSON Lines file where `lines`: a member's name and its
/// value take the member's path, a token inside a string its string's, and a
/// token of a text record its record's.
///
/// # Errors
///
/// Bytes that are not a JSON text, or not a JSON Lines file, or `TREX_SPILL`
/// having a value it does not take, as [`ReadError::Invalid`]; a store the
/// system would not make, write or read, as [`ReadError::Refused`].
pub fn places(tokens: &[Token], bytes: &[u8], lines: bool) -> Result<Places, ReadError> {
    places_with(tokens, bytes, lines, &Placement::Measured)
}

/// [`places`], with `place` deciding where each store is kept.
///
/// # Errors
///
/// What [`places`] reports.
pub(crate) fn places_with(tokens: &[Token], bytes: &[u8], lines: bool, place: &Placement) -> Result<Places, ReadError> {
    let doc = parse_with(bytes, lines, place)?;
    let steps = doc.steps_with(bytes, place)?;
    // Every span a token can be in, with the value whose path it takes: a
    // value's name, then the value where it is not a container. Values come in
    // document order, so the spans come in order of their starts.
    let mut spans = doc
        .nodes(bytes)
        .enumerate()
        .flat_map(|(k, node)| {
            let name = node.name_span().map(|(start, end)| (start, end, k));
            let value = (!node.kind().is_container()).then(|| (node.start(), node.end(), k));
            name.into_iter().chain(value)
        })
        .peekable();
    let mut out = PlacesWriter::new(tokens.len(), doc.lines, place)?;
    for t in tokens {
        while spans.next_if(|&(_, end, _)| end <= t.start()).is_some() {}
        let found = spans.peek().filter(|&&(start, end, _)| t.start() >= start && t.end() <= end).map(|&(_, _, k)| (k + 1, if doc.lines { doc.records[k].record } else { 0 }));
        out.push(found);
    }
    Ok(out.finish(steps)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spill::Refused;
    use crate::supertoken::{Placer, UnitFold};

    /// Each character of a string literal the reader read, in order, with the
    /// bytes of the literal that spell it, read a character at a time: what
    /// [`LiteralPlacer`] and [`literal_bytes`] read a stretch at a time.
    struct LiteralChars<'a> {
        b: &'a [u8],
        /// Where reading goes on.
        at: usize,
        /// Where the closing quote is.
        end: usize,
    }

    impl<'a> LiteralChars<'a> {
        /// The characters of the literal at `start..end`, its quotes among
        /// those bytes.
        fn new(b: &'a [u8], start: usize, end: usize) -> LiteralChars<'a> {
            LiteralChars { b, at: start + 1, end: end - 1 }
        }
    }

    impl Iterator for LiteralChars<'_> {
        type Item = ((usize, usize), char);

        fn next(&mut self) -> Option<((usize, usize), char)> {
            let j = self.at;
            if j >= self.end {
                return None;
            }
            let (c, len) = match self.b[j] {
                b'\\' => escaped(self.b, j),
                lead => {
                    let len = match lead {
                        0x00..=0x7F => 1,
                        0xC0..=0xDF => 2,
                        0xE0..=0xEF => 3,
                        _ => 4,
                    };
                    let text = std::str::from_utf8(&self.b[j..j + len]).expect("the reader read the literal as UTF-8");
                    (text.chars().next().expect("a character's bytes hold the character"), len)
                }
            };
            self.at = j + len;
            Some(((j, j + len), c))
        }
    }

    /// Where the `json` or `jsonl` cut of the file `TREX_JSON_FIXTURE` names
    /// spends its time: the parse, the steps, the folds, the tokens, one pass
    /// of the standard lex over every string's text, and the whole cut.
    /// Ignored: it reads a file and prints, and asserts nothing.
    #[test]
    #[ignore = "a timing over a fixture named by TREX_JSON_FIXTURE"]
    fn where_a_cut_spends_its_time() {
        let path = std::env::var("TREX_JSON_FIXTURE").expect("TREX_JSON_FIXTURE names the JSON text or JSON Lines file to time");
        let bytes = std::fs::read(&path).expect("the fixture reads");
        let lines = path.ends_with(".jsonl");
        let shapes = ShapeSet::new();
        let place = Placement::Measured;
        let doc = parse_with(&bytes, lines, &place).expect("parses");
        let strings = string_tokens(&bytes, &doc, &shapes, &place).expect("lexes");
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
            std::hint::black_box(parse_with(&bytes, lines, &place).expect("parses"));
        }));
        time("steps_with", Box::new(|| {
            std::hint::black_box(doc.steps_with(&bytes, &place).expect("steps"));
        }));
        time("cut_folds", Box::new(|| {
            let mut texts = TextsBuilder::default();
            std::hint::black_box(cut_folds(&bytes, &doc, &mut texts, &place).expect("folds"));
        }));
        time("string_tokens (every string once, across the cores)", Box::new(|| {
            std::hint::black_box(string_tokens(&bytes, &doc, &shapes, &place).expect("lexes"));
        }));
        time("cut_tokens", Box::new(|| {
            std::hint::black_box(cut_tokens(&bytes, &doc, &strings, &place).expect("tokens"));
        }));
        time("one lex of every string's text", Box::new(|| {
            let mut scratch = crate::lexer::LexScratch::default();
            let mut n = 0usize;
            for node in doc.nodes(&bytes) {
                if node.kind() == Kind::String {
                    let text = node.text().expect("a string has a text");
                    n += scratch.lex::<crate::lexer::Standard>(text.as_bytes(), &shapes, &place).expect("lexes").len();
                }
            }
            std::hint::black_box(n);
        }));
        time("lex of the whole input", Box::new(|| {
            std::hint::black_box(crate::lexer::lex_stored_as::<crate::lexer::Standard>(&bytes, &shapes, &place).expect("lexes"));
        }));
        time("cut_with (the lens's cut)", Box::new(|| {
            std::hint::black_box(cut_with(&bytes, &shapes, lines, &place).expect("cuts"));
        }));
        let string_values = doc.nodes(&bytes).filter(|n| n.kind() == Kind::String).count();
        println!("{} bytes, {} values, {string_values} strings, lines {lines}, {} threads", bytes.len(), doc.len(), std::thread::available_parallelism().map_or(1, std::num::NonZero::get));
    }

    /// The tokens of every string and of every line that is not a JSON text,
    /// lexed once across the cores, are the tokens each text lexes to alone,
    /// in memory and spilled; a value of another kind has none.
    #[test]
    fn strings_lexed_once_are_each_strings_own_tokens() {
        let mut b = Vec::new();
        for r in 0..300 {
            b.extend_from_slice(format!("{{\"id\": {r}, \"note\": \"said \\\"hi\\\" at 10.0.0.{}\", \"ok\": true, \"none\": null, \"tags\": [\"a-b\", \"\"]}}\n", r % 256).as_bytes());
            if r % 50 == 0 {
                b.extend_from_slice(b"not json at all, a line of text 42\n");
            }
        }
        let doc = parse_with(&b, true, &Placement::Measured).expect("parses");
        let shapes = ShapeSet::new();
        let folder = std::env::temp_dir().join(format!("trex-json-strings-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        for place in [Placement::Measured, Placement::Spill(folder.clone())] {
            let strings = string_tokens(&b, &doc, &shapes, &place).expect("lexes");
            assert_eq!(strings.is_spilled(), matches!(place, Placement::Spill(_)));
            for (k, node) in doc.nodes(&b).enumerate() {
                let alone: Vec<Token> = match node.kind() {
                    Kind::String => crate::lexer::lex_with_shapes_as::<Standard>(node.text().expect("a string has a text").as_bytes(), &shapes),
                    Kind::Text => crate::lexer::lex_with_shapes_as::<Standard>(&b[node.start()..node.end()], &shapes),
                    _ => Vec::new(),
                };
                assert_eq!(strings.get(k), &alone[..], "value {k}, a {:?} at byte {}", node.kind(), node.start());
            }
        }
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    /// The path of the value `k` of `doc`, read from `input`, written out.
    fn path_of(doc: &Document, input: &[u8], k: usize) -> String {
        let steps = doc.steps(input).expect("the steps");
        Steps::path(&steps, k + 1).text()
    }

    fn shown(cutting: &Cutting, bytes: &[u8]) -> Vec<String> {
        cutting.flat_tokens().iter().map(|t| format!("{} {:?}", t.kind.name(), String::from_utf8_lossy(&bytes[t.start()..t.end()]))).collect()
    }

    /// The JSON fold of unit `k` of `folds`, with its texts read from
    /// `bytes`.
    fn json_fold<'a>(folds: &'a supertoken::Folds, k: usize, bytes: &'a [u8]) -> Fold<'a> {
        match folds.get(k, bytes) {
            Some(UnitFold::Json(fold)) => fold,
            other => panic!("{other:?} is not a JSON fold"),
        }
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(a, b)| ((*a).to_string(), (*b).to_string())).collect()
    }

    #[test]
    fn a_text_reads_to_its_values_with_their_paths() {
        let b = br#"{"user": {"name": "al\"ice", "tags": ["a", "b~/c"], "age": 30, "ok": true, "x": null}}"#;
        let doc = parse(b).expect("reads");
        assert_eq!((doc.len(), doc.depth, doc.lines, doc.roots().collect::<Vec<_>>()), (9, 3, false, vec![0]));
        let steps = doc.steps(b).expect("the steps");
        let paths: Vec<String> = (1..=doc.len()).map(|k| Steps::path(&steps, k).text()).collect();
        assert_eq!(paths, ["", "/user", "/user/name", "/user/tags", "/user/tags/0", "/user/tags/1", "/user/age", "/user/ok", "/user/x"]);
        assert_eq!(doc.node(2, b).text().as_deref(), Some("al\"ice"));
        assert_eq!((doc.node(2, b).name().as_deref(), doc.node(2, b).name_span()), (Some("name"), Some((10, 16))));
        let (user, tags) = (doc.node(1, b), doc.node(3, b));
        assert_eq!((user.len(), user.keys(), tags.len()), (5, 5, 2));
        // A name containing the pointer's own characters is escaped as RFC 6901
        // writes it.
        let odd_bytes = br#"{"a/b": {"~": 1}}"#;
        let odd = parse(odd_bytes).expect("reads");
        assert_eq!(path_of(&odd, odd_bytes, 2), "/a~1b/~0");
        // Duplicate names are members each, and count once among the keys.
        let twice_bytes = br#"{"a": 1, "a": 2}"#;
        let twice = parse(twice_bytes).expect("reads");
        assert_eq!((twice.node(0, twice_bytes).len(), twice.node(0, twice_bytes).keys()), (2, 1));
    }

    #[test]
    fn strings_undo_their_escapes_and_refuse_what_the_grammar_refuses() {
        let escaped = b"\x22\x5cu00e9\x5cud83d\x5cude00\\n\\/x\x22";
        let doc = parse(escaped).expect("reads");
        assert_eq!(doc.node(0, escaped).text().as_deref(), Some("é😀\n/x"));
        let broken = br#""\ud800x""#;
        assert_eq!(parse(broken).expect("reads").node(0, broken).text().as_deref(), Some("\u{FFFD}x"));
        // A string with no escape is read back as the bytes that spell it.
        let plain = b"\"caf\xC3\xA9\"";
        assert!(matches!(parse(plain).expect("reads").node(0, plain).text(), Some(Cow::Borrowed("caf\u{e9}"))));
        assert_eq!(parse(b"\"a\tb\"").expect_err("a raw tab"), "a control character inside a string, which JSON escapes at byte 2".into());
        assert_eq!(parse(br#""\x""#).expect_err("an escape"), "an escape JSON does not define at byte 1".into());
        assert_eq!(parse(b"\"\xFF\"").expect_err("bad utf-8"), "bytes inside a string that are not UTF-8 at byte 1".into());
        assert_eq!(parse(b"[1,]").expect_err("trailing comma"), "a value expected at byte 3".into());
        assert_eq!(parse(b"{\"a\":1,}").expect_err("trailing comma"), "a member name expected at byte 7".into());
        assert_eq!(parse(b"01").expect_err("leading zero"), "bytes after the value at byte 1".into());
        assert_eq!(parse(b"1.").expect_err("point"), "a digit expected after the point of a number at byte 2".into());
        assert_eq!(parse(b"[1 2]").expect_err("no comma"), "a comma or a closing bracket expected after a value at byte 3".into());
        assert_eq!(parse(b"[").expect_err("open"), "the input ends inside the array opened at byte 0".into());
        assert_eq!(parse(b" \n").expect_err("empty"), "no value: the input is empty or whitespace alone".into());
        assert_eq!(parse(b"\xEF\xBB\xBF{}").expect_err("bom"), "a byte order mark, which does not open a JSON text".into());
        assert_eq!(parse(b"nul").expect_err("literal"), "a value expected at byte 0".into());
        // Nesting of any depth reads.
        let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
        assert_eq!(parse(deep.as_bytes()).expect("reads").depth, 100_000);
        // Any value may be a text's root.
        assert_eq!(parse(b" 42 ").expect("reads").node(0, b" 42 ").kind(), Kind::Number);
        assert_eq!(unescape(br#""a\nb""#).expect("reads"), "a\nb");
        assert_eq!(unescape(b"\"a\" ").expect_err("runs on"), "bytes after the string at byte 3");
    }

    #[test]
    fn the_cut_gives_one_token_per_value_with_the_text_cut_inside_strings() {
        let b = br#"{"user": "alice smith", "n": [1, -2.5e3, true, null], "e": ""}"#;
        let shapes = ShapeSet::new();
        let cutting = cut_as(b, &shapes, false).expect("cuts");
        let listed: Vec<String> = shown(&cutting, b).into_iter().filter(|s| !s.starts_with("whitespace")).collect();
        assert_eq!(
            listed,
            [
                "name \"\\\"user\\\"\"",
                "string \"\\\"alice smith\\\"\"",
                "word \"alice\"",
                "word \"smith\"",
                "name \"\\\"n\\\"\"",
                "number \"1\"",
                "number \"-2.5e3\"",
                "boolean \"true\"",
                "null \"null\"",
                "name \"\\\"e\\\"\"",
                "string \"\\\"\\\"\"",
            ]
        );
        // The root object is the partition; the array, the members and the
        // text's groupings are the layers.
        assert_eq!(cutting.supertokens.iter().map(|u| u.role).collect::<Vec<_>>(), [Role::Object]);
        let Fold::Object(root) = json_fold(&cutting.folds, 0, b) else { panic!("the root is an object") };
        assert_eq!((cutting.folds.len(), root.len, root.keys, root.depth, root.bytes, root.path.text()), (1, 3, 3, 0, b.len(), String::new()));
        let names: Vec<(&str, usize)> = cutting.layers.iter().map(|l| (l.name.as_ref(), l.units.len())).collect();
        assert_eq!(names, [("objects", 0), ("arrays", 1), ("members", 3), ("text", 1)]);
        assert_eq!(fold_pairs(&json_fold(&cutting.layers[2].folds, 0, b)), pairs(&[("path", "/user"), ("name", "user"), ("type", "string"), ("depth", "1"), ("bytes", "21")]));
        assert_eq!(fold_pairs(&json_fold(&cutting.layers[1].folds, 0, b)), pairs(&[("path", "/n"), ("len", "4"), ("depth", "1"), ("bytes", "23")]));
        assert_eq!(cutting.layout, Some(Layout::Json(JsonLayout { root: Kind::Object, depth: 2, records: 1, lines: false })));
        // Each token's place.
        let at = places(cutting.flat_tokens(), b, false).expect("places");
        let placed: Vec<String> = (0..at.len()).map(|i| at.get(i).map_or(String::new(), |p| p.path.text())).collect();
        assert_eq!(placed, ["/user", "/user", "/user", "/user", "/user", "/n", "/n/0", "/n/1", "/n/2", "/n/3", "/e", "/e"], "the whitespace inside the string has the string's path too");
    }

    #[test]
    fn the_places_in_the_spill_folder_are_the_places_in_memory() {
        let text: &[u8] = br#"{"user": {"name": "al ice", "tags": ["a", "b c"]}, "n": [1, 2]}"#;
        let lines: &[u8] = b"{\"a\": 1}\nno json text\n{\"b\": [true, null]}\n";
        let folder = std::env::temp_dir().join(format!("trex-json-places-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        for (bytes, as_lines) in [(text, false), (lines, true)] {
            let cutting = cut_as(bytes, &ShapeSet::new(), as_lines).expect("cuts");
            let toks = cutting.flat_tokens();
            let spilled = places_with(toks, bytes, as_lines, &Placement::Spill(folder.clone())).expect("places spilled");
            let in_memory = places_with(toks, bytes, as_lines, &Placement::Measured).expect("places in memory");
            assert!(spilled.nodes.is_spilled(), "the nodes are spilled");
            assert_eq!(spilled.lines.as_ref().map(Store::is_spilled), as_lines.then_some(true), "a JSON Lines file's lines are spilled");
            let all = |p: &Places| (0..p.len()).map(|i| p.get(i)).collect::<Vec<_>>();
            assert_eq!(in_memory.len(), toks.len());
            assert_eq!(all(&spilled), all(&in_memory));
            assert!(all(&in_memory).iter().any(Option::is_some), "a token has a place");
        }
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    #[test]
    fn a_name_the_bytes_spell_is_kept_as_their_span_and_one_with_escapes_as_a_copy() {
        let b = br#"{"a\"b": 1, "c": 2}"#;
        let cutting = cut_as(b, &ShapeSet::new(), false).expect("cuts");
        let supertoken::Folds::Json(Folds { kept: Kept::Members(records), .. }) = &cutting.layers[2].folds else { panic!("the members' folds") };
        let kept: Vec<(u8, u64)> = records.iter().map(|r| (r.name.from, r.name.start)).collect();
        assert_eq!(kept, [(Text::TABLE, 0), (Text::BYTES, 13)], "c is at 13, after its quote");
        let names: Vec<&str> = (0..2).map(|k| if let Fold::Member(m) = json_fold(&cutting.layers[2].folds, k, b) { m.name } else { panic!("a member") }).collect();
        assert_eq!(names, ["a\"b", "c"]);
    }

    #[test]
    fn a_string_with_escapes_places_its_inner_tokens_on_the_bytes_that_spell_them() {
        let b = b"[\x22caf\x5cu00e9 au \x5c\x22lait\x5c\x22\x22]";
        let cutting = cut_as(b, &ShapeSet::new(), false).expect("cuts");
        let listed: Vec<(String, usize, usize)> = cutting
            .flat_tokens()
            .iter()
            .filter(|t| t.kind == TokenKind::Word || t.kind == TokenKind::Quoted)
            .map(|t| (String::from_utf8_lossy(&b[t.start()..t.end()]).into_owned(), t.start(), t.end()))
            .collect();
        // The escaped quotes read as a quoted string inside the value, over
        // the bytes of both escapes.
        assert_eq!(listed, [("caf\\u00e9".to_string(), 2, 11), ("au".to_string(), 12, 14), ("\\\"lait\\\"".to_string(), 15, 23)]);
    }

    #[test]
    fn a_literals_bytes_are_placed_by_walking_its_characters() {
        // Short escapes, a \u escape, a surrogate pair, a broken surrogate,
        // and characters of two, three and four bytes written as themselves.
        let b = b"\"a\\n\\u00e9\\ud83d\\ude00\\ud800x\xC3\xA9\xE6\x97\xA5\xF0\x9F\x98\x80\\/\"";
        let end = literal_end(b, 0).expect("a literal");
        let chars: Vec<((usize, usize), char)> = LiteralChars::new(b, 0, end).collect();
        let text = literal_text(b, 0, end);
        assert_eq!(text, "a\n\u{e9}\u{1F600}\u{FFFD}x\u{e9}\u{65E5}\u{1F600}/");
        assert_eq!(chars.iter().map(|(_, c)| *c).collect::<String>(), text);
        // Each byte of the text is placed on the bytes of the character that
        // contains it, read forward.
        let spans: Vec<(usize, usize)> = chars.iter().flat_map(|&(span, c)| std::iter::repeat_n(span, c.len_utf8())).collect();
        assert_eq!(spans.len(), text.len());
        let mut placer = Placer::new(LiteralChars::new(b, 0, end));
        for (x, span) in spans.iter().enumerate() {
            assert_eq!(placer.span(x), Some(*span), "byte {x}");
        }
        assert_eq!(placer.span(text.len()), None, "past the text");
        assert_eq!(&chars[..3].iter().map(|(span, _)| *span).collect::<Vec<_>>(), &[(1, 2), (2, 4), (4, 10)]);
        assert_eq!(chars[3].0, (10, 22), "a surrogate pair is one character over twelve bytes");
        assert_eq!(chars[4], ((22, 28), '\u{FFFD}'), "a broken surrogate");
    }

    /// A text written as a literal, and one escaped for a report, is each of its
    /// characters written as it is written alone, and a literal reads back as its
    /// text.
    #[test]
    fn a_text_is_escaped_as_each_of_its_characters_is() {
        let escaped_alone = |c: char, named: bool| match c {
            '"' => "\\\"".to_string(),
            '\\' => "\\\\".to_string(),
            '\n' if named => "\\n".to_string(),
            '\r' if named => "\\r".to_string(),
            '\t' if named => "\\t".to_string(),
            c if u32::from(c) < 0x20 => format!("\\u{:04x}", u32::from(c)),
            c => c.to_string(),
        };
        let every: String = (0..0x300).filter_map(char::from_u32).chain(['\u{2028}', '\u{FFFD}', '\u{1F600}', '"', '\\', '\n']).collect();
        let among_runs = format!("plain {every} and {every}plain\"\\\u{1}\u{1f}end");
        for text in ["", "plain", "\"", "\\\\", "\u{0}", "\u{e9}\"", every.as_str(), among_runs.as_str()] {
            let one_by_one = |named: bool| -> String { text.chars().map(|c| escaped_alone(c, named)).collect() };
            assert_eq!(literal(text), format!("\"{}\"", one_by_one(false)));
            assert_eq!(unescape(literal(text).as_bytes()), Ok(text.to_string()));
            assert_eq!(crate::report::json_escape(text), one_by_one(true));
        }
    }

    /// A literal read a stretch at a time gives the text a character at a time
    /// gives, and places every run of its text's bytes where the characters
    /// place it: over literals of every kind of escape and character at random,
    /// alone and inside other bytes, each run and each empty one asked for in
    /// order.
    #[test]
    fn a_literal_read_a_stretch_at_a_time_is_the_literal_read_a_character_at_a_time() {
        const PIECES: [&str; 22] = [
            "a", "word", " ", "some words of plain text that run on past a vector's width and then some", "\\n", "\\t", "\\\"", "\\\\", "\\/", "\\b",
            "\\u0041", "\\u00e9", "\\u65E5", "\\ud83d\\ude00", "\\ud800", "\\udc00", "\u{e9}", "\u{65E5}\u{672C}", "\u{1F600}", "'", "{}", "\u{2014}",
        ];
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (x >> 33) as usize
        };
        for round in 0..400 {
            let before = ["", "[", "{\"k\\\\\": "][round % 3];
            let mut b = before.as_bytes().to_vec();
            b.push(b'"');
            for _ in 0..next() % 24 {
                b.extend_from_slice(PIECES[next() % PIECES.len()].as_bytes());
            }
            b.extend_from_slice(b"\" , \"\\u00e9\"]");
            let start = before.len();
            let end = match literal_end(&b, start) {
                Ok(end) => end,
                Err(why) => panic!("{why:?}"),
            };
            let chars: Vec<((usize, usize), char)> = LiteralChars::new(&b, start, end).collect();
            let text: String = chars.iter().map(|&(_, c)| c).collect();
            assert_eq!(literal_text(&b, start, end), text, "round {round}");
            assert_eq!(literal_bytes(&b, start, end), text.as_bytes(), "round {round}");
            // Runs of the text in order, some empty, some starting inside a
            // character, as a shape's token can.
            let mut placer = Placer::new(LiteralChars::new(&b, start, end));
            let mut stretches = LiteralPlacer::new(&b, start, end);
            let mut s = 0;
            while s <= text.len() {
                let e = (s + next() % 9).min(text.len());
                assert_eq!(stretches.place(s, e, start, end), placer.place(s, e, start, end), "round {round}, {s}..{e} of {text:?}");
                s = if e == s { s + 1 } else { e };
            }
            assert_eq!(stretches.span(text.len()), None, "past the text");
        }
    }

    /// A cut of many runs of values, one of them of more tokens than are written
    /// separately, is the cut written one value after another, in memory and in the
    /// spill folder.
    #[test]
    fn a_cut_of_many_values_is_written_in_runs_as_one_after_another() {
        let folder = std::env::temp_dir().join(format!("trex-json-runs-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        let values = 5 * supertoken::VALUES_A_RUN + 3;
        let long = "(word) ".repeat(70_000);
        let mut text = String::from("[\n");
        for k in 0..values {
            if k > 0 {
                text.push_str(",\n");
            }
            if k == values / 2 {
                text.push_str(&format!("\"{long}\""));
                continue;
            }
            match k % 7 {
                0 => text.push_str(&format!("\"a few words (and [brackets]) {k}\"")),
                1 => text.push_str("\"esc\\\"aped\\n \\u00e9t\\u00e9 [x \\ud83d\\ude00]\""),
                2 => text.push_str(&k.to_string()),
                3 => text.push_str("true"),
                4 => text.push_str(&format!("{{\"k\\\\ey {k}\": \"v (w)\", \"n\": null}}")),
                5 => text.push_str("[\"x y\", -2.5e3, \"\"]"),
                _ => text.push_str("null"),
            }
        }
        text.push_str("\n]");
        let b = text.as_bytes();
        let place = Placement::Measured;
        let doc = parse_with(b, false, &place).expect("a JSON text");
        let strings = string_tokens(b, &doc, &ShapeSet::new(), &place).expect("lexes");
        let values = Values { bytes: b, doc: &doc, strings: &strings };
        for place in [Placement::Measured, Placement::Spill(folder.clone())] {
            let (mut tokens, mut units) = (0, 0);
            for k in 0..values.len() {
                let (t, u) = values.count(k);
                tokens += t;
                units += u;
            }
            assert!(tokens > 300_000, "{tokens} tokens");
            let mut written: Writer<Token> = Writer::placed(tokens, &place).expect("a store");
            let mut text: Writer<SuperToken> = Writer::placed(units, &place).expect("a store");
            for k in 0..values.len() {
                values.write(k, &mut written, &mut text);
            }
            let (want_tokens, want_units) = (written.finish().expect("tokens"), text.finish().expect("units"));
            let (tokens, units) = cut_across_cores(&values, &place).expect("cuts");
            assert!(tokens.as_slice() == want_tokens.as_slice(), "the tokens");
            assert!(units.as_slice() == want_units.as_slice(), "the units");
        }
    }

    #[test]
    fn a_cut_made_in_the_spill_folder_is_the_cut_made_in_memory() {
        let folder = std::env::temp_dir().join(format!("trex-json-cut-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        let text: &[u8] = br#"{"user": {"na\"me": "al\"ice smith", "tags": ["a b", "c\/d e"], "n": [1, -2.5e3, true, null]}, "e": ""}"#;
        let lines: &[u8] = b"{\"a\": \"x y\"}\n{\"b\": [1, 2\n[true, \"z\"]\n";
        let shapes = ShapeSet::new();
        for (b, is_lines) in [(text, false), (lines, true)] {
            let spilled = cut_with(b, &shapes, is_lines, &Placement::Spill(folder.clone())).expect("cuts spilled");
            let in_memory = cut_with(b, &shapes, is_lines, &Placement::Measured).expect("cuts in memory");
            assert!(spilled.tokens.is_spilled() && spilled.supertokens.is_spilled(), "the tokens and the partition are spilled");
            assert_eq!(spilled.tokens.as_flat(), in_memory.tokens.as_flat());
            assert_eq!(spilled.supertokens, in_memory.supertokens);
            for (a, c) in spilled.layers.iter().zip(&in_memory.layers) {
                assert_eq!((&a.name, &a.units), (&c.name, &c.units));
            }
            let folds = |cut: &Cutting| -> Vec<Vec<(String, String)>> {
                let mut out = Vec::new();
                for (folds, len) in std::iter::once((&cut.folds, cut.supertokens.len())).chain(cut.layers.iter().map(|layer| (&layer.folds, layer.units.len()))) {
                    if let supertoken::Folds::Json(_) = folds {
                        out.extend((0..len).map(|k| fold_pairs(&json_fold(folds, k, b))));
                    }
                }
                out
            };
            assert_eq!(folds(&spilled), folds(&in_memory));
        }
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    #[test]
    fn json_lines_read_each_line_as_a_record() {
        let b = b"{\"a\": 1}\n\n{\"a\": 2, \"b\": [true]}\n";
        let doc = parse_lines(b).expect("reads");
        assert_eq!(doc.roots().len(), 2);
        assert_eq!((doc.node(3, b).record(), path_of(&doc, b, 2), path_of(&doc, b, 3), path_of(&doc, b, 5)), (3, "/3".to_string(), "/3/a".to_string(), "/3/b/0".to_string()));
        let cutting = cut_as(b, &ShapeSet::new(), true).expect("cuts");
        assert_eq!(cutting.supertokens.iter().map(|u| u.role).collect::<Vec<_>>(), [Role::Record, Role::Record]);
        assert_eq!(fold_pairs(&json_fold(&cutting.folds, 1, b)), pairs(&[("line", "3"), ("path", "/3"), ("type", "object"), ("len", "2"), ("bytes", "21")]));
        assert_eq!(cutting.layers[0].units.len(), 2, "both roots are objects in the layer");
        assert_eq!(parse_lines(b"\n \n").expect_err("blank"), "no value: every line is empty or whitespace alone".into());
        // Detection's layout: a text with an object root, else lines of two
        // records or more with a key of the template; a lone scalar is
        // neither.
        assert_eq!(laid_out(b"{\"a\": 1}").map(|l| (l.lines, l.records)), Some((false, 1)));
        assert_eq!(laid_out(b).map(|l| (l.lines, l.records)), Some((true, 2)));
        assert_eq!(laid_out(b"{\"a\": 1}\n"), Some(JsonLayout { root: Kind::Object, depth: 1, records: 1, lines: false }));
        assert_eq!(laid_out(b"42"), None);
        assert_eq!(laid_out(b"1\n2\n"), None, "scalars have no key, so no template");
    }

    #[test]
    fn a_line_that_is_not_a_json_text_is_a_record_read_as_text() {
        // A log cut short in its last line: that line is a record of its own,
        // of kind text, and the lines before it keep their records.
        let b = b"{\"id\": 1, \"msg\": \"up\"}\n{\"id\": 2, \"msg\": \"disk full\"}\n{\"id\": 3, \"msg\": \"retr";
        let doc = parse_lines(b).expect("reads");
        assert_eq!(doc.roots().len(), 3);
        assert_eq!(doc.bad(b).collect::<Vec<_>>(), [BadLine { line: 3, why: "a string still open at the input's end, opened at byte 70".to_string() }]);
        let root = doc.roots().nth(2).expect("a third record");
        let text = doc.node(root, b);
        assert_eq!((text.kind(), text.start(), text.end(), path_of(&doc, b, root)), (Kind::Text, 53, 75, "/3".to_string()));
        let cutting = cut_as(b, &ShapeSet::new(), true).expect("cuts");
        assert_eq!(fold_pairs(&json_fold(&cutting.folds, 2, b)), pairs(&[("line", "3"), ("path", "/3"), ("type", "text"), ("len", "0"), ("bytes", "22")]));
        // The text record's tokens are the standard cut's, each at its position
        // in the file and with the record's path and line.
        let placed = places(cutting.flat_tokens(), b, true).expect("places");
        let inside: Vec<(&Token, Option<Place>)> = cutting.flat_tokens().iter().enumerate().map(|(i, t)| (t, placed.get(i))).filter(|(t, _)| t.start() >= 53).collect();
        assert!(inside.iter().all(|(t, p)| t.end() <= 75 && p.as_ref().is_some_and(|p| p.path == "/3" && p.line == Some(3))), "{inside:?}");
        assert!(inside.iter().any(|(t, _)| t.kind == TokenKind::Word && &b[t.start()..t.end()] == b"retr"), "{inside:?}");
        // A pattern finds the text record, and the words inside it.
        assert_eq!(spans(b, "jsonl", r"\{record}{type=text}"), [(53, 75)]);
        assert_eq!(spans(b, "jsonl", r#""retr""#), [(71, 75)]);
        // A file with no line that is a JSON text, or that is not UTF-8, is
        // not a JSON Lines file at all.
        assert_eq!(parse_lines(b"retr\n{\n").expect_err("no JSON line"), "no line is a JSON text; line 1: a value expected at byte 0".into());
        assert_eq!(parse_lines(b"{\"a\": 1}\n\xFF\n").expect_err("no UTF-8"), "bytes that are not UTF-8 at byte 9, where a JSON Lines file is UTF-8".into());
    }

    /// A reading for whose working stacks the system refuses the spill store
    /// says so as a refusal, its words naming the stacks and the byte the
    /// reader had reached, and makes no folder.
    #[test]
    fn a_reading_whose_stacks_the_system_refuses_says_where() {
        let missing = std::env::temp_dir().join(format!("trex-json-refused-{}", std::process::id())).join("missing");
        // In blocks of two, the fourth open array moves the first two to the
        // stack in the spill file, which keeps its newest block in memory
        // and makes the file when it has two: at the sixth open array, the
        // one at byte 5.
        let deep = format!("{}1{}", "[".repeat(10), "]".repeat(10));
        match parse_in_blocks(deep.as_bytes(), false, &Placement::Spill(missing.clone()), 2) {
            Ok(_) => panic!("ten arrays deep read with no stack file"),
            Err(ReadError::Refused { refused: Refused::Store { path, .. }, words }) => {
                assert!(path.starts_with(&missing), "{}", path.display());
                assert!(words.starts_with("the reader's working stacks could not be kept in the spill folder: the system refused the spill store at "), "{words}");
                assert!(words.ends_with(" at byte 5"), "{words}");
            }
            Err(other) => panic!("not refused by the system: {other}"),
        }
        assert!(!missing.exists(), "the refused stack makes no folder");
    }

    #[test]
    fn a_document_read_in_the_spill_folder_is_the_document_read_in_memory() {
        let folder = std::env::temp_dir().join(format!("trex-json-read-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        let place = Placement::Spill(folder.clone());
        // A text, and lines whose second breaks after several values, which
        // both passes take back.
        let text: &[u8] = br#"{"a": [1, {"b": "c\"d"}], "e": null}"#;
        let lines: &[u8] = b"{\"a\": 1}\n{\"b\": {\"c\": [1, 2, 3\n[true, \"x\"]\n";
        for (bytes, is_lines) in [(text, false), (lines, true)] {
            let spilled = parse_with(bytes, is_lines, &place).expect("reads spilled");
            let in_memory = parse_with(bytes, is_lines, &Placement::Measured).expect("reads in memory");
            assert!(spilled.records.is_spilled() && spilled.roots.is_spilled(), "the values and the roots are spilled");
            assert_eq!(spilled, in_memory);
        }
        let doc = parse_with(lines, true, &place).expect("reads spilled");
        assert_eq!(doc.bad(lines).map(|bad| bad.line).collect::<Vec<_>>(), [2]);
        assert_eq!(doc.roots().map(|root| doc.node(root, lines).kind()).collect::<Vec<_>>(), [Kind::Object, Kind::Text, Kind::Array]);
        assert_eq!((doc.len(), doc.depth), (2 + 1 + 3, 1), "the broken line's values and containers are taken back");
        drop(doc);
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    #[test]
    fn open_containers_sent_to_the_spill_folder_come_back_with_their_names() {
        let folder = std::env::temp_dir().join(format!("trex-json-open-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        // Blocks of two containers in the spill folder, where the memory has
        // no room, so nine containers move all but the newest block to the
        // filed stack, which writes all but its own newest block to its file.
        let mut stack = OpenStack::new(&Placement::Spill(folder.clone()), 2);
        let names_of = |node: usize| Names {
            kept: HashMap::from([(format!("n{node}"), node + 1), (format!("n{}", node + 100), node + 101)]),
            full: node.is_multiple_of(3),
            run: node.is_multiple_of(2).then_some(node * 7),
        };
        for node in 0..9 {
            stack.push(Open { node, kind: Kind::Object, start: node * 10, len: node + 2, pending: None, names: names_of(node) }).expect("pushed");
        }
        assert!(!stack.filed.is_empty(), "containers went to the files");
        // Member m's name is "n" and m - 1.
        let name_of = |member: usize| format!("n{}", member - 1);
        let fields = |o: &Open| (o.node, o.kind, o.start, o.len, o.names.kept.clone(), o.names.full, o.names.run);
        for node in (0..9).rev() {
            let open = stack.pop(name_of).expect("read back").expect("a container");
            let want = Open { node, kind: Kind::Object, start: node * 10, len: node + 2, pending: None, names: names_of(node) };
            assert_eq!(fields(&open), fields(&want));
        }
        assert!(stack.pop(name_of).expect("read back").is_none());
        drop(stack);
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "the files go with the stack: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    #[test]
    fn a_text_whose_open_objects_go_to_the_spill_folder_reads_as_in_memory() {
        let folder = std::env::temp_dir().join(format!("trex-json-deep-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        // Thirty objects, each with x, a and b, the next object under n, then
        // x and b again and y, so each counts seven values and five names. In
        // blocks of two with no room in memory, an object keeps x and a, and
        // its other names go on the stack of names before and after the
        // objects inside it. Each object's names come back from the files
        // before its second x is read.
        let mut text = String::new();
        for _ in 0..30 {
            text.push_str("{\"x\": 1, \"a\": 0, \"b\": 0, \"n\": ");
        }
        text.push_str("[]");
        for _ in 0..30 {
            text.push_str(", \"x\": 2, \"b\": 1, \"y\": [3]}");
        }
        let b = text.as_bytes();
        let spilled = parse_in_blocks(b, false, &Placement::Spill(folder.clone()), 2).expect("reads spilled");
        let in_memory = parse_in_blocks(b, false, &Placement::Measured, BLOCK).expect("reads in memory");
        assert_eq!(spilled, in_memory);
        let objects: Vec<(usize, usize)> = in_memory.nodes(b).filter(|n| n.kind() == Kind::Object).map(|n| (n.len(), n.keys())).collect();
        assert_eq!(objects, vec![(7, 5); 30]);
        drop(spilled);
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    #[test]
    fn json_lines_are_detected_where_nine_in_ten_lines_have_a_key_of_the_template() {
        let record = |k: usize| format!("{{\"id\": {k}, \"msg\": \"m{k}\"}}\n");
        let log = |bad: &[usize], header: bool| -> Vec<u8> {
            let mut out = String::new();
            for k in 1..=10 {
                match (k, header) {
                    (1, true) => out.push_str("{\"version\": 2}\n"),
                    _ if bad.contains(&k) => out.push_str(&format!("{{\"id\": {k}, \"msg\n")),
                    _ => out.push_str(&record(k)),
                }
            }
            out.into_bytes()
        };
        let whole = log(&[], false);
        let found = template(&parse_lines(&whole).expect("reads"), &whole);
        assert_eq!((found.keys.clone(), found.lines, found.on, found.off, found.first_off), (vec![Key::Name("id".to_string()), Key::Name("msg".to_string())], 10, 10, 0, None));
        // One line in ten that is not a JSON text, or a header record with none
        // of the template's keys, still reads as JSON Lines; two in ten do not.
        assert_eq!(laid_out(&log(&[10], false)), Some(JsonLayout { root: Kind::Object, depth: 1, records: 10, lines: true }));
        let headed = log(&[], true);
        let found = template(&parse_lines(&headed).expect("reads"), &headed);
        assert_eq!((found.off, found.first_off), (1, Some(1)));
        assert!(laid_out(&log(&[], true)).is_some(), "a header record is one line in ten");
        assert_eq!(laid_out(&log(&[4, 10], false)), None);
        assert_eq!(laid_out(&log(&[10], true)), None, "a bad line and a header record are two in ten");
        // Under ten lines, no line may fail.
        assert_eq!(laid_out(b"{\"id\": 1}\n{\"id\": 2}\n{\"id\": 3, \"m"), None);
        // An array's keys are its positions.
        let arrays = b"[1, 2]\n[3]\n";
        assert_eq!(template(&parse_lines(arrays).expect("reads"), arrays).keys, [Key::Position(0)]);
        assert!(laid_out(b"[1, 2]\n[3]\n").is_some());
    }

    /// The layout detection gives `bytes`, the reading's stores all given by
    /// the system.
    fn laid_out(bytes: &[u8]) -> Option<JsonLayout> {
        match layout(bytes) {
            Ok(laid) => laid,
            Err(refused) => panic!("{refused}"),
        }
    }

    /// The spans `pattern` matches over `bytes` read through the lens `lens`.
    fn spans(bytes: &[u8], lens: &str, pattern: &str) -> Vec<(usize, usize)> {
        let reading = crate::lens::read(bytes, &crate::lens::parse(lens).expect("a lens")).expect("reads");
        let parsed = crate::parse(pattern).expect(pattern);
        crate::engine::scan_reading(&parsed, &reading).expect(pattern).into_iter().map(|s| (s.start as usize, s.end as usize)).collect()
    }

    #[test]
    fn patterns_read_values_members_objects_arrays_and_records() {
        let b = br#"{"user": {"name": "alice smith", "tags": ["a", "b"], "age": 30, "ok": true, "x": null}}"#;
        // A value of each kind, by its typed fields.
        assert_eq!(spans(b, "json", r"\{name}{=age}"), [(53, 58)]);
        assert_eq!(spans(b, "json", r"\{name}{len>3}"), [(1, 7), (10, 16), (33, 39)]);
        assert_eq!(spans(b, "json", r"\{string}{len>5}"), [(18, 31)]);
        assert_eq!(spans(b, "json", r"\{string}{:alice*}"), [(18, 31)]);
        assert_eq!(spans(b, "json", r"\{string}{!=a}"), [(18, 31), (47, 50)]);
        assert_eq!(spans(b, "json", r"\{boolean}{=true}"), [(70, 74)]);
        assert_eq!(spans(b, "json", r"\{null}"), [(81, 85)]);
        assert_eq!(spans(b, "json", r"\N{>20}"), [(60, 62)]);
        // A pattern written for text reads the words inside a string.
        assert_eq!(spans(b, "json", r#""alice" \{word}"#), [(19, 30)]);
        // The members at every depth, by name, by the kind of their value and
        // by path, each taken whole as one step.
        assert_eq!(spans(b, "json", r"\{member}{name=user}"), [(1, 85)]);
        assert_eq!(spans(b, "json", r"\{member}{name=age}"), [(53, 62)]);
        assert_eq!(spans(b, "json", r"\{member}{type=array}"), [(33, 50)]);
        assert_eq!(spans(b, "json", r"\{member}{path=/user/tags}"), [(33, 50)]);
        assert_eq!(spans(b, "json", r"\{member}{name=age} \{member}{name=ok}"), [(53, 74)]);
        // The objects and the arrays by their counts; a match spans the tokens
        // in a unit, so it starts at the first value or name inside.
        assert_eq!(spans(b, "json", r"\{object}{keys>3}"), [(10, 85)]);
        assert_eq!(spans(b, "json", r"\{object}{depth=1,len=5}"), [(10, 85)]);
        assert_eq!(spans(b, "json", r"\{array}{len=2}"), [(42, 50)]);
        assert_eq!(spans(b, "json", r"\{array}{path=/user/tags}"), [(42, 50)]);
        assert_eq!(spans(b, "json", r"@super:object{depth=1} \{name}{=age}"), [(53, 58)]);
        assert_eq!(spans(b, "json", r"@super:array \{string}"), [(42, 45), (47, 50)]);
        // The user member contains every token inside it; the members inside
        // it are at depth 2.
        assert_eq!(spans(b, "json", r"@super:member{depth=1} \{name}").len(), 6);
        assert_eq!(spans(b, "json", r"@super:member{depth=2} \{name}"), [(10, 16), (33, 39), (53, 58), (64, 68), (76, 79)]);
        // Arrays that open at one token: the outermost whose body matches.
        let nested = br#"[[1, 2], [3]]"#;
        assert_eq!(spans(nested, "json", r"\{array}"), [(2, 11)]);
        assert_eq!(spans(nested, "json", r"\{array}{len=2}"), [(2, 11)], "the root and [1, 2] both match; the root is outermost");
        assert_eq!(spans(nested, "json", r"\{array}{depth=1}"), [(2, 6), (10, 11)]);
        // A record of a JSON Lines file by its line.
        let lines = b"{\"a\": 1}\n\n{\"a\": 2, \"b\": [true]}\n";
        assert_eq!(spans(lines, "jsonl", r"\{record}{line=3}"), [(11, 29)]);
        assert_eq!(spans(lines, "jsonl", r"\{record}{type=object}").len(), 2);
        assert_eq!(spans(lines, "jsonl", r"@super:record{line=1} \N"), [(6, 7)]);
        // `\{string}` is a JSON string; the x86 string operations are
        // `\{string_op}`.
        use crate::ast::{Atom, Pattern};
        assert!(matches!(crate::parse(r"\{string}").expect("parses"), Pattern::Atom(Atom::Kind(TokenKind::Json(ValueKind::Str)))));
        assert!(matches!(
            crate::parse(r"\{string_op}").expect("parses"),
            Pattern::Atom(Atom::Kind(TokenKind::Instruction(crate::instructions::Class::String)))
        ));
        // Over text, a JSON atom is refused naming the reading.
        let text = crate::lens::read(b"alice smith", &crate::lens::parse("standard").expect("a lens")).expect("reads");
        let refused = crate::engine::scan_reading(&crate::parse(r"\{member}").expect("parses"), &text).expect_err("no layout");
        assert!(refused.contains("JSON"), "{refused}");
    }

    /// A value is read whole, by its head, or by the words inside it, never as
    /// its head followed by its own words, through every structured reading.
    ///
    /// A value of one word has a head and a word with one span, so every text
    /// atom but the exact literal answered it twice, and two atoms read it as
    /// two words; a head followed by its own first word read as two atoms. A
    /// name, a header field, a key and an end tag answer an exact literal as
    /// they answer its case orbit. A literal equal to a whole value of several
    /// words finds its head, and a match that starts inside a value reads the
    /// words inside it. Through JSON a head's and a name's bytes include their
    /// quotes, so no text atom takes either, and such a literal finds the words.
    #[test]
    fn a_value_is_read_whole_or_by_its_words_never_both() {
        type Rows<'r> = &'r [(&'r str, &'r [(usize, usize)])];
        const CSV: &[u8] = b"level,host,n\nTRACE,worker-22,5\ntrace,x,1\n";
        const TSV: &[u8] = b"level\thost\tn\nTRACE\tworker-22\t5\ntrace\tx\t1\n";
        const YAML: &[u8] = b"level: TRACE\nhost: worker-22\ntags: [trace, \"TRACE\"]\nn: 5\n";
        const JSON: &[u8] = b"{\"level\": \"TRACE\", \"host\": \"worker-22\", \"tags\": [\"trace\"], \"n\": 5}\n";
        const JSONL: &[u8] = b"{\"level\": \"TRACE\", \"host\": \"worker-22\"}\n{\"level\": \"trace\", \"n\": 5}\n";
        const XML: &[u8] = b"<log level=\"TRACE\"><host>worker-22</host><n>5</n>TRACE</log>\n";
        // What a table gives, the same through csv and tsv: one span per field.
        let table: Rows = &[
            ("(?orbit:case \"TRACE\")", &[(13, 18), (31, 36)]),
            ("\"TRACE\"~1", &[(13, 18)]),
            ("`TRACE`", &[(13, 18)]),
            ("\"TRACE\"", &[(13, 18)]),
            ("\"level\"", &[(0, 5)]),
            ("\"worker-22\"", &[(19, 28)]),
            (r"\d", &[(26, 28), (29, 30), (39, 40)]),
            (".", &[(0, 5), (6, 10), (11, 12), (13, 18), (19, 28), (29, 30), (31, 36), (37, 38), (39, 40)]),
            (r"\{string}:x =x", &[]),
            (r"\W:x =x", &[]),
            ("(?orbit:case \"TRACE\") (?orbit:case \"TRACE\")", &[]),
            ("\"worker-22\" \"worker\"", &[]),
            (r"\W", &[(13, 18), (19, 25), (31, 36), (37, 38)]),
            ("\"worker\" \"-\"", &[(19, 26)]),
        ];
        let yaml: Rows = &[
            ("(?orbit:case \"TRACE\")", &[(7, 12), (36, 41), (44, 49)]),
            ("\"TRACE\"~1", &[(7, 12), (44, 49)]),
            ("`TRACE`", &[(7, 12), (44, 49)]),
            ("\"TRACE\"", &[(7, 12), (44, 49)]),
            ("\"level\"", &[(0, 5)]),
            ("\"worker-22\"", &[(19, 28)]),
            (r"\d", &[(26, 28), (55, 56)]),
            (".", &[(0, 5), (7, 12), (13, 17), (19, 28), (29, 33), (36, 41), (43, 50), (52, 53), (55, 56)]),
            (r"\{string}:x =x", &[]),
            (r"\W:x =x", &[]),
            ("(?orbit:case \"TRACE\") (?orbit:case \"TRACE\")", &[]),
            ("\"worker-22\" \"worker\"", &[]),
            (r"\W", &[(7, 12), (19, 25), (36, 41), (44, 49)]),
            ("\"worker\" \"-\"", &[(19, 26)]),
        ];
        let json: Rows = &[
            ("(?orbit:case \"TRACE\")", &[(11, 16), (50, 55)]),
            ("\"TRACE\"~1", &[(11, 16)]),
            ("`TRACE`", &[(11, 16)]),
            ("\"TRACE\"", &[(11, 16)]),
            ("\"level\"", &[]),
            ("\"worker-22\"", &[(28, 37)]),
            (r"\d", &[(35, 37), (64, 65)]),
            (".", &[(1, 8), (10, 17), (19, 25), (27, 38), (40, 46), (49, 56), (59, 62), (64, 65)]),
            (r"\{string}:x =x", &[]),
            (r"\W:x =x", &[]),
            ("(?orbit:case \"TRACE\") (?orbit:case \"TRACE\")", &[]),
            ("\"worker-22\" \"worker\"", &[]),
            (r"\W", &[(11, 16), (28, 34), (50, 55)]),
            ("\"worker\" \"-\"", &[(28, 35)]),
        ];
        let jsonl: Rows = &[
            ("(?orbit:case \"TRACE\")", &[(11, 16), (51, 56)]),
            ("\"TRACE\"~1", &[(11, 16)]),
            ("`TRACE`", &[(11, 16)]),
            ("\"TRACE\"", &[(11, 16)]),
            ("\"level\"", &[]),
            ("\"worker-22\"", &[(28, 37)]),
            (r"\d", &[(35, 37), (64, 65)]),
            (".", &[(1, 8), (10, 17), (19, 25), (27, 38), (41, 48), (50, 57), (59, 62), (64, 65)]),
            (r"\{string}:x =x", &[]),
            (r"\W:x =x", &[]),
            ("(?orbit:case \"TRACE\") (?orbit:case \"TRACE\")", &[]),
            ("\"worker-22\" \"worker\"", &[]),
            (r"\W", &[(11, 16), (28, 34), (51, 56)]),
            ("\"worker\" \"-\"", &[(28, 35)]),
        ];
        let xml: Rows = &[
            ("(?orbit:case \"TRACE\")", &[(12, 17), (49, 54)]),
            ("\"TRACE\"~1", &[(12, 17), (49, 54)]),
            ("`TRACE`", &[(12, 17), (49, 54)]),
            ("\"TRACE\"", &[(12, 17), (49, 54)]),
            ("\"level\"", &[(5, 10)]),
            ("\"host\"", &[(20, 24), (36, 40)]),
            ("\"worker-22\"", &[(25, 34)]),
            (r"\d", &[(32, 34), (44, 45)]),
            (".", &[(1, 4), (5, 10), (11, 18), (20, 24), (25, 34), (36, 40), (42, 43), (44, 45), (47, 48), (49, 54), (56, 59)]),
            (r"\{string}:x =x", &[]),
            (r"\W:x =x", &[]),
            ("(?orbit:case \"TRACE\") (?orbit:case \"TRACE\")", &[]),
            ("\"worker-22\" \"worker\"", &[]),
            (r"\W", &[(12, 17), (25, 31), (49, 54)]),
            ("\"worker\" \"-\"", &[(25, 32)]),
        ];
        for (bytes, lens, rows) in [(CSV, "csv", table), (TSV, "tsv", table), (YAML, "yaml", yaml), (JSON, "json", json), (JSONL, "jsonl", jsonl), (XML, "xml", xml)] {
            for (pattern, want) in rows {
                assert_eq!(spans(bytes, lens, pattern), *want, "{pattern} through {lens}");
            }
        }
    }

    /// A word that is the whole of a value's head is left to the head only where
    /// the literal leads the pattern, so a backward assertion before the literal,
    /// which matches at the word and not at the head, still finds the word.
    ///
    /// Through `level: TRACE` the token before the word `TRACE` is its head, a
    /// string, and the token before the head is the key, a name: the assertion
    /// `~<(\{string})` matches at the word alone. The quoted `"TRACE"` has a head
    /// that includes its quotes, so its word is found as before.
    #[test]
    fn an_assertion_before_a_literal_still_reads_the_word_inside_a_head() {
        const YAML: &[u8] = b"level: TRACE\nhost: worker-22\ntags: [trace, \"TRACE\"]\nn: 5\n";
        assert_eq!(spans(YAML, "yaml", r#"~<(\{string}) "TRACE""#), [(7, 12), (44, 49)]);
        assert_eq!(spans(YAML, "yaml", r#""TRACE""#), [(7, 12), (44, 49)], "the literal leading it is read once a value");
        assert_eq!(spans(YAML, "yaml", r#""TRACE":x =x"#), [], "the head and its word are one place, so nothing follows it twice");
    }

    /// A word answers through every structured reading once at each place where
    /// it occurs as a whole word, under whatever fold its pattern reads it:
    /// written in each of its three cases, under the case orbit, as a byte
    /// pattern that folds case, and as a raw search that folds case over the
    /// bytes. A value of one word is a head and a word with one span, so the
    /// case orbit and the folded byte pattern each answer such a value once,
    /// at the spans the word in its three cases answers between them and the
    /// raw search finds, and a register bound over the word is the span of its
    /// match. Through json and jsonl no key here is the word, a key's bytes
    /// including its quotes. Each reading is checked against it twice: over a
    /// few records, whose attempts run on one thread, and over thousands, whose
    /// tokens run past what one thread attempts alone, so the attempts go
    /// across the cores.
    #[test]
    fn a_word_under_every_fold_answers_once_per_place_through_every_structured_reading() {
        const CSV: &[u8] = b"trace,host,note\nTRACE,a,TRACE x\nTrace,b,x trace\n";
        const TSV: &[u8] = b"trace\thost\tnote\nTRACE\ta\tTRACE x\nTrace\tb\tx trace\n";
        const YAML: &[u8] = b"trace: TRACE\nhost: Trace\ntags: [trace, \"TRACE x\", x trace]\n";
        const JSON: &[u8] = b"{\"level\": \"TRACE\", \"host\": \"Trace\", \"tags\": [\"trace\", \"TRACE x\", \"x trace\"]}\n";
        const JSONL: &[u8] = b"{\"level\": \"TRACE\", \"note\": \"x trace\"}\n{\"level\": \"Trace\", \"tags\": [\"trace\", \"TRACE x\"]}\n";
        const XML: &[u8] = b"<log trace=\"TRACE\"><Trace>trace x</Trace><n>x TRACE</n></log>\n";
        // An opening, `record` written 4,096 times with `between` between
        // each two, and a closing.
        let many = |open: &str, record: &str, between: &str, close: &str| -> Vec<u8> {
            let mut bytes = open.as_bytes().to_vec();
            for at in 0..4096 {
                if at > 0 {
                    bytes.extend_from_slice(between.as_bytes());
                }
                bytes.extend_from_slice(record.as_bytes());
            }
            bytes.extend_from_slice(close.as_bytes());
            bytes
        };
        let inputs = [
            (CSV.to_vec(), "csv"),
            (TSV.to_vec(), "tsv"),
            (YAML.to_vec(), "yaml"),
            (JSON.to_vec(), "json"),
            (JSONL.to_vec(), "jsonl"),
            (XML.to_vec(), "xml"),
            (many("level,host,note\n", "TRACE,a,TRACE x\nTrace,b,x trace\n", "", ""), "csv"),
            (many("level\thost\tnote\n", "TRACE\ta\tTRACE x\nTrace\tb\tx trace\n", "", ""), "tsv"),
            (many("tags:\n", "  - TRACE\n  - \"TRACE x\"\n  - x trace\n  - Trace\n", "", ""), "yaml"),
            (many("[", "{\"level\": \"TRACE\", \"tags\": [\"trace\", \"TRACE x\", \"x Trace\"]}", ", ", "]\n"), "json"),
            (many("", "{\"level\": \"TRACE\", \"note\": \"x trace\"}\n{\"level\": \"Trace\", \"tags\": [\"trace\", \"TRACE x\"]}\n", "", ""), "jsonl"),
            (many("<log>", "<e a=\"TRACE\"><n>trace x</n><n>x Trace</n></e>", "", "</log>\n"), "xml"),
        ];
        let raw = crate::parse_bytes(r"(?i)\bTRACE\b").expect("a raw search");
        type Bound = (usize, usize, Option<(usize, usize)>);
        for (bytes, lens) in &inputs {
            let (bytes, lens) = (bytes.as_slice(), *lens);
            let size = bytes.len();
            let reading = crate::lens::read(bytes, &crate::lens::parse(lens).expect("a lens")).expect("reads");
            let places: Vec<(usize, usize)> =
                crate::engine::scan_reading(&raw, &reading).expect("scans").into_iter().map(|s| (s.start as usize, s.end as usize)).collect();
            assert!(places.len() >= 5, "the raw search finds the word in at least five places through {lens} over {size} bytes, not {}", places.len());
            let mut cases: Vec<(usize, usize)> = ["TRACE", "trace", "Trace"].iter().flat_map(|word| spans(bytes, lens, &format!("\"{word}\""))).collect();
            cases.sort_unstable();
            assert_eq!(cases, places, "the word in its three cases through {lens} over {size} bytes");
            for pattern in ["(?orbit:case \"TRACE\")", "(?orbit:case \"trace\")", "`(?i)TRACE`", "`(?i)trace`"] {
                assert_eq!(spans(bytes, lens, pattern), places, "{pattern} through {lens} over {size} bytes");
            }
            let want: Vec<Bound> = places.iter().map(|&(start, end)| (start, end, Some((start, end)))).collect();
            for pattern in ["(?orbit:case \"TRACE\":x)", "`(?i)TRACE`:x"] {
                let parsed = crate::parse(pattern).expect(pattern);
                let found = crate::engine::scan_reading(&parsed, &reading).expect(pattern);
                let matches = crate::engine::captures_reading(&parsed, &reading, &found).expect(pattern);
                let bound: Vec<Bound> = matches.iter().map(|m| (m.start, m.end, m.capture_named("x").map(|x| (x.start(), x.end())))).collect();
                assert_eq!(bound, want, "{pattern} through {lens} over {size} bytes");
            }
        }
    }

    /// `text` as Python's json.dumps writes a string with ensure_ascii, the
    /// way tools/json_oracle.py writes paths and texts: quoted, with the
    /// quote, the backslash and the five short escapes written as such, every
    /// other character outside printable ASCII as a backslash, `u` and four
    /// lowercase hex digits, and a character past U+FFFF as its surrogate
    /// pair.
    fn ascii_literal(text: &str) -> String {
        let mut out = String::from("\"");
        for c in text.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                '\x08' => out.push_str("\\b"),
                '\x0c' => out.push_str("\\f"),
                ' '..='~' => out.push(c),
                _ => {
                    let mut units = [0u16; 2];
                    for unit in c.encode_utf16(&mut units) {
                        out.push_str(&format!("\\u{unit:04x}"));
                    }
                }
            }
        }
        out.push('"');
        out
    }

    /// The value lines tools/json_oracle.py writes, made from the cut over
    /// `bytes`: each object and array from its unit's fold, each scalar from
    /// its token and its place, each text record from its fold, in the order
    /// they open. The tokens the standard cut makes inside a string or a text
    /// record are not values.
    fn cut_value_lines(bytes: &[u8], lines: bool) -> Result<Vec<String>, String> {
        let cutting = cut_as(bytes, &ShapeSet::new(), lines)?;
        let placed = places(cutting.flat_tokens(), bytes, lines)?;
        let mut out: Vec<(usize, String)> = Vec::new();
        let mut texts: Vec<(usize, usize)> = Vec::new();
        let layers = cutting.layers.iter().filter(|l| l.name == "objects" || l.name == "arrays");
        let units = cutting.supertokens.iter().zip(cutting.folds.iter(bytes)).chain(layers.flat_map(|l| l.units.iter().zip(l.folds.iter(bytes))));
        for (unit, fold) in units {
            match fold {
                UnitFold::Json(Fold::Object(c)) => {
                    out.push((unit.start, format!("value\t{}\tkind=object\tlen={}\tkeys={}", ascii_literal(&c.path.text()), c.len, c.keys)));
                }
                UnitFold::Json(Fold::Array(c)) => out.push((unit.start, format!("value\t{}\tkind=array\tlen={}", ascii_literal(&c.path.text()), c.len))),
                UnitFold::Json(Fold::Record(r)) if r.kind == Kind::Text => {
                    out.push((unit.start, format!("value\t{}\tkind=text", ascii_literal(&r.path.text()))));
                    texts.push((unit.start, unit.end));
                }
                UnitFold::Json(Fold::Member(_) | Fold::Record(_)) => {}
                other => return Err(format!("the unit at byte {} folds to {other:?}, which is not a json fold", unit.start)),
            }
        }
        let mut inside = 0usize;
        for (i, t) in cutting.flat_tokens().iter().enumerate() {
            if t.start() < inside {
                continue;
            }
            if let Some(&(_, end)) = texts.iter().find(|(start, end)| t.start() >= *start && t.start() < *end) {
                inside = end;
                continue;
            }
            let path = match placed.get(i) {
                Some(place) => ascii_literal(&place.path.text()),
                None => return Err(format!("the token at byte {} has no place", t.start())),
            };
            let literal = &bytes[t.start()..t.end()];
            let line = match t.kind {
                TokenKind::Json(ValueKind::Str) => {
                    inside = t.end();
                    format!("value\t{path}\tkind=string\ttext={}", ascii_literal(&unescape(literal)?))
                }
                TokenKind::Number => format!("value\t{path}\tkind=number\ttext={}", String::from_utf8_lossy(literal)),
                TokenKind::Json(ValueKind::Bool) => format!("value\t{path}\tkind=boolean\ttext={}", String::from_utf8_lossy(literal)),
                TokenKind::Json(ValueKind::Null) => format!("value\t{path}\tkind=null"),
                TokenKind::Json(ValueKind::Name) => continue,
                other => return Err(format!("a {} token at byte {} outside every string", other.name(), t.start())),
            };
            out.push((t.start(), line));
        }
        out.sort_by_key(|pair| pair.0);
        Ok(out.into_iter().map(|pair| pair.1).collect())
    }

    /// Whether Python's reading of a JSON Lines file, as its dump gives it,
    /// is JSON Lines by detection's rule: two of its records or more, and
    /// nine in ten, are JSON texts with a key of the template, the keys more
    /// than half its JSON records have, an array's keys being its positions.
    /// A record's root is the value line at `/N`, its keys the lines at
    /// `/N/key`.
    fn python_lines_hold(dump: &crate::oracle::Dump) -> Result<bool, String> {
        let mut records: Vec<(String, String)> = Vec::new();
        let mut keys: HashMap<String, Vec<(bool, String)>> = HashMap::new();
        for line in dump.lines.iter().filter_map(|l| l.strip_prefix("value\t")) {
            let mut fields = line.split('\t');
            let (Some(literal), Some(kind)) = (fields.next(), fields.next().and_then(|k| k.strip_prefix("kind="))) else {
                return Err(format!("a value line with no path or no kind: {line}"));
            };
            let path = unescape(literal.as_bytes())?;
            let segments: Vec<&str> = path.split('/').skip(1).collect();
            match segments.as_slice() {
                [record] => records.push(((*record).to_string(), kind.to_string())),
                [record, key] => {
                    let array = records.last().is_some_and(|(r, k)| r == record && k == "array");
                    let held = keys.entry((*record).to_string()).or_default();
                    let key = (array, (*key).to_string());
                    if !held.contains(&key) {
                        held.push(key);
                    }
                }
                _ => {}
            }
        }
        let json: Vec<&String> = records.iter().filter(|(_, kind)| kind != "text").map(|(record, _)| record).collect();
        let mut counts: HashMap<&(bool, String), usize> = HashMap::new();
        for record in &json {
            for key in keys.get(*record).map_or(&[][..], Vec::as_slice) {
                *counts.entry(key).or_insert(0) += 1;
            }
        }
        let template: Vec<&(bool, String)> = counts.iter().filter(|(_, n)| **n * 2 > json.len()).map(|(key, _)| *key).collect();
        let on = json.iter().filter(|record| keys.get(**record).is_some_and(|held| held.iter().any(|k| template.contains(&k)))).count();
        Ok(on >= 2 && on * 10 >= records.len() * 9)
    }

    /// What detection says about `bytes` that the oracle's dump contradicts: a
    /// JSON type exactly where Python reads a text whose root is an object or
    /// an array, a JSON Lines type exactly where its reading holds by
    /// [`python_lines_hold`], and the oracle's fields on either.
    fn detection_problems(name: &str, bytes: &[u8], dump: &crate::oracle::Dump) -> Vec<String> {
        let found = crate::detect::detect(bytes);
        let read = dump.error.is_none();
        let (kind, expected, keys): (&str, bool, &[&str]) = if dump.format == "jsonl" {
            let holds = match python_lines_hold(dump) {
                Ok(holds) => holds,
                Err(why) => return vec![format!("{name}: {why}")],
            };
            ("jsonl", read && holds, &["records", "root", "depth"])
        } else {
            ("json", read && matches!(dump.field("root"), Some("object" | "array")), &["root", "depth"])
        };
        let mut problems = Vec::new();
        match found.types.iter().find(|t| t.name == kind) {
            Some(t) if expected => {
                let shown: Vec<String> = t.fields.iter().map(crate::detect::Field::shown).collect();
                for key in keys {
                    match dump.field(key) {
                        Some(value) if shown.contains(&format!("{key}={value}")) => {}
                        Some(value) => problems.push(format!("{name}: detection's {kind} type has {} where Python gives {key}={value}", shown.join(" "))),
                        None => problems.push(format!("{name}: the dump has no {key}")),
                    }
                }
            }
            Some(t) => problems.push(format!("{name}: detection names {} where Python's reading is not {kind}", t.name)),
            None if expected => {
                let names: Vec<&str> = found.types.iter().map(|t| t.name).collect();
                problems.push(format!("{name}: detection names no {kind} type, only {}", names.join(" ")));
            }
            None => {}
        }
        problems
    }

    /// Every JSON text of the corpus, the JSON parsing test suite's among
    /// them, and every JSON Lines file tools/json_oracle.py writes from the
    /// suite reads as Python's json module reads it, per the oracle's dumps:
    /// the reader refuses the files Python refuses, and over the rest the cut
    /// gives the same values in document order, with the same paths, kinds,
    /// texts and sizes, and a text record at each line Python's reading of
    /// the line refuses. The suite's own naming holds for the oracle: a y_
    /// file read, an n_ file refused.
    #[test]
    fn every_json_file_of_the_corpus_reads_as_pythons_json_module_reads_it() {
        let (mut checked, mut refused, mut texts) = (0usize, 0usize, 0usize);
        let mut problems: Vec<String> = Vec::new();
        for source in ["jsontestsuite", "jsonl-written", "file-type", "small"] {
            for dump in crate::oracle::dumps_of(source, |format| format == "json" || format == "jsonl") {
                checked += 1;
                let name = format!("{source}/{}", dump.name);
                let bytes = dump.data();
                let lines = dump.format == "jsonl";
                if source == "jsontestsuite" {
                    if dump.name.starts_with("y_") && dump.error.is_some() {
                        problems.push(format!("{name}: Python refuses a file the suite says a parser reads"));
                    }
                    if dump.name.starts_with("n_") && dump.error.is_none() {
                        problems.push(format!("{name}: Python reads a file the suite says a parser refuses"));
                    }
                }
                problems.extend(detection_problems(&name, &bytes, &dump));
                let doc = match if lines { parse_lines(&bytes) } else { parse(&bytes) } {
                    Ok(doc) => doc,
                    Err(why) => {
                        match &dump.error {
                            Some(_python_refuses_it_too) => refused += 1,
                            None => problems.push(format!("{name}: refused ({why}) where Python reads it")),
                        }
                        continue;
                    }
                };
                if let Some(why) = &dump.error {
                    problems.push(format!("{name}: read where Python refuses it: {why}"));
                    continue;
                }
                texts += usize::from(doc.bad(&bytes).next().is_some());
                let theirs: Vec<&str> = dump.lines.iter().map(String::as_str).filter(|l| l.starts_with("value\t")).collect();
                match cut_value_lines(&bytes, lines) {
                    Ok(ours) => {
                        let differs = |k: &usize| ours.get(*k).map(String::as_str) != theirs.get(*k).copied();
                        if let Some(at) = (0..ours.len().max(theirs.len())).find(differs) {
                            problems.push(format!(
                                "{name}: {} values where Python reads {}; value {at} is {:?} where Python's is {:?}",
                                ours.len(),
                                theirs.len(),
                                ours.get(at),
                                theirs.get(at)
                            ));
                        }
                    }
                    Err(why) => problems.push(format!("{name}: the cut fails: {why}")),
                }
                let kinds: Vec<&str> = doc.roots().map(|r| doc.node(r, &bytes).kind()).filter(|&k| k != Kind::Text).map(Kind::name).collect();
                let root = match kinds.first() {
                    Some(&first) if kinds.iter().all(|&k| k == first) => first,
                    Some(_) | None => "mixed",
                };
                if dump.field("root") != Some(root) {
                    problems.push(format!("{name}: root={root} where Python gives {:?}", dump.field("root")));
                }
                let mut counts = vec![("values", doc.len()), ("depth", doc.depth as usize)];
                if lines {
                    counts.push(("records", doc.roots().len()));
                }
                for (key, ours) in counts {
                    if dump.count(key) != Some(ours) {
                        problems.push(format!("{name}: {key}={ours} where Python gives {:?}", dump.field(key)));
                    }
                }
            }
        }
        assert!(problems.is_empty(), "{} problems over {checked} files:\n{}", problems.len(), problems.join("\n"));
        assert!(checked > 450 && refused > 200 && texts > 150, "{checked} files checked, {refused} refused by both readers, {texts} read with a text record");
    }

    /// A JSON text for whose stores the system refuses the memory is read as
    /// that refusal, by parse and by the layout with which detection reads it,
    /// never as bytes of another kind; once the memory is given it reads.
    #[test]
    fn a_text_whose_memory_the_system_refuses_is_read_as_refused() {
        use crate::spill::Ceiling;
        let text: Vec<u8> = std::iter::once(b'[').chain(std::iter::repeat_n(*b"0,", 1000).flatten()).chain(*b"0]").collect();
        let ceiling = Ceiling::vectors(16);
        let parsed = parse(&text);
        let detected = layout(&text);
        drop(ceiling);
        match parsed {
            Ok(_) => panic!("the text read whole under a ceiling of 16 bytes"),
            Err(ReadError::Refused { refused: Refused::Memory { bytes }, .. }) => assert!(bytes > 16, "{bytes} bytes"),
            Err(other) => panic!("not refused by the system: {other}"),
        }
        match detected {
            Ok(found) => panic!("detection said {found:?} under a ceiling of 16 bytes"),
            Err(why) => assert!(matches!(&why, ReadError::Refused { refused: Refused::Memory { bytes }, .. } if *bytes > 16), "{why}"),
        }
        assert_eq!(parse(&text).expect("reads once the memory is given").len(), 1002);
        assert!(layout(&text).expect("detection reads").is_some(), "detection names the json cut");
    }
}
