//! XML as XML 1.0 (fifth edition) and XML 1.1 lay it out, under Namespaces
//! in XML: a reader of UTF-8 text that keeps every value's position in the
//! bytes, and the cut over what it read. The document's own DTD applies:
//! its internal subset, internal parameter entities included, declares the
//! entities and the attribute defaults an element takes. A reference to an
//! entity is kept as written, a node of its own. An internal entity's text
//! is read to check it and to sum the bytes it would take with its own
//! references replaced, and never takes the reference's place; only a
//! namespace declaration's value is read with its references replaced, since
//! the namespace it binds is that text. Nothing outside the text is read, so
//! an entity whose text is outside the document, or that is declared
//! nowhere, has its references kept with no length. A document declaring
//! version 1.1 is read by XML 1.1's rules: NEL and LS end lines, and its
//! restricted characters appear only as references. Names are XML 1.0 fifth
//! edition's.
//!
//! The nodes are elements, attributes, texts, comments, processing
//! instructions and entity references, in document order. A text is a run of
//! character data, character references, predefined entities' references and
//! CDATA sections between the other nodes. A reference inside an attribute's
//! value is a node placed right after its attribute. A value is kept as the
//! stretches of bytes from which it was read. Read back, it gives its text
//! and, for each of its bytes, the bytes of the file from which it came. A
//! character a reference made comes from the reference's bytes.
//!
//! The cut makes a token of each name and value. An element's name in its
//! start tag, an attribute's name and an instruction's target are of the
//! name kind; an end tag's name is of the endtag kind, paired with its start
//! tag's name. An attribute's value, a text and an instruction's data are
//! string heads, and a comment is a comment head, each followed by the
//! standard cut's tokens over its text, mapped to the bytes that spell it.
//! An entity reference is a reference token, whose value is the entity's
//! name; one inside an attribute's value is among the value's tokens. A text
//! of whitespace alone makes no token. The XML declaration and the document
//! type declaration are read by the standard cut. The elements, the
//! attributes and the references are supertokens with their folds: the root
//! element is the partition, and the other elements, as records, the
//! attributes, as members, the references, and the text's own groupings are
//! layers over it. Every token has a path, an XPath as lxml's `getpath`
//! writes one, with names as written.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet, hash_map::Entry};
use std::sync::Arc;

use crate::ast::UnitField;
use crate::custom::ShapeSet;
use crate::json::{Places, PlacesWriter, ValueKind};
use crate::lens::{CutInput, Cutting, Layout};
use crate::lexer::LexScratch;
use crate::names::{NameEntry, NameStack, Names, first_repeat, holds, number};
use crate::paths::{LabelTable, PathRef, Steps, StepsWriter};
use crate::spill::{BLOCK, Placement, ReadError, Refused, SpillError, Stack, Store, Writer};
use crate::supertoken::{self, Layer, Placer, Role, SuperToken, Text, Texts, TextsBuilder, UnitsWriter, word_counts, words_written};
use crate::token::{Token, TokenKind};

/// What a node is.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Element,
    Attribute,
    Text,
    Comment,
    Instruction,
    /// A reference to an entity, kept as written: `&name;` where the entity's
    /// text would go, in content or inside an attribute's value.
    Reference,
}

impl Kind {
    /// The kind's name, as a listing shows it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Kind::Element => "element",
            Kind::Attribute => "attribute",
            Kind::Text => "text",
            Kind::Comment => "comment",
            Kind::Instruction => "instruction",
            Kind::Reference => "reference",
        }
    }
}

/// A name as written, with its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Name {
    start: usize,
    end: usize,
    text: String,
}

/// One node as the reader keeps it, in document order. Its texts are spans
/// of the document's bytes or of the document's table, and its value is a
/// stretch of the document's runs. Its fields have a fixed layout in memory,
/// so a store of nodes can go to a spill file.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NodeRecord {
    /// Its bytes, as [`Node::start`] gives them.
    pub(crate) start: usize,
    pub(crate) end: usize,
    /// The bytes a string head spans, as [`Node::value_start`] gives them.
    pub(crate) value_start: usize,
    pub(crate) value_end: usize,
    /// The element it is in, or [`NO_PARENT`].
    pub(crate) parent: usize,
    /// Where its value's runs start among the document's runs, and how many
    /// there are.
    pub(crate) runs: usize,
    pub(crate) run_count: usize,
    /// The value's length in bytes.
    pub(crate) len: usize,
    /// The bytes of its name, and where the name's text is kept.
    pub(crate) name_start: usize,
    pub(crate) name_end: usize,
    pub(crate) name: Text,
    /// The bytes of the name in its end tag, and where that text is kept.
    pub(crate) close_start: usize,
    pub(crate) close_end: usize,
    pub(crate) close: Text,
    /// Where the namespace name of its name is kept.
    pub(crate) namespace: Text,
    pub(crate) line: u64,
    pub(crate) depth: u64,
    pub(crate) kind: Kind,
    /// Whether the value is the runs' text with its spaces collapsed.
    pub(crate) collapsed: bool,
    /// Whether the value is whitespace alone, as a text between elements
    /// often is.
    pub(crate) blank: bool,
    pub(crate) defaulted: bool,
    /// Whether it is a reference inside an attribute's value, which comes
    /// after its attribute and has its attribute's path.
    pub(crate) in_value: bool,
}

/// No element, as the parent of the root and of what is outside it.
pub(crate) const NO_PARENT: usize = usize::MAX;

impl NodeRecord {
    /// A node of `kind` over `start..end`, in `parent` at `depth`, starting
    /// on `line`, with no name, value or namespace yet.
    fn new(kind: Kind, start: usize, end: usize, parent: Option<usize>, depth: u64, line: u64) -> NodeRecord {
        NodeRecord {
            start,
            end,
            value_start: start,
            value_end: start,
            parent: parent.unwrap_or(NO_PARENT),
            runs: 0,
            run_count: 0,
            len: 0,
            name_start: start,
            name_end: start,
            name: Text::default(),
            close_start: start,
            close_end: start,
            close: Text::default(),
            namespace: Text::default(),
            line,
            depth,
            kind,
            collapsed: false,
            blank: true,
            defaulted: false,
            in_value: false,
        }
    }
}

/// One node as read, in document order: a view of the node the reader kept,
/// with its texts read from the bytes from which the document was read.
#[derive(Clone, Copy)]
pub struct Node<'a> {
    doc: &'a Document,
    input: &'a [u8],
    k: usize,
}

impl<'a> Node<'a> {
    fn record(&self) -> &'a NodeRecord {
        &self.doc.records[self.k]
    }

    /// What the node is.
    #[must_use]
    pub fn kind(&self) -> Kind {
        self.record().kind
    }

    /// Its bytes: an element from its start tag's `<` to its end tag's `>`,
    /// an attribute from its name to its value's closing quote, a text from
    /// its first byte to its last, a comment, an instruction or a reference
    /// whole.
    #[must_use]
    pub fn start(&self) -> usize {
        self.record().start
    }

    /// Where its bytes end, as [`Node::start`] says.
    #[must_use]
    pub fn end(&self) -> usize {
        self.record().end
    }

    /// An element's or an attribute's name, or an instruction's target.
    #[must_use]
    pub fn name(&self) -> Option<&'a str> {
        self.record().name.read(&self.doc.table, self.input)
    }

    /// The bytes of its name in the file.
    #[must_use]
    pub fn name_span(&self) -> Option<(usize, usize)> {
        let record = self.record();
        self.name().map(|_| (record.name_start, record.name_end))
    }

    /// The name in an element's end tag; none for an empty-element tag.
    #[must_use]
    pub fn close(&self) -> Option<&'a str> {
        self.record().close.read(&self.doc.table, self.input)
    }

    /// The bytes of the name in an element's end tag.
    #[must_use]
    pub fn close_span(&self) -> Option<(usize, usize)> {
        let record = self.record();
        self.close().map(|_| (record.close_start, record.close_end))
    }

    /// The line on which it starts, from 1.
    #[must_use]
    pub fn line(&self) -> u64 {
        self.record().line
    }

    /// Its value, as [`Document::value`] reads it.
    #[must_use]
    pub fn value(&self) -> Cow<'a, str> {
        self.doc.value(self.k, self.input)
    }

    /// For each byte of its value, the bytes of the file from which it came, as
    /// [`Document::spans`] gives them.
    #[must_use]
    pub fn spans(&self) -> Vec<(usize, usize)> {
        self.doc.spans(self.k, self.input)
    }

    /// An attribute value's literal with its quotes, the bytes a string head
    /// spans; a text's, a comment's or an instruction's data bytes.
    #[must_use]
    pub fn value_start(&self) -> usize {
        self.record().value_start
    }

    /// Where those bytes end, as [`Node::value_start`] says.
    #[must_use]
    pub fn value_end(&self) -> usize {
        self.record().value_end
    }

    /// The element it is in; an attribute's is its element.
    #[must_use]
    pub fn parent(&self) -> Option<usize> {
        let parent = self.record().parent;
        (parent != NO_PARENT).then_some(parent)
    }

    /// The elements around it, the root element at 0.
    #[must_use]
    pub fn depth(&self) -> u64 {
        self.record().depth
    }

    /// The namespace name an element's or a prefixed attribute's name is in.
    #[must_use]
    pub fn namespace(&self) -> Option<&'a str> {
        self.record().namespace.read(&self.doc.table, self.input)
    }

    /// Whether it is an attribute an `ATTLIST` declaration gives by default,
    /// with no bytes of its own.
    #[must_use]
    pub fn defaulted(&self) -> bool {
        self.record().defaulted
    }
}

/// The node's kind, bytes, name and value.
impl std::fmt::Debug for Node<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Node")
            .field("kind", &self.kind())
            .field("start", &self.start())
            .field("end", &self.end())
            .field("name", &self.name())
            .field("value", &self.value())
            .finish()
    }
}

/// The XML version by whose rules a document is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
    Xml10,
    Xml11,
}

/// Why the reader keeps an entity's references as written: what TREX does
/// not read of the entity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unread {
    /// An external parsed entity, whose text is outside the file.
    External,
    /// An entity given by no declaration TREX reads: one in an external subset,
    /// one after a parameter entity whose text TREX does not read, or one
    /// declared nowhere in a document where Entity Declared does not apply.
    Undeclared,
}

/// A document as read. Its nodes, the runs of their values and its table
/// are each in memory, or in a spill file when the memory available had no
/// room for them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    /// Every node, in document order, each attribute after its element;
    /// [`Document::node`] reads one.
    pub(crate) records: Store<NodeRecord>,
    /// The runs of every node's value, one node's after another.
    pub(crate) runs: Store<ValueRun>,
    /// The root element.
    pub root: usize,
    pub version: Version,
    /// The encoding the XML declaration names, as written.
    pub encoding: Option<String>,
    /// What the XML declaration says about `standalone`, where it says.
    pub standalone: Option<bool>,
    /// The bytes of the XML declaration.
    pub declaration: Option<(usize, usize)>,
    /// The bytes of the document type declaration.
    pub doctype: Option<(usize, usize)>,
    /// How deep the elements nest, the root counting one.
    pub depth: u64,
    /// The entities TREX does not read whose references are kept as written,
    /// in the order first referenced, each with why.
    pub unread: Vec<(String, Unread)>,
    /// The internal entities whose references are kept as written, in the
    /// order first referenced, each with the bytes its text would take with
    /// every reference in it replaced.
    pub kept: Vec<(String, Replaced)>,
    /// The texts from which values are read besides the document's own
    /// bytes, each kept once.
    pub(crate) table: Store<u8>,
}

/// The bytes an internal entity's text takes with every reference in it
/// replaced: a character reference or a predefined entity by its character,
/// an internal entity by its own text so replaced, and a reference to an
/// entity TREX does not read as written; markup counts as written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Replaced {
    Bytes(u128),
    /// More bytes than a `u128` counts.
    PastU128,
}

impl Replaced {
    fn of(length: Option<u128>) -> Replaced {
        length.map_or(Replaced::PastU128, Replaced::Bytes)
    }
}

impl std::fmt::Display for Replaced {
    /// The bytes as a number, or a sentence past what a `u128` counts.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Replaced::Bytes(bytes) => write!(f, "{bytes}"),
            Replaced::PastU128 => write!(f, "more than {}", u128::MAX),
        }
    }
}

/// An entity the DTD declares.
#[derive(Clone, Debug)]
enum Entity {
    /// The replacement text, shared by every reference to it.
    Internal(std::rc::Rc<str>),
    /// Text outside the document, which is not read.
    External,
    /// An unparsed entity, which only an `ENTITY` attribute names.
    Unparsed,
}

/// What an `ATTLIST` declares of one attribute: whether its value is CDATA,
/// kept as normalized, or a tokenized type, its spaces collapsed; and its
/// default.
#[derive(Clone, Debug)]
struct AttDef {
    cdata: bool,
    default: Option<String>,
}

/// Why the reader refuses the text: what breaks, and the byte where it
/// breaks, a byte of the document or, inside an entity's replacement text,
/// the reference that brought the text.
struct Refusal {
    at: usize,
    what: String,
    /// The spill store's failure, where one stopped the read and the text
    /// itself breaks nothing.
    spilled: Option<SpillError>,
}

impl Refusal {
    /// The refusal placed at the reference `on`, for one made inside the
    /// replacement text that reference brought.
    fn on(self, on: (usize, usize)) -> Refusal {
        Refusal { at: on.0, ..self }
    }

    /// The refusal in words.
    fn message(&self) -> String {
        format!("{} at byte {}", self.what, self.at)
    }

    /// The refusal as the caller of [`parse`] reads it: what the system
    /// refused as a refusal, its words beside it, and the rest in words.
    fn read_error(self) -> ReadError {
        let words = self.message();
        match self.spilled {
            Some(SpillError::Refused(refused)) => ReadError::Refused { refused, words },
            Some(SpillError::Count { .. } | SpillError::Setting(_)) | None => ReadError::Invalid(words),
        }
    }

    /// The refusal as detection reads it: the bytes' own refusal inside, as
    /// [`parse`] gives it, and outside it a failure of the spill store, which
    /// says nothing about the bytes: a setting it does not take, a count it did
    /// not meet, or what the system refused.
    fn kept_separate(self) -> Result<ReadError, ReadError> {
        match self.spilled {
            None => Ok(self.read_error()),
            Some(_) => Err(self.read_error()),
        }
    }
}

fn refusal(at: usize, what: &str) -> Refusal {
    Refusal { at, what: what.to_string(), spilled: None }
}

/// The refusal at `at` where a working stack of the reader, its open
/// elements, their namespace bindings or a start tag's names, could not go
/// to a spill file or come back from it, `failed` saying what failed.
fn spill_refusal(at: usize, failed: &SpillError) -> Refusal {
    Refusal { at, what: format!("the reader's working stacks could not be kept in the spill folder: {failed}"), spilled: Some(failed.clone()) }
}

/// The refusal at `at` where the placement could not say where a structure
/// goes, `failed` saying why in its own words.
fn placement_refusal(at: usize, failed: &SpillError) -> Refusal {
    Refusal { at, what: failed.to_string(), spilled: Some(failed.clone()) }
}

/// Whether `c` is a character XML admits in a document of `version`.
#[inline]
fn is_char(c: char, version: Version) -> bool {
    let v = c as u32;
    match version {
        Version::Xml10 => matches!(v, 0x9 | 0xA | 0xD | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10_FFFF),
        Version::Xml11 => matches!(v, 0x1..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10_FFFF),
    }
}

/// Whether XML 1.1 admits `c` only as a reference.
#[inline]
fn is_restricted(c: char) -> bool {
    matches!(c as u32, 0x1..=0x8 | 0xB..=0xC | 0xE..=0x1F | 0x7F..=0x84 | 0x86..=0x9F)
}

#[inline]
fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

/// XML 1.0 fifth edition's NameStartChar.
#[inline]
fn name_start(c: char) -> bool {
    matches!(c as u32,
        0x3A | 0x41..=0x5A | 0x5F | 0x61..=0x7A | 0xC0..=0xD6 | 0xD8..=0xF6 | 0xF8..=0x2FF | 0x370..=0x37D | 0x37F..=0x1FFF | 0x200C..=0x200D
        | 0x2070..=0x218F | 0x2C00..=0x2FEF | 0x3001..=0xD7FF | 0xF900..=0xFDCF | 0xFDF0..=0xFFFD | 0x10000..=0xE_FFFF)
}

/// XML 1.0 fifth edition's NameChar.
#[inline]
fn name_char(c: char) -> bool {
    name_start(c) || matches!(c as u32, 0x2D | 0x2E | 0x30..=0x39 | 0xB7 | 0x300..=0x36F | 0x203F..=0x2040)
}

fn is_name(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(name_start) && chars.all(name_char)
}

/// Whether `s` is a name Namespaces in XML admits for an element or an
/// attribute: one colon at most, with a name on each side of it.
fn is_qname(s: &str) -> bool {
    match s.split_once(':') {
        None => true,
        Some((prefix, local)) => !prefix.is_empty() && !local.is_empty() && !local.contains(':') && is_name(local),
    }
}

/// Whether an attribute of the name `name` declares a namespace.
fn declares_namespace(name: &str) -> bool {
    name == "xmlns" || name.starts_with("xmlns:")
}

const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";
const XMLNS_NAMESPACE: &str = "http://www.w3.org/2000/xmlns/";
const PREDEFINED: [(&str, char); 5] = [("lt", '<'), ("gt", '>'), ("amp", '&'), ("apos", '\''), ("quot", '"')];

/// A value being read, counted as it is read: the bytes of its text, the
/// bytes a collapse of its spaces keeps, whether every character is a space,
/// and its runs. Its text is not built, but goes to `sink` where a reader
/// needs it. A run is written to the reader's store once the next one
/// begins, so one run is kept at a time.
struct Built {
    len: usize,
    collapsed_len: usize,
    blank: bool,
    /// Whether the value's spaces collapse, as those of a value whose
    /// attribute is not CDATA do.
    collapse: bool,
    /// Whether a character other than a space has come, and whether spaces
    /// have come after it, of which a collapse keeps one.
    begun: bool,
    spaced: bool,
    /// The run being read, not yet written.
    open: Option<ValueRun>,
    /// Where the first run is among the runs kept, and how many there are.
    first: usize,
    count: usize,
    /// Whether the runs are written, or only counted, as those of a value
    /// read a second time or of a value only the DTD keeps.
    writes: bool,
    sink: Sink,
}

/// Where the text of a value goes as it is read.
enum Sink {
    /// Nowhere: the value is counted alone.
    Counted,
    /// Into a string, as an ATTLIST default's text, which the DTD keeps.
    Text(String),
    /// Onto the namespace bindings' texts, as a namespace declaration's
    /// name, with what it spells so far.
    Binding(Uri),
}

/// What the bytes of a namespace name spell, counted as they come: how many
/// there are, and whether they spell each namespace Namespaces in XML
/// reserves so far.
#[derive(Clone, Copy, Debug)]
struct Uri {
    bytes: usize,
    xml: bool,
    xmlns: bool,
}

impl Uri {
    /// No byte yet.
    fn new() -> Uri {
        Uri { bytes: 0, xml: true, xmlns: true }
    }

    /// The namespace name `text`, counted whole.
    fn of(text: &str) -> Uri {
        let mut uri = Uri::new();
        for &b in text.as_bytes() {
            uri.add(b);
        }
        uri
    }

    /// Counts the byte `b`, which comes next.
    fn add(&mut self, b: u8) {
        self.xml &= XML_NAMESPACE.as_bytes().get(self.bytes) == Some(&b);
        self.xmlns &= XMLNS_NAMESPACE.as_bytes().get(self.bytes) == Some(&b);
        self.bytes += 1;
    }

    fn is_xml(&self) -> bool {
        self.xml && self.bytes == XML_NAMESPACE.len()
    }

    fn is_xmlns(&self) -> bool {
        self.xmlns && self.bytes == XMLNS_NAMESPACE.len()
    }
}

/// A value read, as a node keeps it: where its runs start among the runs
/// kept, how many there are, the bytes of its text, whether it is blank, and
/// whether its spaces collapse.
#[derive(Clone, Copy, Debug)]
struct Value {
    first: usize,
    count: usize,
    len: usize,
    blank: bool,
    collapsed: bool,
}

impl Built {
    /// An empty value whose spaces collapse where `collapse`, its runs
    /// written where `writes`, its text going to `sink`.
    fn new(collapse: bool, writes: bool, sink: Sink) -> Built {
        Built { len: 0, collapsed_len: 0, blank: true, collapse, begun: false, spaced: false, open: None, first: 0, count: 0, writes, sink }
    }

    /// Counts `c`, and gives the characters the value's text gains. Where
    /// spaces collapse, a space is kept until a character other than a space
    /// comes, and goes before it.
    fn count(&mut self, c: char) -> [Option<char>; 2] {
        self.len += c.len_utf8();
        self.blank &= is_space(c);
        if !self.collapse {
            return [Some(c), None];
        }
        if c == ' ' {
            self.spaced |= self.begun;
            return [None, None];
        }
        let space = std::mem::take(&mut self.spaced);
        self.collapsed_len += usize::from(space) + c.len_utf8();
        self.begun = true;
        [space.then_some(' '), Some(c)]
    }

    /// Writes `run`, the value's next run, where its runs are written.
    fn write(&mut self, run: ValueRun, kept: &mut Pass) {
        if self.count == 0 {
            self.first = kept.counts().runs;
        }
        self.count += 1;
        if self.writes {
            kept.run(run);
        }
    }

    /// Makes `run` the run being read, the one before it written.
    fn begin(&mut self, run: ValueRun, kept: &mut Pass) {
        if let Some(before) = self.open.replace(run) {
            self.write(before, kept);
        }
    }

    /// Appends `c`, read by `rule` from the `len` bytes at `at` of `src`,
    /// and gives the characters the value's text gains.
    fn read(&mut self, c: char, len: usize, src: &Source, at: usize, rule: Rule, kept: &mut Pass) -> [Option<char>; 2] {
        let (from, start, span) = match src.table {
            None => (RunFrom::Input, at, (0, 0)),
            Some(base) => (RunFrom::Table, base + at, src.place(at, at + len)),
        };
        match &mut self.open {
            Some(last) if last.from == from && last.rule == rule && last.end == start && last.span() == span => last.end = start + len,
            _ => self.begin(ValueRun { start, end: start + len, span_start: span.0, span_end: span.1, c: '\0', from, rule }, kept),
        }
        self.count(c)
    }

    /// Appends the plain ASCII `bytes`, one character each, read by `rule`
    /// from `at` of `src`, as [`Built::read`] appends them one at a time. The
    /// value's spaces must not collapse, and its text gains every byte, so
    /// the sink must count alone. A tab, a line feed or a carriage return
    /// among the bytes is a space of the value's text where `rule` is the
    /// attribute rule, and is whitespace either way.
    #[inline]
    fn read_ascii(&mut self, bytes: &[u8], src: &Source, at: usize, rule: Rule, kept: &mut Pass) {
        debug_assert!(!self.collapse && matches!(self.sink, Sink::Counted), "a value that collapses or keeps its text is read a character at a time");
        let (from, start, span) = match src.table {
            None => (RunFrom::Input, at, (0, 0)),
            Some(base) => (RunFrom::Table, base + at, src.place(at, at + bytes.len())),
        };
        let end = start + bytes.len();
        match &mut self.open {
            Some(last) if last.from == from && last.rule == rule && last.end == start && last.span() == span => last.end = end,
            _ => self.begin(ValueRun { start, end, span_start: span.0, span_end: span.1, c: '\0', from, rule }, kept),
        }
        self.len += bytes.len();
        if self.blank {
            self.blank = bytes.iter().all(|&b| matches!(b, b' ' | b'\t' | b'\n' | b'\r'));
        }
    }

    /// Appends `c`, which a reference made, with the reference's bytes
    /// `span`, and gives the characters the value's text gains.
    fn made(&mut self, c: char, span: (usize, usize), kept: &mut Pass) -> [Option<char>; 2] {
        self.begin(ValueRun { start: 0, end: 0, span_start: span.0, span_end: span.1, c, from: RunFrom::Char, rule: Rule::Content }, kept);
        self.count(c)
    }

    /// The value read, its last run written, and where its text went.
    fn finish(mut self, kept: &mut Pass) -> (Value, Sink) {
        if let Some(last) = self.open.take() {
            self.write(last, kept);
        }
        let first = if self.count > 0 { self.first } else { kept.counts().runs };
        let len = if self.collapse { self.collapsed_len } else { self.len };
        (Value { first, count: self.count, len, blank: self.blank, collapsed: self.collapse }, self.sink)
    }
}

/// How the bytes of a stretch of a value are read.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rule {
    /// As content is read: each character as it is.
    Content,
    /// As an attribute's value is read: a tab, a line end or a space becomes
    /// a space.
    Attribute,
}

/// The text from which the bytes of one stretch of a value are read.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RunFrom {
    /// The document's own bytes, each line end read as one line feed. Each
    /// byte of the value comes from its character's bytes in the file.
    Input,
    /// A text the reader keeps once in its table: an internal entity's
    /// replacement text, or the default an ATTLIST declaration gives an
    /// attribute. It is read as it is, and every byte of it comes from the
    /// run's span.
    Table,
    /// One character that a reference made, which comes from the run's
    /// span.
    Char,
}

/// One stretch of a value: the text from which its bytes are read, by what
/// rule, and the bytes of the file from which they come. Its fields have a
/// fixed layout in memory, so a store of runs can go to a spill file.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ValueRun {
    /// The stretch's bytes, `start..end` of the input or of the table.
    pub(crate) start: usize,
    pub(crate) end: usize,
    /// The bytes of the file from which every byte of a table text or a
    /// character comes: the bytes `span_start..span_end` of the reference
    /// that brought it.
    pub(crate) span_start: usize,
    pub(crate) span_end: usize,
    /// The character of a run of one character.
    pub(crate) c: char,
    pub(crate) from: RunFrom,
    pub(crate) rule: Rule,
}

impl ValueRun {
    /// The bytes of the file from which every byte of a table text or a
    /// character comes.
    fn span(&self) -> (usize, usize) {
        (self.span_start, self.span_end)
    }
}

/// A value read back from its runs: its text, and the bytes of the file
/// from which each byte of the text was read.
#[derive(Default)]
struct Decoded {
    text: String,
    spans: Vec<(usize, usize)>,
}

impl Decoded {
    fn push(&mut self, c: char, span: (usize, usize)) {
        self.text.push(c);
        self.spans.resize(self.text.len(), span);
    }

    /// The value with its spaces collapsed, as [`collapsed`] says. Each
    /// character that stays keeps the bytes from which it came.
    fn collapse(self) -> Decoded {
        let mut out = Decoded::default();
        for (i, c) in collapsed(self.text.char_indices(), true) {
            out.push(c, self.spans[i]);
        }
        out
    }
}

/// The text to which `runs` read back, with the bytes of the file from which
/// each of its bytes came. `input` is the document's bytes and `table` the
/// reader's table. `version` is the XML version by which the document is read.
///
/// # Panics
///
/// A run that does not cover whole characters of its bytes.
fn decode(runs: &[ValueRun], input: &[u8], table: &[u8], version: Version) -> Decoded {
    let mut decoded = Decoded::default();
    for (span, c) in Characters::new(runs, input, table, version) {
        decoded.push(c, span);
    }
    decoded
}

/// Each character of a value read back from its runs, in order, with the
/// bytes of the file from which it came. `input` is the document's bytes and
/// `table` the reader's table. `version` is the XML version by which the
/// document is read. A run that does not cover whole characters of its bytes
/// panics.
struct Characters<'d> {
    runs: std::slice::Iter<'d, ValueRun>,
    input: &'d [u8],
    table: &'d [u8],
    version: Version,
    /// The run being read, and where reading goes on in it.
    reading: Option<(&'d ValueRun, usize)>,
}

impl<'d> Characters<'d> {
    fn new(runs: &'d [ValueRun], input: &'d [u8], table: &'d [u8], version: Version) -> Characters<'d> {
        Characters { runs: runs.iter(), input, table, version, reading: None }
    }
}

impl Iterator for Characters<'_> {
    type Item = ((usize, usize), char);

    fn next(&mut self) -> Option<((usize, usize), char)> {
        loop {
            if let Some((run, k)) = self.reading.filter(|&(run, k)| k < run.end) {
                let (bytes, fold) = if run.from == RunFrom::Input { (self.input, true) } else { (self.table, false) };
                let (c, len) = read_char(bytes, k, fold, self.version).expect("a run covers whole characters");
                let c = if run.rule == Rule::Attribute && is_space(c) { ' ' } else { c };
                let span = if run.from == RunFrom::Input { (k, k + len) } else { run.span() };
                self.reading = Some((run, k + len));
                return Some((span, c));
            }
            let run = self.runs.next()?;
            if run.from == RunFrom::Char {
                self.reading = None;
                return Some((run.span(), run.c));
            }
            self.reading = Some((run, run.start));
        }
    }
}

/// Whether reading `bytes` by `rule` from `from` gives them back unchanged.
/// The document's own bytes must contain no CR, and under XML 1.1 no NEL or
/// LS, since those are read as a line feed. Under the attribute rule the
/// bytes must contain no tab, CR or LF, since those become a space.
/// `version` is the XML version by which the document is read.
fn unchanged(bytes: &[u8], from: RunFrom, rule: Rule, version: Version) -> bool {
    let folds = from == RunFrom::Input;
    let spaces = rule == Rule::Attribute;
    let xml11 = version == Version::Xml11;
    !bytes.iter().enumerate().any(|(i, &b)| match b {
        b'\r' => folds || spaces,
        b'\t' | b'\n' => spaces,
        0xC2 => folds && xml11 && bytes.get(i + 1) == Some(&0x85),
        0xE2 => folds && xml11 && bytes.get(i + 1..i + 3) == Some(&[0x80, 0xA8][..]),
        _ => false,
    })
}

/// The text being read, the document or an entity's replacement text, and
/// where its bytes are: the document's are themselves, and every byte of a
/// replacement text has the bytes of the reference that brought it.
#[derive(Clone, Copy)]
struct Source<'s> {
    b: &'s [u8],
    on: Option<(usize, usize)>,
    /// Where a replacement text starts in the reader's table.
    table: Option<usize>,
}

impl Source<'_> {
    /// Where in the file the bytes `start..end` of this text are.
    fn place(&self, start: usize, end: usize) -> (usize, usize) {
        match self.on {
            Some(span) => span,
            None => (start, end),
        }
    }

    /// Where the `len` bytes at `at` of this text are kept: a span of the
    /// document's bytes, or of the reader's table for a replacement text.
    fn text(&self, at: usize, len: usize) -> Text {
        match self.table {
            Some(base) => Text { start: (base + at) as u64, len: len as u64, from: Text::TABLE },
            None => Text { start: at as u64, len: len as u64, from: Text::BYTES },
        }
    }
}

/// An attribute's name as a start tag spells it or the DTD gives it: the
/// bytes of the file it takes, and its text, a slice of the text being read
/// or of the element's ATTLIST declarations.
#[derive(Clone, Copy)]
struct AttributeName<'t> {
    start: usize,
    end: usize,
    text: &'t str,
}

/// An attribute of a start tag being read: its name, where the name starts
/// in the text being read, its value, where its value's literal starts and
/// ends there, and whether the DTD gives it by default.
struct Attribute<'t> {
    name: AttributeName<'t>,
    at: usize,
    value: Value,
    eq: usize,
    end: usize,
    defaulted: bool,
}

/// How many attributes of a start tag are distinguished by comparing each new
/// name with the names listed before it. A tag with more keeps its names by
/// name in a map.
const LISTED_NAMES: usize = 16;

/// What a start tag's first reading finds of its attributes.
struct TagRead<'t> {
    /// Once the tag has [`LISTED_NAMES`] attributes, each different name,
    /// with the offset of the text being read at which it starts. Before
    /// that it is empty, and the tag's names are those of `listed`.
    seen: Names,
    /// The attributes, while the memory available has room for them. Once
    /// it had none, the list is dropped and the tag is read again.
    listed: Option<Vec<Attribute<'t>>>,
    /// Where the attributes' runs start among the runs kept. The first
    /// reading writes them, one attribute after another.
    runs: usize,
    /// How many namespace bindings the tag made.
    bindings: u64,
    /// The first namespace declaration the rules refuse, refused once the
    /// attributes are read.
    refused: Option<Refusal>,
}

impl TagRead<'_> {
    /// Adds the attribute name `name`, which starts at `gap`, and gives false
    /// where the tag has the name already. While `seen` has no name and
    /// fewer than [`LISTED_NAMES`] attributes are listed, the name is
    /// compared with each listed one. From then on each name goes into
    /// `seen`, the listed names first.
    ///
    /// # Errors
    ///
    /// What [`Names::add`] reports.
    fn add(&mut self, name: &str, gap: usize, stack: &mut NameStack) -> Result<bool, SpillError> {
        if self.seen.kept.is_empty()
            && let Some(list) = &self.listed
        {
            if list.len() < LISTED_NAMES {
                return Ok(!list.iter().any(|attribute| attribute.name.text == name));
            }
            for attribute in list {
                let added = self.seen.add(attribute.name.text, attribute.at, stack)?;
                debug_assert!(added, "the listed names are different");
            }
        }
        self.seen.add(name, gap, stack)
    }

    /// Whether the tag has an attribute named `name` among the names it
    /// keeps in memory: the listed ones while `seen` is empty, else those
    /// of `seen`.
    fn has(&self, name: &str) -> bool {
        match &self.listed {
            Some(list) if self.seen.kept.is_empty() => list.iter().any(|attribute| attribute.name.text == name),
            _ => self.seen.kept.contains_key(name),
        }
    }
}

/// A start tag's attributes, to write their nodes: the list the first
/// reading kept, or else the offset past the element's name from which to
/// read them again, and where their runs start among the runs kept.
enum Attributes<'t> {
    Listed(Vec<Attribute<'t>>),
    Again { from: usize, runs: usize },
}

/// An attribute's name as a start tag spells it: the name, the offset at
/// which it starts, and the offset past it.
struct Named<'t> {
    attr: AttributeName<'t>,
    gap: usize,
    past: usize,
}

/// What comes next in a start tag.
enum TagNext<'t> {
    Attribute(Named<'t>),
    /// The tag's end: whether it ends an empty element, and the offset past
    /// it.
    End { empty: bool, past: usize },
}

/// The prefix for which an attribute named `name` declares a namespace, the
/// empty prefix for `xmlns`; none for an attribute that declares none.
fn declared_prefix(name: &str) -> Option<&str> {
    if name == "xmlns" { Some("") } else { name.strip_prefix("xmlns:") }
}

/// A run of text being read across references and CDATA sections.
struct Run {
    built: Built,
    start: usize,
    end: usize,
}

/// An element whose content is being read. It has its node, the length of
/// its name, the offset of its start tag's `<`, and the text on the stack of
/// texts in which it opened, where its end tag must be. It also has its depth
/// and how many namespace bindings its start tag made. Its fields have a fixed
/// layout in memory, so the stack of open elements can go to a spill file.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct OpenElement {
    pub(crate) me: u64,
    pub(crate) name: u64,
    pub(crate) start: u64,
    pub(crate) source: u64,
    pub(crate) bindings: u64,
    pub(crate) depth: u64,
}

/// A namespace binding a start tag made, in scope until its element ends:
/// where its prefix starts among the texts of the bindings in scope, with
/// its namespace name after it, the length of each, the binding before it
/// in its bucket of prefixes, its number among every binding the document
/// made, and its bucket. Its fields have a fixed layout in memory, so the
/// stack of bindings can go to a spill file.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Binding {
    pub(crate) text: u64,
    pub(crate) prefix: u64,
    pub(crate) namespace: u64,
    pub(crate) next: u64,
    pub(crate) number: u64,
    pub(crate) bucket: u64,
}

/// How many buckets the bindings in scope are found in, each keeping the
/// innermost binding whose prefix goes in it.
const BUCKETS: usize = 256;

/// No binding, as the end of a bucket's bindings.
const NO_BINDING: u64 = u64::MAX;

/// How many bindings' namespace texts a reader keeps at once.
const KEPT_NAMESPACES: usize = 8;

/// The bucket of bindings in which `prefix` goes.
fn bucket(prefix: &str) -> usize {
    let hash = prefix.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    (hash % BUCKETS as u64) as usize
}

/// A text from which content is read: the document, or an entity's
/// replacement text with the bytes of the reference that brought it; and
/// where reading goes on in it.
struct OpenText {
    text: Option<std::rc::Rc<str>>,
    on: Option<(usize, usize)>,
    /// Where a replacement text starts in the reader's table.
    table: Option<usize>,
    at: usize,
}

/// An entity's replacement text, the bytes of the reference that brought
/// it, and where the text starts in the reader's table.
type Replacement = (std::rc::Rc<str>, (usize, usize), usize);

/// The entities being replaced, innermost last, with the same names as a
/// set, so whether one is among them is known at once at any depth.
#[derive(Default)]
struct Opened {
    names: Vec<String>,
    set: HashSet<String>,
}

impl Opened {
    fn contains(&self, name: &str) -> bool {
        self.set.contains(name)
    }

    fn push(&mut self, name: String) {
        self.set.insert(name.clone());
        self.names.push(name);
    }

    /// The innermost entity's replacement text ended; the entity's name.
    fn pop(&mut self) -> Option<String> {
        let name = self.names.pop()?;
        self.set.remove(&name);
        Some(name)
    }
}

/// Where an entity's replacement text is read: in content, or in an
/// attribute value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Context {
    Content,
    Attribute,
}

/// How an attribute value's references to internal entities are read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refs {
    /// Replaced by their texts: a namespace declaration's value, which is
    /// the namespace it binds.
    Replaced,
    /// Each entity's text read at its first reference in a value and passed
    /// over at the others, so the value contains each entity's text once.
    Summed,
    /// Kept as written.
    Kept,
}

/// What an entity's replacement text adds where it is referenced, read once:
/// its elements, how many levels deep they nest, the entities it keeps as
/// written, and each namespace prefix its markup resolved outside the text
/// with the namespace to which it resolved, which a later reference must
/// resolve the same for the measure to be valid there.
#[derive(Clone, Debug)]
struct Measure {
    elements: u128,
    levels: u64,
    unread: Vec<(String, Unread)>,
    outer: Vec<(String, Option<String>)>,
}

/// An entity's replacement text that summing is reading in content. It keeps
/// how many entities were unread when the text began, the depth an element
/// directly in the text takes, and how deep the text's elements and summed
/// references reach. It counts the elements in the text, its own and those
/// its references add. It keeps the binding count when the text began: a
/// binding below that count is outside the text. And it keeps each prefix
/// the text's markup resolved outside the text, with the namespace and the
/// binding's number.
struct Measuring {
    name: String,
    unread: usize,
    base: u64,
    deepest: u64,
    elements: u128,
    bound_count: u64,
    outer: Vec<(String, Option<String>, u64)>,
}

/// How many nodes, runs and table bytes a reading has made.
#[derive(Clone, Copy, Debug, Default)]
struct Counts {
    nodes: usize,
    runs: usize,
    table: usize,
}

/// The pass a reader runs over a document. The counting pass counts the
/// nodes it makes, the runs of their values and the bytes of its table, and
/// keeps none of them. The writing pass writes them into stores made at
/// those counts.
enum Pass {
    Counting(Counts),
    Writing(Box<Writers>),
}

/// The writers of the stores the writing pass fills.
struct Writers {
    nodes: Writer<NodeRecord>,
    runs: Writer<ValueRun>,
    table: Writer<u8>,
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
        Ok(Pass::Writing(Box::new(Writers { nodes: Writer::placed(counts.nodes, place)?, runs: Writer::placed(counts.runs, place)?, table: Writer::placed(counts.table, place)? })))
    }

    /// How many nodes, runs and table bytes the pass has made so far.
    fn counts(&self) -> Counts {
        match self {
            Pass::Counting(counts) => *counts,
            Pass::Writing(w) => Counts { nodes: w.nodes.len(), runs: w.runs.len(), table: w.table.len() },
        }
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

    /// Keeps `run` after the runs kept so far.
    fn run(&mut self, run: ValueRun) {
        match self {
            Pass::Counting(counts) => counts.runs += 1,
            Pass::Writing(w) => {
                w.runs.push(run);
            }
        }
    }

    /// Adds `bytes` to the end of the table and returns where they start.
    fn table(&mut self, bytes: &[u8]) -> usize {
        let at = self.counts().table;
        match self {
            Pass::Counting(counts) => counts.table += bytes.len(),
            Pass::Writing(w) => {
                for &b in bytes {
                    w.table.push(b);
                }
            }
        }
        at
    }
}

/// What a reading finds besides the structures it keeps: the root element,
/// the encoding the XML declaration names, and the bytes of the XML
/// declaration and of the document type declaration.
struct Found {
    root: usize,
    encoding: Option<String>,
    declaration: Option<(usize, usize)>,
    doctype: Option<(usize, usize)>,
}

struct Reader<'a> {
    doc: &'a [u8],
    version: Version,
    /// The pass the reader runs, which counts or writes its nodes, the runs
    /// of their values and its table.
    kept: Pass,
    /// Where in the table each node's namespace name is kept, each copied
    /// once.
    namespaces: HashMap<String, Text>,
    /// For a few bindings from which an element took its namespace, the
    /// binding's number and where its namespace name is kept in the table. A
    /// binding is kept in the slot its number gives, the number modulo
    /// [`KEPT_NAMESPACES`]; an empty slot has [`NO_BINDING`]. No two
    /// bindings have one number, so a slot's text stays valid for its number
    /// until the end of the reading.
    kept_namespaces: [(u64, Text); KEPT_NAMESPACES],
    entities: HashMap<String, Entity>,
    parameters: HashMap<String, Entity>,
    attlists: HashMap<String, HashMap<String, AttDef>>,
    /// Whether a parameter entity whose text is not read came before, after
    /// which entity and attribute declarations are not processed.
    unread_parameter: bool,
    /// Whether the document type declaration names an external subset.
    external_subset: bool,
    /// Whether the internal subset contains a parameter entity reference.
    parameter_reference: bool,
    /// The entities whose references are kept as written, in the order first
    /// referenced.
    unread: Vec<(String, Unread)>,
    standalone: bool,
    /// Whether the XML declaration gives `standalone`.
    standalone_declared: bool,
    /// The entities being replaced, for the No Recursion constraint.
    open: Opened,
    /// The namespace bindings the open elements made, innermost last.
    bindings: Stack<Binding>,
    /// The prefix and the namespace name of each binding in `bindings`, one
    /// binding after another.
    binding_texts: Stack<u8>,
    /// For each bucket of prefixes, the innermost binding in scope whose
    /// prefix goes in it, as its index in `bindings`, or [`NO_BINDING`].
    /// Empty until the document's first binding, since a document with no
    /// namespace declaration needs no bucket.
    heads: Vec<u64>,
    /// The number under which the next binding is made, counting up.
    bound_count: u64,
    /// Where the open elements and the bindings go once the memory available
    /// has no room for them.
    place: Placement,
    /// Whether references to internal entities are summed: an entity's text
    /// is read at its first reference and its measure counted at every later
    /// one. Where not, every reference to an entity is kept as written, a
    /// node of its own, and no entity's text is read; a summing reading
    /// refuses the document first where its references break a rule.
    summing: bool,
    /// The internal entities whose references are kept as written, in the
    /// order first referenced, and the same names as a set.
    kept_entities: Vec<String>,
    kept_set: HashSet<String>,
    /// The bytes each internal entity's text takes with every reference in
    /// it replaced, by entity, once measured; `None` past a `u128`.
    replaced: HashMap<String, Option<u128>>,
    /// The measures summing has taken, by entity and context.
    measures: HashMap<(String, Context), Vec<Measure>>,
    /// The entities whose texts summing is reading in content, innermost
    /// last.
    measuring: Vec<Measuring>,
    /// The entities whose texts summing is reading in an attribute value,
    /// innermost last, each with the unread entities there were when its
    /// text began.
    value_measuring: Vec<(String, usize)>,
    /// The elements in the document, counted as they are read. An
    /// element in an entity's text that summing is reading counts for that
    /// text, and the text's count is added where it was referenced.
    elements: u128,
    /// The root element's name and the namespace it is in.
    root: (String, Option<String>),
    /// A change count of the tables into which the internal subset declares
    /// and of the flags its references set, and for each parameter entity
    /// the count when its last replacement text ended: one replaced again
    /// with no change since declares nothing, the first declaration winning.
    declared: u64,
    replaced_at: HashMap<String, u64>,
    depth: u64,
    /// Where each line of the document starts, by the version's line ends.
    /// The writing pass is given these. The counting pass keeps no node, so
    /// it is given none.
    lines: Store<u64>,
    /// The line, from 1, on which the node made last starts, or 0 before the
    /// first node of a reading given its lines: the line from which the
    /// search for the next node's line starts.
    line: std::cell::Cell<usize>,
    /// Where each text in the table starts, by its key. The table contains
    /// once each text from which values are read, other than the document's
    /// own bytes. An entity's replacement text is keyed by the entity's name. An
    /// attribute's default is keyed by a NUL, the element's name, a NUL and
    /// the attribute's name.
    in_table: HashMap<String, usize>,
    /// A start tag's attribute names and expanded names that went past
    /// memory, the tag's own the newest run.
    names: NameStack,
}

/// Gives `start` each offset at which a line of `b` starts, in order: 0, then
/// the offset after each line end. A line end is CR LF, a lone CR or LF, and
/// under XML 1.1 also NEL, CR NEL and LS.
fn line_starts(b: &[u8], version: Version, mut start: impl FnMut(usize)) {
    let xml11 = version == Version::Xml11;
    start(0);
    let mut at = 0;
    loop {
        at = past_line(b, at, xml11);
        if at >= b.len() {
            break;
        }
        let len = match b[at] {
            b'\n' => 1,
            b'\r' if b.get(at + 1) == Some(&b'\n') => 2,
            b'\r' if xml11 && b.get(at + 1..at + 3) == Some(&[0xC2, 0x85][..]) => 3,
            b'\r' => 1,
            0xC2 if xml11 && b.get(at + 1) == Some(&0x85) => 2,
            0xE2 if xml11 && b.get(at + 1..at + 3) == Some(&[0x80, 0xA8][..]) => 3,
            _ => {
                at += 1;
                continue;
            }
        };
        at += len;
        start(at);
    }
}

/// The offset of the first byte of `b` from `from` on that may end a line:
/// a line feed, a carriage return, or under XML 1.1 a byte past ASCII,
/// which may open a NEL or an LS; `b.len()` where there is none. Eight bytes
/// are read as one word where eight remain, and the word that contains such
/// a byte is read byte by byte.
fn past_line(b: &[u8], from: usize, xml11: bool) -> usize {
    let high = if xml11 { HIGHS } else { 0 };
    let mut at = from;
    while let Some(chunk) = b[at..].first_chunk::<8>() {
        let word = u64::from_le_bytes(*chunk);
        if (word & high) | bytes_of(word, b'\n') | bytes_of(word, b'\r') != 0 {
            break;
        }
        at += 8;
    }
    while b.get(at).is_some_and(|&byte| byte != b'\n' && byte != b'\r' && !(xml11 && byte >= 0x80)) {
        at += 1;
    }
    at
}

/// Where each line of `b` starts, as [`line_starts`] finds them. The starts
/// are counted first, then written to a store made at that count, in memory
/// or in the spill folder as `place` decides for its size.
///
/// # Errors
///
/// `TREX_SPILL` has a value it does not take, a spill file could not be
/// made, or the count differs from what was written.
fn stored_lines(b: &[u8], version: Version, place: &Placement) -> Result<Store<u64>, SpillError> {
    let mut count = 0;
    line_starts(b, version, |_| count += 1);
    let mut writer = Writer::<u64>::placed(count, place)?;
    line_starts(b, version, |at| {
        writer.push(at as u64);
    });
    writer.finish()
}

/// The line, from 1, containing byte `at`, by the line starts `starts`.
fn line_of(starts: &[u64], at: usize) -> u64 {
    starts.partition_point(|&s| s <= at as u64) as u64
}

/// Reads the document `b`, UTF-8 text; a byte order mark at its start is
/// skipped. Every reference to an entity is kept as written, a node of its
/// own, and no entity's text is read into the document; a character
/// reference and a predefined entity give their characters. Its nodes, the
/// runs of their values and its table are each kept in memory when they fit
/// the memory available, and in the spill folder otherwise.
///
/// # Errors
///
/// Bytes that are not UTF-8, or text that XML 1.0, XML 1.1 or Namespaces in
/// XML refuses, with the byte where the grammar or a constraint breaks, as
/// [`ReadError::Invalid`]; a spill file the system would not make, write or
/// read, as [`ReadError::Refused`].
pub fn parse(b: &[u8]) -> Result<Document, ReadError> {
    parse_with(b, &Placement::Measured)
}

/// [`parse`], with each structure placed by `place`. The document is read
/// three times. The summing reading, [`summarize`]'s, refuses what the
/// document's grammar and constraints refuse, each entity's text read once
/// where it is referenced. The counting pass keeps nothing. The writing pass
/// writes each structure into a store made at the count the counting pass
/// gave. Neither of those reads an entity's text.
///
/// # Errors
///
/// What [`parse`] refuses.
pub(crate) fn parse_with(b: &[u8], place: &Placement) -> Result<Document, ReadError> {
    if let Err(e) = crate::utf8_simd::from_utf8(b) {
        return Err(refusal(e.valid_up_to(), "bytes that are not UTF-8").read_error());
    }
    Reader::new(b, true, place, Pass::Counting(Counts::default())).document().map_err(Refusal::read_error)?;
    // The counting reader is dropped before the stores are made.
    let (counts, version) = {
        let mut counting = Reader::new(b, false, place, Pass::Counting(Counts::default()));
        counting.document().map_err(Refusal::read_error)?;
        (counting.kept.counts(), counting.version)
    };
    let mut writing = Reader::new(b, false, place, Pass::writing(counts, place)?);
    writing.lines = stored_lines(b, version, place)?;
    let found = writing.document().map_err(Refusal::read_error)?;
    writing.into_document(found)
}

/// What detection reads of a document: its root element's name and the
/// namespace it is in, the version by which it is read, the encoding and the
/// standalone its declaration gives, how deep its elements nest, the root
/// counting one, and how many there are, with every reference to an
/// internal entity replaced, and the entities TREX does not read, whose
/// references are kept as written, in the order first referenced, each with
/// why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub root: String,
    pub namespace: Option<String>,
    pub version: Version,
    pub encoding: Option<String>,
    pub standalone: Option<bool>,
    pub depth: u64,
    pub elements: u128,
    pub unread: Vec<(String, Unread)>,
}

impl Summary {
    /// What the reading notes, as [`Document::notes`] gives it.
    #[must_use]
    pub fn notes(&self) -> Vec<String> {
        unread_notes(&self.unread)
    }
}

/// Reads the document `b` as [`parse`]'s first reading does, which checks
/// every internal entity's text where it is referenced: each entity's
/// replacement text is read at its first reference in content or in an
/// attribute value, and at every other reference what it adds is counted,
/// so an entity whose text replaced would fill any memory sums in the time
/// its declarations take to read. A namespace declaration's value is read
/// whole, references replaced. No node is kept. Its depth and elements are
/// the document's with every reference to an internal entity replaced,
/// where [`parse`]'s document keeps each reference as written.
///
/// # Errors
///
/// What [`parse`] refuses, with the same byte.
pub fn summarize(b: &[u8]) -> Result<Summary, ReadError> {
    summarized(b)?
}

/// [`summarize`]'s reading, with what the bytes refuse kept separate from a
/// failure of the spill store: the inner error says the bytes are not an XML
/// document, and the outer one that the reading could not be made, which
/// says nothing about the bytes.
///
/// # Errors
///
/// A setting the spill store does not take, a count it did not meet, or what
/// the system refused it, as [`parse`] says each.
pub(crate) fn summarized(b: &[u8]) -> Result<Result<Summary, ReadError>, ReadError> {
    if let Err(e) = crate::utf8_simd::from_utf8(b) {
        return Ok(Err(refusal(e.valid_up_to(), "bytes that are not UTF-8").read_error()));
    }
    let mut reader = Reader::new(b, true, &Placement::Measured, Pass::Counting(Counts::default()));
    let found = match reader.document() {
        Ok(found) => found,
        Err(refused) => return refused.kept_separate().map(Err),
    };
    let (root, namespace) = reader.root;
    Ok(Ok(Summary {
        root,
        namespace,
        version: reader.version,
        encoding: found.encoding,
        standalone: reader.standalone_declared.then_some(reader.standalone),
        depth: reader.depth,
        elements: reader.elements,
        unread: reader.unread,
    }))
}

/// The character at `at` of valid UTF-8 `b`, and its length; none at the
/// end of `b`, and none where the bytes at `at` are not one whole character
/// of UTF-8: a byte that only continues a character, a form longer than the
/// shortest, a surrogate, a value past U+10FFFF, or too few bytes.
#[inline]
fn raw_char(b: &[u8], at: usize) -> Option<(char, usize)> {
    let first = *b.get(at)?;
    if first < 0x80 {
        return Some((char::from(first), 1));
    }
    let next = |k: usize| b.get(at + k).copied().filter(|&byte| byte & 0xC0 == 0x80).map(|byte| u32::from(byte & 0x3F));
    let (value, len, shortest) = match first {
        0xC2..=0xDF => ((u32::from(first & 0x1F) << 6) | next(1)?, 2, 0x80),
        0xE0..=0xEF => ((u32::from(first & 0x0F) << 12) | (next(1)? << 6) | next(2)?, 3, 0x800),
        0xF0..=0xF4 => ((u32::from(first & 0x07) << 18) | (next(1)? << 12) | (next(2)? << 6) | next(3)?, 4, 0x1_0000),
        _ => return None,
    };
    if value < shortest {
        return None;
    }
    char::from_u32(value).map(|c| (c, len))
}

/// Whether `b` is a tab, a line feed, a carriage return or a printable ASCII
/// byte below DEL: a byte both XML versions admit as it is, which is a
/// character on its own.
#[inline]
fn is_plain_ascii(b: u8) -> bool {
    matches!(b, b'\t' | b'\n' | b'\r' | 0x20..=0x7E)
}

/// A one in each byte of a word of eight bytes.
const ONES: u64 = 0x0101_0101_0101_0101;

/// The high bit of each byte of a word of eight bytes.
const HIGHS: u64 = 0x8080_8080_8080_8080;

/// The bytes among the eight in `word` that are `byte`, each marked by its
/// high bit, so the mark is not zero exactly where some byte is `byte`. A
/// byte after one that is `byte` may be marked as well, so a word with a
/// mark is read again byte by byte.
#[inline]
fn bytes_of(word: u64, byte: u8) -> u64 {
    let unlike = word ^ (ONES * u64::from(byte));
    unlike.wrapping_sub(ONES) & !unlike & HIGHS
}

/// The offset of the first byte of `b` from `from` on that is not plain
/// ASCII, as [`is_plain_ascii`] says, or `b.len()` where every byte from
/// `from` on is. Eight bytes are read as one word where eight remain: a word
/// with no byte of the high bit set, none below the space and none of DEL is
/// plain through, and any other word is read byte by byte.
fn past_plain_ascii(b: &[u8], from: usize) -> usize {
    let mut at = from;
    while let Some(chunk) = b[at..].first_chunk::<8>() {
        let word = u64::from_le_bytes(*chunk);
        let below_space = word.wrapping_sub(ONES * 0x20) & !word;
        if ((word | below_space) & HIGHS) | bytes_of(word, 0x7F) != 0
            && let Some(k) = chunk.iter().position(|&byte| !is_plain_ascii(byte))
        {
            return at + k;
        }
        at += 8;
    }
    while b.get(at).is_some_and(|&byte| is_plain_ascii(byte)) {
        at += 1;
    }
    at
}

/// XML 1.0 fifth edition's NameStartChar among the ASCII bytes.
#[inline]
fn is_ascii_name_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || matches!(b, b'_' | b':')
}

/// XML 1.0 fifth edition's NameChar among the ASCII bytes.
#[inline]
fn is_ascii_name_char(b: u8) -> bool {
    is_ascii_name_start(b) || b.is_ascii_digit() || matches!(b, b'-' | b'.')
}

/// The offset of the first byte of `b` from `from` on that character data
/// does not take as it is: a `<`, a `&`, a `]`, a carriage return or a byte
/// of a character past ASCII; `b.len()` where there is none. Eight bytes are
/// read as one word where eight remain, and the word that contains such a
/// byte is read byte by byte.
#[inline]
fn past_plain_content(b: &[u8], from: usize) -> usize {
    let mut at = from;
    while let Some(chunk) = b[at..].first_chunk::<8>() {
        let word = u64::from_le_bytes(*chunk);
        if (word & HIGHS) | bytes_of(word, b'<') | bytes_of(word, b'&') | bytes_of(word, b']') | bytes_of(word, b'\r') != 0 {
            break;
        }
        at += 8;
    }
    while b.get(at).is_some_and(|&byte| byte.is_ascii() && !matches!(byte, b'<' | b'&' | b']' | b'\r')) {
        at += 1;
    }
    at
}

/// The offset of the first byte of `b` from `from` on that an attribute
/// value's literal does not take as it is: its `quote`, a `<`, a `&`, a
/// carriage return or a byte of a character past ASCII; `b.len()` where
/// there is none. Eight bytes are read as one word where eight remain, and
/// the word that contains such a byte is read byte by byte.
#[inline]
fn past_plain_literal(b: &[u8], from: usize, quote: u8) -> usize {
    let mut at = from;
    while let Some(chunk) = b[at..].first_chunk::<8>() {
        let word = u64::from_le_bytes(*chunk);
        if (word & HIGHS) | bytes_of(word, quote) | bytes_of(word, b'<') | bytes_of(word, b'&') | bytes_of(word, b'\r') != 0 {
            break;
        }
        at += 8;
    }
    while b.get(at).is_some_and(|&byte| byte.is_ascii() && byte != quote && !matches!(byte, b'<' | b'&' | b'\r')) {
        at += 1;
    }
    at
}

impl<'a> Reader<'a> {
    /// A reader of the document `b`. It sums entity references when
    /// `summing` is set and keeps them as written otherwise. `kept` is the
    /// pass it runs, which counts or writes its nodes, their values' runs and
    /// its table. Its open elements and their namespace bindings go where
    /// `place` says once the memory available has no room for them.
    fn new(b: &'a [u8], summing: bool, place: &Placement, kept: Pass) -> Self {
        Reader {
            doc: b,
            version: Version::Xml10,
            kept,
            namespaces: HashMap::new(),
            kept_namespaces: [(NO_BINDING, Text::default()); KEPT_NAMESPACES],
            entities: HashMap::new(),
            parameters: HashMap::new(),
            attlists: HashMap::new(),
            unread_parameter: false,
            external_subset: false,
            parameter_reference: false,
            unread: Vec::new(),
            standalone: false,
            standalone_declared: false,
            open: Opened::default(),
            bindings: Stack::new(place),
            binding_texts: Stack::new(place),
            heads: Vec::new(),
            bound_count: 1,
            place: place.clone(),
            summing,
            kept_entities: Vec::new(),
            kept_set: HashSet::new(),
            replaced: HashMap::new(),
            measures: HashMap::new(),
            measuring: Vec::new(),
            value_measuring: Vec::new(),
            elements: 0,
            root: (String::new(), None),
            declared: 0,
            replaced_at: HashMap::new(),
            depth: 0,
            lines: Store::default(),
            line: std::cell::Cell::new(0),
            in_table: HashMap::new(),
            names: NameStack::new(place, BLOCK),
        }
    }
}

/// The character at `at` of `b` and how many bytes it took. Where `fold`,
/// the bytes are the document's own, and each line end is read as one line
/// feed: CR LF and CR, and under XML 1.1 CR NEL, NEL and LS. An entity's
/// replacement text keeps its characters as they are. Its literal's line
/// ends were read where the literal was, and a character reference in it
/// made the rest.
#[inline]
fn read_char(b: &[u8], at: usize, fold: bool, version: Version) -> Option<(char, usize)> {
    let (c, len) = raw_char(b, at)?;
    if !fold {
        return Some((c, len));
    }
    let xml11 = version == Version::Xml11;
    match c {
        '\r' => match raw_char(b, at + 1) {
            Some(('\n', 1)) => Some(('\n', 2)),
            Some(('\u{85}', 2)) if xml11 => Some(('\n', 3)),
            _ => Some(('\n', 1)),
        },
        '\u{85}' | '\u{2028}' if xml11 => Some(('\n', len)),
        other => Some((other, len)),
    }
}

impl Reader<'_> {
    /// The character at `at` of `src` as [`read_char`] reads it, with the
    /// line ends folded where `src` is the document's own bytes.
    #[inline]
    fn char_at(&self, src: &Source, at: usize) -> Option<(char, usize)> {
        read_char(src.b, at, src.on.is_none(), self.version)
    }

    /// Where `text` starts in the table, which keeps each text once by its
    /// `key`: an entity's name, or a default's key.
    fn tabled(&mut self, key: &str, text: &str) -> usize {
        if let Some(&at) = self.in_table.get(key) {
            return at;
        }
        let at = self.kept.table(text.as_bytes());
        self.in_table.insert(key.to_string(), at);
        at
    }

    /// A node of `kind` over `start..end`, in `parent` at `depth`, with no
    /// name, value or namespace yet, its runs starting after every run kept
    /// so far.
    fn record(&self, kind: Kind, start: usize, end: usize, parent: Option<usize>, depth: u64) -> NodeRecord {
        let mut node = NodeRecord::new(kind, start, end, parent, depth, self.line_at(start));
        node.runs = self.kept.counts().runs;
        node
    }

    /// The line, from 1, containing byte `at`, as [`line_of`] gives it by the
    /// document's line starts. A node starts on or after the line of the
    /// node made before it, but for a default the DTD gives an attribute,
    /// which takes its element's start: so the starts are passed over
    /// forward from that line, and where `at` is before it, searched.
    fn line_at(&self, at: usize) -> u64 {
        let starts: &[u64] = &self.lines;
        if starts.is_empty() {
            return 0;
        }
        let mut line = self.line.get();
        if line == 0 || starts[line - 1] > at as u64 {
            line = line_of(starts, at) as usize;
        } else {
            while starts.get(line).is_some_and(|&start| start <= at as u64) {
                line += 1;
            }
        }
        self.line.set(line);
        line as u64
    }

    /// `node` given `value` as its value: where its runs start and how many
    /// there are, its length, and whether it is blank or collapsed.
    fn keep_value(node: &mut NodeRecord, value: Value) {
        node.runs = value.first;
        node.run_count = value.count;
        node.len = value.len;
        node.blank = value.blank;
        node.collapsed = value.collapsed;
    }

    /// Reads `c` into `built`, by `rule` from the `len` bytes at `at` of
    /// `src`, and sends what the value's text gains to its sink.
    ///
    /// # Errors
    ///
    /// The namespace bindings' texts could not go to a spill file.
    fn value_read(&mut self, built: &mut Built, c: char, len: usize, src: &Source, at: usize, rule: Rule) -> Result<(), SpillError> {
        let gained = built.read(c, len, src, at, rule, &mut self.kept);
        self.sink(&mut built.sink, gained)
    }

    /// Reads `c`, which a reference made over `span`, into `built`, and
    /// sends what the value's text gains to its sink.
    ///
    /// # Errors
    ///
    /// The namespace bindings' texts could not go to a spill file.
    fn value_made(&mut self, built: &mut Built, c: char, span: (usize, usize)) -> Result<(), SpillError> {
        let gained = built.made(c, span, &mut self.kept);
        self.sink(&mut built.sink, gained)
    }

    /// Sends `gained`, the characters a value's text gains, to `sink`.
    ///
    /// # Errors
    ///
    /// The namespace bindings' texts could not go to a spill file.
    fn sink(&mut self, sink: &mut Sink, gained: [Option<char>; 2]) -> Result<(), SpillError> {
        for c in gained.into_iter().flatten() {
            match sink {
                Sink::Counted => {}
                Sink::Text(text) => text.push(c),
                Sink::Binding(uri) => {
                    let mut utf8 = [0u8; 4];
                    for &b in c.encode_utf8(&mut utf8).as_bytes() {
                        uri.add(b);
                        self.binding_texts.push(b)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Where the namespace name `uri` is kept in the table, each name copied
    /// there once; no text where there is no name.
    fn namespace_text(&mut self, uri: Option<&str>) -> Text {
        let Some(uri) = uri else { return Text::default() };
        if let Some(&text) = self.namespaces.get(uri) {
            return text;
        }
        let at = self.kept.table(uri.as_bytes());
        let text = Text { start: at as u64, len: uri.len() as u64, from: Text::TABLE };
        self.namespaces.insert(uri.to_string(), text);
        text
    }

    /// The text run, ended as a text node in `parent` at `depth`, even where
    /// it is whitespace alone.
    fn flush(&mut self, run: &mut Option<Run>, parent: Option<usize>, depth: u64) {
        let Some(r) = run.take() else { return };
        let (value, _) = r.built.finish(&mut self.kept);
        let mut node = self.record(Kind::Text, r.start, r.end, parent, depth);
        node.value_start = r.start;
        node.value_end = r.end;
        Self::keep_value(&mut node, value);
        self.kept.node(node);
    }

    fn at_str(src: &Source, at: usize, s: &str) -> bool {
        src.b.get(at..).is_some_and(|rest| rest.starts_with(s.as_bytes()))
    }

    fn expect(src: &Source, at: usize, s: &str, what: &str) -> Result<usize, Refusal> {
        if Self::at_str(src, at, s) { Ok(at + s.len()) } else { Err(refusal(at, &format!("{what} expected"))) }
    }

    /// The offset past the whitespace at `at`. The ASCII whitespace bytes
    /// are passed over as bytes, a line end of two or three bytes among them
    /// byte by byte, which ends where the folded reading of it ends; any
    /// other character is read whole, so NEL and LS count under XML 1.1.
    fn space(&self, src: &Source, mut at: usize) -> usize {
        loop {
            while matches!(src.b.get(at), Some(b' ' | b'\t' | b'\n' | b'\r')) {
                at += 1;
            }
            match self.char_at(src, at) {
                Some((c, len)) if is_space(c) => at += len,
                _ => return at,
            }
        }
    }

    /// Whitespace at `at`, which the grammar requires there.
    fn required_space(&self, src: &Source, at: usize, what: &str) -> Result<usize, Refusal> {
        let past = self.space(src, at);
        if past == at { Err(refusal(at, &format!("whitespace expected {what}"))) } else { Ok(past) }
    }

    /// The name at `at`, and the offset past it.
    fn name(src: &Source, at: usize, what: &str) -> Result<(Name, usize), Refusal> {
        let end = Self::name_end(src, at, what)?;
        let (start, end_place) = src.place(at, end);
        Ok((Name { start, end: end_place, text: spelled(src, at, end).to_owned() }, end))
    }

    /// The offset past the name at `at`. The ASCII bytes of the name are
    /// passed over as bytes; any other character is read whole and tested
    /// as a name character.
    fn name_end(src: &Source, at: usize, what: &str) -> Result<usize, Refusal> {
        let mut end = at;
        loop {
            while let Some(&b) = src.b.get(end) {
                let fits = if end == at { is_ascii_name_start(b) } else { is_ascii_name_char(b) };
                if !fits {
                    break;
                }
                end += 1;
            }
            let Some((c, len)) = raw_char(src.b, end).filter(|(c, _)| !c.is_ascii()) else { break };
            let fits = if end == at { name_start(c) } else { name_char(c) };
            if !fits {
                break;
            }
            end += len;
        }
        if end == at { Err(refusal(at, &format!("{what} expected"))) } else { Ok(end) }
    }

    fn nmtoken(src: &Source, at: usize) -> Result<usize, Refusal> {
        let mut end = at;
        while let Some((c, len)) = raw_char(src.b, end) {
            if !name_char(c) {
                break;
            }
            end += len;
        }
        if end == at { Err(refusal(at, "a name token expected")) } else { Ok(end) }
    }

    /// Every character of the document from `from` is one XML admits, and
    /// under XML 1.1 no restricted one appears but as a reference. The
    /// plain ASCII bytes, which both versions admit as they are, are passed
    /// over eight at a time; every other character is read whole.
    fn check_characters(&self, from: usize) -> Result<(), Refusal> {
        let mut at = from;
        loop {
            at = past_plain_ascii(self.doc, at);
            let Some((c, len)) = raw_char(self.doc, at) else { return Ok(()) };
            if !is_char(c, self.version) {
                return Err(refusal(at, &format!("U+{:04X}, a character XML does not admit,", c as u32)));
            }
            if self.version == Version::Xml11 && is_restricted(c) {
                return Err(refusal(at, &format!("U+{:04X}, which XML 1.1 admits only as a reference,", c as u32)));
            }
            at += len;
        }
    }

    fn document(&mut self) -> Result<Found, Refusal> {
        let doc = Source { b: self.doc, on: None, table: None };
        let mut at = if self.doc.starts_with(b"\xEF\xBB\xBF") { 3 } else { 0 };
        let mut encoding = None;
        let mut declaration = None;
        if Self::at_str(&doc, at, "<?xml") && matches!(self.doc.get(at + 5), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            let (end, version, declared) = self.xml_declaration(&doc, at)?;
            self.version = version;
            encoding = declared;
            declaration = Some((at, end));
            at = end;
        }
        self.check_characters(at)?;
        at = self.misc(&doc, at)?;
        let mut doctype = None;
        if Self::at_str(&doc, at, "<!DOCTYPE") {
            let end = self.doctype(&doc, at)?;
            doctype = Some((at, end));
            at = self.misc(&doc, end)?;
        }
        if !Self::at_str(&doc, at, "<") || matches!(doc.b.get(at + 1), Some(b'!' | b'?' | b'/')) {
            return Err(refusal(at, "the root element expected"));
        }
        let root = self.kept.counts().nodes;
        let mut no_text: Option<Run> = None;
        at = self.element(&doc, at, None, 0, &mut no_text)?;
        at = self.misc(&doc, at)?;
        if at != self.doc.len() {
            return Err(refusal(at, "bytes after the root element"));
        }
        Ok(Found { root, encoding, declaration, doctype })
    }

    /// The document the writing pass read: what it found, and the stores it
    /// wrote.
    ///
    /// # Errors
    ///
    /// The writing pass made more or fewer records of a structure than the
    /// counting pass counted.
    fn into_document(mut self, found: Found) -> Result<Document, ReadError> {
        let names = std::mem::take(&mut self.kept_entities);
        let kept = names.into_iter().map(|name| {
            let length = self.replaced_length(&name);
            (name, Replaced::of(length))
        });
        let kept = kept.collect();
        let Pass::Writing(writers) = self.kept else {
            unreachable!("a document is made by the writing pass");
        };
        let Writers { nodes, runs, table } = *writers;
        Ok(Document {
            records: nodes.finish()?,
            runs: runs.finish()?,
            root: found.root,
            version: self.version,
            encoding: found.encoding,
            standalone: self.standalone_declared.then_some(self.standalone),
            declaration: found.declaration,
            doctype: found.doctype,
            depth: self.depth,
            unread: self.unread,
            kept,
            table: table.finish()?,
        })
    }

    /// Comments, processing instructions and whitespace from `at`.
    fn misc(&mut self, src: &Source, mut at: usize) -> Result<usize, Refusal> {
        loop {
            at = self.space(src, at);
            if Self::at_str(src, at, "<!--") {
                at = self.comment(src, at, None, 0, true)?;
            } else if Self::at_str(src, at, "<?") {
                at = self.instruction(src, at, None, 0, true)?;
            } else {
                return Ok(at);
            }
        }
    }

    /// A quoted literal at `at`: where its inside starts and ends, and the
    /// offset past it.
    fn quoted(src: &Source, at: usize, what: &str) -> Result<(usize, usize, usize), Refusal> {
        let quote = match src.b.get(at) {
            Some(&q @ (b'"' | b'\'')) => q,
            _ => return Err(refusal(at, &format!("{what} expected"))),
        };
        match src.b[at + 1..].iter().position(|&c| c == quote) {
            Some(p) => Ok((at + 1, at + 1 + p, at + 2 + p)),
            None => Err(refusal(at, &format!("{what} still open at the input's end, opened"))),
        }
    }

    /// `Eq`: an equals sign with whitespace around it allowed.
    fn equals(&self, src: &Source, at: usize) -> Result<usize, Refusal> {
        let at = self.space(src, at);
        let at = Self::expect(src, at, "=", "an equals sign")?;
        Ok(self.space(src, at))
    }

    /// The XML declaration at `at`: the offset past it, the version and the
    /// encoding it names.
    fn xml_declaration(&mut self, src: &Source, at: usize) -> Result<(usize, Version, Option<String>), Refusal> {
        let close = match src.b[at..].windows(2).position(|w| w == b"?>") {
            Some(p) => at + p,
            None => return Err(refusal(at, "an XML declaration still open at the input's end, opened")),
        };
        if let Some(p) = src.b[at..close].windows(2).position(|w| w == "\u{85}".as_bytes()) {
            return Err(refusal(at + p, "a NEL inside the XML declaration"));
        }
        if let Some(p) = src.b[at..close].windows(3).position(|w| w == "\u{2028}".as_bytes()) {
            return Err(refusal(at + p, "an LS inside the XML declaration"));
        }
        let mut at = self.required_space(src, at + 5, "after <?xml")?;
        at = Self::expect(src, at, "version", "the version")?;
        at = self.equals(src, at)?;
        let (vs, ve, past) = Self::quoted(src, at, "the version number")?;
        let number = &src.b[vs..ve];
        let version = match number {
            b"1.1" => Version::Xml11,
            n if n.len() > 2 && n.starts_with(b"1.") && n[2..].iter().all(u8::is_ascii_digit) => Version::Xml10,
            _ => return Err(refusal(vs, "a version number XML does not define")),
        };
        at = past;
        let mut encoding = None;
        let mut gap = self.space(src, at);
        if gap > at && Self::at_str(src, gap, "encoding") {
            let eq = self.equals(src, gap + 8)?;
            let (es, ee, past) = Self::quoted(src, eq, "the encoding name")?;
            let name = &src.b[es..ee];
            let well = name.first().is_some_and(u8::is_ascii_alphabetic) && name.iter().all(|&c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'));
            if !well {
                return Err(refusal(es, "an encoding name XML does not admit"));
            }
            let label = String::from_utf8_lossy(name).into_owned();
            match crate::encoding::legacy::claim(&label) {
                Some(claim) if claim.declared.decoder != crate::encoding::legacy::Decoder::Replacement => {}
                Some(_) | None => return Err(refusal(es, &format!("the encoding {label:?}, which TREX does not decode"))),
            }
            encoding = Some(label);
            at = past;
            gap = self.space(src, at);
        }
        if gap > at && Self::at_str(src, gap, "standalone") {
            let eq = self.equals(src, gap + 10)?;
            let (ss, se, past) = Self::quoted(src, eq, "the standalone value")?;
            self.standalone = match &src.b[ss..se] {
                b"yes" => true,
                b"no" => false,
                _ => return Err(refusal(ss, "a standalone value other than yes or no")),
            };
            self.standalone_declared = true;
            at = past;
            gap = self.space(src, at);
        }
        let end = Self::expect(src, gap, "?>", "the end of the XML declaration")?;
        Ok((end, version, encoding))
    }

    /// The external identifier at `at`, where one is: the offset past it.
    /// `public_only` admits a PUBLIC literal with no system literal, as a
    /// notation may have.
    fn external_id(&self, src: &Source, at: usize, public_only: bool) -> Result<Option<usize>, Refusal> {
        if Self::at_str(src, at, "SYSTEM") {
            let at = self.required_space(src, at + 6, "after SYSTEM")?;
            let (.., past) = Self::quoted(src, at, "a system literal")?;
            return Ok(Some(past));
        }
        if !Self::at_str(src, at, "PUBLIC") {
            return Ok(None);
        }
        let at = self.required_space(src, at + 6, "after PUBLIC")?;
        let (ps, pe, past) = Self::quoted(src, at, "a public identifier")?;
        if let Some(p) = src.b[ps..pe].iter().position(|&c| !(c.is_ascii_alphanumeric() || b" \r\n-'()+,./:=?;!*#@$_%".contains(&c))) {
            return Err(refusal(ps + p, "a character a public identifier does not admit"));
        }
        let gap = self.space(src, past);
        if matches!(src.b.get(gap), Some(b'"' | b'\'')) && gap > past {
            let (.., past) = Self::quoted(src, gap, "a system literal")?;
            return Ok(Some(past));
        }
        if public_only { Ok(Some(past)) } else { Err(refusal(gap, "a system literal expected")) }
    }

    fn doctype(&mut self, src: &Source, at: usize) -> Result<usize, Refusal> {
        let mut at = self.required_space(src, at + 9, "after <!DOCTYPE")?;
        let (name, past) = Self::name(src, at, "the document type's name")?;
        if !is_qname(&name.text) {
            return Err(refusal(at, "a document type name Namespaces in XML does not admit"));
        }
        at = past;
        let gap = self.space(src, at);
        if gap > at {
            // The external subset is read after the internal one, so every
            // declaration of the internal subset applies whether or not the
            // external one is read.
            match self.external_id(src, gap, false)? {
                Some(past) => {
                    self.external_subset = true;
                    at = past;
                }
                None => at = gap,
            }
        }
        at = self.space(src, at);
        if Self::at_str(src, at, "[") {
            at = self.subset(src, at + 1)?;
            at = Self::expect(src, at, "]", "the end of the internal subset")?;
            at = self.space(src, at);
        }
        Self::expect(src, at, ">", "the end of the document type declaration")
    }

    /// The internal subset's markup declarations from `at` to its `]`; the
    /// offset of the `]`. A parameter entity's replacement text is read
    /// where its reference is, from a stack of the texts being read, so no
    /// chain of references grows the call stack, and a refusal inside one
    /// is placed at the reference that brought it.
    fn subset(&mut self, doc: &Source, at: usize) -> Result<usize, Refusal> {
        let mut texts: Vec<OpenText> = vec![OpenText { text: None, on: doc.on, table: None, at }];
        loop {
            let top = texts.len() - 1;
            let shared = texts[top].text.clone();
            let src = Source { b: shared.as_deref().map_or(doc.b, str::as_bytes), on: texts[top].on, table: None };
            let placed = |r: Refusal| match src.on {
                Some(span) => r.on(span),
                None => r,
            };
            let at = self.space(&src, texts[top].at);
            if at >= src.b.len() {
                if top == 0 {
                    return Err(refusal(at, "an internal subset still open at the input's end"));
                }
                texts.pop();
                if let Some(open) = self.open.pop() {
                    self.replaced_at.insert(open, self.declared);
                }
                continue;
            }
            if top == 0 && Self::at_str(&src, at, "]") {
                return Ok(at);
            }
            let next = if Self::at_str(&src, at, "%") {
                let (name, past) = Self::name(&src, at + 1, "a parameter entity's name").map_err(placed)?;
                let end = Self::expect(&src, past, ";", "a semicolon after a parameter entity reference").map_err(placed)?;
                if !self.parameter_reference {
                    self.parameter_reference = true;
                    self.declared += 1;
                }
                match self.parameters.get(&name.text).cloned() {
                    Some(Entity::Internal(text)) => {
                        let open = format!("%{}", name.text);
                        if self.open.contains(&open) {
                            return Err(placed(refusal(at, &format!("the parameter entity %{}; inside its own replacement text", name.text))));
                        }
                        // A text read to its end with nothing declared or
                        // set since declares nothing new.
                        if self.replaced_at.get(&open) == Some(&self.declared) {
                            end
                        } else {
                            self.open.push(open);
                            texts[top].at = end;
                            texts.push(OpenText { text: Some(text), on: Some(src.place(at, end)), table: None, at: 0 });
                            continue;
                        }
                    }
                    Some(Entity::External | Entity::Unparsed) | None => {
                        if !self.standalone && !self.unread_parameter {
                            self.unread_parameter = true;
                            self.declared += 1;
                        }
                        end
                    }
                }
            } else if Self::at_str(&src, at, "<!--") {
                self.comment(&src, at, None, 0, false).map_err(placed)?
            } else if Self::at_str(&src, at, "<?") {
                self.instruction(&src, at, None, 0, false).map_err(placed)?
            } else if Self::at_str(&src, at, "<!ENTITY") {
                self.entity_declaration(&src, at).map_err(placed)?
            } else if Self::at_str(&src, at, "<!ATTLIST") {
                self.attlist_declaration(&src, at).map_err(placed)?
            } else if Self::at_str(&src, at, "<!ELEMENT") {
                self.element_declaration(&src, at).map_err(placed)?
            } else if Self::at_str(&src, at, "<!NOTATION") {
                self.notation_declaration(&src, at).map_err(placed)?
            } else {
                return Err(placed(refusal(at, "a markup declaration expected")));
            };
            texts[top].at = next;
        }
    }

    /// Where a declaration's markup reaches a `%`, which the internal
    /// subset admits only between declarations.
    fn no_parameter_reference(src: &Source, at: usize) -> Result<(), Refusal> {
        if Self::at_str(src, at, "%") { Err(refusal(at, "a parameter entity reference inside a markup declaration of the internal subset")) } else { Ok(()) }
    }

    fn entity_declaration(&mut self, src: &Source, at: usize) -> Result<usize, Refusal> {
        let mut at = self.required_space(src, at + 8, "after <!ENTITY")?;
        let parameter = Self::at_str(src, at, "%");
        if parameter {
            at = self.required_space(src, at + 1, "after the % of a parameter entity declaration")?;
        }
        Self::no_parameter_reference(src, at)?;
        let (name, past) = Self::name(src, at, "the entity's name")?;
        if name.text.contains(':') {
            return Err(refusal(at, "an entity name with a colon, which Namespaces in XML does not admit"));
        }
        at = self.required_space(src, past, "after the entity's name")?;
        Self::no_parameter_reference(src, at)?;
        let entity = if matches!(src.b.get(at), Some(b'"' | b'\'')) {
            let (text, past) = self.entity_value(src, at)?;
            at = past;
            Entity::Internal(text.into())
        } else {
            let Some(past) = self.external_id(src, at, false)? else {
                return Err(refusal(at, "an entity value or an external identifier expected"));
            };
            at = past;
            let gap = self.space(src, at);
            if gap > at && Self::at_str(src, gap, "NDATA") {
                if parameter {
                    return Err(refusal(gap, "NDATA on a parameter entity"));
                }
                let n = self.required_space(src, gap + 5, "after NDATA")?;
                let (.., past) = Self::name(src, n, "a notation name")?;
                at = past;
                Entity::Unparsed
            } else {
                Entity::External
            }
        };
        at = self.space(src, at);
        let end = Self::expect(src, at, ">", "the end of the entity declaration")?;
        if !self.unread_parameter || self.standalone {
            let table = if parameter { &mut self.parameters } else { &mut self.entities };
            if let Entry::Vacant(slot) = table.entry(name.text) {
                slot.insert(entity);
                self.declared += 1;
            }
        }
        Ok(end)
    }

    /// An entity value's literal at `at`: its replacement text, character
    /// references replaced and general entity references kept, and the
    /// offset past it.
    fn entity_value(&self, src: &Source, at: usize) -> Result<(String, usize), Refusal> {
        let quote = src.b[at];
        let mut text = String::new();
        let mut k = at + 1;
        loop {
            let Some((c, len)) = self.char_at(src, k) else {
                return Err(refusal(at, "an entity value still open at the input's end, opened"));
            };
            if c as u32 == u32::from(quote) {
                return Ok((text, k + len));
            }
            match c {
                '%' => return Err(refusal(k, "a parameter entity reference inside an entity value of the internal subset")),
                '&' if Self::at_str(src, k, "&#") => {
                    let (c, past) = self.char_reference(src, k)?;
                    text.push(c);
                    k = past;
                }
                '&' => {
                    let (name, past) = Self::name(src, k + 1, "an entity's name after &")?;
                    let end = Self::expect(src, past, ";", "a semicolon after an entity reference")?;
                    text.push('&');
                    text.push_str(&name.text);
                    text.push(';');
                    k = end;
                }
                other => {
                    text.push(other);
                    k += len;
                }
            }
        }
    }

    /// The character reference at `at`: the character, and the offset past it.
    fn char_reference(&self, src: &Source, at: usize) -> Result<(char, usize), Refusal> {
        let (digits_at, radix) = if Self::at_str(src, at, "&#x") { (at + 3, 16) } else { (at + 2, 10) };
        let digits = src.b[digits_at..].iter().take_while(|c| if radix == 16 { c.is_ascii_hexdigit() } else { c.is_ascii_digit() }).count();
        let end = Self::expect(src, digits_at + digits, ";", "a semicolon after a character reference")?;
        if digits == 0 {
            return Err(refusal(at, "a character reference with no digits"));
        }
        let text = String::from_utf8_lossy(&src.b[digits_at..digits_at + digits]).into_owned();
        let value = match u32::from_str_radix(&text, radix) {
            Ok(value) => value,
            Err(e) => return Err(refusal(at, &format!("a character reference past every character ({e})"))),
        };
        match char::from_u32(value) {
            Some(c) if is_char(c, self.version) => Ok((c, end)),
            _ => Err(refusal(at, &format!("a reference to U+{value:04X}, a character XML does not admit"))),
        }
    }

    fn attlist_declaration(&mut self, src: &Source, at: usize) -> Result<usize, Refusal> {
        let mut at = self.required_space(src, at + 9, "after <!ATTLIST")?;
        Self::no_parameter_reference(src, at)?;
        let (element, past) = Self::name(src, at, "the element type's name")?;
        at = past;
        loop {
            let gap = self.space(src, at);
            if Self::at_str(src, gap, ">") {
                return Ok(gap + 1);
            }
            if gap == at {
                return Err(refusal(at, "whitespace expected before an attribute definition"));
            }
            Self::no_parameter_reference(src, gap)?;
            let (name, past) = Self::name(src, gap, "an attribute's name")?;
            at = self.required_space(src, past, "after the attribute's name")?;
            Self::no_parameter_reference(src, at)?;
            let mut cdata = false;
            if Self::at_str(src, at, "CDATA") {
                cdata = true;
                at += 5;
            } else if let Some(word) = ["IDREFS", "IDREF", "ID", "ENTITIES", "ENTITY", "NMTOKENS", "NMTOKEN"].iter().find(|w| Self::at_str(src, at, w)) {
                at += word.len();
            } else if Self::at_str(src, at, "NOTATION") {
                at = self.required_space(src, at + 8, "after NOTATION")?;
                at = self.enumeration(src, at, true)?;
            } else if Self::at_str(src, at, "(") {
                at = self.enumeration(src, at, false)?;
            } else {
                return Err(refusal(at, "an attribute type expected"));
            }
            at = self.required_space(src, at, "after the attribute type")?;
            Self::no_parameter_reference(src, at)?;
            let mut default = None;
            if Self::at_str(src, at, "#REQUIRED") {
                at += 9;
            } else if Self::at_str(src, at, "#IMPLIED") {
                at += 8;
            } else {
                if Self::at_str(src, at, "#FIXED") {
                    at = self.required_space(src, at + 6, "after #FIXED")?;
                }
                let refs = self.refs_for(&name.text);
                if refs == Refs::Replaced {
                    self.namespace_room(src, at)?;
                }
                let (built, past) = self.attribute_value(src, at, refs, Built::new(!cdata, false, Sink::Text(String::new())))?;
                if let Sink::Text(text) = built.sink {
                    default = Some(text);
                }
                at = past;
            }
            if (!self.unread_parameter || self.standalone)
                && let Entry::Vacant(slot) = self.attlists.entry(element.text.clone()).or_default().entry(name.text)
            {
                slot.insert(AttDef { cdata, default });
                self.declared += 1;
            }
        }
    }

    /// An enumeration at `at`, of names after NOTATION, else of name
    /// tokens: the offset past its closing parenthesis.
    fn enumeration(&self, src: &Source, at: usize, names: bool) -> Result<usize, Refusal> {
        let mut at = Self::expect(src, at, "(", "an opening parenthesis")?;
        loop {
            at = self.space(src, at);
            at = if names { Self::name(src, at, "a notation name")?.1 } else { Self::nmtoken(src, at)? };
            at = self.space(src, at);
            if Self::at_str(src, at, ")") {
                return Ok(at + 1);
            }
            at = Self::expect(src, at, "|", "a bar or a closing parenthesis")?;
        }
    }

    fn element_declaration(&mut self, src: &Source, at: usize) -> Result<usize, Refusal> {
        let mut at = self.required_space(src, at + 9, "after <!ELEMENT")?;
        Self::no_parameter_reference(src, at)?;
        let (name, past) = Self::name(src, at, "the element type's name")?;
        if !is_qname(&name.text) {
            return Err(refusal(at, "an element type name Namespaces in XML does not admit"));
        }
        at = self.required_space(src, past, "after the element type's name")?;
        Self::no_parameter_reference(src, at)?;
        if Self::at_str(src, at, "EMPTY") {
            at += 5;
        } else if Self::at_str(src, at, "ANY") {
            at += 3;
        } else if Self::at_str(src, at, "(") {
            let inner = self.space(src, at + 1);
            at = if Self::at_str(src, inner, "#PCDATA") { self.mixed(src, inner + 7)? } else { self.particle(src, at)? };
        } else {
            return Err(refusal(at, "a content specification expected"));
        }
        at = self.space(src, at);
        Self::expect(src, at, ">", "the end of the element declaration")
    }

    /// The rest of a mixed content model after `#PCDATA`.
    fn mixed(&self, src: &Source, mut at: usize) -> Result<usize, Refusal> {
        let mut names = false;
        loop {
            at = self.space(src, at);
            if Self::at_str(src, at, ")*") {
                return Ok(at + 2);
            }
            if Self::at_str(src, at, ")") {
                return if names { Err(refusal(at, "a mixed content model with names and no *")) } else { Ok(at + 1) };
            }
            at = Self::expect(src, at, "|", "a bar or a closing parenthesis")?;
            at = self.space(src, at);
            at = Self::name(src, at, "an element type's name")?.1;
            names = true;
        }
    }

    /// A content particle at `at`: a name or a group, with its quantifier.
    /// The open groups are kept on a stack, each with its separator, so
    /// groups of any depth are read in one loop.
    fn particle(&self, src: &Source, mut at: usize) -> Result<usize, Refusal> {
        let quantified = |at: usize| if matches!(src.b.get(at), Some(b'?' | b'*' | b'+')) { at + 1 } else { at };
        let mut groups: Vec<Option<u8>> = Vec::new();
        loop {
            while Self::at_str(src, at, "(") {
                groups.push(None);
                at = self.space(src, at + 1);
            }
            at = quantified(Self::name(src, at, "an element type's name or a group")?.1);
            loop {
                let Some(separator) = groups.last_mut() else { return Ok(at) };
                let k = self.space(src, at);
                match src.b.get(k) {
                    Some(b')') => {
                        groups.pop();
                        at = quantified(k + 1);
                    }
                    Some(&s @ (b'|' | b',')) => {
                        if separator.is_some_and(|held| held != s) {
                            return Err(refusal(k, "a group mixing | and ,"));
                        }
                        *separator = Some(s);
                        at = self.space(src, k + 1);
                        break;
                    }
                    _ => return Err(refusal(k, "a bar, a comma or a closing parenthesis expected")),
                }
            }
        }
    }

    fn notation_declaration(&mut self, src: &Source, at: usize) -> Result<usize, Refusal> {
        let mut at = self.required_space(src, at + 10, "after <!NOTATION")?;
        Self::no_parameter_reference(src, at)?;
        let (name, past) = Self::name(src, at, "the notation's name")?;
        if name.text.contains(':') {
            return Err(refusal(at, "a notation name with a colon, which Namespaces in XML does not admit"));
        }
        at = self.required_space(src, past, "after the notation's name")?;
        let Some(past) = self.external_id(src, at, true)? else {
            return Err(refusal(at, "SYSTEM or PUBLIC expected"));
        };
        at = self.space(src, past);
        Self::expect(src, at, ">", "the end of the notation declaration")
    }

    fn comment(&mut self, src: &Source, at: usize, parent: Option<usize>, depth: u64, keep: bool) -> Result<usize, Refusal> {
        let open = at + 4;
        let mut k = open;
        let mut built = Built::new(false, keep, Sink::Counted);
        loop {
            let Some((c, len)) = self.char_at(src, k) else {
                return Err(refusal(at, "a comment still open at the input's end, opened"));
            };
            if c == '-' && Self::at_str(src, k, "--") {
                if !Self::at_str(src, k, "-->") {
                    return Err(refusal(k, "two hyphens inside a comment"));
                }
                let end = k + 3;
                let (start, end_place) = src.place(at, end);
                let (value_start, value_end) = src.place(open, k);
                if keep {
                    let (value, _) = built.finish(&mut self.kept);
                    let mut node = self.record(Kind::Comment, start, end_place, parent, depth);
                    (node.value_start, node.value_end) = (value_start, value_end);
                    Self::keep_value(&mut node, value);
                    self.kept.node(node);
                }
                return Ok(end);
            }
            built.read(c, len, src, k, Rule::Content, &mut self.kept);
            k += len;
        }
    }

    fn instruction(&mut self, src: &Source, at: usize, parent: Option<usize>, depth: u64, keep: bool) -> Result<usize, Refusal> {
        let (target, past) = Self::name(src, at + 2, "a processing instruction's target")?;
        if target.text.eq_ignore_ascii_case("xml") {
            return Err(refusal(at, "a processing instruction named xml, which XML reserves"));
        }
        if target.text.contains(':') {
            return Err(refusal(at, "a processing instruction target with a colon, which Namespaces in XML does not admit"));
        }
        let mut k = past;
        if !Self::at_str(src, k, "?>") {
            k = self.required_space(src, k, "after the processing instruction's target")?;
        }
        let data_start = k;
        let mut built = Built::new(false, keep, Sink::Counted);
        loop {
            if Self::at_str(src, k, "?>") {
                let end = k + 2;
                let (start, end_place) = src.place(at, end);
                let (value_start, value_end) = src.place(data_start, k);
                if keep {
                    let (value, _) = built.finish(&mut self.kept);
                    let mut node = self.record(Kind::Instruction, start, end_place, parent, depth);
                    (node.value_start, node.value_end) = (value_start, value_end);
                    (node.name_start, node.name_end, node.name) = (target.start, target.end, src.text(at + 2, target.text.len()));
                    Self::keep_value(&mut node, value);
                    self.kept.node(node);
                }
                return Ok(end);
            }
            let Some((c, len)) = self.char_at(src, k) else {
                return Err(refusal(at, "a processing instruction still open at the input's end, opened"));
            };
            built.read(c, len, src, k, Rule::Content, &mut self.kept);
            k += len;
        }
    }

    /// An attribute value's literal at `at`, read into `built`, normalized:
    /// whitespace as spaces, and where `built` collapses its spaces, the
    /// spaces collapsed; its references to internal entities replaced,
    /// summed or kept as written, as `refs` says.
    fn attribute_value(&mut self, src: &Source, at: usize, refs: Refs, mut built: Built) -> Result<(Built, usize), Refusal> {
        let quote = match src.b.get(at) {
            Some(&q @ (b'"' | b'\'')) => q,
            _ => return Err(refusal(at, "an attribute value expected")),
        };
        let mut k = at + 1;
        // The replacement texts being read, innermost last, each with where
        // reading goes on in it.
        let mut texts: Vec<(Replacement, usize)> = Vec::new();
        loop {
            if let Some(top) = texts.len().checked_sub(1) {
                let ((text, span, table), j) = texts[top].clone();
                let inner = Source { b: text.as_bytes(), on: Some(span), table: Some(table) };
                match self.char_at(&inner, j) {
                    Some((c, len)) => {
                        let (next, nested) = self.attribute_char(&inner, j, c, len, &mut built, refs).map_err(|r| r.on(span))?;
                        texts[top].1 = next;
                        if let Some(replacement) = nested {
                            texts.push((replacement, 0));
                        }
                    }
                    None => {
                        texts.pop();
                        self.open.pop();
                        if refs == Refs::Summed {
                            self.measured_value();
                        }
                    }
                }
                continue;
            }
            // A stretch of plain ASCII bytes of the literal goes into the
            // value whole where the value neither collapses its spaces nor
            // sends its text anywhere.
            if !built.collapse && matches!(built.sink, Sink::Counted) {
                let stop = past_plain_literal(src.b, k, quote);
                if stop > k {
                    built.read_ascii(&src.b[k..stop], src, k, Rule::Attribute, &mut self.kept);
                    k = stop;
                    continue;
                }
            }
            let Some((c, len)) = self.char_at(src, k) else {
                return Err(refusal(at, "an attribute value still open at the input's end, opened"));
            };
            if c as u32 == u32::from(quote) && len == 1 {
                k += 1;
                break;
            }
            let (next, nested) = self.attribute_char(src, k, c, len, &mut built, refs)?;
            k = next;
            if let Some(replacement) = nested {
                texts.push((replacement, 0));
            }
        }
        Ok((built, k))
    }

    /// One character or reference of an attribute value at `k`, appended to
    /// `built`: the offset past it, and for a reference to an internal
    /// entity its replacement text, to be read next, with the reference's
    /// bytes; the entity is then among the open ones until its text ends.
    /// Where `refs` sums, a reference to an entity whose text was read in a
    /// value before notes what that reading kept as written and gives no
    /// text; where it keeps, the reference's own characters are appended and
    /// no text is given.
    fn attribute_char(&mut self, src: &Source, k: usize, c: char, len: usize, built: &mut Built, refs: Refs) -> Result<(usize, Option<Replacement>), Refusal> {
        let spilled = |why: SpillError| spill_refusal(k, &why);
        match c {
            '<' => Err(refusal(k, "a < inside an attribute value")),
            '&' if Self::at_str(src, k, "&#") => {
                let (c, past) = self.char_reference(src, k)?;
                self.value_made(built, c, src.place(k, past)).map_err(spilled)?;
                Ok((past, None))
            }
            '&' => {
                let (name, past) = Self::name(src, k + 1, "an entity's name after &")?;
                let end = Self::expect(src, past, ";", "a semicolon after an entity reference")?;
                let span = src.place(k, end);
                if let Some(&(_, c)) = PREDEFINED.iter().find(|(n, _)| *n == name.text) {
                    self.value_made(built, c, span).map_err(spilled)?;
                    return Ok((end, None));
                }
                let text = match self.entities.get(&name.text) {
                    Some(Entity::Internal(text)) => text.clone(),
                    Some(Entity::External) => return Err(refusal(k, &format!("a reference to the external entity &{};, inside an attribute value", name.text))),
                    Some(Entity::Unparsed) => return Err(refusal(k, &format!("a reference to the unparsed entity &{};", name.text))),
                    None if self.must_declare() => return Err(refusal(k, &format!("the entity &{};, which the document does not declare", name.text))),
                    None => {
                        for (c, at, len) in self.kept(src, k, end, &name.text, Unread::Undeclared) {
                            self.value_read(built, c, len, src, at, Rule::Attribute).map_err(spilled)?;
                        }
                        return Ok((end, None));
                    }
                };
                if refs == Refs::Kept {
                    self.keep_entity(&name.text);
                    for (c, at, len) in spelled_chars(src, k, end) {
                        self.value_read(built, c, len, src, at, Rule::Attribute).map_err(spilled)?;
                    }
                    return Ok((end, None));
                }
                if self.open.contains(&name.text) {
                    return Err(refusal(k, &format!("the entity &{}; inside its own replacement text", name.text)));
                }
                if refs == Refs::Summed {
                    if let Some(measure) = self.measures.get(&(name.text.clone(), Context::Attribute)).and_then(|taken| taken.first()).cloned() {
                        self.note_unread(&measure.unread);
                        return Ok((end, None));
                    }
                    self.value_measuring.push((name.text.clone(), self.unread.len()));
                }
                let table = self.tabled(&name.text, &text);
                self.open.push(name.text);
                Ok((end, Some((text, span, table))))
            }
            c if is_space(c) => {
                self.value_read(built, ' ', len, src, k, Rule::Attribute).map_err(spilled)?;
                Ok((k + len, None))
            }
            other => {
                self.value_read(built, other, len, src, k, Rule::Attribute).map_err(spilled)?;
                Ok((k + len, None))
            }
        }
    }

    /// The namespace name to which `prefix` is bound in the open elements,
    /// with the number under which it was bound. The xml prefix, where no
    /// declaration in scope binds it, has its own namespace under number 0.
    ///
    /// # Errors
    ///
    /// A binding in a spill file could not be read.
    fn bound(&self, prefix: &str) -> Result<Option<(String, u64)>, SpillError> {
        match self.binding_of(prefix)? {
            Some(binding) => {
                let namespace = self.binding_texts.range((binding.text + binding.prefix) as usize, binding.namespace as usize)?;
                Ok(Some((String::from_utf8_lossy(&namespace).into_owned(), binding.number)))
            }
            None => Ok((prefix == "xml").then(|| (XML_NAMESPACE.to_string(), 0))),
        }
    }

    /// The innermost binding of `prefix` in the open elements. A binding
    /// whose prefix is of another length is passed over without its text
    /// read, and the empty prefix needs no text read at all.
    ///
    /// # Errors
    ///
    /// A binding in a spill file could not be read.
    fn binding_of(&self, prefix: &str) -> Result<Option<Binding>, SpillError> {
        let mut at = match self.heads.get(bucket(prefix)) {
            Some(&head) => head,
            None => NO_BINDING,
        };
        while at != NO_BINDING {
            let binding = self.bindings.get(at as usize)?;
            if binding.prefix == prefix.len() as u64 && (prefix.is_empty() || self.binding_texts.range(binding.text as usize, prefix.len())? == prefix.as_bytes()) {
                return Ok(Some(binding));
            }
            at = binding.next;
        }
        Ok(None)
    }

    /// Where the namespace name of the element named `qname`, whose name
    /// starts at `at`, is kept in the table: what [`Reader::resolve`] and
    /// [`Reader::namespace_text`] give it. A binding from which a node took
    /// its namespace before gives the same text again, found by the
    /// binding's number, so neither its namespace name nor the table's index
    /// is read again. While summing reads an entity's text, whose measure
    /// notes each prefix resolved outside the text, the name is resolved in
    /// full.
    ///
    /// # Errors
    ///
    /// What [`Reader::resolve`] refuses.
    fn element_namespace(&mut self, qname: &str, at: usize) -> Result<Text, Refusal> {
        if self.measuring.is_empty() {
            let prefix = qname.split_once(':').map_or("", |(prefix, _)| prefix);
            match self.binding_of(prefix).map_err(|why| spill_refusal(at, &why))? {
                Some(binding) if binding.namespace > 0 => {
                    let slot = (binding.number % KEPT_NAMESPACES as u64) as usize;
                    let (number, text) = self.kept_namespaces[slot];
                    if number == binding.number {
                        return Ok(text);
                    }
                    let namespace = self.resolve(qname, true, at)?;
                    let text = self.namespace_text(namespace.as_deref());
                    self.kept_namespaces[slot] = (binding.number, text);
                    return Ok(text);
                }
                None if prefix.is_empty() => return Ok(Text::default()),
                Some(_) | None => {}
            }
        }
        let namespace = self.resolve(qname, true, at)?;
        Ok(self.namespace_text(namespace.as_deref()))
    }

    /// The namespace name to which `prefix` is bound, noted for the entity
    /// text summing reads innermost where the binding is outside that text
    /// or there is none, since the text's measure is valid only where
    /// `prefix` resolves the same.
    ///
    /// # Errors
    ///
    /// A binding in a spill file could not be read.
    fn lookup(&mut self, prefix: &str) -> Result<Option<String>, SpillError> {
        let found = self.bound(prefix)?;
        if let Some(m) = self.measuring.last_mut()
            && found.as_ref().is_none_or(|(_, n)| *n < m.bound_count)
            && !m.outer.iter().any(|(p, ..)| p == prefix)
        {
            let (uri, n) = match &found {
                Some((uri, n)) => (Some(uri.clone()), *n),
                None => (None, 0),
            };
            m.outer.push((prefix.to_string(), uri, n));
        }
        Ok(found.map(|(uri, _)| uri))
    }

    /// Whether every prefix with which `measure` was taken resolves now as
    /// it did then.
    ///
    /// # Errors
    ///
    /// A binding in a spill file could not be read.
    fn holds(&self, measure: &Measure) -> Result<bool, SpillError> {
        for (prefix, uri) in &measure.outer {
            if self.bound(prefix)?.map(|(u, _)| u) != *uri {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Binds `prefix` to `namespace`, the innermost binding of its prefix
    /// until the element whose start tag declares it ends.
    ///
    /// # Errors
    ///
    /// The bindings could not go to a spill file.
    fn bind(&mut self, prefix: &str, namespace: &str) -> Result<(), SpillError> {
        let text = self.binding_texts.len();
        for &b in prefix.as_bytes().iter().chain(namespace.as_bytes()) {
            self.binding_texts.push(b)?;
        }
        self.bind_at(text, prefix, namespace.len())
    }

    /// Binds `prefix` to the namespace name of `namespace` bytes after it,
    /// both already on the bindings' texts from `text` on.
    ///
    /// # Errors
    ///
    /// The bindings could not go to a spill file.
    fn bind_at(&mut self, text: usize, prefix: &str, namespace: usize) -> Result<(), SpillError> {
        if self.heads.is_empty() {
            self.heads = vec![NO_BINDING; BUCKETS];
        }
        let bucket = bucket(prefix);
        let binding = Binding {
            text: text as u64,
            prefix: prefix.len() as u64,
            namespace: namespace as u64,
            next: self.heads[bucket],
            number: self.bound_count,
            bucket: bucket as u64,
        };
        self.heads[bucket] = self.bindings.len() as u64;
        self.bindings.push(binding)?;
        self.bound_count += 1;
        Ok(())
    }

    /// The innermost `count` bindings ended, as an element's end ends the
    /// bindings its start tag declared.
    ///
    /// # Errors
    ///
    /// A binding in a spill file could not be read.
    fn leave(&mut self, count: u64) -> Result<(), SpillError> {
        for _ in 0..count {
            let binding = self.bindings.pop()?.expect("an element's end ends bindings its start tag made");
            self.heads[binding.bucket as usize] = binding.next;
            for _ in 0..binding.prefix + binding.namespace {
                self.binding_texts.pop()?;
            }
        }
        Ok(())
    }

    /// The namespace name of `qname`, an element's where `element`, an
    /// attribute's otherwise, which takes no default namespace.
    fn resolve(&mut self, qname: &str, element: bool, at: usize) -> Result<Option<String>, Refusal> {
        let kept = |why: SpillError| spill_refusal(at, &why);
        match qname.split_once(':') {
            Some((prefix, _)) => match self.lookup(prefix).map_err(kept)? {
                Some(uri) if !uri.is_empty() => Ok(Some(uri)),
                Some(_) | None => Err(refusal(at, &format!("the prefix {prefix}, which no namespace declaration in scope binds"))),
            },
            None if element => Ok(self.lookup("").map_err(kept)?.filter(|uri| !uri.is_empty())),
            None => Ok(None),
        }
    }

    /// The prefix for which the attribute `attr` declares a namespace, the
    /// name its value spells, counted as `uri`, checked against the rules
    /// Namespaces in XML gives a declaration; none for an attribute that
    /// declares none.
    fn declaration<'n>(&self, attr: &AttributeName<'n>, uri: Uri) -> Result<Option<&'n str>, Refusal> {
        let Some(prefix) = declared_prefix(attr.text) else { return Ok(None) };
        if prefix == "xmlns" {
            return Err(refusal(attr.start, "a declaration of the prefix xmlns, which Namespaces in XML reserves"));
        }
        if prefix == "xml" && !uri.is_xml() {
            return Err(refusal(attr.start, "the prefix xml bound to a namespace other than its own"));
        }
        if prefix != "xml" && (uri.is_xml() || uri.is_xmlns()) {
            return Err(refusal(attr.start, "a prefix bound to a namespace Namespaces in XML reserves"));
        }
        if !prefix.is_empty() && uri.bytes == 0 && self.version == Version::Xml10 {
            return Err(refusal(attr.start, &format!("the prefix {prefix} bound to no namespace, which Namespaces in XML 1.0 does not admit")));
        }
        Ok(Some(prefix))
    }

    /// The element at `at`, read whole: its start tag, then its content and
    /// every element inside it from stacks of open elements and texts, so no
    /// depth of nesting grows the call stack; the offset past its end tag.
    fn element(&mut self, src: &Source, at: usize, parent: Option<usize>, depth: u64, outer: &mut Option<Run>) -> Result<usize, Refusal> {
        match self.start_tag(src, at, parent, depth, outer)? {
            (k, None) => Ok(k),
            (k, Some(open)) => self.content(src, k, open),
        }
    }

    /// The start tag at `at`: the element's node, its attributes with the
    /// ones the DTD gives it by default, and its namespace scope; the offset
    /// past the tag, and the element still open unless the tag is an
    /// empty-element tag. The tag is read once for its attributes' names
    /// and namespace declarations, keeping the attributes while the memory
    /// available has room. Where it had none, the tag is read again to write
    /// their nodes. A name or an expanded name repeated past memory is found
    /// when its reading ends, and is refused before any refusal after it.
    fn start_tag(&mut self, src: &Source, at: usize, parent: Option<usize>, depth: u64, outer: &mut Option<Run>) -> Result<(usize, Option<OpenElement>), Refusal> {
        self.flush(outer, parent, depth);
        self.depth = self.depth.max(depth + 1);
        let first = Self::name_end(src, at + 1, "an element's name")?;
        let name = spelled(src, at + 1, first);
        if !is_qname(name) {
            return Err(refusal(at + 1, "an element name Namespaces in XML does not admit"));
        }
        let (start, _) = src.place(at, at + 1);
        let mut element = self.record(Kind::Element, start, start, parent, depth);
        let (name_start, name_end) = src.place(at + 1, first);
        (element.name_start, element.name_end, element.name) = (name_start, name_end, src.text(at + 1, name.len()));
        let me = self.kept.node(element);
        // While summing reads an entity's text, the innermost such text
        // counts the element and the depth it reaches. Otherwise the element
        // counts for the document.
        match self.measuring.last_mut() {
            Some(m) => {
                m.elements = m.elements.saturating_add(1);
                m.deepest = m.deepest.max(depth.saturating_add(1));
            }
            None => self.elements = self.elements.saturating_add(1),
        }
        let declared = match self.attlists.get(name) {
            Some(defs) => defs.clone(),
            None => HashMap::new(),
        };
        let mut tag = TagRead { seen: Names::default(), listed: Some(Vec::new()), runs: self.kept.counts().runs, bindings: 0, refused: None };
        let read = self.read_attributes(src, first, &declared, &mut tag);
        let spilled = |why: SpillError| spill_refusal(at, &why);
        // A tag's names went past memory only where its run on the stack of
        // names was begun; otherwise no run is taken off.
        let seen_past = match tag.seen.run {
            Some(_) => Some(tag.seen.take_run(&mut self.names).map_err(spilled)?),
            None => None,
        };
        let seen: &[NameEntry] = match &seen_past {
            Some(run) => run,
            None => &[],
        };
        let name_of = |key: usize| Self::name(src, key, "an attribute's name").map(|(attr, _)| attr.text);
        if let Some(key) = first_repeat(seen, name_of)? {
            let (attr, _) = Self::name(src, key, "an attribute's name")?;
            return Err(refusal(key, &format!("the attribute {} twice on one element", attr.text)));
        }
        let (empty, k) = read?;
        if let Some(refused) = tag.refused.take() {
            return Err(refused);
        }
        let mut defaults: Vec<(&String, &AttDef)> = Vec::new();
        for (attr_name, def) in &declared {
            if !tag.has(attr_name) && !holds(seen, self.names.hash(attr_name), attr_name, name_of)? {
                defaults.push((attr_name, def));
            }
        }
        defaults.sort_by_key(|(n, _)| (*n).clone());
        let mut defaulted: Vec<Attribute> = Vec::new();
        for (attr_name, def) in defaults {
            if let Some(text) = &def.default {
                let place = AttributeName { start, end: start, text: attr_name.as_str() };
                let table = self.tabled(&format!("\0{name}\0{attr_name}"), text);
                // A default's one run goes after the attributes' runs, as its
                // node goes after theirs.
                let first = self.kept.counts().runs;
                if !text.is_empty() {
                    self.kept.run(ValueRun { start: table, end: table + text.len(), span_start: start, span_end: start, c: '\0', from: RunFrom::Table, rule: Rule::Content });
                }
                let value = Value { first, count: usize::from(!text.is_empty()), len: text.len(), blank: text.chars().all(is_space), collapsed: false };
                if let Some(prefix) = self.declaration(&place, Uri::of(text))? {
                    self.bind(prefix, text).map_err(spilled)?;
                    tag.bindings += 1;
                }
                defaulted.push(Attribute { name: place, at: start, value, eq: start, end: start, defaulted: true });
            }
        }
        let bindings = tag.bindings;
        let text = match parent {
            None => {
                let namespace = self.resolve(name, true, at + 1)?;
                self.root = (name.to_string(), namespace.clone());
                self.namespace_text(namespace.as_deref())
            }
            Some(_) => self.element_namespace(name, at + 1)?,
        };
        self.kept.change(me, |element| element.namespace = text);
        let mut expanded = Names::default();
        let attributes = match tag.listed.take() {
            Some(list) => Attributes::Listed(list),
            None => Attributes::Again { from: first, runs: tag.runs },
        };
        let wrote = self.attribute_nodes(src, &declared, attributes, me, depth, &mut expanded);
        let past_run = match expanded.run {
            Some(_) => Some(expanded.take_run(&mut self.names).map_err(spilled)?),
            None => None,
        };
        let past: &[NameEntry] = match &past_run {
            Some(run) => run,
            None => &[],
        };
        if let Some(key) = first_repeat(past, |key| self.expanded_at(src, key))? {
            let (attr, _) = Self::name(src, key, "an attribute's name")?;
            return Err(refusal(attr.start, &format!("two attributes of one expanded name, {}", attr.text)));
        }
        wrote?;
        for attribute in defaulted {
            self.attribute_node(src, attribute, me, depth, &mut expanded, Some(past))?;
        }
        if empty {
            self.leave(bindings).map_err(|why| spill_refusal(at, &why))?;
            let (_, end) = src.place(at, k);
            self.kept.change(me, |element| element.end = end);
            return Ok((k, None));
        }
        Ok((k, Some(OpenElement { me: me as u64, name: name.len() as u64, start: at as u64, source: 0, bindings, depth })))
    }

    /// What comes at `k` of a start tag, after the element's name or an
    /// attribute: the next attribute's name, or the tag's end.
    fn tag_next<'s>(&self, src: &Source<'s>, k: usize) -> Result<TagNext<'s>, Refusal> {
        let gap = self.space(src, k);
        if Self::at_str(src, gap, "/>") {
            return Ok(TagNext::End { empty: true, past: gap + 2 });
        }
        if Self::at_str(src, gap, ">") {
            return Ok(TagNext::End { empty: false, past: gap + 1 });
        }
        if gap == k {
            return Err(refusal(k, "whitespace, > or /> expected after the element's name or an attribute"));
        }
        let past = Self::name_end(src, gap, "an attribute's name")?;
        let text = spelled(src, gap, past);
        if !is_qname(text) {
            return Err(refusal(gap, "an attribute name Namespaces in XML does not admit"));
        }
        let (start, end) = src.place(gap, past);
        Ok(TagNext::Attribute(Named { attr: AttributeName { start, end, text }, gap, past }))
    }

    /// The attribute `named` names, its value read, its runs written where
    /// `writes`, its text going to `sink`, and where its text went.
    /// `declared` has the ATTLIST declarations of its element.
    fn attribute<'t>(&mut self, src: &Source, named: Named<'t>, declared: &HashMap<String, AttDef>, writes: bool, sink: Sink) -> Result<(Attribute<'t>, Sink), Refusal> {
        let eq = self.equals(src, named.past)?;
        let cdata = declared.get(named.attr.text).is_none_or(|d| d.cdata);
        let refs = self.refs_for(named.attr.text);
        if refs == Refs::Replaced {
            self.namespace_room(src, eq)?;
        }
        let (built, end) = self.attribute_value(src, eq, refs, Built::new(!cdata, writes, sink))?;
        let (value, sink) = built.finish(&mut self.kept);
        Ok((Attribute { name: named.attr, at: named.gap, value, eq, end, defaulted: false }, sink))
    }

    /// Reads a start tag's attributes from `k`, the offset past the
    /// element's name, to the tag's end, writing their runs. Gives whether
    /// the tag ends an empty element, and the offset past the tag. Each name
    /// goes into `tag` by [`TagRead::add`], and one it has already is
    /// refused at once. Each namespace declaration's name goes onto the
    /// bindings' texts as it is read, after its prefix, and is bound, until
    /// the rules refuse one, which `tag.refused` keeps. The attributes are
    /// listed in `tag.listed`. The memory available is read each time the
    /// list fills another block, from the first full block on, and where it
    /// has no room for another block of attributes, the list is dropped.
    fn read_attributes<'t>(&mut self, src: &Source<'t>, mut k: usize, declared: &HashMap<String, AttDef>, tag: &mut TagRead<'t>) -> Result<(bool, usize), Refusal> {
        loop {
            let named = match self.tag_next(src, k)? {
                TagNext::End { empty, past } => return Ok((empty, past)),
                TagNext::Attribute(named) => named,
            };
            let gap = named.gap;
            let spilled = |why: SpillError| spill_refusal(gap, &why);
            if !tag.add(named.attr.text, gap, &mut self.names).map_err(spilled)? {
                return Err(refusal(gap, &format!("the attribute {} twice on one element", named.attr.text)));
            }
            let prefix = declared_prefix(named.attr.text).filter(|_| tag.refused.is_none());
            let text = self.binding_texts.len();
            let sink = match prefix {
                Some(prefix) => {
                    for &b in prefix.as_bytes() {
                        self.binding_texts.push(b).map_err(spilled)?;
                    }
                    Sink::Binding(Uri::new())
                }
                None => Sink::Counted,
            };
            let (attribute, sink) = self.attribute(src, named, declared, true, sink)?;
            k = attribute.end;
            if let (Some(prefix), Sink::Binding(uri)) = (prefix, sink) {
                match self.declaration(&attribute.name, uri) {
                    Ok(_) => {
                        self.bind_at(text, prefix, uri.bytes).map_err(spilled)?;
                        tag.bindings += 1;
                    }
                    Err(refused) => {
                        while self.binding_texts.len() > text {
                            self.binding_texts.pop().map_err(spilled)?;
                        }
                        tag.refused = Some(refused);
                    }
                }
            }
            let Some(list) = &mut tag.listed else { continue };
            list.push(attribute);
            let len = list.len();
            if len >= BLOCK && len.is_multiple_of(BLOCK) {
                let newest = (BLOCK * size_of::<Attribute>()) as u64;
                if !self.place.holds(newest).map_err(spilled)? {
                    tag.listed = None;
                }
            }
        }
    }

    /// Writes the node of each of `attributes` of the element `me`. Where
    /// they are not listed, each is read again from `src`, its runs counted
    /// and not written again, since the first reading wrote them one
    /// attribute after another. `declared` has the element's ATTLIST
    /// declarations. Each prefixed attribute's expanded name goes into
    /// `expanded`.
    fn attribute_nodes(&mut self, src: &Source, declared: &HashMap<String, AttDef>, attributes: Attributes<'_>, me: usize, depth: u64, expanded: &mut Names) -> Result<(), Refusal> {
        let (mut k, mut runs) = match attributes {
            Attributes::Listed(list) => {
                for attribute in list {
                    self.attribute_node(src, attribute, me, depth, expanded, None)?;
                }
                return Ok(());
            }
            Attributes::Again { from, runs } => (from, runs),
        };
        while let TagNext::Attribute(named) = self.tag_next(src, k)? {
            let (mut attribute, _) = self.attribute(src, named, declared, false, Sink::Counted)?;
            attribute.value.first = runs;
            runs += attribute.value.count;
            k = attribute.end;
            self.attribute_node(src, attribute, me, depth, expanded, None)?;
        }
        Ok(())
    }

    /// Writes the node of `attribute` of the element `me`. A prefixed
    /// attribute's expanded name goes into `expanded`, and one kept there in
    /// memory already is refused at once. Where `past` has the expanded
    /// names that went past memory, sorted, as it does for a default, the
    /// name is kept in memory and one among `past` is refused too.
    fn attribute_node(&mut self, src: &Source, attribute: Attribute<'_>, me: usize, depth: u64, expanded: &mut Names, past: Option<&[NameEntry]>) -> Result<(), Refusal> {
        let Attribute { name: attr, at: name_at, value, eq, end, defaulted } = attribute;
        let declaration = declares_namespace(attr.text);
        let namespace = if declaration { Some(XMLNS_NAMESPACE.to_string()) } else { self.resolve(attr.text, false, attr.start)? };
        if let (Some(uri), false) = (&namespace, declaration) {
            let local = attr.text.split_once(':').map_or(attr.text, |(_, local)| local);
            let key = format!("{uri}\0{local}");
            let spilled = |why: SpillError| spill_refusal(attr.start, &why);
            let twice = match past {
                None => !expanded.add(&key, name_at, &mut self.names).map_err(spilled)?,
                Some(past) => {
                    let held = expanded.kept.contains_key(&key) || holds(past, self.names.hash(&key), &key, |k| self.expanded_at(src, k))?;
                    expanded.kept.insert(key, name_at);
                    held
                }
            };
            if twice {
                return Err(refusal(attr.start, &format!("two attributes of one expanded name, {}", attr.text)));
            }
        }
        let (value_start, value_end) = src.place(eq, end);
        let (start, end_place) = if defaulted { (attr.start, attr.start) } else { src.place(attr.start, end) };
        let mut node = self.record(Kind::Attribute, start, end_place, Some(me), depth + 1);
        (node.value_start, node.value_end) = (value_start, value_end);
        // A name the DTD gives is kept once in the table, as its value is.
        let name_text = if defaulted {
            let kept = self.tabled(&format!("\0{}", attr.text), attr.text);
            Text { start: kept as u64, len: attr.text.len() as u64, from: Text::TABLE }
        } else {
            src.text(name_at, attr.text.len())
        };
        (node.name_start, node.name_end, node.name) = (attr.start, attr.end, name_text);
        node.namespace = self.namespace_text(namespace.as_deref());
        node.defaulted = defaulted;
        Self::keep_value(&mut node, value);
        self.kept.node(node);
        if !self.summing && !defaulted && !declaration {
            self.value_references(src, eq + 1, end - 1, me, depth + 1);
        }
        Ok(())
    }

    /// Each reference in the attribute value's literal `at..end` of `src`,
    /// other than a character reference or a predefined entity, kept
    /// as written as a node of the element `me` at `depth`, inside the
    /// attribute's value. The literal was read whole before, so each `&` in
    /// it opens a reference that a semicolon ends.
    fn value_references(&mut self, src: &Source, at: usize, end: usize, me: usize, depth: u64) {
        let mut k = at;
        while k < end {
            if src.b[k] != b'&' {
                k += 1;
                continue;
            }
            let Some(semicolon) = src.b[k..end].iter().position(|&b| b == b';') else { break };
            let close = k + semicolon;
            let name = &src.b[k + 1..close];
            if !name.starts_with(b"#") && !PREDEFINED.iter().any(|(n, _)| n.as_bytes() == name) {
                let (start, stop) = src.place(k, close + 1);
                let (name_start, name_end) = src.place(k + 1, close);
                let mut node = self.record(Kind::Reference, start, stop, Some(me), depth);
                (node.name_start, node.name_end, node.name) = (name_start, name_end, src.text(k + 1, close - k - 1));
                (node.value_start, node.value_end) = (start, stop);
                node.in_value = true;
                self.kept.node(node);
            }
            k = close + 1;
        }
    }

    /// The expanded name of the prefixed attribute whose name starts at
    /// `key` of `src`, as the bindings in scope resolve it: its namespace
    /// name, a NUL, and its local name.
    ///
    /// # Errors
    ///
    /// The name is not at `key`, or a binding in a spill file could not be
    /// read.
    fn expanded_at(&self, src: &Source, key: usize) -> Result<String, Refusal> {
        let (attr, _) = Self::name(src, key, "an attribute's name")?;
        let (prefix, local) = attr.text.split_once(':').unwrap_or(("", attr.text.as_str()));
        let uri = self.bound(prefix).map_err(|why| spill_refusal(key, &why))?.map_or(String::new(), |(uri, _)| uri);
        Ok(format!("{uri}\0{local}"))
    }

    /// The end tag at `k` of the element `open`, read from `src`, the text
    /// containing its start tag: the last text of its content, `run`, ended, the
    /// name checked against the start tag's, and the offset past the tag.
    fn end_tag(&mut self, src: &Source, k: usize, open: OpenElement, run: &mut Option<Run>) -> Result<usize, Refusal> {
        let me = open.me as usize;
        self.flush(run, Some(me), open.depth + 1);
        let close = Self::expect(src, k, "</", "an end tag")?;
        let past = Self::name_end(src, close, "the end tag's name")?;
        // The start tag is in this same text, and its name follows its `<`.
        let from = open.start as usize + 1;
        let open_name = &src.b[from..from + open.name as usize];
        if src.b[close..past] != *open_name {
            let open_name = std::str::from_utf8(open_name).expect("an open element's name is where its start tag spells it");
            return Err(refusal(close, &format!("the end tag {} where {open_name} is open", spelled(src, close, past))));
        }
        let gap = self.space(src, past);
        let k = Self::expect(src, gap, ">", "the end of the end tag")?;
        let (close_start, close_end) = src.place(close, past);
        let close_text = src.text(close, past - close);
        self.leave(open.bindings).map_err(|why| spill_refusal(k, &why))?;
        let (_, end) = src.place(open.start as usize, k);
        self.kept.change(me, |element| {
            (element.close_start, element.close_end, element.close) = (close_start, close_end, close_text);
            element.end = end;
        });
        Ok(k)
    }

    /// The content of the element `root`, from `at` in `doc` to past its end
    /// tag: elements, references, CDATA sections, comments, instructions and
    /// character data, the innermost open element's text running into one
    /// run, an entity's replacement text read where its reference is. The
    /// open elements and the texts being read are kept on two stacks, so
    /// nesting of any depth is read in one loop, and the open elements go to
    /// a spill file once the memory available has no room for them. A
    /// refusal inside a replacement text is placed at the reference that
    /// brought it.
    fn content(&mut self, doc: &Source, at: usize, root: OpenElement) -> Result<usize, Refusal> {
        let mut texts: Vec<OpenText> = vec![OpenText { text: None, on: doc.on, table: doc.table, at }];
        let mut elements: Stack<OpenElement> = Stack::new(&self.place);
        elements.push(root).map_err(|why| spill_refusal(at, &why))?;
        // The text run being read, inside the innermost open element.
        let mut run: Option<Run> = None;
        loop {
            let top = texts.len() - 1;
            let shared = texts[top].text.clone();
            let src = Source { b: shared.as_deref().map_or(doc.b, str::as_bytes), on: texts[top].on, table: texts[top].table };
            let at = texts[top].at;
            // Character data of plain ASCII bytes, none of them opening
            // markup or a reference, ending a CDATA section or starting a
            // line end to fold, goes into the text run as one stretch.
            let stop = past_plain_content(src.b, at);
            if stop > at {
                append_ascii(&mut run, &mut self.kept, &src, at, stop);
                texts[top].at = stop;
                continue;
            }
            let placed = |r: Refusal| match src.on {
                Some(span) => r.on(span),
                None => r,
            };
            let innermost = *elements.last().expect("content is inside an open element");
            let (parent, depth) = (innermost.me as usize, innermost.depth + 1);
            let Some((c, len)) = self.char_at(&src, at) else {
                if top == 0 {
                    return Err(refusal(at, "the input ends inside an element"));
                }
                if innermost.source as usize == top {
                    return Err(placed(refusal(at, "an end tag expected")));
                }
                texts.pop();
                self.open.pop();
                if self.summing {
                    self.measured();
                }
                continue;
            };
            match c {
                '<' if Self::at_str(&src, at, "</") => match elements.pop().map_err(|why| placed(spill_refusal(at, &why)))? {
                    Some(open) if open.source as usize == top => {
                        let k = self.end_tag(&src, at, open, &mut run).map_err(placed)?;
                        texts[top].at = k;
                        if elements.is_empty() {
                            return Ok(k);
                        }
                    }
                    _opened_elsewhere => return Err(placed(refusal(at, "an end tag inside an entity's replacement text with no start tag there"))),
                },
                '<' if Self::at_str(&src, at, "<!--") => {
                    self.flush(&mut run, Some(parent), depth);
                    texts[top].at = self.comment(&src, at, Some(parent), depth, true).map_err(placed)?;
                }
                '<' if Self::at_str(&src, at, "<![CDATA[") => {
                    let open = at + 9;
                    let Some(p) = src.b[open..].windows(3).position(|w| w == b"]]>") else {
                        return Err(placed(refusal(at, "a CDATA section still open at the input's end, opened")));
                    };
                    let mut k = open;
                    while k < open + p {
                        let Some((c, len)) = self.char_at(&src, k) else { break };
                        append_read(&mut run, &mut self.kept, c, len, &src, k);
                        k += len;
                    }
                    texts[top].at = open + p + 3;
                }
                '<' if Self::at_str(&src, at, "<?") => {
                    self.flush(&mut run, Some(parent), depth);
                    texts[top].at = self.instruction(&src, at, Some(parent), depth, true).map_err(placed)?;
                }
                '<' if Self::at_str(&src, at, "<!") => return Err(placed(refusal(at, "markup content does not admit"))),
                '<' => {
                    let (k, open) = self.start_tag(&src, at, Some(parent), depth, &mut run).map_err(placed)?;
                    texts[top].at = k;
                    if let Some(mut open) = open {
                        open.source = top as u64;
                        elements.push(open).map_err(|why| placed(spill_refusal(at, &why)))?;
                    }
                }
                '&' if Self::at_str(&src, at, "&#") => {
                    let (c, past) = self.char_reference(&src, at).map_err(placed)?;
                    append_made(&mut run, &mut self.kept, c, src.place(at, past));
                    texts[top].at = past;
                }
                '&' => {
                    let (name, past) = Self::name(&src, at + 1, "an entity's name after &").map_err(placed)?;
                    let end = Self::expect(&src, past, ";", "a semicolon after an entity reference").map_err(placed)?;
                    let span = src.place(at, end);
                    texts[top].at = end;
                    if let Some(&(_, c)) = PREDEFINED.iter().find(|(n, _)| *n == name.text) {
                        append_made(&mut run, &mut self.kept, c, span);
                        continue;
                    }
                    let text = match self.entities.get(&name.text) {
                        Some(Entity::Internal(text)) => text.clone(),
                        Some(Entity::Unparsed) => return Err(placed(refusal(at, &format!("a reference to the unparsed entity &{};", name.text)))),
                        None if self.must_declare() => return Err(placed(refusal(at, &format!("the entity &{};, which the document does not declare", name.text)))),
                        outside => {
                            let why = if matches!(outside, Some(Entity::External)) { Unread::External } else { Unread::Undeclared };
                            if self.summing {
                                for (c, k, len) in self.kept(&src, at, end, &name.text, why) {
                                    append_read(&mut run, &mut self.kept, c, len, &src, k);
                                }
                            } else {
                                self.unread_entity(&name.text, why);
                                self.reference_node(&src, (at, end), &name, &mut run, parent, depth);
                            }
                            continue;
                        }
                    };
                    if !self.summing {
                        self.keep_entity(&name.text);
                        self.reference_node(&src, (at, end), &name, &mut run, parent, depth);
                        continue;
                    }
                    if self.open.contains(&name.text) {
                        return Err(placed(refusal(at, &format!("the entity &{}; inside its own replacement text", name.text))));
                    }
                    if self.summing {
                        let mut held = None;
                        for measure in self.measures.get(&(name.text.clone(), Context::Content)).into_iter().flatten() {
                            if self.holds(measure).map_err(|why| placed(spill_refusal(at, &why)))? {
                                held = Some(measure.clone());
                                break;
                            }
                        }
                        if let Some(measure) = held {
                            self.counted(&measure, depth).map_err(|why| placed(spill_refusal(at, &why)))?;
                            continue;
                        }
                        self.measuring.push(Measuring {
                            name: name.text.clone(),
                            unread: self.unread.len(),
                            base: depth,
                            deepest: depth,
                            elements: 0,
                            bound_count: self.bound_count,
                            outer: Vec::new(),
                        });
                    }
                    let table = self.tabled(&name.text, &text);
                    self.open.push(name.text);
                    texts.push(OpenText { text: Some(text), on: Some(span), table: Some(table), at: 0 });
                }
                ']' if Self::at_str(&src, at, "]]>") => return Err(placed(refusal(at, "]]> in character data"))),
                other => {
                    append_read(&mut run, &mut self.kept, other, len, &src, at);
                    texts[top].at = at + len;
                }
            }
        }
    }

    /// Whether every entity referenced must be declared where TREX reads it:
    /// the constraint Entity Declared binds a document marked standalone, or
    /// one with no external subset and no parameter entity reference;
    /// elsewhere an undeclared entity is a validity matter.
    fn must_declare(&self) -> bool {
        self.standalone || (!self.external_subset && !self.parameter_reference)
    }

    /// The characters of the reference at `at..end` as the bytes write them,
    /// each with its position, for an entity TREX does not read, which is named
    /// among the unread with `why`.
    fn kept(&mut self, src: &Source, at: usize, end: usize, name: &str, why: Unread) -> Vec<(char, usize, usize)> {
        self.unread_entity(name, why);
        spelled_chars(src, at, end)
    }

    /// The entity `name`, which TREX does not read, among the unread with
    /// `why` from here on.
    fn unread_entity(&mut self, name: &str, why: Unread) {
        if !self.unread.iter().any(|(n, _)| n == name) {
            self.unread.push((name.to_string(), why));
        }
    }

    /// The internal entity `name` among those whose references are kept as
    /// written, from here on.
    fn keep_entity(&mut self, name: &str) {
        if self.kept_set.insert(name.to_string()) {
            self.kept_entities.push(name.to_string());
        }
    }

    /// The reference to `name` over `reference`, offsets of `src`, kept as
    /// written in content: the text run before it ended as a text node, then
    /// the reference as a node of its own in `parent` at `depth`.
    fn reference_node(&mut self, src: &Source, reference: (usize, usize), name: &Name, run: &mut Option<Run>, parent: usize, depth: u64) {
        self.flush(run, Some(parent), depth);
        let (start, end) = src.place(reference.0, reference.1);
        let mut node = self.record(Kind::Reference, start, end, Some(parent), depth);
        (node.name_start, node.name_end, node.name) = (name.start, name.end, src.text(reference.0 + 1, name.text.len()));
        (node.value_start, node.value_end) = (start, end);
        self.kept.node(node);
    }

    /// How the value of the attribute `name` reads its references to
    /// internal entities: a namespace declaration's replaced, since the
    /// namespace it binds is that text; any other's summed or kept as
    /// written, as the reader reads references.
    fn refs_for(&self, name: &str) -> Refs {
        if declares_namespace(name) {
            Refs::Replaced
        } else if self.summing {
            Refs::Summed
        } else {
            Refs::Kept
        }
    }

    /// The references in `text` that replacing it replaces, each with its
    /// length as written and what takes its place: a character reference's or
    /// a predefined entity's character, or an internal entity's text. A
    /// reference to an entity TREX does not read stays as written, so it is
    /// not among them. Where `markup`, `text` is an entity's, and a CDATA
    /// section, a comment or a processing instruction in it contains no
    /// reference.
    fn references_in(&self, text: &[u8], markup: bool) -> Vec<(usize, Referenced)> {
        const SKIPPED: [(&[u8], &[u8]); 3] = [(b"<![CDATA[", b"]]>"), (b"<!--", b"-->"), (b"<?", b"?>")];
        let mut out = Vec::new();
        let mut k = 0;
        while k < text.len() {
            if markup && let Some((_, close)) = SKIPPED.iter().find(|(open, _)| text[k..].starts_with(open)) {
                k = text[k..].windows(close.len()).position(|w| w == *close).map_or(text.len(), |p| k + p + close.len());
                continue;
            }
            if text[k] != b'&' {
                k += 1;
                continue;
            }
            let Some(semicolon) = text[k..].iter().position(|&b| b == b';') else { break };
            let inside = &text[k + 1..k + semicolon];
            let replaced = match inside.strip_prefix(b"#") {
                Some(digits) => referenced_char(digits).map(|c| Referenced::Bytes(c.len_utf8())),
                None => {
                    let name = String::from_utf8_lossy(inside);
                    if PREDEFINED.iter().any(|(n, _)| *n == name) {
                        Some(Referenced::Bytes(1))
                    } else if matches!(self.entities.get(name.as_ref()), Some(Entity::Internal(_))) {
                        Some(Referenced::Entity(name.into_owned()))
                    } else {
                        None
                    }
                }
            };
            if let Some(replaced) = replaced {
                out.push((semicolon + 1, replaced));
            }
            k += semicolon + 1;
        }
        out
    }

    /// The bytes the internal entity `name`'s text takes with every reference
    /// in it replaced: a character reference or a predefined entity by its
    /// character, an internal entity by its own text so replaced, and a
    /// reference to an entity TREX does not read as written; markup counts as
    /// written. Each entity's text is read once and its length kept for every
    /// later reference, and no text is built. `None` past what a `u128`
    /// counts.
    fn replaced_length(&mut self, name: &str) -> Option<u128> {
        if let Some(&known) = self.replaced.get(name) {
            return known;
        }
        // The entities being measured, outermost first, each with the
        // references in its text, the next one to add, and its length so
        // far, every reference before the next one replaced.
        struct Walked {
            name: String,
            references: Vec<(usize, Referenced)>,
            next: usize,
            length: Option<u128>,
        }
        // What the walk does next: ends the innermost entity, measures an
        // entity its next reference names, or adds that reference.
        enum Step {
            Done,
            Enter(String),
            Add,
        }
        let begin = |reader: &Self, name: &str| {
            let text = match reader.entities.get(name) {
                Some(Entity::Internal(text)) => text.clone(),
                _ => std::rc::Rc::from(""),
            };
            Walked { name: name.to_string(), references: reader.references_in(text.as_bytes(), true), next: 0, length: Some(text.len() as u128) }
        };
        let mut walk = vec![begin(self, name)];
        let mut on_walk: HashSet<String> = HashSet::from([name.to_string()]);
        while let Some(top) = walk.last() {
            let step = match top.references.get(top.next) {
                None => Step::Done,
                Some((_, Referenced::Entity(inner))) if !self.replaced.contains_key(inner) && !on_walk.contains(inner) => Step::Enter(inner.clone()),
                Some(_) => Step::Add,
            };
            match step {
                Step::Done => {
                    let done = walk.pop().expect("the walk contains the entity");
                    on_walk.remove(&done.name);
                    self.replaced.insert(done.name, done.length);
                }
                Step::Enter(inner) => {
                    on_walk.insert(inner.clone());
                    let next = begin(self, &inner);
                    walk.push(next);
                }
                Step::Add => {
                    let top = walk.last_mut().expect("the walk contains the entity");
                    let (spelled, referenced) = &top.references[top.next];
                    // An entity on the walk referenced again inside its own
                    // text is a recursion, which the summing reading refuses
                    // before any reading that measures; it counts as written.
                    let replacement = match referenced {
                        Referenced::Bytes(bytes) => Some(*bytes as u128),
                        Referenced::Entity(inner) => self.replaced.get(inner).copied().unwrap_or(Some(*spelled as u128)),
                    };
                    top.length = top.length.and_then(|length| (length - *spelled as u128).checked_add(replacement?));
                    top.next += 1;
                }
            }
        }
        self.replaced.get(name).copied().flatten()
    }

    /// Refuses, before it is read, the namespace declaration's value whose
    /// literal starts at `at` of `src`, where the namespace it binds, its
    /// references replaced, takes more bytes than the memory available and
    /// the spill folder's free space have together. The folder's free space
    /// is read only where the memory has no room.
    fn namespace_room(&mut self, src: &Source, at: usize) -> Result<(), Refusal> {
        let Some(&quote) = src.b.get(at).filter(|q| matches!(q, b'"' | b'\'')) else { return Ok(()) };
        let Some(close) = src.b[at + 1..].iter().position(|&b| b == quote) else { return Ok(()) };
        let literal = &src.b[at + 1..at + 1 + close];
        let mut needed = Some(literal.len() as u128);
        for (spelled, referenced) in self.references_in(literal, false) {
            let replacement = match referenced {
                Referenced::Bytes(bytes) => Some(bytes as u128),
                Referenced::Entity(inner) => self.replaced_length(&inner),
            };
            needed = needed.and_then(|length| (length - spelled as u128).checked_add(replacement?));
        }
        let what = "a namespace declaration whose namespace, its references replaced,";
        let Some(needed) = needed else {
            return Err(refusal(at, &format!("{what} takes more bytes than a 128-bit count can represent")));
        };
        if needed <= u128::from(u64::MAX) && self.place.holds(needed as u64).map_err(|why| placement_refusal(at, &why))? {
            return Ok(());
        }
        let memory = self.place.room().map_err(|why| placement_refusal(at, &why))?.unwrap_or(0);
        if needed <= u128::from(memory) {
            return Ok(());
        }
        let folder = self.place.spill_folder();
        let free = crate::host::free_disk(&folder).map_err(|why| Refusal {
            at,
            what: format!("{what} takes {needed} bytes, more than the {memory} bytes of memory available, and the free space of the spill folder {} could not be read: {why}", folder.display()),
            spilled: Some(SpillError::Refused(Refused::Store { path: folder.clone(), why: format!("its free space could not be read: {why}") })),
        })?;
        if needed > u128::from(memory) + u128::from(free) {
            return Err(refusal(at, &format!("{what} takes {needed} bytes, more than the {memory} bytes of memory available and the {free} bytes free in the spill folder")));
        }
        Ok(())
    }

    /// The entities `unread` names, each among the unread from here on.
    fn note_unread(&mut self, unread: &[(String, Unread)]) {
        for (name, why) in unread {
            if !self.unread.iter().any(|(n, _)| n == name) {
                self.unread.push((name.clone(), *why));
            }
        }
    }

    /// What `measure` adds where its entity is referenced, the elements
    /// directly in its text at depth `base`: its elements, counted for the
    /// entity text summing reads around the reference or else for the
    /// document, and its levels, to the depth reached.
    fn count(&mut self, measure: &Measure, base: u64) {
        let reached = base.saturating_add(measure.levels);
        self.depth = self.depth.max(reached);
        match self.measuring.last_mut() {
            Some(around) => {
                around.elements = around.elements.saturating_add(measure.elements);
                around.deepest = around.deepest.max(reached);
            }
            None => self.elements = self.elements.saturating_add(measure.elements),
        }
    }

    /// A reference whose entity's `measure` is valid where it is, the elements
    /// directly in the entity's text at depth `base`: the entities the
    /// measure keeps as written noted, its outside prefixes noted for the
    /// text summing reads around the reference, and what it adds counted.
    ///
    /// # Errors
    ///
    /// A binding in a spill file could not be read.
    fn counted(&mut self, measure: &Measure, base: u64) -> Result<(), SpillError> {
        self.note_unread(&measure.unread);
        for (prefix, _) in &measure.outer {
            self.lookup(prefix)?;
        }
        self.count(measure, base);
        Ok(())
    }

    /// Ends an entity's text that summing has read to its end in content.
    /// The text's measure is kept for later references to it, and what the
    /// text adds is counted where it was referenced. Each prefix the text
    /// resolved to a binding outside it is noted for the text around it too,
    /// when the binding is outside that text as well.
    fn measured(&mut self) {
        if let Some(m) = self.measuring.pop() {
            let measure = Measure {
                elements: m.elements,
                levels: m.deepest - m.base,
                unread: self.unread[m.unread..].to_vec(),
                outer: m.outer.iter().map(|(prefix, uri, _)| (prefix.clone(), uri.clone())).collect(),
            };
            if let Some(around) = self.measuring.last_mut() {
                for (prefix, uri, n) in m.outer {
                    if n < around.bound_count && !around.outer.iter().any(|(p, ..)| *p == prefix) {
                        around.outer.push((prefix, uri, n));
                    }
                }
            }
            self.count(&measure, m.base);
            self.measures.entry((m.name, Context::Content)).or_default().push(measure);
        }
    }

    /// The entity text summing has read to its end in an attribute value:
    /// the entities it keeps as written, kept as its measure there.
    fn measured_value(&mut self) {
        if let Some((name, unread)) = self.value_measuring.pop() {
            let measure = Measure { elements: 0, levels: 0, unread: self.unread[unread..].to_vec(), outer: Vec::new() };
            self.measures.entry((name, Context::Attribute)).or_default().push(measure);
        }
    }

}

/// The characters of `chars` that a collapse keeps, each with what it
/// carries, where `collapse` is true, and every character where it is not.
/// The value of an attribute whose declared type is not CDATA is collapsed.
/// No space stays at either end, and of each stretch of spaces between other
/// characters only the first stays.
fn collapsed<T>(chars: impl Iterator<Item = (T, char)>, collapse: bool) -> impl Iterator<Item = (T, char)> {
    let mut chars = chars.peekable();
    let mut begun = false;
    std::iter::from_fn(move || {
        loop {
            let (i, c) = chars.next()?;
            if c != ' ' || !collapse {
                begun = true;
                return Some((i, c));
            }
            while chars.next_if(|(_, c)| *c == ' ').is_some() {}
            if begun && chars.peek().is_some() {
                return Some((i, ' '));
            }
        }
    })
}

/// The stretches of a value between the references inside it. `chars` gives
/// each of the value's characters with the bytes of the file from which it
/// came, and `references` the bytes of each reference in the value, in order;
/// a reference's characters are its own bytes, as the value keeps it as
/// written. Each stretch is a range of the value's byte offsets. There is one
/// more stretch than references, and reference `i` comes after stretch `i`.
fn stretches(chars: impl Iterator<Item = ((usize, usize), char)>, references: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut out = Vec::with_capacity(references.len() + 1);
    let (mut start, mut at, mut next) = (0usize, 0usize, 0usize);
    let mut inside = false;
    // Passes reference `next`: the stretch before it ends where it was not
    // entered, and the next stretch starts here.
    let pass = |out: &mut Vec<(usize, usize)>, inside: &mut bool, start: &mut usize, at: usize| {
        if !*inside {
            out.push((*start, at));
        }
        *inside = false;
        *start = at;
    };
    for (span, c) in chars {
        while next < references.len() && span.0 >= references[next].1 {
            pass(&mut out, &mut inside, &mut start, at);
            next += 1;
        }
        if !inside && next < references.len() && span.0 >= references[next].0 {
            out.push((start, at));
            inside = true;
        }
        at += c.len_utf8();
    }
    while next < references.len() {
        pass(&mut out, &mut inside, &mut start, at);
        next += 1;
    }
    out.push((start, at));
    out
}

/// The text run, one begun at `span` where none is, extended to `span`.
#[inline]
fn extend(run: &mut Option<Run>, span: (usize, usize)) -> &mut Built {
    let r = run.get_or_insert_with(|| Run { built: Built::new(false, true, Sink::Counted), start: span.0, end: span.1 });
    r.end = r.end.max(span.1);
    &mut r.built
}

/// What takes the place of a reference replaced.
enum Referenced {
    /// A character, of this many bytes: a character reference's or a
    /// predefined entity's.
    Bytes(usize),
    /// An internal entity's text, by the entity's name.
    Entity(String),
}

/// The character a character reference's digits after its `#` name: `x` and
/// hex digits, or decimal digits; `None` where they name no character.
fn referenced_char(digits: &[u8]) -> Option<char> {
    let (digits, radix) = match digits.strip_prefix(b"x") {
        Some(hex) => (hex, 16),
        None => (digits, 10),
    };
    let value = u32::from_str_radix(std::str::from_utf8(digits).ok()?, radix).ok()?;
    char::from_u32(value)
}

/// The text the bytes `at..end` of `src` spell, which are whole characters,
/// as a name's are.
fn spelled<'s>(src: &Source<'s>, at: usize, end: usize) -> &'s str {
    std::str::from_utf8(&src.b[at..end]).expect("a name is whole characters of UTF-8 text")
}

/// The characters the bytes `at..end` of `src` spell, each with its offset
/// in `src` and its length.
fn spelled_chars(src: &Source, at: usize, end: usize) -> Vec<(char, usize, usize)> {
    String::from_utf8_lossy(&src.b[at..end]).char_indices().map(|(i, c)| (c, at + i, c.len_utf8())).collect()
}

/// `c` appended to the text run, read by the content rule from the `len`
/// bytes at `at` of `src`, its runs written as `kept` writes them.
fn append_read(run: &mut Option<Run>, kept: &mut Pass, c: char, len: usize, src: &Source, at: usize) {
    extend(run, src.place(at, at + len)).read(c, len, src, at, Rule::Content, kept);
}

/// The plain ASCII bytes `at..stop` of `src`, one character each, appended
/// to the text run by the content rule, its runs written as `kept` writes
/// them.
#[inline]
fn append_ascii(run: &mut Option<Run>, kept: &mut Pass, src: &Source, at: usize, stop: usize) {
    extend(run, src.place(at, stop)).read_ascii(&src.b[at..stop], src, at, Rule::Content, kept);
}

/// `c`, which a reference made, appended to the text run with the
/// reference's bytes `span`, its runs written as `kept` writes them.
fn append_made(run: &mut Option<Run>, kept: &mut Pass, c: char, span: (usize, usize)) {
    extend(run, span).made(c, span, kept);
}

/// One sentence for each reason the entities `unread` names have their
/// references kept as written.
fn unread_notes(unread: &[(String, Unread)]) -> Vec<String> {
    let mut notes = Vec::new();
    for (why, one, many) in [
        (Unread::Undeclared, "is declared nowhere TREX reads", "are declared nowhere TREX reads"),
        (Unread::External, "has its text outside the file", "have their text outside the file"),
    ] {
        let names: Vec<String> = unread.iter().filter(|(_, w)| *w == why).map(|(name, _)| format!("&{name};")).collect();
        match names.as_slice() {
            [] => {}
            [only] => notes.push(format!("the entity {only} {one}, so its references are kept as written")),
            [rest @ .., last] => notes.push(format!("the entities {} and {last} {many}, so their references are kept as written", rest.join(", "))),
        }
    }
    notes
}

impl Document {
    /// The entities whose references the reader keeps as written: one
    /// sentence for each reason it does not read an entity, then one for each
    /// internal entity, with the bytes its text would take replaced.
    #[must_use]
    pub fn notes(&self) -> Vec<String> {
        let mut notes = unread_notes(&self.unread);
        for (name, replaced) in &self.kept {
            notes.push(format!("the entity &{name}; is kept as written; replaced, it would take {replaced} bytes"));
        }
        notes
    }

    /// How many nodes the document has.
    #[must_use]
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Whether the document has no node, which a document read whole never
    /// is.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Node `k`, its texts read from `input`, the bytes from which the
    /// document was read.
    ///
    /// # Panics
    ///
    /// `k` past the last node.
    #[must_use]
    pub fn node<'a>(&'a self, k: usize, input: &'a [u8]) -> Node<'a> {
        assert!(k < self.records.len(), "node {k} of {}", self.records.len());
        Node { doc: self, input, k }
    }

    /// Every node in document order, its texts read from `input`, the bytes
    /// from which the document was read.
    pub fn nodes<'a>(&'a self, input: &'a [u8]) -> impl Iterator<Item = Node<'a>> + 'a {
        (0..self.records.len()).map(move |k| Node { doc: self, input, k })
    }

    /// The runs of node `k`'s value.
    fn runs_of(&self, k: usize) -> &[ValueRun] {
        let record = &self.records[k];
        &self.runs[record.runs..record.runs + record.run_count]
    }

    /// The bytes of each reference inside node `k`'s value, in order: the
    /// reference nodes after an attribute; none after any other node.
    fn inside(&self, k: usize) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut j = k + 1;
        while j < self.records.len() && self.records[j].in_value {
            out.push((self.records[j].start, self.records[j].end));
            j += 1;
        }
        out
    }

    /// The stretches of node `k`'s value, `len` bytes long, between the
    /// references inside it, as byte offsets of [`Document::value`]: one more
    /// stretch than there are references, reference `i` coming after stretch
    /// `i`. A value with no reference inside it is one stretch, found without
    /// reading the value.
    fn stretches(&self, k: usize, input: &[u8], len: usize) -> Vec<(usize, usize)> {
        let references = self.inside(k);
        if references.is_empty() {
            return vec![(0, len)];
        }
        let chars = collapsed(Characters::new(self.runs_of(k), input, &self.table, self.version), self.records[k].collapsed);
        stretches(chars, &references)
    }

    /// The value of node `k`: an attribute's value, a text's characters, a
    /// comment's text or an instruction's data; an element and an entity
    /// reference have none. A character reference or a predefined entity in
    /// it gives its character, a reference to any other entity is kept as
    /// written, its line ends are normalized, and an attribute's whitespace
    /// normalized. `input` is the bytes from which the document was read. A
    /// value that those bytes, or a text the reader keeps once, spell byte
    /// for byte is borrowed from them.
    ///
    /// # Panics
    ///
    /// `k` past the last node, or `input` other than the bytes read.
    #[must_use]
    pub fn value<'a>(&'a self, k: usize, input: &'a [u8]) -> Cow<'a, str> {
        match self.spelled(k, input) {
            Some(text) => Cow::Borrowed(text),
            None => Cow::Owned(self.decoded(k, input).text),
        }
    }

    /// For each byte of node `k`'s value, as [`Document::value`] reads it
    /// from `input`, the bytes of the file from which it came. A character a
    /// reference made comes from the reference. Each byte of a value the DTD
    /// gives by default has the empty span at its element's start.
    ///
    /// # Panics
    ///
    /// `k` past the last node, or `input` other than the bytes read.
    #[must_use]
    pub fn spans(&self, k: usize, input: &[u8]) -> Vec<(usize, usize)> {
        self.decoded(k, input).spans
    }

    /// Node `k`'s value read back from its runs, collapsed where the reader
    /// collapsed it.
    fn decoded(&self, k: usize, input: &[u8]) -> Decoded {
        let decoded = decode(self.runs_of(k), input, &self.table, self.version);
        if self.records[k].collapsed { decoded.collapse() } else { decoded }
    }

    /// A walk over node `k`'s value, as [`Document::value`] reads it from
    /// `input`, that finds the bytes of the file from which each of its
    /// bytes came.
    fn placer<'a>(&'a self, k: usize, input: &'a [u8]) -> Placer<impl Iterator<Item = ((usize, usize), char)> + 'a> {
        let chars = Characters::new(self.runs_of(k), input, &self.table, self.version);
        Placer::new(collapsed(chars, self.records[k].collapsed))
    }

    /// Node `k`'s value where it is empty, or where one run of `input` or of
    /// the table contains it byte for byte.
    fn spelled<'a>(&'a self, k: usize, input: &'a [u8]) -> Option<&'a str> {
        let run = match self.runs_of(k) {
            [] => return Some(""),
            [run] if !self.records[k].collapsed => run,
            _ => return None,
        };
        let bytes = match run.from {
            RunFrom::Input => input.get(run.start..run.end)?,
            RunFrom::Table => self.table.get(run.start..run.end)?,
            RunFrom::Char => return None,
        };
        if !unchanged(bytes, run.from, run.rule, self.version) {
            return None;
        }
        Some(std::str::from_utf8(bytes).expect("a run covers whole characters"))
    }

    /// The steps of every node's path, as lxml's `getpath` writes one with
    /// the names as written. An element's step is its name, a text's is
    /// `text()`, a comment's is `comment()` and an instruction's is
    /// `processing-instruction('target')`; a reference's is `reference()`,
    /// TREX's own, since XPath has no step for one. Where a node has a
    /// sibling of the same kind and name, its step ends with `[n]`, its
    /// position among them from 1. An attribute's step is `@name`, after its element's
    /// path, and a reference inside an attribute's value has the attribute's
    /// path. A text of whitespace alone counts among the texts. `input` is
    /// the bytes from which the document was read. Node `k`'s path is
    /// `Steps::path(&steps, k + 1)`, since node 0 of the steps is the root.
    /// The steps are counted first and written into stores that can spill.
    /// The open elements, with how many of their children have each label,
    /// go to the spill folder a block at a time when the memory available
    /// has no room. A label is written to the text once while the memory has
    /// room for the table of labels. After that, a new label is written each
    /// time it occurs.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` has a value it does not take, as
    /// [`ReadError::Invalid`], or a spill file the system would not make,
    /// write or read, as [`ReadError::Refused`].
    pub fn steps(&self, input: &[u8]) -> Result<Arc<Steps>, ReadError> {
        Ok(self.steps_with(input, &Placement::Measured)?)
    }

    /// [`Document::steps`], with `place` deciding where the stores are kept.
    pub(crate) fn steps_with(&self, input: &[u8], place: &Placement) -> Result<Arc<Steps>, SpillError> {
        self.steps_in_blocks(input, place, BLOCK)
    }

    /// [`Document::steps_with`], with the open elements going to the spill
    /// folder `block` levels at a time.
    fn steps_in_blocks(&self, input: &[u8], place: &Placement, block: usize) -> Result<Arc<Steps>, SpillError> {
        let mut label = String::new();
        let mut table = LabelTable::new(place);
        for k in 0..self.len() {
            if self.records[k].in_value {
                continue;
            }
            self.label_into(k, input, &mut label);
            table.count(&label)?;
        }
        let mut steps = StepsWriter::new(self.len(), table, place)?;
        let label_of = |k: usize| {
            let mut out = String::new();
            self.label_into(k, input, &mut out);
            out
        };
        // The labels past memory, each open element's the newest run.
        let mut stack = NameStack::new(place, block);
        // A child alone with its label keeps no number. Entry k + 1 of the
        // steps is node k's.
        let close = |level: Level, steps: &mut StepsWriter, stack: &mut NameStack| -> Result<(), SpillError> {
            for (count, first) in level.labels.into_values() {
                if count == 1 {
                    steps.renumber(first, 0);
                }
            }
            if let Some(start) = level.run {
                let run = stack.take(start)?;
                number(&run, |entry| Ok::<_, SpillError>(label_of(entry - 1)), |entry, nth| steps.renumber(entry, nth))?;
            }
            Ok(())
        };
        let mut open = OpenLevels::new(place, block);
        // The entry of the attribute read last, whose path a reference
        // inside its value has.
        let mut attribute = Steps::ROOT;
        for (k, node) in self.records.iter().enumerate() {
            while open.last().is_some_and(|element| element != node.parent) {
                let level = open.pop(label_of)?.expect("an element is open");
                close(level, &mut steps, &mut stack)?;
            }
            if node.in_value {
                steps.bare(attribute);
                continue;
            }
            let above = if node.parent == NO_PARENT { Steps::ROOT } else { node.parent + 1 };
            self.label_into(k, input, &mut label);
            if node.kind == Kind::Attribute {
                steps.push(above, &label, 0);
                attribute = k + 1;
                continue;
            }
            let numbered = open.last_mut().expect("the document is open").number(&label, k + 1, &mut stack)?;
            steps.push(above, &label, numbered);
            if node.kind == Kind::Element {
                open.push(k)?;
            }
        }
        while let Some(level) = open.pop(label_of)? {
            close(level, &mut steps, &mut stack)?;
        }
        Ok(Arc::new(steps.finish()?))
    }

    /// Writes node `k`'s step label into `out`, replacing what was there: an
    /// element's name, `@name` for an attribute, `text()`, `comment()`,
    /// `processing-instruction('target')`, or `reference()`.
    fn label_into(&self, k: usize, input: &[u8], out: &mut String) {
        out.clear();
        let node = self.node(k, input);
        let named = node.name().unwrap_or("");
        match node.kind() {
            Kind::Element => out.push_str(named),
            Kind::Attribute => {
                out.push('@');
                out.push_str(named);
            }
            Kind::Text => out.push_str("text()"),
            Kind::Comment => out.push_str("comment()"),
            Kind::Reference => out.push_str("reference()"),
            Kind::Instruction => {
                out.push_str("processing-instruction('");
                out.push_str(named);
                out.push_str("')");
            }
        }
    }
}

/// The labels of an element's children read so far. Each label maps to how
/// many of the children have it and the first one's entry in the steps.
/// Attributes are not counted as children.
type Labels = HashMap<String, (u64, usize)>;

/// An open element whose children are being read: the element, the labels
/// of its children kept in memory, and where its labels past memory start
/// on the stack of names once one has gone there.
#[derive(Debug, PartialEq)]
struct Level {
    element: usize,
    labels: Labels,
    /// Whether the memory available had no room when it was last read, so
    /// new labels go to the stack of names.
    full: bool,
    run: Option<usize>,
}

impl Level {
    /// The level of `element`, with no children yet.
    fn new(element: usize) -> Level {
        Level { element, labels: Labels::new(), full: false, run: None }
    }

    /// The number of the child whose label is `label` and whose entry in the
    /// steps is `entry`, among the children with that label so far. A label
    /// kept in memory counts from 1. A label past memory goes on `names` and
    /// gives 0, and the element's close numbers it. The memory available is
    /// read each time the labels kept fill another block, from the first
    /// full block on.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` has a value it does not take, or the stack's file could
    /// not be made, reserved or written.
    fn number(&mut self, label: &str, entry: usize, names: &mut NameStack) -> Result<u64, SpillError> {
        if let Some((count, _)) = self.labels.get_mut(label) {
            *count += 1;
            return Ok(*count);
        }
        let kept = self.labels.len();
        if !self.full && kept >= names.block() && kept.is_multiple_of(names.block()) {
            self.full = !names.room(size_of::<(String, (u64, usize))>())?;
        }
        if !self.full {
            self.labels.insert(label.to_string(), (1, entry));
            return Ok(1);
        }
        self.run.get_or_insert(names.len());
        names.push(label, entry)?;
        Ok(0)
    }
}

/// A record of an open element's level that went to the spill folder. A
/// level goes as one record for each label of its children, with the first
/// child's entry with that label and how many children have it. Then comes
/// one record giving where its labels past memory start, or `u64::MAX`, and
/// 1 where new labels go past memory. Last comes one record with the element
/// and how many labels it has.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct LevelRecord {
    pub(crate) first: u64,
    pub(crate) count: u64,
}

/// The open elements whose children are being read, the document first, each
/// with the labels of its children. The newest levels are kept in memory.
/// Each time the levels in memory fill another block, the memory available
/// is read. Where it has no room for another block, every level in memory
/// but the newest block goes to a file in the spill folder. The levels come
/// back a block at a time as the elements close.
struct OpenLevels {
    /// The levels in memory, the newest last. While the file holds a level,
    /// at least one level is here.
    top: Vec<Level>,
    /// The levels that went to the file, as records.
    filed: Stack<LevelRecord>,
    /// How many levels went to the file.
    levels: usize,
    /// Where the file goes, and how the memory available is read.
    place: Placement,
    /// How many levels make a block.
    block: usize,
}

impl OpenLevels {
    /// The document's level alone. Older levels go where `place` says,
    /// `block` levels at a time.
    fn new(place: &Placement, block: usize) -> OpenLevels {
        OpenLevels { top: vec![Level::new(NO_PARENT)], filed: Stack::with_block(place, block), levels: 0, place: place.clone(), block }
    }

    /// The newest level's element.
    fn last(&self) -> Option<usize> {
        self.top.last().map(|level| level.element)
    }

    /// The newest level, to change.
    fn last_mut(&mut self) -> Option<&mut Level> {
        self.top.last_mut()
    }

    /// Adds a level for `element`, with no children yet.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` has a value it does not take, or the file could not be
    /// made, reserved or written.
    fn push(&mut self, element: usize) -> Result<(), SpillError> {
        self.top.push(Level::new(element));
        if self.top.len() >= 2 * self.block && self.top.len().is_multiple_of(self.block) && !self.room()? {
            self.spill()?;
        }
        Ok(())
    }

    /// Takes the newest level off. Where that empties the memory and the file
    /// holds a level, the file's newest block of levels comes back. `label`
    /// gives a node's label, so each label is read again from its first
    /// child.
    ///
    /// # Errors
    ///
    /// The file could not be read.
    fn pop(&mut self, label: impl Fn(usize) -> String) -> Result<Option<Level>, SpillError> {
        let popped = self.top.pop();
        if self.top.is_empty() && self.levels > 0 {
            let back = self.block.min(self.levels);
            let mut levels = Vec::with_capacity(back);
            for _ in 0..back {
                let element = self.filed.pop()?.expect("a level's record");
                let past = self.filed.pop()?.expect("a level's record of its labels past memory");
                let mut labels = Labels::with_capacity(element.count as usize);
                for _ in 0..element.count {
                    let child = self.filed.pop()?.expect("a label's record");
                    labels.insert(label(child.first as usize - 1), (child.count, child.first as usize));
                }
                let run = (past.first != u64::MAX).then_some(past.first as usize);
                levels.push(Level { element: element.first as usize, labels, full: past.count == 1, run });
            }
            levels.reverse();
            self.levels -= back;
            self.top = levels;
        }
        Ok(popped)
    }

    /// Whether the memory available has room for another block of levels,
    /// each as large as those of the newest block.
    fn room(&self) -> Result<bool, SpillError> {
        let newest = &self.top[self.top.len() - self.block..];
        let block: usize = newest.iter().map(|level| level_bytes(&level.labels)).sum();
        self.place.holds(block as u64)
    }

    /// Writes every level in memory but the newest block to the file, the
    /// oldest first.
    fn spill(&mut self) -> Result<(), SpillError> {
        let out = self.top.len() - self.block;
        for level in self.top.drain(..out) {
            for &(count, first) in level.labels.values() {
                self.filed.push(LevelRecord { first: first as u64, count })?;
            }
            self.filed.push(LevelRecord { first: level.run.map_or(u64::MAX, |run| run as u64), count: u64::from(level.full) })?;
            self.filed.push(LevelRecord { first: level.element as u64, count: level.labels.len() as u64 })?;
            self.levels += 1;
        }
        Ok(())
    }
}

/// The bytes a level takes in memory: its slot on the stack, its map's
/// slots, and its labels' text.
fn level_bytes(labels: &Labels) -> usize {
    size_of::<Level>() + labels.capacity() * size_of::<(String, (u64, usize))>() + labels.keys().map(String::capacity).sum::<usize>()
}

/// Which of a node's texts a head token reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// Its name: an element's or an attribute's, or an instruction's target.
    Name,
    /// Its value: an attribute's, a text's, a comment's, or an instruction's
    /// data.
    Value,
    /// The name in an element's end tag.
    Close,
}

/// What the cut makes, in the order it makes it.
enum Piece {
    /// A head token of `kind` over `start..end`, reading `part` of the node
    /// `node`; the standard cut's tokens over the node's value follow it
    /// where `inner`.
    Head { kind: ValueKind, start: usize, end: usize, node: usize, part: Part, inner: bool },
    /// A reference token over `start..end` inside the value of the attribute
    /// before it, reading the reference node `node`: it is written among the
    /// tokens of that value.
    Inside { start: usize, end: usize, node: usize },
    /// The end of an element, after its content and after its end tag's
    /// name where it has an end tag.
    Ended,
    /// Markup the standard cut reads: the XML declaration or the document
    /// type declaration.
    Markup { start: usize, end: usize },
}

/// Gives `each` what the cut makes of `doc`, in order: each node's head
/// tokens, an element's end tag's name after its content and then the
/// element's end, and the declaration and the document type declaration
/// where they are. A reference inside an attribute's value comes after the
/// attribute's value, as a piece of its own. A defaulted attribute, which
/// has no bytes, and a text of whitespace alone make none. The elements
/// whose content is being read are kept on a stack, which goes where `place`
/// says once the memory available has no room for it.
///
/// # Errors
///
/// What `each` returns, or the stack could not go to a spill file or come
/// back from it, as `each`'s error type takes a [`SpillError`].
fn pieces<E: From<SpillError>>(doc: &Document, place: &Placement, mut each: impl FnMut(Piece) -> Result<(), E>) -> Result<(), E> {
    let markup: Vec<(usize, usize)> = doc.declaration.into_iter().chain(doc.doctype).collect();
    let mut next_markup = 0;
    // The elements whose content is being read, innermost last.
    let mut open: Stack<u64> = Stack::new(place);
    for (k, node) in doc.records.iter().enumerate() {
        while let Some(&(start, end)) = markup.get(next_markup).filter(|m| m.0 < node.start) {
            each(Piece::Markup { start, end })?;
            next_markup += 1;
        }
        while let Some(&top) = open.last() {
            if top as usize == node.parent {
                break;
            }
            open.pop()?;
            ended(doc, top as usize, &mut each)?;
        }
        let named = node.name.from != Text::NONE;
        let name = || Piece::Head { kind: ValueKind::Name, start: node.name_start, end: node.name_end, node: k, part: Part::Name, inner: false };
        match node.kind {
            Kind::Element => {
                if named {
                    each(name())?;
                }
                open.push(k as u64)?;
            }
            Kind::Attribute if node.defaulted => {}
            Kind::Attribute => {
                if named {
                    each(name())?;
                }
                let inner = node.len > 0;
                each(Piece::Head { kind: ValueKind::Str, start: node.value_start, end: node.value_end, node: k, part: Part::Value, inner })?;
            }
            Kind::Text if node.blank => {}
            Kind::Text => each(Piece::Head { kind: ValueKind::Str, start: node.start, end: node.end, node: k, part: Part::Value, inner: true })?,
            Kind::Comment => {
                let inner = node.len > 0;
                each(Piece::Head { kind: ValueKind::Comment, start: node.start, end: node.end, node: k, part: Part::Value, inner })?;
            }
            Kind::Instruction => {
                if named {
                    each(name())?;
                }
                if node.len > 0 {
                    each(Piece::Head { kind: ValueKind::Str, start: node.value_start, end: node.value_end, node: k, part: Part::Value, inner: true })?;
                }
            }
            Kind::Reference if node.in_value => each(Piece::Inside { start: node.start, end: node.end, node: k })?,
            Kind::Reference => each(Piece::Head { kind: ValueKind::Reference, start: node.start, end: node.end, node: k, part: Part::Name, inner: false })?,
        }
    }
    while let Some(top) = open.pop()? {
        ended(doc, top as usize, &mut each)?;
    }
    for &(start, end) in &markup[next_markup..] {
        each(Piece::Markup { start, end })?;
    }
    Ok(())
}

/// Gives `each` the end of the element `element`: its end tag's name where
/// it has an end tag, then the element's end.
///
/// # Errors
///
/// What `each` returns.
fn ended<E>(doc: &Document, element: usize, each: &mut impl FnMut(Piece) -> Result<(), E>) -> Result<(), E> {
    let node = &doc.records[element];
    if node.close.from != Text::NONE {
        each(Piece::Head { kind: ValueKind::Endtag, start: node.close_start, end: node.close_end, node: element, part: Part::Close, inner: false })?;
    }
    each(Piece::Ended)
}

/// What a reading carries of the document it cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct XmlLayout {
    /// The version by which the document is read.
    pub version: Version,
    /// How deep the elements nest, the root counting one.
    pub depth: u64,
    /// The elements.
    pub elements: u128,
}

impl XmlLayout {
    fn of(doc: &Document) -> XmlLayout {
        let elements = doc.records.iter().filter(|n| n.kind == Kind::Element).count() as u128;
        XmlLayout { version: doc.version, depth: doc.depth, elements }
    }
}

/// The layout detection gives `bytes` where they are an XML document: their
/// first byte past a byte order mark and whitespace opens markup, and they
/// read whole, their entities summed ([`summarize`]).
///
/// # Errors
///
/// A failure of the spill store, which says nothing about the bytes: a setting it
/// does not take, a count it did not meet, or what the system refused it, the
/// memory for a store or a spill file it would not make, write or read. The
/// bytes may be XML all the same.
pub fn layout(bytes: &[u8]) -> Result<Option<XmlLayout>, ReadError> {
    let body = match bytes.strip_prefix(b"\xEF\xBB\xBF") {
        Some(rest) => rest,
        None => bytes,
    };
    if body.trim_ascii_start().first() != Some(&b'<') {
        return Ok(None);
    }
    match summarized(bytes)? {
        Ok(summary) => Ok(Some(XmlLayout { version: summary.version, depth: summary.depth, elements: summary.elements })),
        Err(why) => {
            crate::trace::event(format_args!("xml: the bytes refused as an XML document: {why}"));
            Ok(None)
        }
    }
}

/// The fold of an element: its name as written and its namespace, the line
/// containing its start tag, its depth, its bytes, its child elements, its
/// attributes, the names of those the DTD gives it by default, and its path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ElementFold<'a> {
    pub name: &'a str,
    pub namespace: Option<&'a str>,
    pub line: u64,
    pub depth: u64,
    pub bytes: usize,
    /// Its child elements, as Python's `len(element)` counts them.
    pub len: usize,
    /// Its attributes, the ones the DTD gives it by default among them.
    pub keys: usize,
    /// The attributes the DTD gives it by default, which have no bytes.
    pub defaulted: Defaulted<'a>,
    pub path: PathRef<'a>,
}

/// The fold of an attribute: its name as written and its namespace, its
/// depth, its bytes from its name to its value's closing quote, and its path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AttributeFold<'a> {
    pub name: &'a str,
    pub namespace: Option<&'a str>,
    pub depth: u64,
    pub bytes: usize,
    pub path: PathRef<'a>,
}

/// The fold of a reference kept as written: its entity's name, its depth,
/// its own bytes, the bytes its entity's text takes with every reference in
/// it replaced, and its path. An entity TREX does not read has no replaced
/// length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReferenceFold<'a> {
    pub name: &'a str,
    pub depth: u64,
    pub bytes: usize,
    pub replaced: Option<Replaced>,
    pub path: PathRef<'a>,
}

/// What a unit of the cut folds to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fold<'a> {
    Element(ElementFold<'a>),
    Attribute(AttributeFold<'a>),
    Reference(ReferenceFold<'a>),
}

/// The names of the attributes the DTD gives an element by default, which
/// an element's fold reads from the cut's text table.
#[derive(Clone, Copy, Default)]
pub struct Defaulted<'a> {
    names: &'a [Text],
    table: &'a [u8],
    bytes: &'a [u8],
}

impl<'a> Defaulted<'a> {
    /// The names, in the order in which the DTD gives them.
    pub fn iter(&self) -> impl Iterator<Item = &'a str> + 'a {
        let (table, bytes) = (self.table, self.bytes);
        self.names.iter().map(move |name| name.read(table, bytes).expect("a defaulted attribute has a name"))
    }

    /// How many names there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.names.len()
    }

    /// Whether there is no name.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }
}

impl PartialEq for Defaulted<'_> {
    /// Two lists are equal when their names are, in order.
    fn eq(&self, other: &Defaulted<'_>) -> bool {
        self.iter().eq(other.iter())
    }
}

impl Eq for Defaulted<'_> {}

impl std::fmt::Debug for Defaulted<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

/// An element's fold as its store keeps it. Its fields have a fixed layout in
/// memory, and its name and namespace are [`Text`]s. The names of the
/// attributes the DTD gives it by default are a span of every element's
/// names, kept one element after another. Its path is kept as the number of
/// its node in the tree of steps.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ElementRecord {
    pub(crate) name: Text,
    pub(crate) namespace: Text,
    pub(crate) bytes: u64,
    pub(crate) len: u64,
    pub(crate) keys: u64,
    pub(crate) path: u64,
    /// Where the element's defaulted names start among every element's.
    pub(crate) defaulted_at: u64,
    /// How many defaulted names the element has.
    pub(crate) defaulted: u32,
    pub(crate) line: u64,
    pub(crate) depth: u64,
}

/// An attribute's fold as its store keeps it. Its fields have a fixed layout
/// in memory, its name and namespace are [`Text`]s, and its path is kept as
/// the number of its node in the tree of steps.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AttributeRecord {
    pub(crate) name: Text,
    pub(crate) namespace: Text,
    pub(crate) bytes: u64,
    pub(crate) path: u64,
    pub(crate) depth: u64,
}

/// A reference's fold as its store keeps it. Its fields have a fixed layout in
/// memory, its name is a [`Text`], and its path is kept as the number of its
/// node in the tree of steps. Its replaced length is the `u128` of its two
/// halves where `measured` is 1, past a `u128` where 2, and none where 0, for
/// an entity TREX does not read.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ReferenceRecord {
    pub(crate) name: Text,
    pub(crate) replaced_low: u64,
    pub(crate) replaced_high: u64,
    pub(crate) bytes: u64,
    pub(crate) path: u64,
    pub(crate) depth: u64,
    pub(crate) measured: u8,
}

impl ReferenceRecord {
    /// The record's replaced length, as its fold gives it.
    fn replaced(&self) -> Option<Replaced> {
        match self.measured {
            1 => Some(Replaced::Bytes(u128::from(self.replaced_high) << 64 | u128::from(self.replaced_low))),
            2 => Some(Replaced::PastU128),
            _ => None,
        }
    }
}

/// The folds of the partition of the XML cut, or of one of its layers, with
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
    /// Each element's record, and every element's defaulted names one after
    /// another.
    Elements { records: Store<ElementRecord>, defaulted: Store<Text> },
    Attributes(Store<AttributeRecord>),
    References(Store<ReferenceRecord>),
}

impl Folds {
    /// The folds of elements, with every element's defaulted names.
    fn elements(records: Store<ElementRecord>, defaulted: &Store<Text>, texts: &Texts, steps: &Arc<Steps>) -> supertoken::Folds {
        let kept = Kept::Elements { records, defaulted: defaulted.clone() };
        supertoken::Folds::Xml(Folds { kept, texts: texts.clone(), steps: Arc::clone(steps) })
    }

    /// The folds of attributes.
    fn attributes(records: Store<AttributeRecord>, texts: &Texts, steps: &Arc<Steps>) -> supertoken::Folds {
        supertoken::Folds::Xml(Folds { kept: Kept::Attributes(records), texts: texts.clone(), steps: Arc::clone(steps) })
    }

    /// The folds of references kept as written.
    fn references(records: Store<ReferenceRecord>, texts: &Texts, steps: &Arc<Steps>) -> supertoken::Folds {
        supertoken::Folds::Xml(Folds { kept: Kept::References(records), texts: texts.clone(), steps: Arc::clone(steps) })
    }

    /// How many folds there are, one for each unit.
    #[must_use]
    pub fn len(&self) -> usize {
        match &self.kept {
            Kept::Elements { records, .. } => records.len(),
            Kept::Attributes(store) => store.len(),
            Kept::References(store) => store.len(),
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
        let name = |text: &Text| self.texts.get(text, bytes).expect("an element, an attribute or a reference has a name");
        Some(match &self.kept {
            Kept::Elements { records, defaulted } => {
                let record = records.get(k)?;
                let at = record.defaulted_at as usize;
                Fold::Element(ElementFold {
                    name: name(&record.name),
                    namespace: self.texts.get(&record.namespace, bytes),
                    line: record.line,
                    depth: record.depth,
                    bytes: record.bytes as usize,
                    len: record.len as usize,
                    keys: record.keys as usize,
                    defaulted: Defaulted { names: &defaulted[at..at + record.defaulted as usize], table: self.texts.table(), bytes },
                    path: self.steps.path_ref(record.path as usize),
                })
            }
            Kept::Attributes(store) => {
                let record = store.get(k)?;
                Fold::Attribute(AttributeFold {
                    name: name(&record.name),
                    namespace: self.texts.get(&record.namespace, bytes),
                    depth: record.depth,
                    bytes: record.bytes as usize,
                    path: self.steps.path_ref(record.path as usize),
                })
            }
            Kept::References(store) => {
                let record = store.get(k)?;
                Fold::Reference(ReferenceFold {
                    name: name(&record.name),
                    depth: record.depth,
                    bytes: record.bytes as usize,
                    replaced: record.replaced(),
                    path: self.steps.path_ref(record.path as usize),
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
            (Fold::Element(e), UnitField::Len) => e.len as f64,
            (Fold::Element(e), UnitField::Keys) => e.keys as f64,
            (Fold::Element(e), UnitField::Depth) => e.depth as f64,
            (Fold::Element(e), UnitField::Bytes) => e.bytes as f64,
            (Fold::Element(e), UnitField::Line) => e.line as f64,
            (Fold::Attribute(a), UnitField::Len) => a.name.chars().count() as f64,
            (Fold::Attribute(a), UnitField::Depth) => a.depth as f64,
            (Fold::Attribute(a), UnitField::Bytes) => a.bytes as f64,
            (Fold::Reference(r), UnitField::Depth) => r.depth as f64,
            (Fold::Reference(r), UnitField::Bytes) => r.bytes as f64,
            (Fold::Reference(r), UnitField::Replaced) => match r.replaced? {
                Replaced::Bytes(bytes) => bytes as f64,
                Replaced::PastU128 => f64::INFINITY,
            },
            // An end tag closes an element, a quote an attribute and a
            // semicolon a reference, so none has a tail.
            (_, UnitField::Tail) => 0.0,
            _ => return None,
        };
        Some(v)
    }

    /// The fold's path.
    #[must_use]
    pub fn path(&self) -> PathRef<'a> {
        match self {
            Fold::Element(e) => e.path,
            Fold::Attribute(a) => a.path,
            Fold::Reference(r) => r.path,
        }
    }

    /// The name of the element or the attribute as written, or the name of
    /// the entity a reference names.
    #[must_use]
    pub fn name(&self) -> &'a str {
        match self {
            Fold::Element(e) => e.name,
            Fold::Attribute(a) => a.name,
            Fold::Reference(r) => r.name,
        }
    }

    /// The namespace name the element's or the attribute's name is in; a
    /// reference's name is in none.
    #[must_use]
    pub fn namespace(&self) -> Option<&'a str> {
        match self {
            Fold::Element(e) => e.namespace,
            Fold::Attribute(a) => a.namespace,
            Fold::Reference(_) => None,
        }
    }

    /// The attributes the DTD gives an element by default.
    #[must_use]
    pub fn defaulted(&self) -> Defaulted<'a> {
        match self {
            Fold::Element(e) => e.defaulted,
            Fold::Attribute(_) | Fold::Reference(_) => Defaulted::default(),
        }
    }

    /// The type a unit's value has: an attribute's is a string.
    #[must_use]
    pub fn kind(&self) -> Option<&'static str> {
        match self {
            Fold::Element(_) | Fold::Reference(_) => None,
            Fold::Attribute(_) => Some("string"),
        }
    }
}

/// What a listing shows of a unit's fold, as `name=value` pairs: the path,
/// the name and its namespace, an element's line, child elements,
/// attributes and defaulted attributes, an attribute's type, the depth and
/// the bytes, and a reference's replaced length where its entity is read.
#[must_use]
pub fn fold_pairs(fold: &Fold<'_>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let pair = |name: &str, value: String| (name.to_string(), value);
    out.push(pair("path", fold.path().to_string()));
    out.push(pair("name", fold.name().to_string()));
    if let Some(namespace) = fold.namespace() {
        out.push(pair("namespace", namespace.to_string()));
    }
    match fold {
        Fold::Element(e) => {
            out.push(pair("line", e.line.to_string()));
            out.push(pair("len", e.len.to_string()));
            out.push(pair("keys", e.keys.to_string()));
            if !e.defaulted.is_empty() {
                out.push(pair("defaulted", e.defaulted.iter().collect::<Vec<_>>().join(",")));
            }
            out.push(pair("depth", e.depth.to_string()));
            out.push(pair("bytes", e.bytes.to_string()));
        }
        Fold::Attribute(a) => {
            out.push(pair("type", "string".to_string()));
            out.push(pair("depth", a.depth.to_string()));
            out.push(pair("bytes", a.bytes.to_string()));
        }
        Fold::Reference(r) => {
            out.push(pair("depth", r.depth.to_string()));
            out.push(pair("bytes", r.bytes.to_string()));
            if let Some(replaced) = r.replaced {
                out.push(pair("replaced", replaced.to_string()));
            }
        }
    }
    out
}

/// The cut over an XML document.
///
/// # Errors
///
/// Bytes that are not an XML document, or a spill file the system would not
/// make, write or read, as [`parse`] says them.
pub fn cut(input: &CutInput) -> Result<Cutting, ReadError> {
    cut_as(input.bytes, input.shapes)
}

/// The cut over `bytes` read as an XML document: a token for each name and
/// value, the standard cut's tokens after a string's or a comment's head
/// over its text, and the standard cut's over the XML declaration and the
/// document type declaration; the root element as the partition; the other
/// elements as records, the attributes as members and the text's own
/// groupings as layers.
///
/// # Errors
///
/// Bytes that are not an XML document, or a spill file the system would not
/// make, write or read, as [`parse`] says them.
pub fn cut_as(bytes: &[u8], shapes: &ShapeSet) -> Result<Cutting, ReadError> {
    let doc = parse(bytes)?;
    Ok(cut_document(bytes, shapes, &doc, &Placement::Measured)?)
}

/// Where the value of each namespace declaration in `doc` is spelled byte for
/// byte in `bytes`: the namespace name, and where it starts inside the
/// declaration's quotes. The first declaration of a name is kept.
fn declared_namespaces(doc: &Document, bytes: &[u8]) -> HashMap<String, usize> {
    let mut spelled: HashMap<String, usize> = HashMap::new();
    for node in doc.nodes(bytes) {
        if node.kind() != Kind::Attribute || node.defaulted() || !node.name().is_some_and(declares_namespace) {
            continue;
        }
        let value = node.value();
        let start = node.value_start() + 1;
        if !spelled.contains_key(value.as_ref()) && start.checked_add(value.len()).and_then(|end| bytes.get(start..end)) == Some(value.as_bytes()) {
            spelled.insert(value.into_owned(), start);
        }
    }
    spelled
}

/// Where `node`'s name and namespace are kept. The name is the span of the
/// bytes that spell it, or else its copy, and an empty name where the node
/// has none. The namespace is the span of a declaration's value that spells
/// it, from `declared`, or else its copy, kept once for each different
/// namespace.
fn names_of(texts: &mut TextsBuilder, bytes: &[u8], node: &Node<'_>, declared: &HashMap<String, usize>) -> (Text, Text) {
    let name = match (node.name(), node.name_span()) {
        (Some(name), Some((start, _))) => texts.text(bytes, start, name),
        _ => texts.text(bytes, node.start(), ""),
    };
    let namespace = node.namespace();
    (name, texts.optional(bytes, namespace.and_then(|uri| declared.get(uri).copied()), namespace))
}

/// The cut over a document already read. Each structure it makes is counted
/// first, then written into a store made at its count, in memory or in the
/// spill folder as `place` decides for its size.
///
/// # Errors
///
/// A store or a working stack could not be kept in the spill folder.
fn cut_document(bytes: &[u8], shapes: &ShapeSet, doc: &Document, place: &Placement) -> Result<Cutting, SpillError> {
    let steps = doc.steps_with(bytes, place)?;
    let mut texts = TextsBuilder::default();
    let CutFolds {
        partition: (roots, root_folds),
        records: (records, record_folds),
        members: (members, member_folds),
        references: (references, reference_folds),
        defaulted,
    } = cut_folds(bytes, doc, &mut texts, place)?;
    let (tokens, text) = cut_tokens(bytes, shapes, doc, place)?;
    let texts = texts.finish();
    let layers = vec![
        Layer::new("records", records, Folds::elements(record_folds, &defaulted, &texts, &steps)),
        Layer::new("members", members, Folds::attributes(member_folds, &texts, &steps)),
        Layer::new("references", references, Folds::references(reference_folds, &texts, &steps)),
        Layer::new("text", text, supertoken::Folds::None),
    ];
    Ok(Cutting {
        tokens: crate::repeats::Grammar::flat(tokens),
        supertokens: roots,
        folds: Folds::elements(root_folds, &defaulted, &texts, &steps),
        layers,
        layout: Some(Layout::Xml(XmlLayout::of(doc))),
        axes: None,
        notes: doc.notes(),
    })
}

/// What the cut folds: the units of its partition, its records and its
/// members, each with its folds, and every element's defaulted names, one
/// element after another.
struct CutFolds {
    partition: (Store<SuperToken>, Store<ElementRecord>),
    records: (Store<SuperToken>, Store<ElementRecord>),
    members: (Store<SuperToken>, Store<AttributeRecord>),
    references: (Store<SuperToken>, Store<ReferenceRecord>),
    defaulted: Store<Text>,
}

/// An element whose fold the cut is making. It has its node, where its fold
/// is among the partition's or the records', and how many child elements,
/// attributes and defaulted attributes it has so far. Its fields have a
/// fixed layout in memory, so the stack of them can go to a spill file.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct OpenFold {
    pub(crate) node: u64,
    pub(crate) index: u64,
    pub(crate) len: u64,
    pub(crate) keys: u64,
    pub(crate) defaulted: u64,
}

/// The cut's units of its partition, records and members, with their folds,
/// and every element's defaulted names. They are counted first, then
/// written into stores made at those counts. An element's counts of child
/// elements, attributes and defaulted attributes are written into its fold
/// once its content is read. Node `k`'s path is node `k + 1` of the
/// document's steps, since node 0 of the steps is the root.
///
/// # Errors
///
/// A store or the stack of elements could not be kept in the spill folder.
fn cut_folds(bytes: &[u8], doc: &Document, texts: &mut TextsBuilder, place: &Placement) -> Result<CutFolds, SpillError> {
    let (mut elements, mut members, mut defaulted, mut references) = (0usize, 0usize, 0usize, 0usize);
    for (k, node) in doc.records.iter().enumerate() {
        match node.kind {
            Kind::Element => elements += 1,
            Kind::Attribute if node.defaulted => {
                defaulted += 1;
                // A name the DTD gives has no bytes of its own, so it is a
                // copy. The copies are made first, in document order.
                if let Some(name) = doc.node(k, bytes).name() {
                    texts.copy(name);
                }
            }
            Kind::Attribute => members += 1,
            Kind::Reference => references += 1,
            Kind::Text | Kind::Comment | Kind::Instruction => {}
        }
    }
    let replaced: HashMap<&str, Replaced> = doc.kept.iter().map(|(name, replaced)| (name.as_str(), *replaced)).collect();
    let mut reference_units: UnitsWriter<ReferenceRecord> = UnitsWriter::new(references, place)?;
    // The root is the partition's one unit, and every other element is a
    // record.
    let mut partition: UnitsWriter<ElementRecord> = UnitsWriter::new(1, place)?;
    let mut records: UnitsWriter<ElementRecord> = UnitsWriter::new(elements.saturating_sub(1), place)?;
    let mut member_units: UnitsWriter<AttributeRecord> = UnitsWriter::new(members, place)?;
    let mut names: Writer<Text> = Writer::placed(defaulted, place)?;
    let declared = declared_namespaces(doc, bytes);
    // The elements whose content is being read, innermost last.
    let mut open: Stack<OpenFold> = Stack::new(place);
    for (k, node) in doc.records.iter().enumerate() {
        while let Some(&top) = open.last() {
            if top.node as usize == node.parent {
                break;
            }
            open.pop()?;
            close_fold(&mut partition, &mut records, top, doc.root);
        }
        match node.kind {
            Kind::Element => {
                if let Some(mut parent) = open.pop()? {
                    parent.len += 1;
                    open.push(parent)?;
                }
                let (name, namespace) = names_of(texts, bytes, &doc.node(k, bytes), &declared);
                let unit = SuperToken { start: node.start, end: node.end, depth: node.depth, role: Role::Record };
                let record = ElementRecord {
                    name,
                    namespace,
                    bytes: (node.end - node.start) as u64,
                    len: 0,
                    keys: 0,
                    path: (k + 1) as u64,
                    defaulted_at: names.len() as u64,
                    defaulted: 0,
                    line: node.line,
                    depth: node.depth,
                };
                let index = if k == doc.root { partition.push(unit, record) } else { records.push(unit, record) };
                open.push(OpenFold { node: k as u64, index: index as u64, len: 0, keys: 0, defaulted: 0 })?;
            }
            Kind::Attribute => {
                let mut element = open.pop()?.expect("an attribute comes after its element");
                element.keys += 1;
                if node.defaulted {
                    if let Some(name) = doc.node(k, bytes).name() {
                        names.push(texts.copy(name));
                        element.defaulted += 1;
                    }
                } else {
                    let (name, namespace) = names_of(texts, bytes, &doc.node(k, bytes), &declared);
                    member_units.push(
                        SuperToken { start: node.start, end: node.end, depth: node.depth, role: Role::Member },
                        AttributeRecord { name, namespace, bytes: (node.end - node.start) as u64, path: (k + 1) as u64, depth: node.depth },
                    );
                }
                open.push(element)?;
            }
            Kind::Reference => {
                let entity = doc.node(k, bytes).name().expect("a reference names its entity");
                let (replaced_low, replaced_high, measured) = match replaced.get(entity) {
                    Some(Replaced::Bytes(length)) => (*length as u64, (*length >> 64) as u64, 1),
                    Some(Replaced::PastU128) => (0, 0, 2),
                    None => (0, 0, 0),
                };
                reference_units.push(
                    SuperToken { start: node.start, end: node.end, depth: node.depth, role: Role::Reference },
                    ReferenceRecord {
                        name: texts.text(bytes, node.name_start, entity),
                        replaced_low,
                        replaced_high,
                        bytes: (node.end - node.start) as u64,
                        path: (k + 1) as u64,
                        depth: node.depth,
                        measured,
                    },
                );
            }
            Kind::Text | Kind::Comment | Kind::Instruction => {}
        }
    }
    while let Some(top) = open.pop()? {
        close_fold(&mut partition, &mut records, top, doc.root);
    }
    Ok(CutFolds {
        partition: partition.finish()?,
        records: records.finish()?,
        members: member_units.finish()?,
        references: reference_units.finish()?,
        defaulted: names.finish()?,
    })
}

/// Writes the counts of the element `top`, whose content is read, into its
/// fold: the partition's where it is the root, else the records'.
fn close_fold(partition: &mut UnitsWriter<ElementRecord>, records: &mut UnitsWriter<ElementRecord>, top: OpenFold, root: usize) {
    let folds = if top.node as usize == root { partition } else { records };
    folds.change(top.index as usize, |record| {
        record.len = top.len;
        record.keys = top.keys;
        record.defaulted = top.defaulted as u32;
    });
}

/// The cut's tokens and the units of its text layer. They are counted
/// first, then written into stores made at those counts. Every value is
/// lexed into one scratch for the whole cut.
///
/// # Errors
///
/// A store or a working stack could not be kept in the spill folder.
fn cut_tokens(bytes: &[u8], shapes: &ShapeSet, doc: &Document, place: &Placement) -> Result<(Store<Token>, Store<SuperToken>), SpillError> {
    let mut scratch = LexScratch::default();
    let (mut tokens, mut units) = (0usize, 0usize);
    pieces(doc, place, |piece| -> Result<(), SpillError> {
        let (t, u) = match piece {
            Piece::Head { node, inner: true, .. } => {
                let value = doc.value(node, bytes);
                let (mut t, mut u) = (1 + doc.inside(node).len(), 0);
                for (s, e) in doc.stretches(node, bytes, value.len()) {
                    let (words, groupings) = word_counts(&value.as_bytes()[s..e], shapes, place, &mut scratch)?;
                    (t, u) = (t + words, u + groupings);
                }
                (t, u)
            }
            Piece::Head { .. } => (1, 0),
            Piece::Markup { start, end } => word_counts(&bytes[start..end], shapes, place, &mut scratch)?,
            Piece::Inside { .. } | Piece::Ended => (0, 0),
        };
        tokens += t;
        units += u;
        Ok(())
    })?;
    let mut written: Writer<Token> = Writer::placed(tokens, place)?;
    let mut text: Writer<SuperToken> = Writer::placed(units, place)?;
    // The token of each open element's name, innermost last, for its end
    // tag's name to pair with.
    let mut opened: Stack<u64> = Stack::new(place);
    pieces(doc, place, |piece| -> Result<(), SpillError> {
        match piece {
            Piece::Head { kind, start, end, node, part, inner } => {
                let index = written.len();
                let mut token = Token::new(TokenKind::Json(kind), start, end);
                match part {
                    Part::Name if doc.records[node].kind == Kind::Element => opened.push(index as u64)?,
                    Part::Close => {
                        let open = *opened.last().expect("an end tag's element is open") as usize;
                        token.set_mate(Some(open));
                        written.update(open, |t| t.set_mate(Some(index)));
                    }
                    Part::Name | Part::Value => {}
                }
                written.push(token);
                if inner {
                    let n = &doc.records[node];
                    let value = doc.value(node, bytes);
                    let mut placer = doc.placer(node, bytes);
                    let references = doc.inside(node);
                    for (i, (s, e)) in doc.stretches(node, bytes, value.len()).into_iter().enumerate() {
                        let at = |a: usize, b: usize| placer.place(s + a, s + b, n.value_start, n.value_end);
                        words_written(&mut written, &mut text, &value.as_bytes()[s..e], shapes, place, &mut scratch, at)?;
                        if let Some(&(start, end)) = references.get(i) {
                            written.push(Token::new(TokenKind::Json(ValueKind::Reference), start, end));
                        }
                    }
                }
            }
            Piece::Inside { .. } => {}
            Piece::Ended => {
                opened.pop()?;
            }
            Piece::Markup { start, end } => words_written(&mut written, &mut text, &bytes[start..end], shapes, place, &mut scratch, |s, e| (start + s, start + e))?,
        }
        Ok(())
    })?;
    Ok((written.finish()?, text.finish()?))
}

/// The node a token reads and, for a head, the part of the node its value
/// is; none for a token of the declaration or the document type declaration.
type Owner = Option<(usize, Option<Part>)>;

/// Gives `each` what each of `tokens` reads, in order: the node and, for a
/// head, the part of the node its value is; the tokens of the declaration
/// and the document type declaration read none.
fn owners(tokens: &[Token], doc: &Document, place: &Placement, mut each: impl FnMut(Owner)) -> Result<(), ReadError> {
    let mut next = 0usize;
    // The span of the last head and the node it reads, which the standard
    // cut's tokens inside it read too.
    let mut current: Option<(usize, usize, usize)> = None;
    let inside = |t: &Token, current: Option<(usize, usize, usize)>| current.filter(|&(start, end, _)| t.start() >= start && t.end() <= end).map(|(_, _, node)| (node, None));
    let unmade = |t: &Token, kind: ValueKind| ReadError::Invalid(format!("a {} token at byte {} that the xml cut of these bytes does not make", kind.name(), t.start()));
    // Each head takes the next head token, and the tokens before that one
    // read the head before it.
    pieces(doc, place, |piece| -> Result<(), ReadError> {
        // A reference inside a value is among the value's tokens, and the
        // tokens after it read the value's head again.
        let (kind, start, end, node, part, in_value) = match piece {
            Piece::Head { kind, start, end, node, part, .. } => (kind, start, end, node, part, false),
            Piece::Inside { start, end, node } => (ValueKind::Reference, start, end, node, Part::Name, true),
            Piece::Markup { .. } | Piece::Ended => return Ok(()),
        };
        while let Some(t) = tokens.get(next) {
            next += 1;
            match t.kind {
                TokenKind::Json(found) if found == kind && t.start() == start && t.end() == end => {
                    if !in_value {
                        current = Some((start, end, node));
                    }
                    each(Some((node, Some(part))));
                    return Ok(());
                }
                TokenKind::Json(found) => return Err(unmade(t, found)),
                _ => each(inside(t, current)),
            }
        }
        Ok(())
    })?;
    for t in &tokens[next..] {
        if let TokenKind::Json(found) = t.kind {
            return Err(unmade(t, found));
        }
        each(inside(t, current));
    }
    Ok(())
}

/// The place of each of `tokens` in the document in `bytes`: the path of the
/// node it reads, an end tag's name its element's, a token inside a value
/// its value's.
///
/// # Errors
///
/// Bytes that are not an XML document, tokens other than the xml cut's
/// tokens of those bytes, or `TREX_SPILL` having a value it does not take, as
/// [`ReadError::Invalid`]; a store the system would not make, write or read,
/// as [`ReadError::Refused`].
pub fn places(tokens: &[Token], bytes: &[u8]) -> Result<Places, ReadError> {
    places_with(tokens, bytes, &Placement::Measured)
}

/// [`places`], with `place` deciding where each store is kept.
///
/// # Errors
///
/// What [`places`] reports.
pub(crate) fn places_with(tokens: &[Token], bytes: &[u8], place: &Placement) -> Result<Places, ReadError> {
    let doc = parse_with(bytes, place)?;
    let steps = doc.steps_with(bytes, place)?;
    let mut out = PlacesWriter::new(tokens.len(), false, place)?;
    owners(tokens, &doc, place, |owner| out.push(owner.map(|(node, _)| (node + 1, 0))))?;
    Ok(out.finish(steps)?)
}

/// A token whose node gives it no value.
const HEAD_NONE: u8 = 0;
/// A head whose value is its node's name.
const HEAD_NAME: u8 = 1;
/// A head whose value is its node's value.
const HEAD_VALUE: u8 = 2;

/// What a token of an XML reading reads for its value: its node, and
/// whether the value is the node's name, its value, or nothing. Its fields
/// have a fixed layout in memory, so a store of them can go to a spill file.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HeadAt {
    pub(crate) node: u64,
    pub(crate) part: u8,
}

/// What each token of an XML reading is worth, by its position in the
/// stream: a name's text, an attribute's, a text's or an instruction's value
/// as [`Document::value`] reads it, a comment's text, and the name of the
/// entity a reference names. Only a head has one. The document is kept with
/// what each token reads, in a store of one entry per token, and a value is
/// read back from the bytes when it is asked for.
#[derive(Clone, Debug)]
pub struct Values {
    doc: Document,
    heads: Store<HeadAt>,
}

impl Values {
    /// The value of the token at `index`, where it is a head, read from
    /// `input`, the bytes from which the document was read.
    #[must_use]
    pub fn get<'a>(&'a self, index: usize, input: &'a [u8]) -> Option<Cow<'a, str>> {
        let head = self.heads.get(index)?;
        let node = head.node as usize;
        match head.part {
            HEAD_NAME => self.doc.node(node, input).name().map(Cow::Borrowed),
            HEAD_VALUE => Some(self.doc.value(node, input)),
            _ => None,
        }
    }
}

/// The value of each of `tokens` in the document in `bytes`.
///
/// # Errors
///
/// Bytes that are not an XML document, tokens other than the xml cut's
/// tokens of those bytes, or `TREX_SPILL` having a value it does not take, as
/// [`ReadError::Invalid`]; a store the system would not make, write or read,
/// as [`ReadError::Refused`].
pub fn values(tokens: &[Token], bytes: &[u8]) -> Result<Values, ReadError> {
    values_with(tokens, bytes, &Placement::Measured)
}

/// [`values`], with `place` deciding where each store is kept.
///
/// # Errors
///
/// What [`values`] reports.
pub(crate) fn values_with(tokens: &[Token], bytes: &[u8], place: &Placement) -> Result<Values, ReadError> {
    let doc = parse_with(bytes, place)?;
    let mut heads: Writer<HeadAt> = Writer::placed(tokens.len(), place)?;
    owners(tokens, &doc, place, |owner| {
        let (node, part) = match owner {
            Some((node, Some(Part::Name | Part::Close))) => (node, HEAD_NAME),
            Some((node, Some(Part::Value))) => (node, HEAD_VALUE),
            Some((_, None)) | None => (0, HEAD_NONE),
        };
        heads.push(HeadAt { node: node as u64, part });
    })?;
    Ok(Values { doc, heads: heads.finish()? })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::supertoken::UnitFold;

    /// Where the `xml` cut of the file `TREX_XML_FIXTURE` names spends its
    /// time: the parse, the steps, the folds, the tokens, one pass of the
    /// standard lex over every text and markup piece, and the whole cut.
    /// Ignored: it reads a file and prints, and asserts nothing.
    #[test]
    #[ignore = "a timing over a fixture named by TREX_XML_FIXTURE"]
    fn where_a_cut_spends_its_time() {
        let path = std::env::var("TREX_XML_FIXTURE").expect("TREX_XML_FIXTURE names the XML document to time");
        let bytes = std::fs::read(&path).expect("the fixture reads");
        let shapes = ShapeSet::new();
        let place = Placement::Measured;
        let doc = parse_with(&bytes, &place).expect("parses");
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
            std::hint::black_box(doc.steps_with(&bytes, &place).expect("steps"));
        }));
        time("cut_folds", Box::new(|| {
            let mut texts = TextsBuilder::default();
            std::hint::black_box(cut_folds(&bytes, &doc, &mut texts, &place).expect("folds"));
        }));
        time("cut_tokens", Box::new(|| {
            std::hint::black_box(cut_tokens(&bytes, &shapes, &doc, &place).expect("tokens"));
        }));
        time("one lex of every text and markup piece", Box::new(|| {
            let mut scratch = LexScratch::default();
            let mut n = 0usize;
            pieces(&doc, &place, |piece| -> Result<(), SpillError> {
                match piece {
                    Piece::Head { node, inner: true, .. } => {
                        let value = doc.value(node, &bytes);
                        for (s, e) in doc.stretches(node, &bytes, value.len()) {
                            n += scratch.lex::<crate::lexer::Standard>(&value.as_bytes()[s..e], &shapes, &place)?.len();
                        }
                    }
                    Piece::Markup { start, end } => n += scratch.lex::<crate::lexer::Standard>(&bytes[start..end], &shapes, &place)?.len(),
                    Piece::Head { .. } | Piece::Inside { .. } | Piece::Ended => {}
                }
                Ok(())
            })
            .expect("lexes");
            std::hint::black_box(n);
        }));
        time("lex of the whole input", Box::new(|| {
            std::hint::black_box(crate::lexer::lex_stored_as::<crate::lexer::Standard>(&bytes, &shapes, &place).expect("lexes"));
        }));
        time("cut_document (the lens's cut)", Box::new(|| {
            std::hint::black_box(cut_document(&bytes, &shapes, &doc, &place).expect("cuts"));
        }));
        println!("{} bytes, {} nodes, {} threads", bytes.len(), doc.len(), std::thread::available_parallelism().map_or(1, std::num::NonZero::get));
    }

    /// Where one reading pass over the file `TREX_XML_FIXTURE` names spends
    /// its time, each arm the best of five: the character check, the
    /// character decoder over every character, with and without the line
    /// ends folded, the summing pass, the counting pass, the writing pass
    /// and the whole parse; then the counting pass over documents of the
    /// fixture's size made of one shape each, so the cost of a byte of text,
    /// of an element, of a name, of an attribute, of a value and of
    /// whitespace is read on its own; and the cost every reading has, from
    /// small documents read many times. Ignored: it reads a file and prints,
    /// and asserts nothing.
    #[test]
    #[ignore = "a timing over a fixture named by TREX_XML_FIXTURE"]
    fn where_a_pass_spends_its_time() {
        let path = std::env::var("TREX_XML_FIXTURE").expect("TREX_XML_FIXTURE names the XML document to time");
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
        let report = |label: &str, ms: f64, bytes: usize, nodes: usize| {
            let per_node = if nodes == 0 { 0.0 } else { ms * 1e6 / nodes as f64 };
            println!("{label}\t{ms:.3} ms\t{:.2} ns/byte\t{per_node:.0} ns/node\t{bytes} bytes\t{nodes} nodes", ms * 1e6 / bytes as f64);
        };
        let counted = |b: &[u8], summing: bool| -> usize {
            let mut reader = Reader::new(b, summing, &place, Pass::Counting(Counts::default()));
            reader.document().map_err(|r| r.message()).expect("reads");
            reader.kept.counts().nodes
        };
        let n = bytes.len();
        let mut nodes = 0;
        report("check_characters", best(Box::new(|| Reader::new(&bytes, false, &place, Pass::Counting(Counts::default())).check_characters(0).map_err(|r| r.message()).expect("admitted"))), n, 0);
        report(
            "raw_char over every character",
            best(Box::new(|| {
                let mut at = 0;
                while let Some((c, len)) = raw_char(&bytes, at) {
                    std::hint::black_box(c);
                    at += len;
                }
            })),
            n,
            0,
        );
        report(
            "read_char over every character, line ends folded",
            best(Box::new(|| {
                let mut at = 0;
                while let Some((c, len)) = read_char(&bytes, at, true, Version::Xml10) {
                    std::hint::black_box(c);
                    at += len;
                }
            })),
            n,
            0,
        );
        report("summing pass", best(Box::new(|| nodes = counted(&bytes, true))), n, nodes);
        report("counting pass", best(Box::new(|| nodes = counted(&bytes, false))), n, nodes);
        let counts = {
            let mut counting = Reader::new(&bytes, false, &place, Pass::Counting(Counts::default()));
            counting.document().map_err(|r| r.message()).expect("reads");
            counting.kept.counts()
        };
        report(
            "writing pass",
            best(Box::new(|| {
                let mut writing = Reader::new(&bytes, false, &place, Pass::writing(counts, &place).expect("stores"));
                writing.lines = stored_lines(&bytes, Version::Xml10, &place).expect("lines");
                let found = writing.document().map_err(|r| r.message()).expect("reads");
                std::hint::black_box(writing.into_document(found).expect("a document"));
            })),
            n,
            counts.nodes,
        );
        report(
            "parse_with",
            best(Box::new(|| {
                std::hint::black_box(parse_with(&bytes, &place).expect("parses"));
            })),
            n,
            counts.nodes,
        );
        // Documents of the fixture's size, each of one shape.
        let shaped = |label: &str, each: &str| {
            let times = (n - 7) / each.len();
            let b = format!("<r>{}</r>", each.repeat(times));
            let mut nodes = 0;
            let ms = best(Box::new(|| nodes = counted(b.as_bytes(), false)));
            report(label, ms, b.len(), nodes);
        };
        shaped("one text of x", "x");
        shaped("one text of spaces", " ");
        shaped("empty elements <a></a>", "<a></a>");
        shaped("empty-element tags <a/>", "<a/>");
        shaped("elements of a long name", "<abcdefghijklmnopqrstuvwxyz></abcdefghijklmnopqrstuvwxyz>");
        shaped("elements of one short attribute", "<a b=\"cc\"/>");
        shaped("elements of one long attribute value", "<a b=\"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc\"/>");
        shaped("elements of four attributes", "<a b=\"cc\" d=\"ee\" f=\"gg\" h=\"ii\"/>");
        shaped("elements around whitespace", "<a>                    </a>");
        shaped("elements around a word", "<a>abcdefghijklmnopqrst</a>");
        shaped("nested pairs <a><b></b></a>", "<a><b></b></a>");
        // What a reading costs whatever the document's size, from a small
        // document read 20,000 times: one refused at its first element's
        // text, one of an empty element, and one of an element in a
        // namespace with an attribute and a text. Each arm's time is that of
        // the 20,000 readings.
        let fixed = |label: &str, doc: &[u8]| {
            let mut made = 0usize;
            let ms = best(Box::new(|| {
                for _ in 0..20_000 {
                    made += match std::hint::black_box(parse_with(doc, &place)) {
                        Ok(doc) => doc.len(),
                        Err(ReadError::Invalid(why)) => why.len(),
                        Err(ReadError::Refused { words, .. }) => panic!("{words}"),
                    };
                }
            }));
            std::hint::black_box(made);
            report(label, ms, doc.len() * 20_000, 0);
        };
        fixed("20,000 readings of a refused <r>U+FFFF</r>", "<r>\u{FFFF}</r>".as_bytes());
        fixed("20,000 readings of <r/>", b"<r/>");
        fixed("20,000 readings of <r xmlns=\"urn:r\" a=\"1\"><s>t</s></r>", b"<r xmlns=\"urn:r\" a=\"1\"><s>t</s></r>");
        println!("{n} bytes, {} threads", std::thread::available_parallelism().map_or(1, std::num::NonZero::get));
    }

    /// The character decoder reads one character as the standard library's
    /// UTF-8 chunks read the bytes its first byte says the character takes:
    /// the same character and length where those bytes are one valid chunk
    /// whole, and none where they are not or are cut short. Every first and
    /// second byte is tried; every third byte after a first byte of a
    /// three-byte character, and a byte from each class of continuation
    /// bytes elsewhere; a fourth byte from each class after a first byte of
    /// a four-byte character; each at every length from one byte to four.
    #[test]
    fn the_character_decoder_reads_what_the_utf8_chunks_read() {
        let by_chunks = |b: &[u8]| -> Option<(char, usize)> {
            let len = match *b.first()? {
                0x00..=0x7F => 1,
                0xC0..=0xDF => 2,
                0xE0..=0xEF => 3,
                _ => 4,
            };
            let whole = b.get(..len)?.utf8_chunks().next().filter(|chunk| chunk.valid().len() == len)?;
            whole.valid().chars().next().map(|c| (c, len))
        };
        let classes = [0x00, 0x7F, 0x80, 0x8F, 0x90, 0x9F, 0xA0, 0xBF, 0xC0, 0xFF];
        let mut tried = 0usize;
        for first in 0..=255u8 {
            let thirds: Vec<u8> = if (0xE0..=0xEF).contains(&first) { (0..=255).collect() } else { classes.to_vec() };
            let fourths: &[u8] = if first >= 0xF0 { &classes } else { &[0x80] };
            for second in 0..=255u8 {
                for &third in &thirds {
                    for &fourth in fourths {
                        let bytes = [first, second, third, fourth];
                        for len in 1..=4 {
                            let b = &bytes[..len];
                            assert_eq!(raw_char(b, 0), by_chunks(b), "{b:02X?}");
                            tried += 1;
                        }
                    }
                }
            }
        }
        assert_eq!(tried, 8_126_464, "the byte strings tried");
    }

    /// A start tag's attribute names are distinguished whether the tag has
    /// fewer attributes than [`LISTED_NAMES`], that many or more: a name
    /// repeated after any other is refused at its repeat, and a default the
    /// DTD gives an attribute goes only where no attribute of its name is
    /// written.
    #[test]
    fn a_repeated_attribute_is_refused_on_either_side_of_the_listed_names() {
        for count in [LISTED_NAMES - 1, LISTED_NAMES, LISTED_NAMES + 1, 3 * LISTED_NAMES] {
            let names: Vec<String> = (0..count).map(|k| format!("a{k}")).collect();
            let written: String = names.iter().map(|name| format!(" {name}='v'")).collect();
            let text = format!("<!DOCTYPE r [<!ATTLIST r a0 CDATA 'd' z CDATA 'dz'>]><r{written}/>");
            let b = text.as_bytes();
            let doc = parse(b).expect("reads");
            let attributes: Vec<(String, String)> = doc.nodes(b).filter(|n| n.kind() == Kind::Attribute).map(|n| (n.name().unwrap_or("").to_string(), n.value().into_owned())).collect();
            assert_eq!(attributes.len(), count + 1, "{count} attributes written and the default of z");
            assert!(attributes.contains(&("a0".to_string(), "v".to_string())), "a0 is written, so its default is not");
            assert!(attributes.contains(&("z".to_string(), "dz".to_string())), "z is not written, so its default is");
            for repeated in [0, count / 2, count - 1] {
                let name = &names[repeated];
                let twice = format!("<r{written} {name}='w'/>");
                let at = twice.len() - format!("{name}='w'/>").len();
                assert_eq!(parse(twice.as_bytes()).expect_err("a name twice"), format!("the attribute {name} twice on one element at byte {at}").into(), "{count} attributes, a{repeated} again");
            }
        }
    }

    /// Each node's line is the line containing its first byte, the lines
    /// counted a byte at a time by the version's line ends: a line feed, a
    /// carriage return with or without a line feed after it, and under XML
    /// 1.1 a NEL, a carriage return before a NEL, and an LS. That is true
    /// whatever the order in which the nodes start, as a default the DTD
    /// gives an attribute starts at its element, before the attributes
    /// written.
    #[test]
    fn every_node_is_on_the_line_containing_its_first_byte() {
        for text in [
            "<!DOCTYPE r [<!ATTLIST e d CDATA 'x'>]>\n<r>\n<e\n a='1'\r\n b='2'>a text longer than a word\rs</e>\r\n<e/>\r\r\n</r>",
            "<?xml version='1.1'?><r>a text longer than a word\u{85}<e\u{2028}a='1'/>\r\u{85}b\r\n\u{2028}</r>",
        ] {
            let b = text.as_bytes();
            let doc = parse(b).expect("reads");
            let xml11 = doc.version == Version::Xml11;
            let mut starts = vec![0u64];
            let mut at = 0;
            while at < b.len() {
                let len = match b[at] {
                    b'\n' => 1,
                    b'\r' if b.get(at + 1) == Some(&b'\n') => 2,
                    b'\r' if xml11 && b.get(at + 1..at + 3) == Some(&[0xC2, 0x85][..]) => 3,
                    b'\r' => 1,
                    0xC2 if xml11 && b.get(at + 1) == Some(&0x85) => 2,
                    0xE2 if xml11 && b.get(at + 1..at + 3) == Some(&[0x80, 0xA8][..]) => 3,
                    _ => {
                        at += 1;
                        continue;
                    }
                };
                at += len;
                starts.push(at as u64);
            }
            let lines: Vec<u64> = doc.records.iter().map(|record| record.line).collect();
            let expected: Vec<u64> = doc.records.iter().map(|record| starts.partition_point(|&start| start <= record.start as u64) as u64).collect();
            assert_eq!(lines, expected, "{text:?}");
            let defaults = text.contains("ATTLIST");
            assert_eq!(lines.windows(2).any(|pair| pair[1] < pair[0]), defaults, "a default goes back to its element's line in {text:?}");
        }
    }

    /// The corpus directory, and every XML document under it by path, in
    /// order.
    fn corpus_xml_documents() -> (std::path::PathBuf, Vec<std::path::PathBuf>) {
        let root = crate::oracle::corpus_dir();
        let mut paths = Vec::new();
        let mut pending = vec![root.clone()];
        while let Some(dir) = pending.pop() {
            let entries = std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
            for entry in entries {
                let path = entry.expect("an entry of the corpus").path();
                if path.is_dir() {
                    pending.push(path);
                } else if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("xml")) {
                    paths.push(path);
                }
            }
        }
        paths.sort();
        (root, paths)
    }

    /// The path of the document `path` under the corpus directory `root`,
    /// with forward slashes.
    fn corpus_name(root: &std::path::Path, path: &std::path::Path) -> String {
        path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/")
    }

    /// Every XML document under the corpus directory, read and summed, as
    /// one line each: its path under the corpus, a hash of the document its
    /// reading of the bytes gives or the refusal, a hash of the summary of
    /// the bytes or the refusal, and the same two for the text the detect
    /// lens reads the bytes as, where that text is not the bytes themselves.
    /// The hash covers every field of every node, every run of every value,
    /// the table, the root, the version, the declarations, the depth and the
    /// entities noted. Two runs over the same reader print the same lines,
    /// so a change to the reader is checked by comparing a run before it with
    /// a run after. Ignored: it reads the corpus and prints, and asserts
    /// nothing.
    #[test]
    #[ignore = "a listing of every XML document of the corpus, hashed"]
    fn every_xml_document_of_the_corpus_as_a_hash_of_its_reading() {
        use std::hash::{Hash, Hasher};
        let (root, paths) = corpus_xml_documents();
        let finished = |hasher: std::hash::DefaultHasher| format!("{:016x}", hasher.finish());
        let hashed = |bytes: &[u8]| -> String {
            let read = match parse_with(bytes, &Placement::Measured) {
                Ok(doc) => {
                    let mut hasher = std::hash::DefaultHasher::new();
                    format!("{:?} {:?} {:?} {:?} {:?} {} {} {:?} {:?} {:?}", doc.version, doc.encoding, doc.standalone, doc.declaration, doc.doctype, doc.root, doc.depth, doc.unread, doc.kept, doc.notes()).hash(&mut hasher);
                    for record in doc.records.iter() {
                        format!("{record:?}").hash(&mut hasher);
                    }
                    for run in doc.runs.iter() {
                        format!("{run:?}").hash(&mut hasher);
                    }
                    for b in doc.table.iter() {
                        b.hash(&mut hasher);
                    }
                    format!("{} {} {}", doc.records.len(), doc.runs.len(), doc.table.len()).hash(&mut hasher);
                    finished(hasher)
                }
                Err(why) => format!("refused: {why}"),
            };
            let summed = match summarize(bytes) {
                Ok(summary) => {
                    let mut hasher = std::hash::DefaultHasher::new();
                    format!("{summary:?} {:?}", summary.notes()).hash(&mut hasher);
                    finished(hasher)
                }
                Err(why) => format!("refused: {why}"),
            };
            format!("{read}\t{summed}")
        };
        for path in &paths {
            let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let decoded = match lens_text(&bytes) {
                Ok(Cow::Borrowed(_)) => "the bytes themselves".to_string(),
                Ok(Cow::Owned(text)) => hashed(&text),
                Err(why) => format!("not decoded: {why}"),
            };
            println!("{}\t{}\t{decoded}", corpus_name(&root, path), hashed(&bytes));
        }
        println!("{} documents", paths.len());
    }

    /// The time [`parse_with`] takes over each XML document under the
    /// corpus directory, read as the text the detect lens reads it as, one
    /// line each: its path under the corpus, the bytes of the text, and the
    /// best time of one reading in nanoseconds, a refusal's time included. A
    /// small document is read many times in a round, so a round takes about
    /// a millisecond, and the best of five rounds is kept. Ignored: it reads
    /// the corpus and prints, and asserts nothing.
    #[test]
    #[ignore = "a timing of every XML document of the corpus"]
    fn every_xml_document_of_the_corpus_timed() {
        let (root, paths) = corpus_xml_documents();
        let place = Placement::Measured;
        let mut total = 0.0;
        for path in &paths {
            let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let name = corpus_name(&root, path);
            let text = match lens_text(&bytes) {
                Ok(text) => text,
                Err(why) => {
                    println!("{name}\tnot decoded: {why}");
                    continue;
                }
            };
            let mut made = 0usize;
            let mut once = || {
                made += match std::hint::black_box(parse_with(&text, &place)) {
                    Ok(doc) => doc.len(),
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
            println!("{name}\t{}\t{:.0}", text.len(), best * 1e9);
        }
        println!("{} documents, {:.3} ms in all", paths.len(), total * 1e3);
    }

    /// The path of every node of `doc`, read from `input`, written out, in
    /// document order.
    fn paths_of(doc: &Document, input: &[u8]) -> Vec<String> {
        let steps = doc.steps(input).expect("the steps");
        (1..=doc.len()).map(|k| Steps::path(&steps, k).text()).collect()
    }

    fn nodes_read(b: &[u8]) -> Vec<String> {
        let doc = parse(b).expect("reads");
        doc.nodes(b).map(|n| format!("{} {} {:?}", n.kind().name(), n.name().unwrap_or(""), n.value())).collect()
    }

    #[test]
    fn a_document_reads_to_its_elements_attributes_texts_and_comments() {
        let b = b"<?xml version=\"1.0\"?>\n<!DOCTYPE r [<!ENTITY e \"x&amp;y\"><!ATTLIST r d CDATA \"dv\" t NMTOKENS #IMPLIED>]>\n<r a=\"&e;\" t=\"  p   q \"><!-- note -->t&e;<![CDATA[<c>]]><?pi da ta?><c>1</c>\n  <c>2</c>\n</r>";
        assert_eq!(
            nodes_read(b),
            [
                "element r \"\"",
                "attribute a \"&e;\"",
                "reference e \"\"",
                "attribute t \"p q\"",
                "attribute d \"dv\"",
                "comment  \" note \"",
                "text  \"t\"",
                "reference e \"\"",
                "text  \"<c>\"",
                "instruction pi \"da ta\"",
                "element c \"\"",
                "text  \"1\"",
                "text  \"\\n  \"",
                "element c \"\"",
                "text  \"2\"",
                "text  \"\\n\"",
            ]
        );
        let doc = parse(b).expect("reads");
        assert!(doc.node(4, b).defaulted(), "d comes from the ATTLIST");
        // A reference is a node of its own, its bytes the reference's, in an
        // attribute's value and in content alike.
        for k in [2, 7] {
            let node = doc.node(k, b);
            assert_eq!((node.kind(), &b[node.start()..node.end()]), (Kind::Reference, &b"&e;"[..]), "node {k}");
        }
        assert_eq!(doc.kept, [("e".to_string(), Replaced::Bytes(3))]);
        assert_eq!(doc.depth, 2);
    }

    #[test]
    fn nesting_of_any_depth_is_read_without_growing_the_call_stack() {
        // Start tags no end tag closes, as a charmap's lines of `<Uxxxx>`
        // are, refused by message.
        let open = format!("<r>{}", "<U0000>".repeat(100_000));
        assert_eq!(parse(open.as_bytes()).expect_err("unclosed"), format!("the input ends inside an element at byte {}", open.len()).into());
        assert_eq!(summarize(open.as_bytes()).expect_err("unclosed"), format!("the input ends inside an element at byte {}", open.len()).into());
        // Elements nested that deep and closed read whole.
        let nested = format!("{}{}", "<a>".repeat(100_000), "</a>".repeat(100_000));
        assert_eq!(parse(nested.as_bytes()).expect("reads").depth, 100_000);
        assert_eq!(summarize(nested.as_bytes()).expect("sums").depth, 100_000);
        // A chain of entities, each referencing the next, read in content and
        // in an attribute value by the summing reading, and measured to its
        // end for the length a reference would take replaced.
        let entities: String = (0..100_000).map(|k| format!("<!ENTITY e{k} '&e{};'>", k + 1)).collect();
        let chain = format!("<!DOCTYPE r [{entities}<!ENTITY e100000 'end'>]><r a='&e0;'>&e0;</r>");
        let doc = parse(chain.as_bytes()).expect("reads");
        let values: Vec<Cow<str>> = doc.nodes(chain.as_bytes()).filter(|n| matches!(n.kind(), Kind::Attribute | Kind::Text)).map(|n| n.value()).collect();
        assert_eq!(values, ["&e0;"]);
        assert_eq!(doc.records.iter().filter(|n| n.kind == Kind::Reference).count(), 2);
        assert_eq!(doc.kept, [("e0".to_string(), Replaced::Bytes(3))]);
        assert_eq!(summarize(chain.as_bytes()).expect("sums"), summary_of(&doc, chain.as_bytes()));
        // A chain of parameter entities, the last declaring the entity the
        // content references.
        let parameters: String = (0..100_000).map(|k| format!("<!ENTITY % p{k} '&#37;p{};'>", k + 1)).collect();
        let chain = format!("<!DOCTYPE r [{parameters}<!ENTITY % p100000 '<!ENTITY e \"end\">'>%p0;]><r>&e;</r>");
        let doc = parse(chain.as_bytes()).expect("reads");
        assert!(doc.records.iter().any(|n| n.kind == Kind::Reference));
        assert_eq!(doc.kept, [("e".to_string(), Replaced::Bytes(3))]);
        // A content model's groups nested that deep.
        let groups = format!("<!DOCTYPE r [<!ELEMENT r {}a{}>]><r/>", "(".repeat(100_000), ")".repeat(100_000));
        assert_eq!(parse(groups.as_bytes()).expect("reads").depth, 1);
        // A binding lasts until its element's end, an inner one hiding an
        // outer one until then.
        let b = b"<r xmlns:p='urn:a' xmlns='urn:r'><p:i xmlns:p='urn:b'/><p:j/><k xmlns=''/><l/></r>";
        let scoped = parse(b).expect("reads");
        let spaces: Vec<(&str, Option<&str>)> = scoped.nodes(b).filter(|n| n.kind() == Kind::Element).map(|n| (n.name().unwrap_or(""), n.namespace())).collect();
        assert_eq!(spaces, [("r", Some("urn:r")), ("p:i", Some("urn:b")), ("p:j", Some("urn:a")), ("k", None), ("l", Some("urn:r"))]);
        assert_eq!(parse(b"<r><a xmlns:p='urn:a'/><p:b/></r>").expect_err("ended"), "the prefix p, which no namespace declaration in scope binds at byte 24".into());
    }

    #[test]
    fn a_reading_past_the_memory_given_spills_and_reads_as_in_memory() {
        let folder = std::env::temp_dir().join(format!("trex-xml-reading-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        let spilled = |b: &[u8]| parse_with(b, &Placement::Spill(folder.clone()));
        // Nested past several blocks of open elements, each element binding
        // a prefix of its own, and the innermost using the root's binding.
        let depth = 20_000;
        let opened: String = (0..depth).map(|k| format!("<e xmlns:q{k}='urn:{k}'>")).collect();
        let text = format!("<r xmlns:p='urn:root'>{opened}<p:i/>{}</r>", "</e>".repeat(depth));
        let doc = spilled(text.as_bytes()).expect("reads spilled");
        assert!(doc.records.is_spilled() && doc.runs.is_spilled() && doc.table.is_spilled(), "the nodes, their runs and the table are spilled");
        assert_eq!(doc, parse(text.as_bytes()).expect("reads in memory"), "the same document either way");
        let inner = doc.nodes(text.as_bytes()).find(|n| n.name() == Some("p:i")).expect("p:i");
        assert_eq!(inner.namespace(), Some("urn:root"));
        drop(doc);
        // A wrong end tag under the spilled elements is refused as in memory.
        let wrong = format!("<r xmlns:p='urn:root'>{opened}<p:i/></x>{}</r>", "</e>".repeat(depth - 1));
        let refused = spilled(wrong.as_bytes()).expect_err("refused spilled");
        assert_eq!(refused, parse(wrong.as_bytes()).expect_err("refused in memory"));
        assert!(matches!(&refused, ReadError::Invalid(why) if why.starts_with("the end tag x where e is open")), "{refused}");
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its stack: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    /// A start tag whose attributes do not fit the memory given is read
    /// twice and gives the document it gives in memory. A name or an
    /// expanded name repeated past memory is refused at its first repeat,
    /// before a refusal after it, as in memory.
    #[test]
    fn a_start_tag_past_the_memory_given_reads_as_in_memory() {
        let folder = std::env::temp_dir().join(format!("trex-xml-attributes-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        let spilled = |b: &str| parse_with(b.as_bytes(), &Placement::Spill(folder.clone()));
        // Twenty thousand attributes, a namespace declaration and a prefixed
        // attribute among them, and a default the DTD gives.
        let attributes: String = (0..20_000).map(|k| format!(" a{k}='v{k}'")).collect();
        let text = format!("<!DOCTYPE r [<!ATTLIST r d CDATA 'dv' a7 CDATA 'x'>]><r{attributes} xmlns:p='urn:p' p:q='1'><c/></r>");
        let doc = spilled(&text).expect("reads spilled");
        assert_eq!(doc, parse(text.as_bytes()).expect("reads in memory"), "the same document either way");
        let b = text.as_bytes();
        let attribute = |name: &str| doc.nodes(b).find(|n| n.kind() == Kind::Attribute && n.name() == Some(name)).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(doc.nodes(b).filter(|n| n.kind() == Kind::Attribute).count(), 20_003);
        assert_eq!(attribute("p:q").namespace(), Some("urn:p"));
        assert_eq!(attribute("a7").value(), "v7", "a7 is written, so its default is not");
        assert_eq!(attribute("d").value(), "dv");
        drop(doc);
        let prefixed: String = (0..20_000).map(|k| format!(" p:a{k}='v'")).collect();
        for (text, refused) in [
            (format!("<r{attributes} a19000='w' z='<'/>"), "the attribute a19000 twice on one element"),
            (format!("<r xmlns:p='urn:p' xmlns:s='urn:p'{prefixed} s:a19000='w' u:z='1'/>"), "two attributes of one expanded name, s:a19000"),
        ] {
            let why = spilled(&text).expect_err("refused spilled");
            assert_eq!(why, parse(text.as_bytes()).expect_err("refused in memory"));
            assert!(matches!(&why, ReadError::Invalid(words) if words.starts_with(refused)), "{why}");
        }
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    /// A namespace declaration for which the memory has no room, read where the
    /// system will not say the spill folder's free space, is the system's
    /// refusal of the spill store at that folder, the words naming the
    /// declaration and its byte; nothing is made there.
    #[test]
    fn a_namespace_past_memory_where_the_folder_will_not_say_its_space_is_refused_by_the_system() {
        let missing = std::env::temp_dir().join(format!("trex-xml-namespace-{}", std::process::id())).join("missing");
        let forced = crate::spill::Forced::to(missing.clone());
        let refused = parse(b"<r xmlns=\"urn:x\"/>");
        drop(forced);
        match refused {
            Ok(_) => panic!("read with no room for the namespace"),
            Err(ReadError::Refused { refused: Refused::Store { path, why }, words }) => {
                assert_eq!(path, missing);
                assert!(why.starts_with("its free space could not be read: "), "{why}");
                assert!(words.starts_with("a namespace declaration whose namespace, its references replaced, takes 5 bytes, more than the 0 bytes of memory available, and the free space of the spill folder "), "{words}");
                assert!(words.ends_with(" at byte 9"), "{words}");
            }
            Err(other) => panic!("not refused by the system: {other}"),
        }
        assert!(!missing.exists(), "nothing is made in the folder");
    }

    /// Detection's reading of a refusal: a failure of the spill store, a
    /// setting it does not take, a count it did not meet or what the system
    /// refused, goes outside with the words `parse` gives it, and what the
    /// bytes refuse stays inside.
    #[test]
    fn a_failure_of_the_spill_store_is_kept_separate_from_what_the_bytes_refuse() {
        let failures = [
            SpillError::Setting("TREX_SPILL is x, and the one value it takes is always".to_string()),
            SpillError::Count { counted: 3, made: 2 },
            SpillError::Refused(Refused::Memory { bytes: 4096 }),
        ];
        for failed in &failures {
            assert_eq!(spill_refusal(7, failed).kept_separate(), Err(spill_refusal(7, failed).read_error()), "{failed}");
            assert_eq!(placement_refusal(7, failed).kept_separate(), Err(placement_refusal(7, failed).read_error()), "{failed}");
        }
        assert_eq!(refusal(5, "a name expected").kept_separate(), Ok(ReadError::Invalid("a name expected at byte 5".to_string())));
        let missing = std::env::temp_dir().join(format!("trex-xml-separate-{}", std::process::id())).join("missing");
        let forced = crate::spill::Forced::to(missing.clone());
        let stopped = summarized(b"<r xmlns=\"urn:x\"/>");
        drop(forced);
        match stopped {
            Err(ReadError::Refused { refused: Refused::Store { path, .. }, .. }) => assert_eq!(path, missing),
            Err(other) => panic!("not refused by the system: {other}"),
            Ok(Ok(_)) => panic!("read with no room for the namespace"),
            Ok(Err(why)) => panic!("read as bytes that refuse: {why}"),
        }
        match summarized(b"<r></x>") {
            Ok(Err(ReadError::Invalid(why))) => assert!(why.starts_with("the end tag x where r is open"), "{why}"),
            Ok(Err(other)) => panic!("refused by the system: {other}"),
            Ok(Ok(_)) => panic!("read whole"),
            Err(failed) => panic!("the bytes' refusal read as the store's: {failed}"),
        }
    }

    #[test]
    fn a_cut_made_in_the_spill_folder_is_the_cut_made_in_memory() {
        let folder = std::env::temp_dir().join(format!("trex-xml-cut-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        let b: &[u8] = b"<?xml version=\"1.0\"?>\n<!DOCTYPE r [<!ENTITY e \"x&amp;y\"><!ATTLIST c d CDATA \"dv\">]>\n<r xmlns:p=\"urn:p\" a=\"&e; f(x)\"><!-- a note --><p:c k=\"two words\">t&e;<![CDATA[<c>]]><?pi da ta?><c/></p:c>\n  <c>[1, 2]</c>\n</r>";
        let doc = parse(b).expect("reads");
        let shapes = ShapeSet::new();
        let spilled = cut_document(b, &shapes, &doc, &Placement::Spill(folder.clone())).expect("cuts spilled");
        let in_memory = cut_document(b, &shapes, &doc, &Placement::Measured).expect("cuts in memory");
        assert!(spilled.tokens.is_spilled() && spilled.supertokens.is_spilled(), "the tokens and the partition are spilled");
        assert!(spilled.layers.iter().all(|layer| layer.units.is_spilled()), "every layer's units are spilled");
        assert_eq!(spilled.tokens.as_flat(), in_memory.tokens.as_flat());
        assert_eq!(spilled.supertokens, in_memory.supertokens);
        for (a, b) in spilled.layers.iter().zip(&in_memory.layers) {
            assert_eq!((&a.name, &a.units), (&b.name, &b.units));
        }
        // Every fold, the defaulted names among them, reads the same.
        let folds = |cut: &Cutting| -> Vec<Vec<(String, String)>> {
            let mut out = Vec::new();
            for (folds, len) in std::iter::once((&cut.folds, cut.supertokens.len())).chain(cut.layers.iter().map(|layer| (&layer.folds, layer.units.len()))) {
                if let supertoken::Folds::Xml(folds) = folds {
                    out.extend((0..len).map(|k| fold_pairs(&folds.get(k, b).expect("a fold for each unit"))));
                }
            }
            out
        };
        let pairs = folds(&spilled);
        assert_eq!(pairs, folds(&in_memory));
        assert!(pairs.iter().flatten().any(|(name, value)| name == "defaulted" && value == "d"), "{pairs:?}");
        drop(spilled);
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    #[test]
    fn open_levels_sent_to_the_spill_folder_come_back_with_their_labels() {
        let folder = std::env::temp_dir().join(format!("trex-xml-levels-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        // Blocks of two levels in the spill folder, where the memory has no
        // room, so nine levels send all but the newest block to the file.
        let mut open = OpenLevels::new(&Placement::Spill(folder.clone()), 2);
        let level_of = |element: usize| Level {
            element,
            labels: Labels::from([(format!("n{element}"), (2, element + 1)), (format!("n{}", element + 100), (1, element + 101))]),
            full: element.is_multiple_of(3),
            run: element.is_multiple_of(2).then_some(element * 7),
        };
        for element in 0..9 {
            open.push(element).expect("pushed");
            *open.last_mut().expect("a level") = level_of(element);
        }
        assert!(open.levels > 0, "levels went to the file");
        // Node k's label is "n" and k. A label's record has its first
        // child's entry, which is node k + 1.
        let label = |k: usize| format!("n{k}");
        for element in (0..9).rev() {
            let level = open.pop(label).expect("read back").expect("a level");
            assert_eq!(level, level_of(element));
        }
        let document = open.pop(label).expect("read back").expect("the document's level");
        assert_eq!(document, Level::new(NO_PARENT));
        assert!(open.pop(label).expect("read back").is_none());
        drop(open);
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "the file goes with the stack: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    #[test]
    fn steps_whose_open_elements_go_to_the_spill_folder_are_the_steps_made_in_memory() {
        let folder = std::env::temp_dir().join(format!("trex-xml-steps-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        // Forty levels. Each has an attribute, two b, a c, the next level and
        // then a second a, so each level numbers its children, and its counts
        // come back from the file before its second a is read.
        let mut text = String::from("<r>");
        for _ in 0..40 {
            text.push_str("<a n=\"1\"><b/><b/><c/>");
        }
        for _ in 0..40 {
            text.push_str("</a><a/>");
        }
        text.push_str("</r>");
        let b = text.as_bytes();
        let doc = parse(b).expect("reads");
        let in_memory = doc.steps_in_blocks(b, &Placement::Measured, BLOCK).expect("steps in memory");
        let spilled = doc.steps_in_blocks(b, &Placement::Spill(folder.clone()), 2).expect("steps spilled");
        let paths = |steps: &Arc<Steps>| -> Vec<String> { (1..=doc.len()).map(|k| Steps::path(steps, k).text()).collect() };
        let written = paths(&in_memory);
        assert_eq!(paths(&spilled), written);
        for path in ["/r/a[1]/a[2]", "/r/a[1]/a[1]/b[2]", "/r/a[1]/a[1]/@n", "/r/a[1]/c", "/r/a[2]"] {
            assert!(written.iter().any(|p| p == path), "{path} among {written:?}");
        }
        drop(spilled);
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    /// The standard cut's tokens over `raw` and its groupings, kept in
    /// vectors, each placed by `place` from its own start and end.
    fn words(tokens: &mut Vec<Token>, text: &mut Vec<SuperToken>, raw: &[u8], shapes: &ShapeSet, mut place: impl Fn(usize, usize) -> (usize, usize)) {
        let base = tokens.len();
        let sub = crate::lexer::lex_with_shapes_as::<crate::lexer::Standard>(raw, shapes);
        for unit in crate::supertoken::supertokens_as::<crate::lexer::Standard>(&sub, raw) {
            let (start, end) = place(unit.start, unit.end);
            text.push(SuperToken { start, end, depth: unit.depth, role: unit.role });
        }
        tokens.extend(sub.iter().map(|t| crate::supertoken::placed_token(t, base, &mut place)));
    }

    #[test]
    fn a_values_bytes_are_placed_by_walking_its_runs_as_by_a_span_for_each_byte() {
        // Line ends that fold, entities in content and in values, character
        // references, CDATA, a collapsed value, a default and characters of
        // several bytes, by XML 1.0 and by XML 1.1.
        let documents: [&[u8]; 2] = [
            b"<!DOCTYPE r [<!ENTITY e \"x&#233;y\"><!ATTLIST r t NMTOKENS #IMPLIED d CDATA \"d v\">]>\r\n<r t=\"  p \r\n  q&e;  \" a=\"1&#x41;\r\n&e;\">t\r\nx&e;&amp;<![CDATA[c\r\nd]]>\xC3\xA9 \xE6\x97\xA5 f(x)<!-- c\r\no --><?pi d\r\ne?></r>",
            b"<?xml version=\"1.1\"?><r a=\"x\xC2\x85y\">a\r\xC2\x85b\xE2\x80\xA8c [1, 2]</r>",
        ];
        let shapes = ShapeSet::new();
        let place = Placement::Measured;
        for b in documents {
            let doc = parse(b).expect("reads");
            for k in 0..doc.len() {
                let spans = doc.spans(k, b);
                let mut placer = doc.placer(k, b);
                for (x, span) in spans.iter().enumerate() {
                    assert_eq!(placer.span(x), Some(*span), "byte {x} of node {k}");
                }
                assert_eq!(placer.span(spans.len()), None, "past the value of node {k}");
                // The tokens and units of the value, placed by the walk, are
                // those placed by a span for each byte.
                let value = doc.value(k, b);
                let n = &doc.records[k];
                let by_spans = |s: usize, e: usize| {
                    let from = spans.get(s).map_or(n.value_start, |span| span.0);
                    let to = spans.get(e.saturating_sub(1)).map_or(n.value_end, |span| span.1);
                    (from, to.max(from))
                };
                let (mut want_tokens, mut want_units) = (Vec::new(), Vec::new());
                words(&mut want_tokens, &mut want_units, value.as_bytes(), &shapes, by_spans);
                let mut scratch = LexScratch::default();
                let (count, units) = word_counts(value.as_bytes(), &shapes, &place, &mut scratch).expect("counted");
                let mut tokens: Writer<Token> = Writer::placed(count, &place).expect("a writer");
                let mut text: Writer<SuperToken> = Writer::placed(units, &place).expect("a writer");
                let mut walk = doc.placer(k, b);
                let at = |s: usize, e: usize| walk.place(s, e, n.value_start, n.value_end);
                words_written(&mut tokens, &mut text, value.as_bytes(), &shapes, &place, &mut scratch, at).expect("written");
                assert_eq!(tokens.finish().expect("the tokens").as_slice(), want_tokens.as_slice(), "the tokens of node {k}");
                assert_eq!(text.finish().expect("the units").as_slice(), want_units.as_slice(), "the units of node {k}");
            }
        }
    }

    #[test]
    fn detection_sums_each_entity_and_never_replaces_its_references() {
        // Billion laughs: ten entities each referencing the one before ten
        // times, three billion bytes of text were they replaced.
        let laughs: String = (1..=9).map(|k| format!("<!ENTITY lol{k} \"{}\">", format!("&lol{};", k - 1).repeat(10))).collect();
        let bomb = format!("<?xml version=\"1.0\"?><!DOCTYPE lolz [<!ENTITY lol0 \"lol\">{laughs}]><lolz>&lol9;</lolz>");
        let summary = summarize(bomb.as_bytes()).expect("reads");
        assert_eq!((summary.root.as_str(), summary.depth, summary.elements), ("lolz", 1, 1));
        match layout(bomb.as_bytes()) {
            Ok(laid) => assert_eq!(laid, Some(XmlLayout { version: Version::Xml10, depth: 1, elements: 1 })),
            Err(refused) => panic!("{refused}"),
        }
        // The reading keeps the reference as written, a node of its own, its
        // length replaced summed and never built, and so does the cut.
        let doc = parse(bomb.as_bytes()).expect("reads");
        assert_eq!(doc.kept, [("lol9".to_string(), Replaced::Bytes(3_000_000_000))]);
        assert_eq!(doc.notes(), ["the entity &lol9; is kept as written; replaced, it would take 3000000000 bytes"]);
        let cutting = cut_as(bomb.as_bytes(), &ShapeSet::new()).expect("cuts");
        let reference = cutting.flat_tokens().iter().find(|t| t.kind == TokenKind::Json(ValueKind::Reference)).expect("a reference token");
        assert_eq!(&bomb.as_bytes()[reference.span()], b"&lol9;");
        let layer = cutting.layers.iter().find(|l| l.name == "references").expect("the references layer");
        let supertoken::Folds::Xml(folds) = &layer.folds else { panic!("xml folds") };
        let pairs = fold_pairs(&folds.get(0, bomb.as_bytes()).expect("a fold"));
        assert_eq!(pairs.iter().find(|(name, _)| name == "replaced").map(|(_, v)| v.as_str()), Some("3000000000"), "{pairs:?}");
        // Forty levels of ten replace past what a u128 counts.
        let deep: String = (1..=40).map(|k| format!("<!ENTITY lol{k} \"{}\">", format!("&lol{};", k - 1).repeat(10))).collect();
        let deeper = format!("<!DOCTYPE lolz [<!ENTITY lol0 \"lol\">{deep}]><lolz>&lol40;</lolz>");
        assert_eq!(parse(deeper.as_bytes()).expect("reads").kept, [("lol40".to_string(), Replaced::PastU128)]);
        // The same bomb in an attribute's value, and in a default the DTD
        // gives, is kept as written there.
        let valued = format!("<!DOCTYPE lolz [<!ENTITY lol0 \"lol\">{laughs}<!ATTLIST lolz d CDATA \"&lol9;\">]><lolz a=\"&lol9;\"/>");
        let doc = parse(valued.as_bytes()).expect("reads");
        let values: Vec<Cow<str>> = doc.nodes(valued.as_bytes()).filter(|n| n.kind() == Kind::Attribute).map(|n| n.value()).collect();
        assert_eq!(values, ["&lol9;", "&lol9;"]);
        // A namespace declaration is replaced, the namespace it binds, so one
        // that would take more than the memory and the spill folder have room
        // for is refused before a byte of it is written.
        let thirteen: String = (1..=13).map(|k| format!("<!ENTITY lol{k} \"{}\">", format!("&lol{};", k - 1).repeat(10))).collect();
        let bound = format!("<!DOCTYPE lolz [<!ENTITY lol0 \"lol\">{thirteen}]><lolz xmlns:p=\"&lol13;\"/>");
        // Summing refuses it as parsing does, at the same byte; the memory
        // available is measured where each reading refuses.
        let refused = parse(bound.as_bytes()).expect_err("too long to bind");
        let summed = summarize(bound.as_bytes()).expect_err("too long to bind");
        for message in [&refused, &summed] {
            let ReadError::Invalid(message) = message else { panic!("refused by the system, not as too long: {message}") };
            assert!(message.starts_with("a namespace declaration whose namespace, its references replaced, takes 30000000000000 bytes, more than the "), "{message}");
            assert!(message.ends_with(" bytes free in the spill folder at byte 1087"), "{message}");
        }
        // Elements: twenty entities each containing the one before ten times,
        // 10^20 elements under the root, counted and never built.
        let elements: String = (1..=20).map(|k| format!("<!ENTITY e{k} \"{}\">", format!("&e{};", k - 1).repeat(10))).collect();
        let summary = summarize(format!("<!DOCTYPE r [<!ENTITY e0 \"<x/>\">{elements}]><r>&e20;</r>").as_bytes()).expect("reads");
        assert_eq!((summary.depth, summary.elements), (2, 10u128.pow(20) + 1));
        // Depth through entities, each wrapping the one before in an element,
        // summed as parsing gives it.
        let wraps: String = (1..=50).map(|k| format!("<!ENTITY d{k} \"<y>&d{};</y>\">", k - 1)).collect();
        let wrapped = format!("<!DOCTYPE r [<!ENTITY d0 \"<y/>\">{wraps}]><r>&d50;&d50;</r>");
        let summary = summarize(wrapped.as_bytes()).expect("reads");
        assert_eq!((summary.depth, summary.elements), (52, 103));
        // The reading keeps both references as written, so its own elements
        // are the root alone.
        let doc = parse(wrapped.as_bytes()).expect("parses");
        assert_eq!((doc.depth, doc.records.iter().filter(|n| n.kind == Kind::Reference).count()), (1, 2));
        // A prefix the entity's markup leaves to its reference resolves
        // where each reference is: the measure taken under the binding is
        // not valid where nothing binds the prefix.
        let scoped = b"<!DOCTYPE r [<!ENTITY e '<p:i/>'>]><r><a xmlns:p='urn:p'>&e;&e;</a><b>&e;</b></r>";
        let refused = parse(scoped).expect_err("unbound at the third reference");
        assert!(matches!(&refused, ReadError::Invalid(why) if why.starts_with("the prefix p, which no namespace declaration in scope binds at byte ")), "{refused}");
        assert_eq!(summarize(scoped).expect_err("unbound at the third reference"), refused);
        let bound = b"<!DOCTYPE r [<!ENTITY e '<p:i/>'>]><r><a xmlns:p='urn:p'>&e;&e;</a><b xmlns:p='urn:q'>&e;</b></r>";
        assert_eq!(summarize(bound).expect("reads").elements, 6);
        // An entity kept as written inside a summed one is noted once; the
        // reading keeps the outer entity's references as written and counts
        // the inner one's as written in its length.
        let kept = b"<!DOCTYPE r SYSTEM 'r.dtd' [<!ENTITY e 'a&u;b'>]><r t='&e;&e;'>&e;&e;</r>";
        assert_eq!(summarize(kept).expect("reads").notes(), ["the entity &u; is declared nowhere TREX reads, so its references are kept as written"]);
        assert_eq!(parse(kept).expect("parses").notes(), ["the entity &e; is kept as written; replaced, it would take 5 bytes"]);
        // Parameter entities each referencing the one before ten times: a text
        // read once to its end with nothing declared since declares nothing,
        // so thirty levels read in thirty-one replacements.
        let parameters: String = (1..=30).map(|k| format!("<!ENTITY % p{k} '{}'>", format!("&#37;p{};", k - 1).repeat(10))).collect();
        let nested = format!("<!DOCTYPE r [<!ENTITY % p0 '<!ENTITY a \"1\">'>{parameters}%p30;]><r>&a;</r>");
        let doc = parse(nested.as_bytes()).expect("parses");
        assert_eq!((doc.node(1, nested.as_bytes()).kind(), doc.node(1, nested.as_bytes()).name()), (Kind::Reference, Some("a")));
        assert_eq!(doc.kept, [("a".to_string(), Replaced::Bytes(1))]);
        assert_eq!(summarize(nested.as_bytes()).expect("reads").elements, 1);
    }

    #[test]
    fn the_grammar_and_its_constraints_refuse_what_they_refuse() {
        assert_eq!(parse(b"<r><c></r>").expect_err("mismatch"), "the end tag r where c is open at byte 8".into());
        assert_eq!(parse(b"<r a='1' a='2'/>").expect_err("twice"), "the attribute a twice on one element at byte 9".into());
        assert_eq!(parse(b"<r>&nope;</r>").expect_err("undeclared"), "the entity &nope;, which the document does not declare at byte 3".into());
        assert_eq!(parse(b"<p:r/>").expect_err("unbound"), "the prefix p, which no namespace declaration in scope binds at byte 1".into());
        assert_eq!(parse(b"<r a='<'/>").expect_err("lt"), "a < inside an attribute value at byte 6".into());
        assert_eq!(parse(b"<r>]]></r>").expect_err("cdata end"), "]]> in character data at byte 3".into());
        assert_eq!(parse(b"<!DOCTYPE r [<!ENTITY e '&e;'>]><r>&e;</r>").expect_err("recursion"), "the entity &e; inside its own replacement text at byte 35".into());
        // A refusal inside replacement text names the reference in the file
        // that brought the text, however deep the references go.
        assert_eq!(parse(b"<!DOCTYPE r [<!ENTITY e 'x<y'>]><r v='&e;'/>").expect_err("lt by entity"), "a < inside an attribute value at byte 38".into());
        assert_eq!(
            parse(b"<!DOCTYPE r [<!ENTITY a '&b;'><!ENTITY b '&nope;'>]><r>&a;</r>").expect_err("two deep"),
            "the entity &nope;, which the document does not declare at byte 55".into()
        );
        assert_eq!(parse(b"<r>\x01</r>").expect_err("control"), "U+0001, a character XML does not admit, at byte 3".into());
        assert_eq!(parse(b"<r/><s/>").expect_err("two roots"), "bytes after the root element at byte 4".into());
        assert_eq!(parse(b"<r><!-- a -- b --></r>").expect_err("hyphens"), "two hyphens inside a comment at byte 10".into());
        assert_eq!(parse(b"<?xml version=\"1.0\" encoding=\"xyz\"?><r/>").expect_err("no such encoding"), "the encoding \"xyz\", which TREX does not decode at byte 30".into());
    }

    /// The heads the xml cut makes over `b`, each as its kind and its bytes.
    fn heads(b: &[u8]) -> Vec<String> {
        let cutting = cut_as(b, &ShapeSet::new()).expect("cuts");
        cutting.flat_tokens().iter().filter(|t| matches!(t.kind, TokenKind::Json(_))).map(|t| format!("{} {}", t.kind.name(), String::from_utf8_lossy(&b[t.span()]))).collect()
    }

    #[test]
    fn the_cut_makes_a_token_of_each_name_and_value() {
        let b = b"<?xml version=\"1.0\"?>\n<!DOCTYPE c [<!ENTITY e \"x&amp;y\">]>\n<c xmlns:p=\"urn:p\" p:id=\"1\">\n  <b n=\"a &e;\">t</b>\n  <!-- note -->\n  <b/>\n  <?pi da ta?>\n</c>\n";
        assert_eq!(
            heads(b),
            [
                "name c",
                "name xmlns:p",
                "string \"urn:p\"",
                "name p:id",
                "string \"1\"",
                "name b",
                "name n",
                "string \"a &e;\"",
                "reference &e;",
                "string t",
                "endtag b",
                "comment <!-- note -->",
                "name b",
                "name pi",
                "string da ta",
                "endtag c",
            ]
        );
        let cutting = cut_as(b, &ShapeSet::new()).expect("cuts");
        let toks = cutting.flat_tokens();
        let at = |kind: ValueKind, text: &[u8], nth: usize| -> usize {
            let mut found = toks.iter().enumerate().filter(|(_, t)| t.kind == TokenKind::Json(kind) && &b[t.span()] == text);
            found.nth(nth).map(|(i, _)| i).expect("the token")
        };
        // An end tag's name and its start tag's name are each other's mates;
        // an empty-element tag has no end tag.
        let (c, c_end) = (at(ValueKind::Name, b"c", 0), at(ValueKind::Endtag, b"c", 0));
        assert_eq!((toks[c].mate(), toks[c_end].mate()), (Some(c_end), Some(c)));
        let (b1, b_end) = (at(ValueKind::Name, b"b", 0), at(ValueKind::Endtag, b"b", 0));
        assert_eq!((toks[b1].mate(), toks[b_end].mate()), (Some(b_end), Some(b1)));
        assert_eq!(toks[at(ValueKind::Name, b"b", 1)].mate(), None);
        // The standard cut's words follow a value's head, and a reference kept
        // inside the value is a reference token among them, over its bytes.
        let value = at(ValueKind::Str, b"\"a &e;\"", 0);
        let inside: Vec<(bool, &[u8])> = toks[value + 1..].iter().take_while(|t| !matches!(t.kind, TokenKind::Json(kind) if kind != ValueKind::Reference)).filter(|t| t.is_significant()).map(|t| (t.kind == TokenKind::Json(ValueKind::Reference), &b[t.span()])).collect();
        assert_eq!(inside, [(false, &b"a"[..]), (true, &b"&e;"[..])]);
        // The declarations are read by the standard cut.
        assert!(toks.iter().any(|t| &b[t.span()] == b"version") && toks.iter().any(|t| &b[t.span()] == b"DOCTYPE"));
        assert_eq!(cutting.layout, Some(Layout::Xml(XmlLayout { version: Version::Xml10, depth: 2, elements: 3 })));
    }

    #[test]
    fn every_node_has_its_path_as_lxml_writes_one() {
        let b = b"<a id='1'><b/>t1<b><c/></b><!--x-->t2<?p d?><!--y--></a>";
        let doc = parse(b).expect("reads");
        assert_eq!(
            paths_of(&doc, b),
            [
                "/a",
                "/a/@id",
                "/a/b[1]",
                "/a/text()[1]",
                "/a/b[2]",
                "/a/b[2]/c",
                "/a/comment()[1]",
                "/a/text()[2]",
                "/a/processing-instruction('p')",
                "/a/comment()[2]",
            ]
        );
        // A text of whitespace alone makes no token, and still counts among
        // its element's texts.
        let b = b"<a> <b/>x</a>";
        let blank = parse(b).expect("reads");
        assert_eq!(paths_of(&blank, b), ["/a", "/a/text()[1]", "/a/b", "/a/text()[2]"]);
        // Names are as written, a prefix with them.
        let b = b"<p:r xmlns:p='urn:p'><p:i/></p:r>";
        let prefixed = parse(b).expect("reads");
        assert_eq!(paths_of(&prefixed, b), ["/p:r", "/p:r/@xmlns:p", "/p:r/p:i"]);
    }

    #[test]
    fn an_element_folds_to_its_counts_and_its_defaulted_attributes() {
        let element = b"<r xmlns='urn:r' a='1'>\n<i/><i/>\n</r>";
        let b = [&b"<!DOCTYPE r [<!ATTLIST r d CDATA 'dv'>]>\n"[..], element].concat();
        let cutting = cut_as(&b, &ShapeSet::new()).expect("cuts");
        let fold = |unit: UnitFold<'_>| match unit {
            UnitFold::Xml(fold) => fold_pairs(&fold).into_iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(" "),
            other => panic!("{other:?}"),
        };
        assert_eq!(cutting.supertokens.len(), 1);
        let root: Vec<String> = cutting.folds.iter(&b).map(fold).collect();
        assert_eq!(root, [format!("path=/r name=r namespace=urn:r line=2 len=2 keys=3 defaulted=d depth=0 bytes={}", element.len())]);
        let records: Vec<String> = cutting.layers[0].folds.iter(&b).map(fold).collect();
        assert_eq!(
            records,
            [
                "path=/r/i[1] name=i namespace=urn:r line=3 len=0 keys=0 depth=1 bytes=4",
                "path=/r/i[2] name=i namespace=urn:r line=3 len=0 keys=0 depth=1 bytes=4",
            ]
        );
        let members: Vec<String> = cutting.layers[1].folds.iter(&b).map(fold).collect();
        assert_eq!(
            members,
            [
                format!("path=/r/@xmlns name=xmlns namespace={XMLNS_NAMESPACE} type=string depth=1 bytes=13"),
                "path=/r/@a name=a type=string depth=1 bytes=5".to_string(),
            ]
        );
        // The names, and the namespace its declaration spells, are spans of
        // the bytes. The cut does not know where the DTD spells the defaulted
        // name, and the namespace of xmlns itself is spelled nowhere in the
        // document, so each of those is copied into the table.
        let supertoken::Folds::Xml(Folds { kept: Kept::Elements { records, defaulted }, texts, .. }) = &cutting.layers[0].folds else { panic!("the records' folds") };
        assert!(records.iter().all(|r| r.name.from == Text::BYTES && r.namespace.from == Text::BYTES));
        assert_eq!((records[0].namespace, defaulted.len()), (records[1].namespace, 1));
        assert_eq!(texts.table(), b"d".iter().chain(XMLNS_NAMESPACE.as_bytes()).copied().collect::<Vec<u8>>());
    }

    #[test]
    fn a_head_is_worth_its_documents_value_and_every_token_has_a_place() {
        let b = b"<!DOCTYPE r [<!ENTITY e 'two words'>]><r a='&e; &lt;'>&e;<!--c--></r>";
        let cutting = cut_as(b, &ShapeSet::new()).expect("cuts");
        let worth = values(cutting.flat_tokens(), b).expect("values");
        let placed = places(cutting.flat_tokens(), b).expect("places");
        let read: Vec<String> = cutting
            .flat_tokens()
            .iter()
            .enumerate()
            .filter(|(_, t)| matches!(t.kind, TokenKind::Json(_)))
            .map(|(i, t)| format!("{} {:?} {}", t.kind.name(), worth.get(i, b), placed.get(i).map_or("-".to_string(), |p| p.path.text())))
            .collect();
        assert_eq!(
            read,
            [
                "name Some(\"r\") /r",
                "name Some(\"a\") /r/@a",
                "string Some(\"&e; <\") /r/@a",
                "reference Some(\"e\") /r/@a",
                "reference Some(\"e\") /r/reference()",
                "comment Some(\"c\") /r/comment()",
                "endtag Some(\"r\") /r",
            ]
        );
        // A token inside a value takes the value's path, the punctuation
        // after the reference as the reference does; the document type
        // declaration's tokens take none.
        let lt = cutting.flat_tokens().iter().position(|t| t.kind == TokenKind::Punct && &b[t.span()] == b"&lt;").expect("the < a reference made");
        assert_eq!(placed.get(lt).map(|p| p.path.text()), Some("/r/@a".to_string()));
        let doctype = cutting.flat_tokens().iter().position(|t| &b[t.span()] == b"DOCTYPE").expect("the doctype's word");
        assert_eq!(placed.get(doctype), None);
        // Tokens the cut did not make of these bytes are refused.
        let other = cut_as(b"<q/>", &ShapeSet::new()).expect("cuts");
        assert_eq!(places(other.flat_tokens(), b).expect_err("another document's tokens"), "a name token at byte 1 that the xml cut of these bytes does not make".into());
        // The places and the values in the spill folder are those in memory.
        let toks = cutting.flat_tokens();
        let folder = std::env::temp_dir().join(format!("trex-xml-places-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        let spill = Placement::Spill(folder.clone());
        let (spilled_at, spilled_worth) = (places_with(toks, b, &spill).expect("places spilled"), values_with(toks, b, &spill).expect("values spilled"));
        assert!(std::fs::read_dir(&folder).expect("the folder reads").next().is_some(), "the places and the values are spilled");
        for i in 0..toks.len() {
            assert_eq!((spilled_at.get(i), spilled_worth.get(i, b)), (placed.get(i), worth.get(i, b)), "token {i}");
        }
        drop((spilled_at, spilled_worth));
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    /// The spans `pattern` matches over `bytes` read through the xml lens.
    fn spans(bytes: &[u8], pattern: &str) -> Vec<(usize, usize)> {
        let reading = crate::lens::read(bytes, &crate::lens::parse("xml").expect("a lens")).expect("reads");
        let parsed = crate::parse(pattern).expect(pattern);
        crate::engine::scan_reading(&parsed, &reading).expect(pattern).into_iter().map(|s| (s.start as usize, s.end as usize)).collect()
    }

    #[test]
    fn patterns_read_names_values_comments_records_and_members() {
        let b = b"<!DOCTYPE r [<!ENTITY e 'two words'>]>\n<r xmlns:p='urn:p'><i p:k='&e;'>one</i><i/><!--c--></r>";
        assert_eq!(spans(b, r"\{name}"), [(40, 41), (42, 49), (59, 60), (61, 64), (79, 80)]);
        assert_eq!(spans(b, r"\{name}{=r}"), [(40, 41)]);
        assert_eq!(spans(b, r"\{endtag}"), [(76, 77), (92, 93)]);
        assert_eq!(spans(b, r"\{endtag}{=i}"), [(76, 77)]);
        // A value reads as its document gives it, an entity's reference kept
        // as written: a reference token whose value is the entity's name,
        // and a unit whose fold gives what the entity's text takes replaced.
        assert_eq!(spans(b, r"\{string}{:two*}"), []);
        assert_eq!(spans(b, r"\{reference}{=e}"), [(66, 69)]);
        assert_eq!(spans(b, r"@super:reference{replaced=9} \{reference}"), [(66, 69)]);
        let refused = crate::parse(r"\{reference}{replaced=9}").expect_err("the token kind has no fold");
        assert!(refused.msg.contains("@super:reference{replaced=9}"), "{}", refused.msg);
        assert_eq!(spans(b, r"\{comment}{=c}"), [(82, 90)]);
        // Records and members by their folds; a match spans the unit's
        // tokens.
        assert_eq!(spans(b, r"\{record}{name=i}"), [(59, 77), (79, 80)]);
        assert_eq!(spans(b, r"\{record}{len=2}"), [(40, 93)]);
        assert_eq!(spans(b, r"\{record}{depth=1,keys=0}"), [(79, 80)]);
        assert_eq!(spans(b, r"\{member}{namespace=urn:p}"), [(61, 70)]);
        assert_eq!(spans(b, r"\{member}{path=/r/i[1]/@p:k}"), [(61, 70)]);
        assert_eq!(spans(b, r"@super:record{depth=1,keys=1} \{string}"), [(65, 70), (71, 74)]);
        // An attribute the DTD gives by default is among an element's keys
        // and in its defaulted list, and a comment's text takes a glob.
        let d = b"<!DOCTYPE r [<!ATTLIST i lang CDATA 'en'>]><r><i/><!-- TODO later --></r>";
        assert_eq!(spans(d, r"\{record}{defaulted=lang}"), [(47, 48)]);
        assert_eq!(spans(d, r"\{record}{keys=1}"), [(47, 48)]);
        assert_eq!(spans(d, r"\{record}{len>0}"), [(44, 72)]);
        assert_eq!(spans(d, r"\{comment}{:*TODO*}"), [(50, 69)]);
    }

    #[test]
    fn a_reference_to_an_entity_outside_the_file_reads_as_written() {
        // An external subset makes an undeclared entity a validity matter:
        // its references read as written, in content and in a value, and
        // the document names it.
        let b = b"<!DOCTYPE r SYSTEM 'r.dtd'><r a='x &e; y'>&e;&f;</r>";
        let doc = parse(b).expect("reads");
        assert_eq!(doc.value(1, b), "x &e; y");
        let references: Vec<(Kind, Option<&str>, bool)> = (2..=4).map(|k| (doc.node(k, b).kind(), doc.node(k, b).name(), doc.records[k].in_value)).collect();
        assert_eq!(references, [(Kind::Reference, Some("e"), true), (Kind::Reference, Some("e"), false), (Kind::Reference, Some("f"), false)]);
        assert_eq!(doc.unread, [("e".to_string(), Unread::Undeclared), ("f".to_string(), Unread::Undeclared)]);
        assert_eq!(doc.notes(), ["the entities &e; and &f; are declared nowhere TREX reads, so their references are kept as written"]);
        // An external parsed entity reads as written in content, and is
        // refused in an attribute value, as XML refuses it there.
        let b = b"<!DOCTYPE r [<!ENTITY c SYSTEM 'c.xml'>]><r>&c;</r>";
        let external = parse(b).expect("reads");
        assert_eq!((external.node(1, b).kind(), external.node(1, b).name()), (Kind::Reference, Some("c")));
        assert_eq!(external.notes(), ["the entity &c; has its text outside the file, so its references are kept as written"]);
        assert_eq!(
            parse(b"<!DOCTYPE r [<!ENTITY c SYSTEM 'c.xml'>]><r a='&c;'/>").expect_err("external in a value"),
            "a reference to the external entity &c;, inside an attribute value at byte 47".into()
        );
        // A document marked standalone declares every entity it references.
        assert_eq!(
            parse(b"<?xml version='1.0' standalone='yes'?><!DOCTYPE r SYSTEM 'r.dtd'><r>&e;</r>").expect_err("standalone"),
            "the entity &e;, which the document does not declare at byte 68".into()
        );
        // A parameter entity reference alone makes it a validity matter too.
        let b = b"<!DOCTYPE r [<!ENTITY % p '<!ENTITY a \"1\">'>%p;]><r>&a;&b;</r>";
        let parameter = parse(b).expect("reads");
        let references: Vec<(Kind, Option<&str>)> = (1..=2).map(|k| (parameter.node(k, b).kind(), parameter.node(k, b).name())).collect();
        assert_eq!(references, [(Kind::Reference, Some("a")), (Kind::Reference, Some("b"))]);
        assert_eq!((parameter.unread.len(), &parameter.kept[..]), (1, &[("a".to_string(), Replaced::Bytes(1))][..]));
        // The cut keeps the reference's tokens, and the reading carries the note.
        let reading = crate::lens::read(b"<!DOCTYPE r SYSTEM 'r.dtd'><r>&e;</r>", &crate::lens::parse("detect").expect("a lens")).expect("reads");
        assert_eq!(reading.notes, ["the entity &e; is declared nowhere TREX reads, so its references are kept as written"]);
        let found = crate::detect::detect(b"<!DOCTYPE r SYSTEM 'r.dtd'><r>&e;</r>");
        assert_eq!(found.types[0].evidence[1], "the entity &e; is declared nowhere TREX reads, so its references are kept as written");
    }

    #[test]
    fn a_declared_encoding_reads_through_the_text_lens() {
        let b = b"<?xml version=\"1.0\" encoding=\"Shift_JIS\"?><r a=\"\x82\xA0\">\x82\xA2</r>";
        let reading = crate::lens::read(b, &crate::lens::parse("detect").expect("a lens")).expect("reads");
        assert_eq!(reading.path, ["text", "xml"]);
        let worth = values(reading.flat_tokens(), &reading.bytes).expect("values");
        let heads: Vec<(String, (usize, usize))> = reading
            .flat_tokens()
            .iter()
            .enumerate()
            .filter(|(_, t)| t.kind == TokenKind::Json(ValueKind::Str))
            .map(|(i, t)| (worth.get(i, &reading.bytes).expect("a head's value").to_string(), reading.source_span(t.start(), t.end())))
            .collect();
        // Each value maps back to the Shift_JIS bytes from which it was read.
        assert_eq!(heads, [("\u{3042}".to_string(), (47, 51)), ("\u{3044}".to_string(), (52, 54))]);
        let found = crate::detect::detect(b);
        assert_eq!(found.types[0].name, "shift_jis");
        assert_eq!(found.types[0].inner.as_ref().map(|inner| inner.types[0].name), Some("xml"));
        assert_eq!(
            found.types[0].inner.as_ref().map(|inner| inner.types[0].evidence[0].as_str()),
            Some("a whole parse as XML 1.0: 1 element under the root r")
        );
    }

    /// `text` as Python's json.dumps writes a string: quoted, the quote and
    /// the backslash escaped, and every character outside printable ASCII
    /// written as its UTF-16 units.
    fn py_string(text: &str) -> String {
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
                '\x20'..='\x7e' => out.push(c),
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

    /// A name as expat gives it: `{namespace}local` for a name in a
    /// namespace, else as written.
    fn expanded(name: &str, namespace: Option<&str>) -> String {
        match namespace {
            Some(uri) => format!("{{{uri}}}{}", name.split_once(':').map_or(name, |(_, local)| local)),
            None => name.to_string(),
        }
    }

    /// The node lines tools/xml_oracle.py writes, made from TREX's reading
    /// `doc` of `text`: the nodes inside the root element in document order,
    /// with names and paths in expat's expanded form, an element's
    /// attributes after it in name order but its namespace declarations,
    /// which expat does not report, a reference in content as a line of its
    /// own, and a text of whitespace alone left out; and the file line's
    /// root, elements and depth.
    fn oracle_lines(doc: &Document, text: &[u8]) -> (Vec<String>, String) {
        let count = doc.len();
        let mut children: Vec<Vec<usize>> = vec![Vec::new(); count];
        for (k, node) in doc.nodes(text).enumerate() {
            if let (Some(parent), false) = (node.parent(), node.kind() == Kind::Attribute || doc.records[k].in_value) {
                children[parent].push(k);
            }
        }
        let name_of = |k: usize| {
            let node = doc.node(k, text);
            expanded(node.name().unwrap_or(""), node.namespace())
        };
        let label = |k: usize| match doc.records[k].kind {
            Kind::Element | Kind::Attribute => name_of(k),
            Kind::Text => "text()".to_string(),
            Kind::Comment => "comment()".to_string(),
            Kind::Instruction => format!("processing-instruction('{}')", doc.node(k, text).name().unwrap_or("")),
            Kind::Reference => "reference()".to_string(),
        };
        let declaration = |k: usize| doc.node(k, text).namespace() == Some(XMLNS_NAMESPACE);
        let mut paths = vec![String::new(); count];
        paths[doc.root] = format!("/{}", label(doc.root));
        for k in doc.root..count {
            let mut totals: HashMap<String, usize> = HashMap::new();
            for &kid in &children[k] {
                *totals.entry(label(kid)).or_insert(0) += 1;
            }
            let mut seen: HashMap<String, usize> = HashMap::new();
            for &kid in &children[k] {
                let step = label(kid);
                let place = seen.entry(step.clone()).or_insert(0);
                *place += 1;
                paths[kid] = if totals.get(&step).is_some_and(|&n| n > 1) { format!("{}/{step}[{place}]", paths[k]) } else { format!("{}/{step}", paths[k]) };
            }
        }
        let mut lines = Vec::new();
        let mut elements = 0usize;
        for k in doc.root..count {
            let node = doc.node(k, text);
            if k != doc.root && node.parent().is_none() {
                continue;
            }
            match node.kind() {
                Kind::Element => {
                    elements += 1;
                    let mut attributes: Vec<(String, Cow<str>)> = doc
                        .nodes(text)
                        .enumerate()
                        .filter(|(a, n)| n.kind() == Kind::Attribute && n.parent() == Some(k) && !declaration(*a))
                        .map(|(a, n)| (name_of(a), n.value()))
                        .collect();
                    attributes.sort();
                    let len = children[k].iter().filter(|&&kid| doc.records[kid].kind == Kind::Element).count();
                    lines.push(format!("element\t{}\tname={}\tlen={len}\tkeys={}", py_string(&paths[k]), py_string(&name_of(k)), attributes.len()));
                    for (name, value) in attributes {
                        lines.push(format!("attribute\t{}\tname={}\ttext={}", py_string(&format!("{}/@{name}", paths[k])), py_string(&name), py_string(&value)));
                    }
                }
                Kind::Attribute => {}
                Kind::Text if doc.records[k].blank => {}
                Kind::Text => lines.push(format!("text\t{}\ttext={}", py_string(&paths[k]), py_string(&doc.value(k, text)))),
                Kind::Comment => lines.push(format!("comment\t{}\ttext={}", py_string(&paths[k]), py_string(&doc.value(k, text)))),
                Kind::Instruction => {
                    let target = node.name().unwrap_or("");
                    lines.push(format!("instruction\t{}\tname={}\ttext={}", py_string(&paths[k]), py_string(target), py_string(&doc.value(k, text))));
                }
                Kind::Reference if doc.records[k].in_value => {}
                Kind::Reference => lines.push(format!("reference\t{}\tname={}", py_string(&paths[k]), py_string(node.name().unwrap_or("")))),
            }
        }
        let file = format!("root={} elements={elements} depth={}", py_string(&name_of(doc.root)), doc.depth);
        (lines, file)
    }

    /// The text the detect lens reads the document `bytes` as: the text a
    /// byte order mark, UTF-16 or UTF-32, or a declared encoding makes, or
    /// the bytes themselves.
    ///
    /// # Errors
    ///
    /// The declared encoding does not decode the bytes.
    fn lens_text(bytes: &[u8]) -> Result<Cow<'_, [u8]>, String> {
        let (encoding, mark) = crate::encoding::read_as(bytes);
        let declared = if mark == 0 { crate::encoding::declared::read(bytes) } else { None };
        match declared {
            Some(Ok((_, reading))) => Ok(Cow::Owned(reading.decoded.text.into_bytes())),
            Some(Err(why)) => Err(why),
            None if mark > 0 || encoding != crate::encoding::Encoding::Utf8 => Ok(crate::encoding::text_of(bytes)),
            None => Ok(Cow::Borrowed(bytes)),
        }
    }

    /// The document in `bytes` as the detect lens reads one, with the text
    /// from which it was read, [`lens_text`]'s, read by the xml cut's reader.
    fn read_document(bytes: &[u8]) -> Result<(Document, Cow<'_, [u8]>), String> {
        let text = lens_text(bytes)?;
        let doc = checked(&text)?;
        Ok((doc, text))
    }

    /// The document `text` parses to, after [`summarize`] has read it as
    /// parsing does: the same refusal, or the same root and declaration.
    /// Where the document references no internal entity the summary is the
    /// document's own. Where it does, the summary reads each reference
    /// replaced, so it nests at least as deep, has at least as many
    /// elements, and keeps unread every entity the document keeps unread.
    fn checked(text: &[u8]) -> Result<Document, ReadError> {
        let parsed = parse(text);
        match (summarize(text), &parsed) {
            (Err(summed), Err(why)) => assert_eq!(&summed, why, "summing refuses as parsing does"),
            (Ok(summed), Ok(doc)) => {
                let kept = summary_of(doc, text);
                let declared = |s: &Summary| (s.root.clone(), s.namespace.clone(), s.version, s.encoding.clone(), s.standalone);
                assert_eq!(declared(&summed), declared(&kept), "summing reads the root and the declaration as parsing does");
                if doc.kept.is_empty() {
                    assert_eq!(summed, kept, "summing reads as parsing does where no internal entity is referenced");
                } else {
                    assert!(summed.depth >= kept.depth && summed.elements >= kept.elements, "the references replaced nest as deep and have as many elements: summing gives {summed:?}, parsing {kept:?}");
                    assert!(kept.unread.iter().all(|u| summed.unread.contains(u)), "summing keeps unread what parsing does: summing gives {summed:?}, parsing {kept:?}");
                }
            }
            (summed, ours) => panic!("summing gives {summed:?} where parsing gives {:?}", ours.as_ref().map(|doc| summary_of(doc, text))),
        }
        parsed.inspect(|doc| read_back(doc, text))
    }

    /// Checks that every value of `doc`, read from `text`, reads back the
    /// same where it is borrowed as where it is decoded, with one span for
    /// each of its bytes, and with the length and the blank flag the reader
    /// gave its node.
    fn read_back(doc: &Document, text: &[u8]) {
        for (k, node) in doc.records.iter().enumerate() {
            let decoded = doc.decoded(k, text);
            let kind = node.kind.name();
            assert_eq!(doc.value(k, text), decoded.text, "node {k}, a {kind}, reads the same borrowed as decoded");
            assert_eq!((decoded.text.len(), decoded.spans.len()), (node.len, node.len), "node {k}, a {kind}: its length and its spans");
            assert_eq!(decoded.text.chars().all(is_space), node.blank, "node {k}, a {kind}: whether it is blank");
        }
    }

    #[test]
    fn every_value_reads_back_from_its_own_runs() {
        let b = b"<?xml version=\"1.0\"?>\r\n<!DOCTYPE r [<!ENTITY e \"x&amp;y\"><!ENTITY n \"<i>&e;</i>\"><!ATTLIST r d CDATA \"dv\" t NMTOKENS #IMPLIED>]>\r\n<r a=\"&e;&#9;b\r\nc\" t=\"  p\tq \"><!-- one\r\ntwo -->t&e;&n;<![CDATA[<c>\r\n]]><?pi da\r\nta?>&#x41;&lt;</r>";
        let doc = parse(b).expect("reads");
        read_back(&doc, b);
        // Each text from which a value or a name is read, other than the
        // document's own bytes, is in the table once: the default of d and
        // the name d. No entity's text is read into the document.
        assert_eq!(&doc.table[..], b"dvd");
        // The comment's CR LF is read inside its one run of the input.
        let comment = doc.records.iter().position(|n| n.kind == Kind::Comment).expect("a comment");
        assert_eq!(doc.value(comment, b), " one\ntwo ");
        assert_eq!(doc.records[comment].run_count, 1);
        let t = doc.nodes(b).position(|n| n.name() == Some("t")).expect("t");
        assert!(doc.records[t].collapsed);
        assert_eq!(doc.value(t, b), "p q");
        // A default is borrowed from the table, which spells it.
        let d = doc.records.iter().position(|n| n.defaulted).expect("d");
        assert!(matches!(doc.value(d, b), Cow::Borrowed("dv")));
        // A value the bytes contain unchanged is borrowed from them, and one
        // whose CR LF is read as a line feed is not.
        let plain = b"<r a='v w'>text<!--c\r\n--></r>";
        let doc = parse(plain).expect("reads");
        let borrowed: Vec<bool> = doc.nodes(plain).map(|n| matches!(n.value(), Cow::Borrowed(_))).collect();
        assert_eq!(borrowed, [true, true, true, false]);
    }

    /// A namespace declaration's name goes onto the bindings as it is read,
    /// its references replaced, and its spaces collapsed where the DTD
    /// declares the attribute other than CDATA. One the rules refuse binds
    /// nothing.
    #[test]
    fn a_namespace_declarations_name_is_read_into_its_binding() {
        let b = b"<!DOCTYPE r [<!ENTITY u \"urn:\"><!ATTLIST r xmlns:s NMTOKEN #IMPLIED>]><r xmlns:p='&u;p&#x41;' xmlns:s='  urn:s  '><p:c/><s:d/></r>";
        let doc = parse(b).expect("reads");
        let namespace = |name: &str| doc.nodes(b).find(|n| n.name() == Some(name)).and_then(|n| n.namespace()).map(str::to_string);
        assert_eq!((namespace("p:c"), namespace("s:d")), (Some("urn:pA".to_string()), Some("urn:s".to_string())));
        read_back(&doc, b);
        assert_eq!(parse(b"<r xmlns:p='http://www.w3.org/2000/xmlns/'/>").expect_err("refused"), "a prefix bound to a namespace Namespaces in XML reserves at byte 3".into());
        assert_eq!(parse(b"<r xmlns:xml='urn:x'/>").expect_err("refused"), "the prefix xml bound to a namespace other than its own at byte 3".into());
    }

    /// What [`summarize`] gives of a document that `doc` parsed whole from
    /// `input`.
    fn summary_of(doc: &Document, input: &[u8]) -> Summary {
        let root = doc.node(doc.root, input);
        Summary {
            root: root.name().unwrap_or("").to_string(),
            namespace: root.namespace().map(str::to_string),
            version: doc.version,
            encoding: doc.encoding.clone(),
            standalone: doc.standalone,
            depth: doc.depth,
            elements: doc.records.iter().filter(|n| n.kind == Kind::Element).count() as u128,
            unread: doc.unread.clone(),
        }
    }

    /// One test of the W3C suite, as tools/xml_oracle.py writes its catalog.
    struct SuiteTest {
        id: String,
        kind: String,
        entities: String,
        version: String,
        edition: String,
        recommendation: String,
        namespace: String,
        document: String,
    }

    fn suite_tests() -> Vec<SuiteTest> {
        let path = crate::oracle::corpus_dir().join("oracle").join("xmlts").join("tests.tsv");
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", path.display()));
        text.lines()
            .map(|line| {
                let f: Vec<&str> = line.split('\t').collect();
                assert_eq!(f.len(), 8, "a tests.tsv line of eight fields: {line}");
                SuiteTest {
                    id: f[0].to_string(),
                    kind: f[1].to_string(),
                    entities: f[2].to_string(),
                    version: f[3].to_string(),
                    edition: f[4].to_string(),
                    recommendation: f[5].to_string(),
                    namespace: f[6].to_string(),
                    document: f[7].to_string(),
                }
            })
            .collect()
    }

    /// Every test document of the W3C XML conformance suite reads as its
    /// catalog says, under the rules by which TREX reads, and as Python's
    /// xml.etree, over expat, reads it, per the oracle's dumps: where both
    /// read a document, the same nodes in the same order with the same
    /// names, paths and values. Every difference is counted by its cause.
    #[test]
    fn every_document_of_the_suite_reads_as_its_catalog_and_expat_say() {
        let base = crate::oracle::source_dir("xmlts");
        let dumps: HashMap<String, crate::oracle::Dump> = crate::oracle::dumps("xmlts")
            .into_iter()
            .map(|d| (d.file.strip_prefix(&base).expect("a suite document").to_string_lossy().replace('\\', "/"), d))
            .collect();
        let mut causes: std::collections::BTreeMap<String, Vec<String>> = std::collections::BTreeMap::new();
        let mut cause = |name: String, test: &SuiteTest, detail: String| causes.entry(name).or_default().push(format!("{} {}: {detail}", test.id, test.document));
        let mut agreed = 0usize;
        for test in suite_tests() {
            let dump = dumps.get(&test.document).unwrap_or_else(|| panic!("{}: no dump", test.document));
            let bytes = dump.data();
            let ours = read_document(&bytes);
            let edition5 = test.edition.is_empty() || test.edition.split_whitespace().any(|e| e == "5");
            let xml11 = test.version == "1.1" || test.recommendation.contains("1.1");
            // The measured claim read another encoding than the declared one,
            // or a mark or the units another than the declaration names.
            let measured = match crate::encoding::declared::read(&bytes) {
                Some(Ok((declared, reading))) => crate::encoding::legacy::claim(&declared.encoding).is_some_and(|claim| claim.declared.name != reading.encoding),
                Some(Err(_the_declared_encoding_does_not_read)) => false,
                None => false,
            };
            let (read_as, mark) = crate::encoding::read_as(&bytes);
            let text = crate::encoding::text_of(&bytes);
            let against = crate::encoding::declared::against(&text, read_as, mark > 0).is_some();
            // A document type declaration naming an external subset, which a
            // catalog may not count among the entities a test needs.
            let subset = text.windows(9).position(|w| w == b"<!DOCTYPE").is_some_and(|at| {
                let head = &text[at..];
                let end = match head.iter().position(|&c| c == b'[' || c == b'>') {
                    Some(p) => p,
                    None => head.len(),
                };
                head[..end].windows(6).any(|w| w == b"SYSTEM" || w == b"PUBLIC")
            });
            let tag = format!(
                "{}{}{}{}{}{}{}",
                test.kind,
                if edition5 { "" } else { ", editions before the fifth" },
                if xml11 { ", XML 1.1" } else { "" },
                if test.namespace == "no" { ", namespaces off" } else { "" },
                if matches!(test.entities.as_str(), "" | "none") && !subset { "" } else { ", external entities" },
                if measured { ", another encoding measured" } else { "" },
                if against { ", the declaration against the mark" } else { "" },
            );
            match (&ours, &dump.error) {
                (Ok((_, text)), Some(theirs)) => {
                    // An entity TREX keeps as written is one expat calls
                    // undefined, whichever entity it is, the document's own
                    // reference or one inside an internal entity's text.
                    let named = theirs.split("undefined entity &").nth(1).and_then(|rest| rest.split(';').next());
                    let summed = summarize(text).expect("summing reads what parsing reads");
                    if named.is_some_and(|name| summed.unread.iter().any(|(n, _)| n == name)) {
                        cause(format!("{tag}: TREX keeps an entity as written, expat calls it undefined"), &test, theirs.clone());
                    } else {
                        cause(format!("{tag}: TREX reads, expat refuses ({})", theirs.split(':').take(2).collect::<Vec<_>>().join(":")), &test, theirs.clone());
                    }
                }
                (Err(why), None) => cause(format!("{tag}: TREX refuses, expat reads"), &test, why.clone()),
                (Err(why), Some(_)) => {
                    if matches!(test.kind.as_str(), "valid" | "invalid") {
                        cause(format!("{tag}: both refuse a well-formed document"), &test, why.clone());
                    } else {
                        agreed += 1;
                    }
                }
                (Ok((doc, text)), None) => {
                    let (lines, file) = oracle_lines(doc, text);
                    let theirs: Vec<&str> = dump.lines.iter().map(String::as_str).collect();
                    let head = format!("root={} elements={} depth={}", dump.field("root").unwrap_or(""), dump.field("elements").unwrap_or(""), dump.field("depth").unwrap_or(""));
                    if let Some(at) = (0..lines.len().max(theirs.len())).find(|&k| lines.get(k).map(String::as_str) != theirs.get(k).copied()) {
                        cause(format!("{tag}: both read, the nodes differ"), &test, format!("line {at}: {:?} where expat gives {:?}", lines.get(at), theirs.get(at)));
                    } else if file != head {
                        cause(format!("{tag}: both read, the file line differs"), &test, format!("{file} where expat gives {head}"));
                    } else if test.kind == "not-wf" {
                        cause(format!("{tag}: both read a document the catalog calls not well-formed"), &test, String::new());
                    } else {
                        agreed += 1;
                    }
                }
            }
        }
        // Each group of differences, distinguished by the test's catalog
        // attributes, how each reader did and expat's error, with the cause
        // that makes it.
        let fifth = "the fifth edition's names, which expat reads with the older tables";
        let older = "a verdict for the editions before the fifth, under whose names the document is not well-formed; TREX reads with the fifth's";
        let xml11 = "XML 1.1's rules, where expat applies 1.0's to the document";
        let outside = "an entity whose text or declaration is outside the document, or declared nowhere, which TREX keeps as written and xml.etree calls undefined";
        let unread = "the error is in text outside the document, which neither reader reads";
        let unread_entity = "the error is in an external entity's text, which TREX does not read, keeping the reference as written, and xml.etree calls the entity undefined";
        let namespaces = "a test for a reader with namespaces off, whose names Namespaces in XML refuses";
        let measured = "the measured claim reads windows-1252 where the declared ISO-8859-1 gives a C1 control";
        let mark = "a declaration of another encoding than the one in which the bytes are written, read as the bytes say, the evidence naming it";
        let known: &[(usize, &str, &str)] = &[
            (1, "error, XML 1.1, external entities: TREX keeps an entity as written, expat calls it undefined", unread_entity),
            (1, "error, XML 1.1: TREX refuses, expat reads", "an error test a reader may refuse: the version 42.88, for which XML gives no rules"),
            (3, "error, external entities: TREX keeps an entity as written, expat calls it undefined", unread_entity),
            (2, "error, external entities: TREX reads, expat refuses (ParseError: not well-formed (invalid token))", "ISO-2022-JP, which expat does not decode"),
            (4, "error, external entities: TREX reads, expat refuses (ValueError: multi-byte encodings are not supported)", "EUC-JP and Shift_JIS, which expat does not decode"),
            (2, "invalid, XML 1.1, another encoding measured: both read, the nodes differ", measured),
            (3, "invalid, XML 1.1: TREX reads, expat refuses (ParseError: not well-formed (invalid token))", xml11),
            (6, "invalid, external entities: TREX keeps an entity as written, expat calls it undefined", outside),
            (2, "invalid, namespaces off: both refuse a well-formed document", namespaces),
            (1, "invalid: TREX keeps an entity as written, expat calls it undefined", outside),
            (12, "invalid: TREX reads, expat refuses (ParseError: not well-formed (invalid token))", fifth),
            (2, "not-wf, XML 1.1, another encoding measured: both read, the nodes differ", measured),
            (23, "not-wf, XML 1.1, external entities: TREX keeps an entity as written, expat calls it undefined", unread_entity),
            (6, "not-wf, XML 1.1, external entities: both read a document the catalog calls not well-formed", unread),
            (32, "not-wf, XML 1.1: TREX refuses, expat reads", xml11),
            (1, "not-wf, editions before the fifth, XML 1.1, another encoding measured: TREX reads, expat refuses (ParseError: not well-formed (invalid token))", older),
            (2, "not-wf, editions before the fifth, XML 1.1: TREX reads, expat refuses (ParseError: not well-formed (invalid token))", older),
            (302, "not-wf, editions before the fifth: TREX reads, expat refuses (ParseError: not well-formed (invalid token))", older),
            (9, "not-wf, external entities: TREX keeps an entity as written, expat calls it undefined", unread_entity),
            (1, "not-wf, external entities: TREX refuses, expat reads", "a processing instruction named xml, which expat reads and TREX refuses as the catalog does"),
            (50, "not-wf, external entities: both read a document the catalog calls not well-formed", unread),
            (2, "not-wf, the declaration against the mark: TREX reads, expat refuses (ParseError: encoding specified in XML declaration is incorrect)", mark),
            (1, "not-wf, the declaration against the mark: both read a document the catalog calls not well-formed", mark),
            (4, "valid, XML 1.1, another encoding measured: both read, the nodes differ", measured),
            (13, "valid, XML 1.1, external entities: TREX keeps an entity as written, expat calls it undefined", outside),
            (13, "valid, XML 1.1, external entities: TREX reads, expat refuses (ParseError: not well-formed (invalid token))", xml11),
            (5, "valid, XML 1.1, namespaces off: both refuse a well-formed document", namespaces),
            (2, "valid, XML 1.1: TREX reads, expat refuses (ParseError: must not undeclare prefix)", "Namespaces in XML 1.1's undeclared prefix, which expat reads with 1.0's rules"),
            (2, "valid, XML 1.1: TREX reads, expat refuses (ParseError: not well-formed (invalid token))", xml11),
            (5, "valid, XML 1.1: TREX reads, expat refuses (ParseError: reference to invalid character number)", xml11),
            (9, "valid, XML 1.1: both read, the nodes differ", "XML 1.1's line ends, NEL and LS, which expat keeps as characters"),
            (23, "valid, external entities: TREX keeps an entity as written, expat calls it undefined", outside),
            (1, "valid, external entities: TREX reads, expat refuses (ParseError: undefined entity &tricky;)", "the declarations in an internal parameter entity, which expat does not read"),
            (6, "valid, namespaces off: both refuse a well-formed document", namespaces),
            (301, "valid: TREX reads, expat refuses (ParseError: not well-formed (invalid token))", fifth),
        ];
        let mut problems = Vec::new();
        for &(count, group, why) in known {
            match causes.remove(group) {
                Some(cases) if cases.len() == count => {}
                Some(cases) => problems.push(format!("{} where {count} are known, {why}: {group}\n    {}", cases.len(), cases.join("\n    "))),
                None => problems.push(format!("none where {count} are known, {why}: {group}")),
            }
        }
        for (group, cases) in &causes {
            problems.push(format!("{} of no known cause: {group}\n    {}", cases.len(), cases.join("\n    ")));
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
        assert_eq!(agreed, 1733, "the tests on which the catalog and both readers agree");
    }

    /// Every XML document in the corpus besides the suite, the file-type
    /// fixtures, the small samples and the PRONOM export's records, reads as
    /// Python's xml.etree reads it: refused where expat refuses it, and
    /// otherwise the same nodes in the same order with the same names, paths
    /// and values. A declaration of another encoding than its byte order
    /// mark declares, which expat refuses, is read as the mark says.
    #[test]
    fn every_xml_document_of_the_corpus_reads_as_expat_reads_it() {
        let (mut read, mut refused, mut against) = (0usize, 0usize, 0usize);
        let mut problems: Vec<String> = Vec::new();
        for source in ["file-type", "small", "skeleton"] {
            for dump in crate::oracle::dumps_of(source, |format| format == "xml") {
                let name = format!("{source}/{}", dump.name);
                let bytes = dump.data();
                let ours = read_document(&bytes);
                let (read_as, mark) = crate::encoding::read_as(&bytes);
                if ours.is_ok()
                    && crate::encoding::declared::against(&crate::encoding::text_of(&bytes), read_as, mark > 0).is_some()
                    && dump.error.as_deref().is_some_and(|e| e.contains("encoding specified in XML declaration is incorrect"))
                {
                    against += 1;
                    continue;
                }
                match (ours, &dump.error) {
                    (Ok((doc, text)), None) => {
                        read += 1;
                        let (lines, file) = oracle_lines(&doc, &text);
                        let theirs: Vec<&str> = dump.lines.iter().map(String::as_str).collect();
                        let head = format!("root={} elements={} depth={}", dump.field("root").unwrap_or(""), dump.field("elements").unwrap_or(""), dump.field("depth").unwrap_or(""));
                        if let Some(at) = (0..lines.len().max(theirs.len())).find(|&k| lines.get(k).map(String::as_str) != theirs.get(k).copied()) {
                            problems.push(format!("{name}: line {at} is {:?} where expat gives {:?}", lines.get(at), theirs.get(at)));
                        } else if file != head {
                            problems.push(format!("{name}: {file} where expat gives {head}"));
                        }
                    }
                    (Err(_both_refuse), Some(_expat_refuses_it_too)) => refused += 1,
                    (Err(why), None) => problems.push(format!("{name}: refused ({why}) where expat reads it")),
                    (Ok(_), Some(theirs)) => problems.push(format!("{name}: read where expat refuses it: {theirs}")),
                }
            }
        }
        assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
        assert!(read > 1500, "{read} documents read by both readers, {refused} refused by both");
        assert_eq!(against, 1, "the documents whose declaration names another encoding than their byte order mark");
    }

    #[test]
    fn version_1_1_reads_by_its_own_rules() {
        let b = "<?xml version=\"1.1\"?><r>a\u{85}b&#x1;</r>".as_bytes();
        let doc = parse(b).expect("reads");
        assert_eq!(doc.version, Version::Xml11);
        assert_eq!(doc.value(1, b), "a\nb\u{1}");
        assert_eq!(parse(b"<?xml version=\"1.1\"?><r>\x01</r>").expect_err("restricted"), "U+0001, which XML 1.1 admits only as a reference, at byte 24".into());
    }

    /// An XML document for whose stores the system refuses the memory is
    /// read as that refusal, by parse and by the layout detection that reads
    /// it, never as bytes of another kind; once the memory is given it reads.
    #[test]
    fn a_document_whose_memory_the_system_refuses_is_read_as_refused() {
        use crate::spill::{Ceiling, Refused};
        let text: Vec<u8> = b"<r>".iter().copied().chain(std::iter::repeat_n(*b"<c/>", 1000).flatten()).chain(*b"</r>").collect();
        let ceiling = Ceiling::vectors(16);
        let parsed = parse(&text);
        let detected = layout(&text);
        drop(ceiling);
        match parsed {
            Ok(_) => panic!("the document read whole under a ceiling of 16 bytes"),
            Err(ReadError::Refused { refused: Refused::Memory { bytes }, .. }) => assert!(bytes > 16, "{bytes} bytes"),
            Err(other) => panic!("not refused by the system: {other}"),
        }
        match detected {
            Ok(found) => panic!("detection said {found:?} under a ceiling of 16 bytes"),
            Err(why) => assert!(matches!(&why, ReadError::Refused { refused: Refused::Memory { bytes }, .. } if *bytes > 16), "{why}"),
        }
        parse(&text).expect("reads once the memory is given");
        assert!(layout(&text).expect("detection reads").is_some(), "detection names the xml cut");
    }
}
