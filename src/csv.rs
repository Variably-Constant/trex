//! Tables of separated values: CSV as RFC 4180 lays it out, and TSV quoted
//! the same way with a tab between the fields, read as Python's `csv` module
//! reads them in its strict mode. A reader keeps every field's position in
//! the bytes. Whether the first row names the columns is read from TREX's own
//! signals over each column: what the lexer finds in the first row's cell
//! against what it finds in the cells below it. The cut over what was read
//! makes a row a record of members, as a JSON Lines line is: a header field
//! is a token of kind `name`, a data field a head token of kind `string`
//! containing its text with the doubled quotes undone, the standard cut's tokens
//! following over that text. The records are the partition, and the members
//! and the text's own groupings are layers. Every token has its path,
//! `/row/column`, the row counted from one with a header as row 1, and the
//! column named by its header or counted from one where there is none, as
//! RFC 7111 counts them.

use std::borrow::Cow;
use std::sync::Arc;

use crate::custom::ShapeSet;
use crate::json::{Folds, Kind, LineRecord, MemberRecord, Places, PlacesWriter, ValueKind};
use crate::lens::{CutInput, Cutting, Layout};
use crate::lexer::{Standard, TextTokens, lex_stored_as};
use crate::names::{NameStack, Names};
use crate::paths::{LabelTable, Steps, StepsWriter};
use crate::spill::{BLOCK, Placement, ReadError, SpillError, Stack, Store, Writer, sorted};
use crate::supertoken::{
    self, CutValues, Layer, Role, SuperToken, Text, TextsBuilder, TokenSink, UnitCount, UnitSink, UnitsWriter, cut_across_cores, placed_token, units_as,
    units_written,
};
use crate::token::{Token, TokenKind};

/// The separators a table is read at, a tie between them going to the one
/// listed first.
pub const SEPARATORS: [u8; 4] = *b"\t,;|";

/// One field as read: its bytes, its quotes among them where it is quoted.
/// Its fields have fixed positions in memory, so a store of fields can go to
/// a spill file.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Field {
    pub start: usize,
    pub end: usize,
    pub quoted: bool,
}

impl Field {
    /// The field's text with the doubled quotes undone, read again from
    /// `bytes`, the bytes from which it was read. It is borrowed where it is
    /// in the bytes unchanged.
    ///
    /// # Panics
    ///
    /// `bytes` are not the bytes the field was read from.
    #[must_use]
    pub fn text<'a>(&self, bytes: &'a [u8]) -> Cow<'a, str> {
        let raw = &bytes[self.start..self.end];
        match raw {
            [b'"', inside @ .., b'"'] if self.quoted && inside.contains(&b'"') => {
                Cow::Owned(field_text(raw).expect("a field is whole characters of the text"))
            }
            [b'"', inside @ .., b'"'] if self.quoted => Cow::Borrowed(std::str::from_utf8(inside).expect("a field is whole characters of the text")),
            _ => Cow::Borrowed(std::str::from_utf8(raw).expect("a field is whole characters of the text")),
        }
    }

    /// The bytes of [`Field::text`].
    fn text_bytes<'a>(&self, bytes: &'a [u8]) -> Cow<'a, [u8]> {
        let raw = &bytes[self.start..self.end];
        match raw {
            [b'"', inside @ .., b'"'] if self.quoted && inside.contains(&b'"') => Cow::Owned(unquoted(inside)),
            [b'"', inside @ .., b'"'] if self.quoted => Cow::Borrowed(inside),
            _ => Cow::Borrowed(raw),
        }
    }
}

/// One record: its bytes from the first field's start to the last field's
/// end, the line it starts on, from 1, and where its fields are among the
/// table's. Its fields have fixed positions in memory, so a store of records
/// can go to a spill file.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Record {
    pub start: usize,
    pub end: usize,
    pub first: usize,
    pub fields: usize,
    pub line: u64,
}

/// A table as read: its records, and the fields of every record one after
/// another, each in memory or in the spill folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Records {
    pub records: Store<Record>,
    pub fields: Store<Field>,
}

impl Records {
    /// The fields of `record`.
    #[must_use]
    pub fn fields(&self, record: &Record) -> &[Field] {
        &self.fields[record.first..record.first + record.fields]
    }

    /// How many records there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Whether there is no record.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }
}

/// The standard cut's tokens over every field's text of `records` under the
/// declared `shapes`, lexed once across the cores, field `k` of the table's
/// fields at `k`. A token's span is in its field's text, the doubled quotes
/// of a quoted field undone, as [`Field::text`] gives it. The table
/// detection reads the tokens for the column kinds and the header, and the
/// cut places them in the file.
///
/// # Errors
///
/// `TREX_SPILL` has a value it does not take, or a store could not be made
/// or written.
fn cell_tokens(records: &Records, bytes: &[u8], shapes: &ShapeSet, place: &Placement) -> Result<TextTokens, SpillError> {
    TextTokens::of(records.fields.len(), |k| Some(records.fields[k].text_bytes(bytes)), shapes, place)
}

/// Refuses the field `f` of `b` where its text is not UTF-8, naming the
/// position in its text, its doubled quotes undone, where the UTF-8 breaks.
fn utf8(b: &[u8], f: &Field) -> Result<(), String> {
    let raw = if f.quoted { &b[f.start + 1..f.end - 1] } else { &b[f.start..f.end] };
    if crate::utf8_simd::is_utf8(raw) {
        return Ok(());
    }
    let text: Vec<u8> = if f.quoted { unquoted(raw) } else { raw.to_vec() };
    match std::str::from_utf8(&text) {
        Ok(_) => Ok(()),
        Err(e) => Err(format!("bytes that are not UTF-8 in the field at byte {} ({e})", f.start)),
    }
}

/// The inside of a quoted field, `inside`, each doubled quote read as one.
fn unquoted(inside: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(inside.len());
    let mut k = 0;
    while k < inside.len() {
        out.push(inside[k]);
        k += 1 + usize::from(inside[k] == b'"' && inside.get(k + 1) == Some(&b'"'));
    }
    out
}

/// The records of `b`, the fields of each separated by `separator`: a field
/// that opens with a quote runs to the quote that closes it, two quotes
/// inside it standing for one, and any other field runs to the next
/// separator or line end, a quote inside it a character of its own, as a NUL
/// is in any field. A line end is a line feed, a carriage return, or both; a
/// line with nothing on it is not a record.
///
/// # Errors
///
/// Bytes that are not UTF-8; anything but a separator or a line end after a
/// closing quote; the input ending inside a quoted field; or `TREX_SPILL`
/// having a value it does not take, as [`ReadError::Invalid`]. A store the
/// system would not make or write, as [`ReadError::Refused`].
pub fn parse(b: &[u8], separator: u8) -> Result<Records, ReadError> {
    parse_with(b, separator, &Placement::Measured)
}

/// [`parse`], with each store placed by `place`. The bytes are read twice:
/// once to count the records and the fields, then into stores made at those
/// counts.
///
/// # Errors
///
/// What [`parse`] refuses.
pub(crate) fn parse_with(b: &[u8], separator: u8, place: &Placement) -> Result<Records, ReadError> {
    read_records(b, separator, place)?.map_err(ReadError::Invalid)
}

/// [`parse_with`], keeping its two kinds of error separate: the outer error is
/// a store that could not be made or written, and the inner one is what the
/// bytes' reading refuses.
fn read_records(b: &[u8], separator: u8, place: &Placement) -> Result<Result<Records, String>, SpillError> {
    read_records_known(b, separator, place, false)
}

/// [`read_records`], `known` saying the whole of `b` was read as UTF-8, so
/// that no field's bytes are read again for it.
fn read_records_known(b: &[u8], separator: u8, place: &Placement, known: bool) -> Result<Result<Records, String>, SpillError> {
    let (mut records, mut fields) = (0usize, 0usize);
    if let Err(refused) = walk(b, separator, known, |_| fields += 1, |_| records += 1) {
        return Ok(Err(refused));
    }
    let mut record_writer = Writer::placed(records, place)?;
    let mut field_writer = Writer::placed(fields, place)?;
    // The count above read every field's bytes as UTF-8.
    let read = walk(
        b,
        separator,
        true,
        |f| {
            field_writer.push(f);
        },
        |r| {
            record_writer.push(r);
        },
    );
    if let Err(refused) = read {
        return Ok(Err(refused));
    }
    Ok(Ok(Records { records: record_writer.finish()?, fields: field_writer.finish()? }))
}

/// Gives `field` each field of `b` and `record` each record, in order, as
/// [`parse`] reads them, each field's bytes read as UTF-8 unless `utf8_read`
/// says every field's were.
fn walk(b: &[u8], separator: u8, utf8_read: bool, mut field: impl FnMut(Field), mut record: impl FnMut(Record)) -> Result<(), String> {
    let mut i = 0usize;
    let mut line = 1u64;
    let mut before = 0usize;
    while i < b.len() {
        match b[i] {
            b'\n' => {
                i += 1;
                line += 1;
                continue;
            }
            b'\r' => {
                i += 1 + usize::from(b.get(i + 1) == Some(&b'\n'));
                line += 1;
                continue;
            }
            _ => {}
        }
        let (start, first_line) = (i, line);
        let mut count = 0usize;
        let mut end: usize;
        loop {
            let f = if b.get(i) == Some(&b'"') {
                let open = i;
                let mut j = i + 1;
                loop {
                    match b.get(j) {
                        None => return Err(format!("the input ends inside the quoted field opened at byte {open}")),
                        Some(b'"') if b.get(j + 1) == Some(&b'"') => j += 2,
                        Some(b'"') => {
                            j += 1;
                            break;
                        }
                        Some(&c) => {
                            if c == b'\n' || (c == b'\r' && b.get(j + 1) != Some(&b'\n')) {
                                line += 1;
                            }
                            j += 1;
                        }
                    }
                }
                match b.get(j) {
                    None | Some(b'\r' | b'\n') => {}
                    Some(&c) if c == separator => {}
                    Some(_) => return Err(format!("a separator or a line end expected after the quoted field closing at byte {}", j - 1)),
                }
                Field { start: open, end: j, quoted: true }
            } else {
                let mut j = i;
                while let Some(&c) = b.get(j) {
                    if c == separator || c == b'\r' || c == b'\n' {
                        break;
                    }
                    j += 1;
                }
                Field { start: i, end: j, quoted: false }
            };
            if !utf8_read {
                utf8(b, &f)?;
            }
            (i, end) = (f.end, f.end);
            count += 1;
            field(f);
            match b.get(i) {
                Some(&c) if c == separator => i += 1,
                Some(b'\r') => {
                    i += 1 + usize::from(b.get(i + 1) == Some(&b'\n'));
                    line += 1;
                    break;
                }
                Some(b'\n') => {
                    i += 1;
                    line += 1;
                    break;
                }
                _ => break,
            }
        }
        record(Record { start, end, first: before, fields: count, line: first_line });
        before += count;
    }
    Ok(())
}

/// The text of a field from its bytes: a quoted field's inside with the
/// doubled quotes undone, any other field as written.
///
/// # Errors
///
/// Bytes that are not UTF-8; every field [`parse`] reads is UTF-8.
pub fn field_text(bytes: &[u8]) -> Result<String, String> {
    let raw = match bytes {
        [b'"', inside @ .., b'"'] => unquoted(inside),
        other => other.to_vec(),
    };
    String::from_utf8(raw).map_err(|e| format!("bytes that are not UTF-8 in a field ({})", e.utf8_error()))
}

/// What TREX's lexer reads in a field: nothing, one token of a typed kind,
/// words alone, or text of several kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Class {
    Empty,
    Typed(TokenKind),
    Words,
    Text,
}

/// A field as the signals read it.
#[derive(Clone, Debug)]
struct Cell {
    class: Class,
    /// The text written as its runs of character classes, `A` an upper case
    /// letter, `a` a lower case one, `9` a digit, a space for a space and any
    /// other character as itself: `E1` is `A9`, `EventId` is `AaAa`.
    shape: String,
    /// The significant tokens.
    tokens: usize,
    /// A number's digits before its point, and whether it has one.
    number: Option<(usize, bool)>,
    text: String,
}

fn shape_of(text: &str) -> String {
    let mut out = String::new();
    shape_into(text, &mut out);
    out
}

/// Writes the shape of `text` into `out`, cleared first, as [`shape_of`]
/// gives it, so that one buffer serves every cell a reading writes a shape
/// for.
fn shape_into(text: &str, out: &mut String) {
    out.clear();
    for c in text.trim().chars() {
        let class = if c.is_uppercase() {
            'A'
        } else if c.is_alphabetic() {
            'a'
        } else if c.is_ascii_digit() {
            '9'
        } else if c.is_whitespace() {
            ' '
        } else {
            c
        };
        if !out.ends_with(class) || !matches!(class, 'A' | 'a' | '9' | ' ') {
            out.push(class);
        }
    }
}

/// Whether a token of `kind` is a typed value: a number, a timestamp, an
/// address and the rest the lexer recognizes, rather than a word, a mark or
/// a bracket.
fn typed(kind: TokenKind) -> bool {
    !matches!(kind, TokenKind::Word | TokenKind::Punct | TokenKind::Whitespace | TokenKind::Quoted | TokenKind::Open(_) | TokenKind::Close(_))
}

/// The class of the field `text` and how many significant tokens it has,
/// from `toks`, the standard cut's tokens over the text.
fn read_class(text: &str, toks: &[Token]) -> (Class, usize) {
    // Marks that join the words of one name: `first_name`, `e-mail`,
    // `no./unit`.
    let joiner = |t: &Token| t.kind == TokenKind::Punct && matches!(&text.as_bytes()[t.start()..t.end()], b"_" | b"-" | b"." | b"/" | b"'" | b"&");
    let (mut tokens, mut first, mut words, mut joined) = (0usize, None, false, true);
    for t in toks.iter().filter(|t| t.is_significant()) {
        tokens += 1;
        first.get_or_insert(t.kind);
        words |= t.kind == TokenKind::Word;
        joined &= t.kind == TokenKind::Word || joiner(t);
    }
    let class = match first {
        None => Class::Empty,
        Some(kind) if tokens == 1 && typed(kind) => Class::Typed(kind),
        _ if words && joined => Class::Words,
        _ => Class::Text,
    };
    (class, tokens)
}

/// A number's digits before its point and whether it has one, where `class`
/// is the class of the field `text` and reads it as a number.
fn number_of(class: Class, text: &str) -> Option<(usize, bool)> {
    match class {
        Class::Typed(TokenKind::Number) => {
            let digits = text.trim().trim_start_matches(['-', '+']);
            let (whole, point) = match digits.split_once('.') {
                Some((whole, _)) => (whole, true),
                None => (digits, false),
            };
            Some((whole.chars().filter(char::is_ascii_digit).count(), point))
        }
        _ => None,
    }
}

/// The field `text` as the signals read it, from `toks`, the standard cut's
/// tokens over the text.
fn cell(text: &str, toks: &[Token]) -> Cell {
    let (class, tokens) = read_class(text, toks);
    Cell { class, shape: shape_of(text), tokens, number: number_of(class, text), text: text.trim().to_string() }
}

/// A field below the first row as [`Below`] reads it: a [`Cell`] without its
/// shape, its text borrowed from the field's. A cell of words has its shape
/// written into a buffer that every cell's reading shares.
struct CellRef<'a> {
    class: Class,
    tokens: usize,
    number: Option<(usize, bool)>,
    /// The text, trimmed.
    text: &'a str,
}

impl<'a> CellRef<'a> {
    /// The field `text` as the signals read it, from `toks`, the standard
    /// cut's tokens over the text.
    fn of(text: &'a str, toks: &[Token]) -> CellRef<'a> {
        let (class, tokens) = read_class(text, toks);
        CellRef { class, tokens, number: number_of(class, text), text: text.trim() }
    }
}

/// The coarser kind a column is read by: a typed kind, words, or text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Group {
    Typed(TokenKind),
    Words,
    Text,
}

fn group(class: Class) -> Option<Group> {
    match class {
        Class::Empty => None,
        Class::Typed(kind) => Some(Group::Typed(kind)),
        Class::Words => Some(Group::Words),
        Class::Text => Some(Group::Text),
    }
}

/// How many of a column's cells are in each group: each group in the order
/// the column's cells first show it, with its count. A column has few groups,
/// and a cell finds its own by comparing them in turn.
#[derive(Default)]
struct Groups(Vec<(Group, usize)>);

impl Groups {
    /// Counts a cell of `class`. An empty cell is in no group.
    fn add(&mut self, class: Class) {
        if let Some(g) = group(class) {
            match self.0.iter_mut().find(|(seen, _)| *seen == g) {
                Some((_, n)) => *n += 1,
                None => self.0.push((g, 1)),
            }
        }
    }

    /// How many cells are in a group, every cell but the empty ones.
    fn total(&self) -> usize {
        self.0.iter().map(|&(_, n)| n).sum()
    }

    /// The group more than half the cells are in, where one is.
    fn dominant(&self) -> Option<Group> {
        let total = self.total();
        self.0.iter().find(|&&(_, n)| n * 2 > total).map(|&(g, _)| g)
    }
}

/// What the cells of a column below the first row say against its first
/// cell, read one cell at a time.
#[derive(Default)]
struct Below {
    groups: Groups,
    /// The first number's digits before its point and whether it has one,
    /// and whether every number below has the same.
    number: Option<((usize, bool), bool)>,
    /// Whether a cell's text is the first cell's.
    repeats: bool,
    /// How many cells are words alone.
    words: usize,
    /// The shape of words a running majority vote leads with, and its lead.
    /// Where more than half the cells of words share a shape, it is this one.
    leader: Option<(String, usize)>,
    /// The fewest tokens in a cell of text.
    fewest: Option<usize>,
}

impl Below {
    /// Adds the cell `x` below the first cell `h`, where the first row has
    /// one in the column, the shape of a cell of words written into `shape`.
    /// An empty cell adds nothing.
    fn add(&mut self, x: &CellRef<'_>, h: Option<&Cell>, shape: &mut String) {
        if x.class == Class::Empty {
            return;
        }
        self.groups.add(x.class);
        if let Some(n) = x.number {
            self.number = Some(match self.number {
                None => (n, true),
                Some((first, alike)) => (first, alike && first == n),
            });
        }
        self.repeats |= h.is_some_and(|h| x.text == h.text);
        match x.class {
            Class::Words => {
                self.words += 1;
                shape_into(x.text, shape);
                self.leader = match self.leader.take() {
                    None => Some((shape.clone(), 1)),
                    Some((leading, lead)) if leading == *shape => Some((leading, lead + 1)),
                    Some((_, 1)) => None,
                    Some((leading, lead)) => Some((leading, lead - 1)),
                };
            }
            Class::Text => self.fewest = Some(self.fewest.map_or(x.tokens, |f| f.min(x.tokens))),
            Class::Empty | Class::Typed(_) => {}
        }
    }
}

/// What a column says about its first row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Vote {
    /// The first cell names the column, with this weight.
    Name(u32),
    /// The first cell is a value like the ones below it, with this weight.
    Data(u32),
    Silent,
}

/// The first cell `h` of a column against the cells `below` it. `alike`
/// counts the cells of words below that are written in a shape, and is
/// called only where the vote turns on that shape.
///
/// # Errors
///
/// What `alike` reports.
fn vote(h: &Cell, below: &Below, alike: impl FnOnce(&str) -> Result<usize, String>) -> Result<Vote, String> {
    if h.class == Class::Empty || below.groups.total() == 0 {
        return Ok(Vote::Silent);
    }
    Ok(match below.groups.dominant() {
        Some(Group::Typed(kind)) => match h.class {
            Class::Typed(k) if k == kind => match below.number {
                // A number written in another shape than every number below
                // it, a year over amounts, still names its column.
                Some((shape, true)) if kind == TokenKind::Number && h.number.is_some() && h.number != Some(shape) => Vote::Name(1),
                _ => Vote::Data(2),
            },
            // Words over typed values name them; text with marks in it, a
            // sentence, names them less surely.
            Class::Words => Vote::Name(2),
            _ => Vote::Name(1),
        },
        Some(Group::Words) => match h.class {
            Class::Words => {
                if below.repeats {
                    return Ok(Vote::Data(1));
                }
                let common = match &below.leader {
                    Some((shape, _)) => (alike(shape)? * 2 > below.words).then_some(shape),
                    None => None,
                };
                match common {
                    // Written as the words below it are, `E1` over `E2`, the
                    // first cell is one of them; written unlike words
                    // that share one shape, `EventId` over `E2`, it names
                    // them.
                    Some(shape) if *shape == h.shape => Vote::Data(1),
                    Some(_) => Vote::Name(1),
                    None => Vote::Silent,
                }
            }
            _ => Vote::Silent,
        },
        Some(Group::Text) => match (h.class, below.fewest) {
            (Class::Words, Some(n)) if h.tokens < n => Vote::Name(1),
            _ => Vote::Silent,
        },
        None => Vote::Silent,
    })
}

/// The fields of column `c` in the records below the first, each with its
/// index among the table's fields.
fn column(table: &Records, c: usize) -> impl Iterator<Item = (usize, &Field)> {
    table.records.get(1..).unwrap_or(&[]).iter().filter_map(move |r| table.fields(r).get(c).map(|f| (r.first + c, f)))
}

/// Whether the first of a table's records names the columns, as TREX's
/// signals read it, with the evidence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub present: bool,
    pub evidence: String,
}

/// Whether the first of `records` names the columns: each column votes, the
/// first cell against the cells below it, by what TREX's lexer reads in each,
/// its typed kind, a number's shape, the shape its words are written in,
/// whether it recurs below; the first row names the columns where the votes
/// for names outweigh the votes for data, a header being unlike the data it
/// heads. A lone row names the columns unless it has a typed value. Each
/// column is read one cell at a time, and `place` decides where what the
/// reading keeps goes.
///
/// # Errors
///
/// `TREX_SPILL` having a value it does not take, as [`ReadError::Invalid`];
/// a store the system would not make, write or read, as
/// [`ReadError::Refused`].
pub fn header(table: &Records, bytes: &[u8], place: &Placement) -> Result<Header, ReadError> {
    let cells = cell_tokens(table, bytes, &ShapeSet::new(), place)?;
    header_in_blocks(table, bytes, &cells, place, BLOCK)
}

/// [`header`], reading `cells`, the tokens of every field, the first row's
/// names going past memory `block` at a time.
fn header_in_blocks(table: &Records, bytes: &[u8], cells: &TextTokens, place: &Placement, block: usize) -> Result<Header, ReadError> {
    let Some(first) = table.records.first() else {
        return Ok(Header { present: false, evidence: "no rows".to_string() });
    };
    if table.len() == 1 {
        let present = !table.fields(first).iter().enumerate().any(|(c, f)| matches!(read_class(&f.text(bytes), cells.get(first.first + c)).0, Class::Typed(_)));
        let evidence = if present {
            "one row, of words, which names the columns".to_string()
        } else {
            "one row, with a typed value, which no header has".to_string()
        };
        return Ok(Header { present, evidence });
    }
    let heads = head_cells(table, bytes, cells);
    let belows = column_belows(table, bytes, cells, &heads, heads.len());
    header_voted(table, bytes, cells, place, block, &heads, &belows)
}

/// The cells of the first of `table`'s records as the signals read them,
/// from `cells`, the tokens of every field.
fn head_cells(table: &Records, bytes: &[u8], cells: &TextTokens) -> Vec<Cell> {
    match table.records.first() {
        Some(first) => table.fields(first).iter().enumerate().map(|(c, f)| cell(&f.text(bytes), cells.get(first.first + c))).collect(),
        None => Vec::new(),
    }
}

/// What the cells below the first row of `table` say against the first
/// row's cells, `heads`, in each of the first `columns` columns, each column
/// read one cell at a time: what [`header_voted`] votes on, and in their
/// groups the column kinds table detection counts.
fn column_belows(table: &Records, bytes: &[u8], cells: &TextTokens, heads: &[Cell], columns: usize) -> Vec<Below> {
    let mut shape = String::new();
    (0..columns)
        .map(|c| {
            let mut below = Below::default();
            for (k, x) in column(table, c) {
                below.add(&CellRef::of(&x.text(bytes), cells.get(k)), heads.get(c), &mut shape);
            }
            below
        })
        .collect()
}

/// [`header_in_blocks`] over a table of two records or more, from the first
/// row's cells, `heads`, and what the cells below say in each column,
/// `belows`, which has a reading for every column the first row has.
fn header_voted(table: &Records, bytes: &[u8], cells: &TextTokens, place: &Placement, block: usize, heads: &[Cell], belows: &[Below]) -> Result<Header, ReadError> {
    let Some(first) = table.records.first() else {
        return Ok(Header { present: false, evidence: "no rows".to_string() });
    };
    let head = table.fields(first);
    let (mut names, mut data, mut naming, mut holding) = (0u32, 0u32, 0usize, 0usize);
    // The first row's names that are not empty, kept in memory while it has
    // room and past it as their hashes.
    let (mut stack, mut distinct, mut named) = (NameStack::new(place, block), Names::default(), 0usize);
    // The shape of the cell of words below the first row read last.
    let mut shape = String::new();
    for (c, h) in heads.iter().enumerate() {
        if h.class != Class::Empty {
            named += 1;
            distinct.add(&h.text, c, &mut stack)?;
        }
        let alike = |leading: &str| -> Result<usize, String> {
            Ok(column(table, c)
                .filter(|&(k, x)| {
                    let text = x.text(bytes);
                    read_class(&text, cells.get(k)).0 == Class::Words && {
                        shape_into(&text, &mut shape);
                        shape == leading
                    }
                })
                .count())
        };
        match vote(h, &belows[c], alike)? {
            Vote::Name(w) => {
                names += w;
                naming += 1;
            }
            Vote::Data(w) => {
                data += w;
                holding += 1;
            }
            Vote::Silent => {}
        }
    }
    // Names are distinct; a value the first row repeats is data.
    if distinct.close(&mut stack, |c| Ok::<_, ReadError>(head[c].text(bytes).trim().to_string()))? < named {
        data += 1;
    }
    let columns = head.len();
    if names == 0 && data == 0 {
        return Ok(Header { present: false, evidence: format!("no column of {columns} tells the first row from the rows below it, so it is data") });
    }
    if names > data {
        Ok(Header {
            present: true,
            evidence: format!("the first row reads as names over {naming} of {columns} columns and as data in {holding}, names outweighing data {names} to {data}"),
        })
    } else {
        let weighed = if data > names { format!("data outweighing names {data} to {names}") } else { format!("names and data both weighing {data}") };
        Ok(Header { present: false, evidence: format!("the first row reads as data like the rows below it in {holding} of {columns} columns and as names in {naming}, {weighed}") })
    }
}

/// What a reading carries of the table it cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableLayout {
    /// The byte between the fields.
    pub separator: u8,
    /// Whether the first row names the columns.
    pub header: bool,
    /// The number of fields most records have.
    pub columns: u32,
    /// The records, a header among them.
    pub records: u32,
}

impl TableLayout {
    /// The separator's name, as detection's field gives it.
    #[must_use]
    pub fn separator_name(self) -> &'static str {
        match self.separator {
            b'\t' => "tab",
            b',' => "comma",
            b';' => "semicolon",
            b'|' => "bar",
            _ => "other",
        }
    }
}

/// A table detection found: its layout and its evidence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    pub layout: TableLayout,
    pub evidence: Vec<String>,
}

/// The number of fields most of `records` have, preferring more on a tie,
/// and how many records have that many. The records' counts of fields are sorted
/// into a store placed by `place`, and each run of one count is counted.
///
/// # Errors
///
/// `TREX_SPILL` has a value it does not take, or a store the sort makes
/// could not be made, written or read.
fn modal(records: &[Record], place: &Placement) -> Result<(usize, usize), SpillError> {
    let counts = sorted(records.len(), records.iter().map(|r| Ok::<_, SpillError>(r.fields as u64)), place, |&fields| fields)?;
    let (mut best, mut k) = ((0usize, 0usize), 0usize);
    while k < counts.len() {
        let fields = counts[k];
        let n = counts[k..].iter().take_while(|&&m| m == fields).count();
        if (n, fields as usize) > (best.1, best.0) {
            best = (fields as usize, n);
        }
        k += n;
    }
    Ok(best)
}

/// The splits between the fields of a table's records, read record after
/// record in order against `toks`, TREX's lexer's tokens over the whole input,
/// and `depth`, how many mated bracket pairs contain each of them. The token at
/// each split is found by walking forward from the one found at the split
/// before it, so over the whole table the walk reads each token once.
struct SplitWalk<'a> {
    toks: &'a [Token],
    depth: &'a [u32],
    /// The first token that ends past the split read last.
    k: usize,
}

impl SplitWalk<'_> {
    /// Whether the lexer reads the separator at each split between two of
    /// `fields`, a record's fields after every record this walk has read, as
    /// a mark of its own, outside every bracket pair it mates: not inside a
    /// timestamp, an address, a number or a word, and not between a call's
    /// arguments. A split may be inside a url or a geo token, since a URL's
    /// path takes the commas after it and two decimals with a comma between
    /// them read as one coordinate, though each is a field of its own.
    fn between_tokens(&mut self, fields: &[Field]) -> bool {
        let splits = fields.len().saturating_sub(1);
        fields[..splits].iter().all(|f| {
            let at = f.end;
            while self.toks.get(self.k).is_some_and(|t| t.end() <= at) {
                self.k += 1;
            }
            match self.toks.get(self.k) {
                Some(t) if t.start() <= at => {
                    matches!(t.kind, TokenKind::Punct | TokenKind::Whitespace | TokenKind::Url | TokenKind::Geo) && self.depth[self.k] == 0
                }
                _ => true,
            }
        })
    }
}

/// How many mated bracket pairs contain each of `toks`, written into a store
/// made at their count and placed by `place`. The closes of the pairs open
/// at the token at hand are kept on a stack that spills in blocks.
///
/// # Errors
///
/// `TREX_SPILL` has a value it does not take, or a store could not be
/// made, written or read.
fn bracket_depths(toks: &[Token], place: &Placement) -> Result<Store<u32>, SpillError> {
    let mut depth: Writer<u32> = Writer::placed(toks.len(), place)?;
    let mut opened: Stack<u64> = Stack::new(place);
    for (k, t) in toks.iter().enumerate() {
        while opened.last().is_some_and(|&close| close < k as u64) {
            opened.pop()?;
        }
        depth.push(opened.len() as u32);
        if let (TokenKind::Open(_), Some(close)) = (t.kind, t.mate())
            && close > k
        {
            opened.push(close as u64)?;
        }
    }
    depth.finish()
}

/// The table `bytes` read as, where they read as one, by TREX's signals: of
/// the separators, the one whose strict reading gives two records or more,
/// nine in ten of them having the commonest count of fields, two at least,
/// or one field more, the lexer reading the separator at every split
/// as a mark of its own outside a bracket pair; the most fields win, the
/// commonest count being the table's columns. That reading is a table where
/// half its columns or more have one kind of value below the first row, two
/// columns or more have a value on some row below it, two of them on half the
/// rows or more where the first row does not read as a header, and no more than half
/// its records open with a space or a tab. The header is read from the
/// columns.
///
/// # Errors
///
/// `TREX_SPILL` having a value it does not take, as [`ReadError::Invalid`];
/// a store the reading makes that the system would not make, write or read,
/// as [`ReadError::Refused`].
pub fn read_table(bytes: &[u8]) -> Result<Option<Table>, ReadError> {
    read_table_with(bytes, &Placement::Measured)
}

/// [`read_table`], with `place` deciding where each structure is kept: the
/// input's tokens and their bracket depths, the records, and what the reading
/// of the columns keeps.
///
/// # Errors
///
/// What [`read_table`] reports.
pub(crate) fn read_table_with(bytes: &[u8], place: &Placement) -> Result<Option<Table>, ReadError> {
    Ok(read_table_kept(bytes, place)?.map(|(table, _)| table))
}

/// What detection read of a table that its cut reads again: the records at
/// the layout's separator, and the standard cut's tokens over every field
/// under no declared shape.
struct Detected {
    records: Records,
    cells: TextTokens,
}

/// [`read_table_with`], with the records and the cells the table was read
/// from.
///
/// # Errors
///
/// What [`read_table`] reports.
fn read_table_kept(bytes: &[u8], place: &Placement) -> Result<Option<(Table, Detected)>, ReadError> {
    // The input's tokens and their bracket depths, made for the first
    // separator whose records the split check below can still keep.
    let mut lexed = None;
    // Every field of bytes that are UTF-8 is UTF-8, a field ending at a
    // separator, a quote or a line end, none of which is inside a character.
    let known = crate::utf8_simd::is_utf8(bytes);
    let mut best: Option<(u8, Records, usize, usize, usize)> = None;
    for sep in SEPARATORS {
        let records = match read_records_known(bytes, sep, place, known)? {
            Ok(records) => records,
            Err(_no_table_at_this_separator) => continue,
        };
        if records.len() < 2 {
            continue;
        }
        let (fields, at_modal) = modal(&records.records, place)?;
        if fields < 2 || at_modal < 2 {
            continue;
        }
        // The split check keeps only records of the commonest count or one
        // more, so where those are under nine in ten no split decides it.
        let near = records.records.iter().filter(|r| r.fields == fields || r.fields == fields + 1).count();
        if near * 10 < records.len() * 9 {
            continue;
        }
        if lexed.is_none() {
            let toks = lex_stored_as::<Standard>(bytes, &ShapeSet::new(), place)?;
            let depth = bracket_depths(&toks, place)?;
            lexed = Some((toks, depth));
        }
        let Some((toks, depth)) = &lexed else {
            continue;
        };
        // A record with one field more than the commonest count is steady
        // where every split is between tokens: a column only some rows fill,
        // or one separator inside an unquoted value.
        let (mut exact, mut more) = (0usize, 0usize);
        let mut walk = SplitWalk { toks, depth, k: 0 };
        for r in records.records.iter().filter(|r| (r.fields == fields || r.fields == fields + 1) && walk.between_tokens(records.fields(r))) {
            if r.fields == fields {
                exact += 1;
            } else {
                more += 1;
            }
        }
        if (exact + more) * 10 < records.len() * 9 {
            continue;
        }
        if best.as_ref().is_some_and(|(_, _, most, _, _)| fields <= *most) {
            continue;
        }
        best = Some((sep, records, fields, exact, more));
    }
    let Some((sep, records, fields, exact, more)) = best else {
        return Ok(None);
    };
    // Each column's cells below the first row, read once against the first
    // row's cell in the column: for the column's kind, for how many rows have
    // a value in it, and for the header's votes.
    let rows = records.len() - 1;
    let cells = cell_tokens(&records, bytes, &ShapeSet::new(), place)?;
    let heads = head_cells(&records, bytes, &cells);
    let belows = column_belows(&records, bytes, &cells, &heads, fields.max(heads.len()));
    let (mut agreeing, mut filled, mut half_filled) = (0usize, 0usize, 0usize);
    for kinds in belows[..fields].iter().map(|below| &below.groups) {
        if kinds.dominant().is_some() {
            agreeing += 1;
        }
        let holding = kinds.total();
        if holding > 0 {
            filled += 1;
        }
        if holding * 2 >= rows {
            half_filled += 1;
        }
    }
    // A column no row below the first fills, as a separator ending every
    // line makes, is not a column.
    if agreeing * 2 < fields || filled < 2 {
        return Ok(None);
    }
    let head = header_voted(&records, bytes, &cells, place, BLOCK, &heads, &belows)?;
    // With no header naming the columns, two of them have a value on half
    // the rows or more.
    if !head.present && half_filled < 2 {
        return Ok(None);
    }
    // Lines of code open indented; a table's rows start at the margin.
    let indented = records.records.iter().filter(|r| matches!(bytes.get(r.start), Some(b' ' | b'\t'))).count();
    if indented * 2 > records.len() {
        return Ok(None);
    }
    let layout = TableLayout { separator: sep, header: head.present, columns: fields as u32, records: records.len() as u32 };
    let shown = match sep {
        b'\t' => "a tab".to_string(),
        other => format!("'{}'", other as char),
    };
    let held = match more {
        0 => format!("{fields} fields on {exact} of {} records", records.len()),
        _ => format!("{fields} fields on {exact} and {} on {more} of {} records", fields + 1, records.len()),
    };
    let mut evidence = vec![format!("{held}, split at {shown}")];
    evidence.push(format!("{agreeing} of {fields} columns hold one kind of value"));
    evidence.push(head.evidence);
    Ok(Some((Table { layout, evidence }, Detected { records, cells })))
}

/// The layout detection gives `bytes` where they read as a table.
///
/// # Errors
///
/// What [`read_table`] reports.
pub fn layout(bytes: &[u8]) -> Result<Option<TableLayout>, ReadError> {
    Ok(read_table(bytes)?.map(|t| t.layout))
}

/// The layout `bytes` are read with when the `csv` lens or the `tsv` lens is
/// named: the table detection finds at one of `separators`, else the bytes
/// read at the one of them giving the most fields, with the header read from
/// the columns. With it, the records and the cells it was read from. `place`
/// decides where each structure is kept.
fn named_layout(bytes: &[u8], separators: &[u8], place: &Placement) -> Result<(TableLayout, Detected), ReadError> {
    if let Some((table, detected)) = read_table_kept(bytes, place)?
        && separators.contains(&table.layout.separator)
    {
        return Ok((table.layout, detected));
    }
    let mut best: Option<(u8, Records, usize)> = None;
    let mut refused = String::new();
    for &sep in separators {
        match read_records(bytes, sep, place)? {
            Ok(records) => {
                let fields = modal(&records.records, place)?.0;
                if best.as_ref().is_none_or(|(_, _, most)| fields > *most) {
                    best = Some((sep, records, fields));
                }
            }
            Err(why) => {
                if refused.is_empty() {
                    refused = why;
                }
            }
        }
    }
    match best {
        Some((sep, records, fields)) => {
            let cells = cell_tokens(&records, bytes, &ShapeSet::new(), place)?;
            let head = header_in_blocks(&records, bytes, &cells, place, BLOCK)?;
            let layout = TableLayout { separator: sep, header: head.present, columns: fields as u32, records: records.len() as u32 };
            Ok((layout, Detected { records, cells }))
        }
        None => Err(ReadError::Invalid(refused)),
    }
}

/// A JSON Pointer's token for a column's name.
fn column_token(name: &str) -> String {
    name.replace('~', "~0").replace('/', "~1")
}

/// The header's fields under `layout`, none where there is no header.
fn header_fields(records: &Records, layout: TableLayout) -> &[Field] {
    match records.records.first() {
        Some(first) if layout.header => records.fields(first),
        _ => &[],
    }
}

/// The name of column `c`: its field in the header `head`, or its number
/// from one where the header leaves it empty or has no field for it, as
/// where there is no header.
fn column_name<'a>(head: &[Field], bytes: &'a [u8], c: usize) -> Cow<'a, str> {
    match head.get(c).map(|f| f.text(bytes)) {
        Some(name) if !name.is_empty() => name,
        _ => Cow::Owned((c + 1).to_string()),
    }
}

/// The node of record `r` in a table's steps. The root is node 0, and each
/// record before `r` takes a node and one for each of its fields, so the
/// nodes before it follow from where its fields start. Its field `c` is the
/// node after it plus `c`.
fn row_node(r: usize, record: &Record) -> usize {
    1 + r + record.first
}

/// The steps of a table's paths, a record at `/row` with its rows counted
/// from one and a field at `/row/column`, its column by its name. The labels
/// and the nodes are counted first, then written into stores placed by
/// `place`.
///
/// # Errors
///
/// `TREX_SPILL` has a value it does not take, or a store could not be
/// made.
fn table_steps(records: &Records, bytes: &[u8], layout: TableLayout, place: &Placement) -> Result<Arc<Steps>, SpillError> {
    let head = header_fields(records, layout);
    // Each column's label, made once for every record that has the column.
    let widest = records.records.iter().map(|r| r.fields).fold(0, usize::max);
    let columns: Vec<String> = (0..widest).map(|c| column_token(&column_name(head, bytes, c))).collect();
    let mut labels = LabelTable::new(place);
    for (r, record) in records.records.iter().enumerate() {
        labels.count(&(r + 1).to_string())?;
        for label in &columns[..record.fields] {
            labels.count(label)?;
        }
    }
    let mut steps = StepsWriter::new(records.len() + records.fields.len(), labels, place)?;
    for (r, record) in records.records.iter().enumerate() {
        let row = steps.push(Steps::ROOT, &(r + 1).to_string(), 0);
        for label in &columns[..record.fields] {
            steps.push(row, label, 0);
        }
    }
    Ok(Arc::new(steps.finish()?))
}

/// The cut over a table, its separator and its header read from the bytes.
///
/// # Errors
///
/// Bytes that are not a table, or a store the system refused, as
/// [`cut_as`] says them.
pub fn cut(input: &CutInput) -> Result<Cutting, ReadError> {
    let (layout, detected) = named_layout(input.bytes, &SEPARATORS[1..], &Placement::Measured)?;
    cut_named(input, layout, detected)
}

/// The cut over a table whose fields a tab separates.
///
/// # Errors
///
/// Bytes that are not a table, or a store the system refused, as
/// [`cut_as`] says them.
pub fn cut_tsv(input: &CutInput) -> Result<Cutting, ReadError> {
    let (layout, detected) = named_layout(input.bytes, &SEPARATORS[..1], &Placement::Measured)?;
    cut_named(input, layout, detected)
}

/// The cut of a table under `layout` that a lens body names: with `columns` keys,
/// each naming a column by its header's text or its number from one, the
/// fields of those columns alone carry the tokens of their text, and every
/// other field keeps its head token and its member with no token after them,
/// since a question about the named columns alone looks at no other column;
/// with none, every field carries its tokens. `detected` is what the layout
/// was read from.
///
/// # Errors
///
/// A key other than `columns`, or a column the table does not have, as
/// [`ReadError::Invalid`]; what [`cut_as`] refuses.
fn cut_named(input: &CutInput, layout: TableLayout, detected: Detected) -> Result<Cutting, ReadError> {
    if let Some((key, _)) = input.params.iter().find(|(key, _)| key != "columns") {
        return Err(ReadError::Invalid(format!("a table's lens takes columns=NAME or columns=NUMBER, not {key}")));
    }
    let columns: Vec<&str> = input.params.iter().map(|(_, value)| value.as_str()).collect();
    cut_kept(input.bytes, input.shapes, layout, &Placement::Measured, &columns, Some(detected))
}

/// Whether each column of `records` under `layout` is one of `columns`, each
/// named by its header's text or its number from one, a name two columns
/// share naming both; `None` where `columns` is empty, every column lexed.
///
/// # Errors
///
/// A name that no column has and that is not a column's number, as
/// [`ReadError::Invalid`].
fn kept_columns(records: &Records, bytes: &[u8], layout: TableLayout, columns: &[&str]) -> Result<Option<Vec<bool>>, ReadError> {
    if columns.is_empty() {
        return Ok(None);
    }
    let head = header_fields(records, layout);
    let widest = records.records.iter().map(|r| r.fields).fold(0, usize::max);
    let names: Vec<Cow<'_, str>> = (0..widest).map(|c| column_name(head, bytes, c)).collect();
    let mut kept = vec![false; widest];
    for &name in columns {
        let mut named = false;
        for (c, column) in names.iter().enumerate() {
            if column == name {
                kept[c] = true;
                named = true;
            }
        }
        if named {
            continue;
        }
        match name.parse::<usize>() {
            Ok(n) if n >= 1 && n <= widest => kept[n - 1] = true,
            Ok(n) => return Err(ReadError::Invalid(format!("the table has no column {n}: its columns are numbered 1 to {widest}"))),
            Err(why) => return Err(ReadError::Invalid(format!("the table has no column named {name}, and {name} is not a column number: {why}"))),
        }
    }
    Ok(Some(kept))
}

/// [`cell_tokens`] over the fields of the columns in `kept`, each field's
/// column counted from its record's first field, the rest lexed to nothing.
///
/// # Errors
///
/// What [`cell_tokens`] gives.
fn kept_cell_tokens(records: &Records, bytes: &[u8], shapes: &ShapeSet, place: &Placement, kept: &[bool]) -> Result<TextTokens, SpillError> {
    let mut column = vec![0usize; records.fields.len()];
    for record in records.records.iter() {
        for c in 0..record.fields {
            column[record.first + c] = c;
        }
    }
    TextTokens::of(records.fields.len(), |k| matches!(kept.get(column[k]), Some(true)).then(|| records.fields[k].text_bytes(bytes)), shapes, place)
}

/// A stretch of a field's text: a run of the field's bytes taken as they are,
/// and the doubled quote after them, where one is.
#[derive(Clone, Copy)]
struct Stretch {
    /// Where the stretch starts in the text, and in the file.
    text: usize,
    at: usize,
    /// How many of the field's bytes are taken as they are, and whether a doubled
    /// quote, one byte of the text from two of the file, is after them.
    run: usize,
    quote: bool,
}

impl Stretch {
    /// Where the stretch ends in the text, and in the file.
    fn ends(&self) -> (usize, usize) {
        let quote = usize::from(self.quote);
        (self.text + self.run + quote, self.at + self.run + 2 * quote)
    }

    /// The bytes of the file from which byte `x` of the text came.
    fn span(&self, x: usize) -> (usize, usize) {
        let k = x - self.text;
        (self.at + k, self.at + k + 1 + usize::from(k == self.run))
    }
}

/// Where in the file each byte of a field's text came from, its doubled
/// quotes undone, found by reading the field forward, a stretch at a time, as
/// offsets are asked for. A doubled quote of a quoted field is one byte of the
/// text from two bytes of the file. An offset asked for may be at most one byte
/// before the one asked for last.
struct FieldPlacer<'a> {
    bytes: &'a [u8],
    field: Field,
    /// Where the text ends in the file.
    to: usize,
    /// The stretch read last, and the one before it.
    current: Stretch,
    previous: Stretch,
}

impl FieldPlacer<'_> {
    /// A placer over the field `field` of `bytes`.
    fn new(bytes: &[u8], field: Field) -> FieldPlacer<'_> {
        let (at, to) = if field.quoted { (field.start + 1, field.end - 1) } else { (field.start, field.end) };
        let none = Stretch { text: 0, at, run: 0, quote: false };
        FieldPlacer { bytes, field, to, current: none, previous: none }
    }

    /// The bytes of the file from which byte `x` of the text came; none past
    /// the text's end.
    fn span(&mut self, x: usize) -> Option<(usize, usize)> {
        loop {
            let (text, at) = self.current.ends();
            if x < text {
                break;
            }
            if at >= self.to {
                return None;
            }
            let quote = if self.field.quoted { crate::byte_simd::find(&self.bytes[at..self.to], b"\"\"") } else { None };
            let next = match quote {
                Some(run) => Stretch { text, at, run, quote: true },
                None => Stretch { text, at, run: self.to - at, quote: false },
            };
            (self.previous, self.current) = (self.current, next);
        }
        Some(if x >= self.current.text { self.current.span(x) } else { self.previous.span(x) })
    }

    /// The bytes of the file from which the text's bytes `s..e` came, never
    /// ending before they start. Where there is no such byte, the field's
    /// start or its end is given.
    fn place(&mut self, s: usize, e: usize) -> (usize, usize) {
        let from = self.span(s).map_or(self.field.start, |span| span.0);
        let to = self.span(e.saturating_sub(1)).map_or(self.field.end, |span| span.1);
        (from, to.max(from))
    }
}

/// The cut over `bytes` read as a table under `layout`: a header field a
/// token of kind `name`, a data field a head token of kind `string` with the
/// standard cut's tokens over its text after it, an empty field none; the
/// rows below the header as records, the partition, the fields as members
/// and the text's own groupings as layers.
///
/// # Errors
///
/// Bytes that are not a table under the layout's separator, or `TREX_SPILL`
/// having a value it does not take, as [`ReadError::Invalid`]; a store the
/// system would not make, write or read, as [`ReadError::Refused`].
pub fn cut_as(bytes: &[u8], shapes: &ShapeSet, layout: TableLayout) -> Result<Cutting, ReadError> {
    cut_with(bytes, shapes, layout, &Placement::Measured)
}

/// [`cut_as`], with `place` deciding where each structure is kept. Each
/// structure the cut makes is counted first, then written into a store made
/// at its count, in memory or in the spill folder as `place` decides for its
/// size.
///
/// # Errors
///
/// What [`cut_as`] refuses.
pub(crate) fn cut_with(bytes: &[u8], shapes: &ShapeSet, layout: TableLayout, place: &Placement) -> Result<Cutting, ReadError> {
    cut_kept(bytes, shapes, layout, place, &[], None)
}

/// [`cut_with`], the fields of the columns `columns` names alone lexed where
/// it names any, as [`cut_named`] reads them. Where `detected` gives what
/// detection read of the table, its records are the cut's, and so are its
/// cells where `shapes` changes no lex, the columns a columns key keeps
/// alone showing their tokens.
///
/// # Errors
///
/// What [`cut_with`] and [`kept_columns`] refuse.
fn cut_kept(bytes: &[u8], shapes: &ShapeSet, layout: TableLayout, place: &Placement, columns: &[&str], detected: Option<Detected>) -> Result<Cutting, ReadError> {
    let (records, read) = match detected {
        Some(Detected { records, cells }) => (records, Some(cells)),
        None => (parse_with(bytes, layout.separator, place)?, None),
    };
    let kept = kept_columns(&records, bytes, layout, columns)?;
    let cells = match (&kept, read) {
        (_, Some(read)) if shapes.is_empty() => read,
        (Some(kept), _) => kept_cell_tokens(&records, bytes, shapes, place, kept)?,
        (None, _) => cell_tokens(&records, bytes, shapes, place)?,
    };
    let steps = table_steps(&records, bytes, layout, place)?;
    let mut texts = TextsBuilder::default();
    // Each column's name is kept once: as the span of the header field that
    // spells it, or else as a copy, such as a column's number.
    let head = header_fields(&records, layout);
    let widest = records.records.iter().map(|r| r.fields).fold(0, usize::max);
    let mut names: Writer<Text> = Writer::placed(widest, place)?;
    for c in 0..widest {
        let at = head.get(c).map(|f| if f.quoted { f.start + 1 } else { f.start });
        names.push(texts.optional(bytes, at, Some(&*column_name(head, bytes, c))));
    }
    let names = names.finish()?;
    // The rows below the header, and their fields that are not empty.
    let below = |r: usize| !(layout.header && r == 0);
    let (mut rows, mut members) = (0usize, 0usize);
    for (_, record) in records.records.iter().enumerate().filter(|&(r, _)| below(r)) {
        rows += 1;
        members += records.fields(record).iter().filter(|f| f.end > f.start).count();
    }
    let mut partition: UnitsWriter<LineRecord> = UnitsWriter::new(rows, place)?;
    let mut member_units: UnitsWriter<MemberRecord> = UnitsWriter::new(members, place)?;
    for (r, record) in records.records.iter().enumerate().filter(|&(r, _)| below(r)) {
        let row = row_node(r, record);
        partition.push(
            SuperToken { start: record.start, end: record.end, depth: 0, role: Role::Record },
            LineRecord { len: record.fields as u64, bytes: (record.end - record.start) as u64, path: row as u64, line: record.line, kind: Kind::Object },
        );
        for (c, f) in records.fields(record).iter().enumerate().filter(|(_, f)| f.end > f.start) {
            member_units.push(
                SuperToken { start: f.start, end: f.end, depth: 1, role: Role::Member },
                MemberRecord { name: names[c], bytes: (f.end - f.start) as u64, path: (row + 1 + c) as u64, depth: 1, kind: Kind::String },
            );
        }
    }
    let (tokens, text) = cut_tokens(bytes, &records, &cells, layout, kept.as_deref(), place)?;
    let texts = texts.finish();
    let (units, lines) = partition.finish()?;
    let (members, member_folds) = member_units.finish()?;
    let layers = vec![Layer::new("members", members, Folds::members(member_folds, &texts, &steps)), Layer::new("text", text, supertoken::Folds::None)];
    Ok(Cutting { tokens: crate::repeats::Grammar::flat(tokens), supertokens: units, folds: Folds::lines(lines, &texts, &steps), layers, layout: Some(Layout::Table(layout)), axes: None, notes: Vec::new() })
}

/// The cut's tokens and the units of its text layer, counted first, then
/// written into stores made at those counts. A header field is one token. A
/// data field's head token is followed by `cells`'s tokens over its text,
/// each placed on the bytes of the field that spell it, and the text's
/// groupings are read from those tokens; where `kept` says which columns a
/// columns key keeps, a field of any other column has its head token alone.
///
/// # Errors
///
/// `TREX_SPILL` has a value it does not take, or a spill file could not be
/// made.
fn cut_tokens(bytes: &[u8], records: &Records, cells: &TextTokens, layout: TableLayout, kept: Option<&[bool]>, place: &Placement) -> Result<(Store<Token>, Store<SuperToken>), SpillError> {
    cut_across_cores(&Rows { bytes, records, cells, layout, kept }, place)
}

/// A table's records as its cut writes them: the bytes and the records in
/// them, with the tokens of each field's text.
struct Rows<'a> {
    bytes: &'a [u8],
    records: &'a Records,
    cells: &'a TextTokens,
    layout: TableLayout,
    /// Whether each column's fields show their tokens, where a columns key
    /// keeps some columns; every column's do where it is none.
    kept: Option<&'a [bool]>,
}

impl Rows<'_> {
    /// The fields of record `r` that are not empty, each with its tokens, none
    /// in a column the columns key does not keep, and none at all where the
    /// record is the header.
    fn fields(&self, r: usize) -> impl Iterator<Item = (&Field, Option<&[Token]>)> {
        let record = &self.records.records[r];
        let header = self.layout.header && r == 0;
        let shown = move |c: usize| self.kept.is_none_or(|kept| matches!(kept.get(c), Some(true)));
        self.records
            .fields(record)
            .iter()
            .enumerate()
            .filter(|(_, f)| f.end > f.start)
            .map(move |(c, f)| (f, (!header).then(|| if shown(c) { self.cells.get(record.first + c) } else { &[] })))
    }
}

impl CutValues for Rows<'_> {
    fn len(&self) -> usize {
        self.records.len()
    }

    fn count(&self, r: usize) -> (usize, usize) {
        let (mut tokens, mut units) = (0usize, 0usize);
        for (f, toks) in self.fields(r) {
            tokens += 1;
            if let Some(toks) = toks
                && !toks.is_empty()
            {
                tokens += toks.len();
                let mut count = UnitCount::default();
                units_as::<Standard, _>(toks, &f.text_bytes(self.bytes), &mut count);
                units += count.0;
            }
        }
        (tokens, units)
    }

    fn write<T: TokenSink, U: UnitSink>(&self, r: usize, tokens: &mut T, text: &mut U) {
        for (f, toks) in self.fields(r) {
            let Some(toks) = toks else {
                tokens.token(Token::new(TokenKind::Json(ValueKind::Name), f.start, f.end));
                continue;
            };
            tokens.token(Token::new(TokenKind::Json(ValueKind::Str), f.start, f.end));
            if !toks.is_empty() {
                let value = f.text_bytes(self.bytes);
                let mut placer = FieldPlacer::new(self.bytes, *f);
                let base = tokens.written();
                for t in toks {
                    tokens.token(placed_token(t, base, &mut |s, e| placer.place(s, e)));
                }
                units_written(text, tokens, toks, &value, base);
            }
        }
    }
}

/// The place of each of `tokens` in the table in `bytes` under `layout`:
/// a field's tokens take its path, `/row/column`, and the line its record
/// starts on.
///
/// # Errors
///
/// Bytes that are not a table under the layout's separator, or `TREX_SPILL`
/// having a value it does not take, as [`ReadError::Invalid`]; a store the
/// system would not make, write or read, as [`ReadError::Refused`].
pub fn places(tokens: &[Token], bytes: &[u8], layout: TableLayout) -> Result<Places, ReadError> {
    places_with(tokens, bytes, layout, &Placement::Measured)
}

/// [`places`], with `place` deciding where each store is kept.
///
/// # Errors
///
/// What [`places`] reports.
pub(crate) fn places_with(tokens: &[Token], bytes: &[u8], layout: TableLayout, place: &Placement) -> Result<Places, ReadError> {
    let records = parse_with(bytes, layout.separator, place)?;
    let steps = table_steps(&records, bytes, layout, place)?;
    // Every field that is not empty, in order, with its node and its
    // record's line.
    let mut spans = records
        .records
        .iter()
        .enumerate()
        .flat_map(|(r, record)| {
            let row = row_node(r, record);
            records.fields(record).iter().enumerate().filter(|(_, f)| f.end > f.start).map(move |(c, f)| (f.start, f.end, row + 1 + c, record.line))
        })
        .peekable();
    let mut out = PlacesWriter::new(tokens.len(), true, place)?;
    for t in tokens {
        while spans.next_if(|&(_, e, _, _)| e <= t.start()).is_some() {}
        out.push(spans.peek().filter(|(s, e, _, _)| t.start() >= *s && t.end() <= *e).map(|&(_, _, node, line)| (node, line)));
    }
    Ok(out.finish(steps)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where each byte of a field's text came from, read a byte at a time: what
    /// [`FieldPlacer`] reads a stretch at a time.
    fn spans_of(bytes: &[u8], field: Field) -> Vec<(usize, usize)> {
        let (mut at, to) = if field.quoted { (field.start + 1, field.end - 1) } else { (field.start, field.end) };
        let mut spans = Vec::new();
        while at < to {
            let width = 1 + usize::from(field.quoted && bytes[at] == b'"' && at + 1 < to && bytes[at + 1] == b'"');
            spans.push((at, at + width));
            at += width;
        }
        spans
    }

    /// A field's text and the places of its runs, read a stretch at a time, are
    /// what a byte at a time gives: over fields of every mix of words and doubled
    /// quotes at random, quoted and not, each run and each empty one asked for in
    /// order.
    #[test]
    fn a_fields_bytes_are_placed_a_stretch_at_a_time_as_a_byte_at_a_time() {
        const PIECES: [&str; 9] = ["a", "word", " ", "\"\"", "\"\"\"\"", "some words that run on past a vector's width and then some more", "\u{e9}", "\u{65E5}", "\n"];
        let mut x = 0xD129_0BD3_2CF3_7C15u64;
        let mut next = move || {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (x >> 33) as usize
        };
        for round in 0..400 {
            let quoted = round % 3 != 0;
            let mut inside = String::new();
            for _ in 0..next() % 16 {
                inside.push_str(PIECES[next() % PIECES.len()]);
            }
            let before = "x,".repeat(next() % 3);
            let raw = if quoted { format!("\"{inside}\"") } else { inside.replace(['\n', '"'], "'") };
            let b = format!("{before}{raw},\"z\"\n").into_bytes();
            let field = Field { start: before.len(), end: before.len() + raw.len(), quoted };
            let text = field.text(&b).into_owned();
            assert_eq!(&*field.text_bytes(&b), text.as_bytes(), "round {round}");
            let spans = spans_of(&b, field);
            assert_eq!(spans.len(), text.len(), "round {round}");
            let mut placer = FieldPlacer::new(&b, field);
            let mut s = 0;
            while s <= text.len() {
                let e = (s + next() % 7).min(text.len());
                let want_from = spans.get(s).map_or(field.start, |span| span.0);
                let want_to = spans.get(e.saturating_sub(1)).map_or(field.end, |span| span.1);
                assert_eq!(placer.place(s, e), (want_from, want_to.max(want_from)), "round {round}, {s}..{e} of {text:?}");
                s = if e == s { s + 1 } else { e };
            }
            assert_eq!(placer.span(text.len()), None, "past the text");
        }
    }

    /// Whether the token at each split between `fields` is a mark of its own
    /// outside every bracket pair, the token found by a binary search over
    /// `toks`: what [`SplitWalk`] finds by walking forward.
    fn split_by_search(fields: &[Field], toks: &[Token], depth: &[u32]) -> bool {
        fields.iter().rev().skip(1).all(|f| {
            let k = toks.partition_point(|t| t.end() <= f.end);
            match toks.get(k) {
                Some(t) if t.start() <= f.end => matches!(t.kind, TokenKind::Punct | TokenKind::Whitespace | TokenKind::Url | TokenKind::Geo) && depth[k] == 0,
                _ => true,
            }
        })
    }

    /// The walk reads each split between a table's fields as a search for the
    /// token at that split reads it: over tables of numbers, words, stamps,
    /// URLs, quoted commas and calls and lists a comma splits, each record
    /// read in order and some passed over, as detection passes over a record
    /// of another count of fields.
    #[test]
    fn a_split_walk_reads_each_split_as_a_search_for_its_token_does() {
        const PIECES: [&str; 12] = ["12", "3.5", "2024-01-02 10:11:12", "word", "two words", "f(x", "y)", "[1", "2]", "http://a.b/c", "-0.25", "\"q, r\""];
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (x >> 33) as usize
        };
        let place = Placement::Measured;
        for round in 0..300 {
            let mut b = Vec::new();
            for _ in 0..1 + next() % 40 {
                let fields = 1 + next() % 6;
                let line: Vec<&str> = (0..fields).map(|_| PIECES[next() % PIECES.len()]).collect();
                b.extend_from_slice(line.join(",").as_bytes());
                b.push(b'\n');
            }
            let records = parse(&b, b',').expect("reads");
            let toks = lex_stored_as::<Standard>(&b, &ShapeSet::new(), &place).expect("lexes");
            let depth = bracket_depths(&toks, &place).expect("depths");
            let mut walk = SplitWalk { toks: &toks, depth: &depth, k: 0 };
            for (r, record) in records.records.iter().enumerate() {
                if next() % 4 == 0 {
                    continue;
                }
                let fields = records.fields(record);
                assert_eq!(walk.between_tokens(fields), split_by_search(fields, &toks, &depth), "round {round}, record {r} of {:?}", String::from_utf8_lossy(&b));
            }
        }
    }

    /// Where the `csv` cut of the file `TREX_CSV_FIXTURE` names spends its
    /// time, or the `tsv` cut where the name ends in `.tsv`: the table
    /// detection, the layout named for the lens, the parse, the path labels,
    /// the tokens, one pass of the standard lex over every field's text, the
    /// whole cut, and the cut with the columns key naming the first column.
    /// Ignored: it reads a file and prints, and asserts nothing.
    #[test]
    #[ignore = "a timing over a fixture named by TREX_CSV_FIXTURE"]
    fn where_a_cut_spends_its_time() {
        let path = std::env::var("TREX_CSV_FIXTURE").expect("TREX_CSV_FIXTURE names the table to time");
        let bytes = std::fs::read(&path).expect("the fixture reads");
        let shapes = ShapeSet::new();
        let place = Placement::Measured;
        let separators = if path.ends_with(".tsv") { &SEPARATORS[..1] } else { &SEPARATORS[1..] };
        let layout = named_layout(&bytes, separators, &place).expect("a table").0;
        let records = parse_with(&bytes, layout.separator, &place).expect("parses");
        let cells = cell_tokens(&records, &bytes, &shapes, &place).expect("lexes");
        let fields = records.fields.len();
        let time = |label: &str, mut f: Box<dyn FnMut()>| {
            let mut best = f64::MAX;
            for _ in 0..5 {
                let clock = std::time::Instant::now();
                f();
                best = best.min(clock.elapsed().as_secs_f64() * 1e3);
            }
            println!("{label}\t{best:.3} ms");
        };
        time("read_table_with (detection)", Box::new(|| {
            std::hint::black_box(read_table_with(&bytes, &place).expect("reads"));
        }));
        time("named_layout", Box::new(|| {
            std::hint::black_box(named_layout(&bytes, separators, &place).expect("a table"));
        }));
        time("parse_with", Box::new(|| {
            std::hint::black_box(parse_with(&bytes, layout.separator, &place).expect("parses"));
        }));
        time("table_steps", Box::new(|| {
            std::hint::black_box(table_steps(&records, &bytes, layout, &place).expect("steps"));
        }));
        time("cut_tokens", Box::new(|| {
            std::hint::black_box(cut_tokens(&bytes, &records, &cells, layout, None, &place).expect("tokens"));
        }));
        time("one lex of every field's text", Box::new(|| {
            let mut scratch = crate::lexer::LexScratch::default();
            let mut n = 0usize;
            for record in records.records.iter() {
                for f in records.fields(record) {
                    let text = f.text(&bytes);
                    n += scratch.lex::<Standard>(text.as_bytes(), &shapes, &place).expect("lexes").len();
                }
            }
            std::hint::black_box(n);
        }));
        time("cell_tokens (every field once, across the cores)", Box::new(|| {
            std::hint::black_box(cell_tokens(&records, &bytes, &shapes, &place).expect("lexes"));
        }));
        time("lex of the whole input", Box::new(|| {
            std::hint::black_box(crate::lexer::lex_stored_as::<Standard>(&bytes, &shapes, &place).expect("lexes"));
        }));
        time("lex of the whole input and its bracket depths", Box::new(|| {
            let toks = crate::lexer::lex_stored_as::<Standard>(&bytes, &shapes, &place).expect("lexes");
            std::hint::black_box(bracket_depths(&toks, &place).expect("depths"));
        }));
        time("read_records at the four separators", Box::new(|| {
            for sep in SEPARATORS {
                // A separator at which the bytes are not a table reads as an error, which
                // is one of the outcomes timed.
                std::hint::black_box(read_records(&bytes, sep, &place).expect("reads").is_ok());
            }
        }));
        time("modal at the table's separator", Box::new(|| {
            std::hint::black_box(modal(&records.records, &place).expect("counts"));
        }));
        time("header_in_blocks", Box::new(|| {
            std::hint::black_box(header_in_blocks(&records, &bytes, &cells, &place, BLOCK).expect("a header"));
        }));
        time("cut_with (the lens's cut)", Box::new(|| {
            std::hint::black_box(cut_with(&bytes, &shapes, layout, &place).expect("cuts"));
        }));
        time("cut_kept with the columns key naming the first column", Box::new(|| {
            std::hint::black_box(cut_kept(&bytes, &shapes, layout, &place, &["1"], None).expect("cuts"));
        }));
        println!("{} bytes, {} records, {fields} fields, separator {:?}, header {}, {} threads", bytes.len(), records.len(), layout.separator as char, layout.header, std::thread::available_parallelism().map_or(1, std::num::NonZero::get));
    }

    /// The tokens of every field, lexed once by record across the cores, are
    /// the tokens each field's text lexes to alone, in memory and spilled,
    /// over a table with quoted fields with doubled quotes, typed values
    /// and empty fields.
    #[test]
    fn cells_lexed_once_are_each_fields_own_tokens() {
        let mut b = b"name,note,count\n".to_vec();
        for r in 0..300 {
            b.extend_from_slice(format!("row{r},\"said \"\"hi\"\" at 10.0.0.{}\",{}\n", r % 256, r * 7).as_bytes());
            if r % 50 == 0 {
                b.extend_from_slice(b"empty,,\n");
            }
        }
        let records = parse(&b, b',').expect("reads");
        let shapes = ShapeSet::new();
        let folder = std::env::temp_dir().join(format!("trex-csv-cells-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        for place in [Placement::Measured, Placement::Spill(folder.clone())] {
            let cells = cell_tokens(&records, &b, &shapes, &place).expect("lexes");
            assert_eq!(cells.is_spilled(), matches!(place, Placement::Spill(_)));
            for record in records.records.iter() {
                for (c, f) in records.fields(record).iter().enumerate() {
                    let text = f.text(&b);
                    let alone = crate::lexer::lex_with_shapes_as::<Standard>(text.as_bytes(), &shapes);
                    assert_eq!(cells.get(record.first + c), &alone[..], "field {c} of the record at byte {}", record.start);
                }
            }
        }
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    fn texts(records: &Records, b: &[u8]) -> Vec<Vec<String>> {
        records.records.iter().map(|r| records.fields(r).iter().map(|f| f.text(b).into_owned()).collect()).collect()
    }

    #[test]
    fn a_table_reads_as_pythons_strict_reader_reads_it() {
        let b = b"a,b,c\n1,\"ha \"\"ha\"\" ha\",\"x\ny\"\r\n\n4,,\"\"\r5,6";
        let records = parse(b, b',').expect("reads");
        assert_eq!(texts(&records, b), [vec!["a", "b", "c"], vec!["1", "ha \"ha\" ha", "x\ny"], vec!["4", "", ""], vec!["5", "6"]]);
        assert_eq!(records.records.iter().map(|r| r.line).collect::<Vec<_>>(), [1, 2, 5, 6], "a quoted line break is a line, a blank line is not a record");
        let second = records.fields(&records.records[1])[1];
        assert_eq!((second.start, second.end, second.quoted), (8, 22, true));
        // A field whose text is in the bytes unchanged is borrowed from them;
        // one with a doubled quote is not.
        let borrowed: Vec<bool> = records.fields(&records.records[1]).iter().map(|f| matches!(f.text(b), Cow::Borrowed(_))).collect();
        assert_eq!(borrowed, [true, false, true]);
        // The records and fields read in the spill folder are those read in
        // memory.
        let folder = std::env::temp_dir().join(format!("trex-csv-read-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        let spilled = parse_with(b, b',', &Placement::Spill(folder.clone())).expect("reads spilled");
        assert!(spilled.records.is_spilled() && spilled.fields.is_spilled());
        assert_eq!(spilled, records);
        drop(spilled);
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
        // A quote inside an unquoted field is a character, and so is a NUL in
        // any field; anything after a closing quote but a separator or a line
        // end, and a quote never closed, are refused.
        assert_eq!(texts(&parse(b"a\"b,c", b',').expect("reads"), b"a\"b,c"), [vec!["a\"b", "c"]]);
        assert_eq!(texts(&parse(b"a\0b,\"c\0\"", b',').expect("reads"), b"a\0b,\"c\0\""), [vec!["a\0b", "c\0"]]);
        assert_eq!(parse(b"\"a\"b,c", b',').expect_err("after a quote"), ReadError::from("a separator or a line end expected after the quoted field closing at byte 2"));
        assert_eq!(parse(b"\"a,b", b',').expect_err("never closed"), ReadError::from("the input ends inside the quoted field opened at byte 0"));
        assert_eq!(field_text(b"\"ha \"\"ha\"\"\"").expect("a field of UTF-8"), "ha \"ha\"");
        assert_eq!(field_text(b"plain").expect("a field of UTF-8"), "plain");
        assert_eq!(field_text(b"\"\xff\"").expect_err("not UTF-8"), "bytes that are not UTF-8 in a field (invalid utf-8 sequence of 1 bytes from index 0)");
    }

    #[test]
    fn the_header_is_read_from_each_column_against_the_rows_below_it() {
        let read = |b: &[u8]| header(&parse(b, b',').expect("reads"), b, &Placement::Measured).expect("a header read in memory");
        // Words over numbers, addresses and phone numbers name the columns.
        assert!(read(b"id,name,score\n1,alice,9.5\n2,bob,7.25\n").present);
        assert!(read(b"Contact Phone Number,City\n2095257564,Modesto\n2095257565,Fresno\n").present);
        // The same table without its first row: the first row is data.
        let none = read(b"1,alice,9.5\n2,bob,7.25\n3,carol,8.0\n");
        assert!(!none.present, "{}", none.evidence);
        // A year over amounts still names its column.
        assert!(read(b"2019,2020\n1500000.50,1600000.25\n1700000.75,1800000.00\n").present);
        // Names written unlike the words below them name the columns;
        // the first row written as the rows below it is data, a header being
        // unlike what it heads.
        assert!(read(b"EventId,EventTemplate\nE1,started job <*>\nE2,stopped job <*> now\n").present);
        assert!(!read(b"E1,started job <*>\nE2,stopped job <*> now\nE3,job <*> failed\n").present);
        let words = read(b"name,city\nalice,paris\nbob,rome\n");
        assert!(!words.present, "{}", words.evidence);
        assert_eq!(words.evidence, "the first row reads as data like the rows below it in 2 of 2 columns and as names in 0, data outweighing names 2 to 0");
        // A value the first row repeats below it is data.
        assert!(!read(b"red,small\nred,large\nblue,small\n").present);
        // A lone row names the columns unless it has a typed value.
        assert!(read(b"a,b,c").present);
        assert!(!read(b"1,2,3").present);
        // Words written unlike the shape most words below share name
        // their column, whichever shape the running vote leads with first;
        // where no shape has more than half of them, or the shape the vote
        // ends on has no more than half, the column is silent.
        assert_eq!(read(b"Code,n\nAbc,1\nE1,2\nE2,3\nXyz,4\nE3,5\n").evidence, "the first row reads as names over 2 of 2 columns and as data in 0, names outweighing data 3 to 0");
        assert_eq!(read(b"Code,n\nAbc,1\nE1,2\nXyz,3\nE2,4\n").evidence, "the first row reads as names over 1 of 2 columns and as data in 0, names outweighing data 2 to 0");
        assert_eq!(read(b"Code,n\nE1,1\nAbc,2\nxyz,3\n").evidence, "the first row reads as names over 1 of 2 columns and as data in 0, names outweighing data 2 to 0");
    }

    /// The first row's names read past memory, in blocks of two, and the
    /// header read from them are those read in memory, a name the row
    /// repeats among them.
    #[test]
    fn the_header_reads_the_same_past_memory() {
        let folder = std::env::temp_dir().join(format!("trex-csv-header-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        let tables: [&[u8]; 4] = [b"a,b,a,c,b\n1,2,3,4,5\n6,7,8,9,10\n", b"p,q,r,s\n1,2,3,4\n5,6,7,8\n", b"EventId,EventTemplate\nE1,started job <*>\nE2,stopped job <*> now\n", b"name,city\nalice,paris\nbob,rome\n"];
        let spill = Placement::Spill(folder.clone());
        for b in tables {
            let records = parse(b, b',').expect("reads");
            let in_memory = header(&records, b, &Placement::Measured).expect("a header read in memory");
            let cells = cell_tokens(&records, b, &ShapeSet::new(), &spill).expect("lexes");
            let spilled = header_in_blocks(&records, b, &cells, &spill, 2).expect("a header read past memory");
            assert_eq!(spilled, in_memory);
        }
        let repeated = parse(tables[0], b',').expect("reads");
        // The cells' spill files go with the cells, before the folder is
        // checked.
        let evidence = {
            let cells = cell_tokens(&repeated, tables[0], &ShapeSet::new(), &spill).expect("lexes");
            header_in_blocks(&repeated, tables[0], &cells, &spill, 2).expect("a header read past memory").evidence
        };
        assert_eq!(evidence, "the first row reads as names over 5 of 5 columns and as data in 0, names outweighing data 10 to 1");
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    /// Detection run in the spill folder gives each input the layout and the
    /// evidence it gives in memory, and the cut made there is the cut made in
    /// memory: its tokens, its records, its layers and their folds.
    #[test]
    fn detection_and_the_cut_in_the_spill_folder_are_those_in_memory() {
        let folder = std::env::temp_dir().join(format!("trex-csv-cut-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        let spill = Placement::Spill(folder.clone());
        let inputs: [&[u8]; 5] = [
            b"id,name\n1,alice\n2,bob\n3,carol\n",
            b"a\tb\n1\t2\n3\t4\n",
            b"x = foo(a, b)\ny = bar(c, d)\nz = baz(e, f)\n",
            b"0041;LATIN CAPITAL LETTER A;Lu;\n0042;LATIN CAPITAL LETTER B;Lu;\n0043;LATIN CAPITAL LETTER C;Lu;\n",
            b"Hello, world. This is prose.\nIt runs on, and on, and on.\n",
        ];
        for b in inputs {
            assert_eq!(read_table_with(b, &spill).expect("detection in the spill folder"), read_table(b).expect("detection in memory"));
        }
        let b: &[u8] = b"id,name,note\n1,\"al \"\"ice\"\"\",f(x, y)\n2,bob,\n,carol,\"two\nlines\"\n";
        for header in [true, false] {
            let layout = TableLayout { separator: b',', header, columns: 3, records: 4 };
            let spilled = cut_with(b, &ShapeSet::new(), layout, &spill).expect("cuts spilled");
            let in_memory = cut_with(b, &ShapeSet::new(), layout, &Placement::Measured).expect("cuts in memory");
            assert!(spilled.tokens.is_spilled() && spilled.supertokens.is_spilled(), "the tokens and the partition are spilled");
            assert_eq!(spilled.tokens.as_flat(), in_memory.tokens.as_flat());
            assert_eq!(spilled.supertokens, in_memory.supertokens);
            for (a, c) in spilled.layers.iter().zip(&in_memory.layers) {
                assert_eq!((&a.name, &a.units), (&c.name, &c.units));
            }
            let folds = |cut: &Cutting| -> Vec<String> {
                std::iter::once((&cut.folds, cut.supertokens.len()))
                    .chain(cut.layers.iter().map(|layer| (&layer.folds, layer.units.len())))
                    .flat_map(|(folds, len)| (0..len).map(move |k| format!("{:?}", folds.get(k, b))))
                    .collect()
            };
            assert_eq!(folds(&spilled), folds(&in_memory));
        }
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    #[test]
    fn detection_reads_a_table_by_its_columns_and_splits_between_tokens() {
        let read = |b: &[u8]| read_table(b).expect("detection reads in memory");
        let table = read(b"id,name\n1,alice\n2,bob\n3,carol\n").expect("a table");
        assert_eq!(table.layout, TableLayout { separator: b',', header: true, columns: 2, records: 4 });
        // A stray short row in ten is a table still.
        let mut rows = String::from("id,name\n");
        for k in 0..9 {
            rows.push_str(&format!("{k},n{k}\n"));
        }
        rows.push_str("9\n");
        assert_eq!(read(rows.as_bytes()).map(|t| t.layout.columns), Some(2));
        // Commas between a call's arguments, colons inside a timestamp and
        // prose split at commas are not a table.
        assert_eq!(read(b"x = foo(a, b)\ny = bar(c, d)\nz = baz(e, f)\n"), None);
        assert_eq!(read(b"10:00:01 start\n10:00:02 run\n10:00:03 stop\n"), None);
        assert_eq!(read(b"Hello, world. This is prose.\nIt runs on, and on, and on.\n"), None);
        // A separator ending every line makes a column no row fills, lines
        // that open indented are code, and with no header a column with a
        // value on fewer than half the rows below the first does not count.
        assert_eq!(read(b"let a = 1;\nlet b = 2;\nlet c = 3;\n"), None);
        assert_eq!(read(b"    mov ax, bx\n    mov cx, dx\n    add ax, cx\n"), None);
        assert_eq!(read(b"a,\nb,\nc,x\nd,\n"), None);
        // An empty last field on every row leaves the other columns a table.
        let unicode = read(b"0041;LATIN CAPITAL LETTER A;Lu;\n0042;LATIN CAPITAL LETTER B;Lu;\n0043;LATIN CAPITAL LETTER C;Lu;\n");
        assert_eq!(unicode.map(|t| (t.layout.separator, t.layout.columns)), Some((b';', 4)));
        // A tab table.
        assert_eq!(read(b"a\tb\n1\t2\n3\t4\n").map(|t| t.layout.separator), Some(b'\t'));
        // A URL takes the commas after it, and two decimals with a comma
        // between them read as one coordinate, so a split is inside each;
        // a table with a URL column or with a coordinate's halves as two
        // columns reads as one.
        let urls = read(b"id,site,kind,count\n1,http://1688.com/at/nunc/blandit.aspx,Customer,28549\n2,https://example.org/a/b,Partner,1203\n3,http://example.net/x,Customer,77\n");
        assert_eq!(urls.map(|t| t.layout.columns), Some(4));
        let halves = read(b"lat,long\n0.915046236652548,0.143475253741286\n0.512345678901234,0.987654321098765\n0.333333333333333,0.666666666666666\n");
        assert_eq!(halves.map(|t| t.layout.columns), Some(2));
        // A store the system will not make for detection is its refusal,
        // never a reading that finds no table.
        let missing = std::env::temp_dir().join(format!("trex-csv-no-folder-{}", std::process::id())).join("missing");
        match read_table_with(b"id,name\n1,alice\n2,bob\n", &Placement::Spill(missing.clone())) {
            Err(ReadError::Refused { refused: crate::spill::Refused::Store { path, .. }, words }) => {
                assert!(path.starts_with(&missing), "{}", path.display());
                assert!(words.starts_with(&format!("the system refused the spill store at {}", missing.display())), "{words}");
            }
            other => panic!("the spill store refused, not {other:?}"),
        }
    }

    /// A record with one field more than the commonest count is steady
    /// where every split is between tokens, so a file whose rows have an
    /// optional last field and a table whose values contain its separator
    /// with no quote read as tables, the commonest count their columns, and
    /// the evidence counts those records separately; a record two fields over
    /// is not a steady record.
    #[test]
    fn a_record_with_one_field_more_than_the_commonest_count_is_steady_where_its_splits_are_between_tokens() {
        let read = |b: &[u8]| read_table(b).expect("detection reads in memory").map(|t| (t.layout.separator, t.layout.columns));
        let counted = |b: &[u8]| read_table(b).expect("detection reads in memory").map(|t| t.evidence[0].clone());
        // One row of five with an optional third field, as typst's abbr
        // package's example.csv has.
        let optional = b"PDE,Partial Differential Equation\r\nBC, Boundary Condition\r\nDOF,Degree of Freedom,Degrees of Freedom\r\nTGV,High speed train\r\netc.,and so on\r\n";
        assert_eq!(read(optional), Some((b',', 2)));
        assert_eq!(counted(optional).as_deref(), Some("2 fields on 4 and 3 on 1 of 5 records, split at ','"));
        // A company's name containing a comma with no quote on three rows of
        // ten, as northwind's suppliers.csv has.
        let mut suppliers = String::from("id,company,city,country\n");
        for k in 0..7 {
            suppliers.push_str(&format!("{k},Traders {k},London,UK\n"));
        }
        for k in 7..10 {
            suppliers.push_str(&format!("{k},Pavlova, Ltd.,Melbourne,Australia\n"));
        }
        assert_eq!(read(suppliers.as_bytes()), Some((b',', 4)));
        assert_eq!(counted(suppliers.as_bytes()).as_deref(), Some("4 fields on 8 and 5 on 3 of 11 records, split at ','"));
        // A name containing two commas puts its row two fields over.
        let mut doubled = String::from("id,company,city,country\n");
        for k in 0..7 {
            doubled.push_str(&format!("{k},Traders {k},London,UK\n"));
        }
        for k in 7..10 {
            doubled.push_str(&format!("{k},Pavlova, Ltd., Pty,Melbourne,Australia\n"));
        }
        assert_eq!(read(doubled.as_bytes()), None);
        // A row whose extra split is inside a call's brackets is not a steady
        // record.
        let mut called = String::from("id,name\n");
        for k in 0..7 {
            called.push_str(&format!("{k},n{k}\n"));
        }
        for k in 7..10 {
            called.push_str(&format!("{k},f(a, b)\n"));
        }
        assert_eq!(read(called.as_bytes()), None);
    }

    #[test]
    fn the_cut_makes_records_of_members_with_their_paths() {
        let b = b"id,name\n1,\"al \"\"ice\"\"\"\n2,bob\n";
        let layout = TableLayout { separator: b',', header: true, columns: 2, records: 3 };
        let cutting = cut_as(b, &ShapeSet::new(), layout).expect("cuts");
        let shown: Vec<(String, String)> = cutting
            .flat_tokens()
            .iter()
            .filter(|t| t.is_significant())
            .map(|t| (t.kind.name().to_string(), String::from_utf8_lossy(&b[t.start()..t.end()]).into_owned()))
            .collect();
        let pairs: Vec<(&str, &str)> = shown.iter().map(|(k, t)| (k.as_str(), t.as_str())).collect();
        assert_eq!(
            pairs,
            [
                ("name", "id"),
                ("name", "name"),
                ("string", "1"),
                ("number", "1"),
                ("string", "\"al \"\"ice\"\"\""),
                ("word", "al"),
                ("quoted", "\"\"ice\"\""),
                ("string", "2"),
                ("number", "2"),
                ("string", "bob"),
                ("word", "bob"),
            ]
        );
        assert_eq!(cutting.supertokens.iter().map(|u| (u.start, u.end, u.role)).collect::<Vec<_>>(), [(8, 22, Role::Record), (23, 28, Role::Record)]);
        let at = places(cutting.flat_tokens(), b, layout).expect("places");
        let placed: Vec<String> = (0..at.len()).map(|i| at.get(i).map_or(String::new(), |p| p.path.text())).collect();
        assert_eq!(placed[..5], ["/1/id", "/1/name", "/2/id", "/2/id", "/2/name"]);
        // Without a header the columns are counted.
        let bare = TableLayout { header: false, ..layout };
        let cutting = cut_as(b, &ShapeSet::new(), bare).expect("cuts");
        let at = places(cutting.flat_tokens(), b, bare).expect("places");
        let placed: Vec<String> = (0..at.len()).map(|i| at.get(i).map_or(String::new(), |p| p.path.text())).collect();
        assert_eq!(placed[..2], ["/1/1", "/1/1"]);
        assert_eq!(cutting.supertokens.len(), 3, "every row is a record");
    }

    #[test]
    fn a_cut_of_named_columns_lexes_their_fields_alone_and_keeps_every_head() {
        let b = b"id,name\n1,\"al \"\"ice\"\"\"\n2,bob\n";
        let layout = TableLayout { separator: b',', header: true, columns: 2, records: 3 };
        let shown = |columns: &[&str]| -> Vec<(String, String)> {
            let cutting = cut_kept(b, &ShapeSet::new(), layout, &Placement::Measured, columns, None).expect("cuts");
            cutting
                .flat_tokens()
                .iter()
                .filter(|t| t.is_significant())
                .map(|t| (t.kind.name().to_string(), String::from_utf8_lossy(&b[t.start()..t.end()]).into_owned()))
                .collect()
        };
        let expected: Vec<(String, String)> = [
            ("name", "id"),
            ("name", "name"),
            ("string", "1"),
            ("string", "\"al \"\"ice\"\"\""),
            ("word", "al"),
            ("quoted", "\"\"ice\"\""),
            ("string", "2"),
            ("string", "bob"),
            ("word", "bob"),
        ]
        .iter()
        .map(|(kind, text)| ((*kind).to_string(), (*text).to_string()))
        .collect();
        assert_eq!(shown(&["name"]), expected, "the name column's fields lexed, the id column's heads kept");
        assert_eq!(shown(&["2"]), expected, "a column named by its number from one");
        assert_eq!(shown(&["id", "name"]), shown(&[]), "every column named is the whole cut");
        // A name two columns have keeps both, as a member atom naming it finds
        // the members of both.
        let twice = b"id,v,v\n1,a b,c d\n2,e f,g h\n";
        let three = TableLayout { separator: b',', header: true, columns: 3, records: 3 };
        let words = |columns: &[&str]| -> Vec<String> {
            let cutting = cut_kept(twice, &ShapeSet::new(), three, &Placement::Measured, columns, None).expect("cuts");
            cutting.flat_tokens().iter().filter(|t| t.kind.name() == "word").map(|t| String::from_utf8_lossy(&twice[t.start()..t.end()]).into_owned()).collect()
        };
        assert_eq!(words(&["v"]), ["a", "b", "c", "d", "e", "f", "g", "h"], "both columns named v lexed");
        assert_eq!(words(&["v"]), words(&[]), "as the whole cut lexes them");
        match cut_kept(b, &ShapeSet::new(), layout, &Placement::Measured, &["email"], None) {
            Err(ReadError::Invalid(why)) => assert!(why.contains("no column named email"), "{why}"),
            Err(other) => panic!("a column the table does not have is refused as invalid: {other:?}"),
            Ok(_) => panic!("a column the table does not have is refused"),
        }
        let params = vec![("rows".to_string(), "1".to_string())];
        let input = CutInput { bytes: b, shapes: &ShapeSet::new(), fields: &[], params: &params };
        match cut(&input) {
            Err(ReadError::Invalid(why)) => assert!(why.contains("not rows"), "{why}"),
            Err(other) => panic!("a key other than columns is refused as invalid: {other:?}"),
            Ok(_) => panic!("a key other than columns is refused"),
        }
    }

    /// Every token of a cut, its kind and span, and every supertoken, its
    /// span and role.
    type Made = (Vec<(TokenKind, usize, usize)>, Vec<(usize, usize, Role)>);

    /// A columns key over the cells detection lexed cuts what the key's own
    /// lex of the kept columns cuts, every token and every supertoken: over a
    /// table with a quoted field with doubled quotes, a quoted comma and a
    /// name two columns share, the columns named by name, by number and two
    /// at once.
    #[test]
    fn a_columns_key_over_detections_cells_cuts_what_its_own_lex_cuts() {
        let b = b"id,name,name,note\n1,\"al \"\"ice\"\"\",x y,10.0.0.1\n2,bob,z,\"a, b\"\n3,carol,w v,2024-01-02\n";
        let shapes = ShapeSet::new();
        let (layout, _) = named_layout(b, &SEPARATORS[1..], &Placement::Measured).expect("a table");
        let made = |cutting: &Cutting| -> Made {
            (cutting.flat_tokens().iter().map(|t| (t.kind, t.start(), t.end())).collect(), cutting.supertokens.iter().map(|u| (u.start, u.end, u.role)).collect())
        };
        for columns in [&["name"][..], &["1"], &["note", "id"], &["4"]] {
            let params: Vec<(String, String)> = columns.iter().map(|c| ("columns".to_string(), (*c).to_string())).collect();
            let input = CutInput { bytes: b, shapes: &shapes, fields: &[], params: &params };
            let over_detection = cut(&input).expect("cuts");
            let lexed = cut_kept(b, &shapes, layout, &Placement::Measured, columns, None).expect("cuts");
            assert_eq!(made(&over_detection), made(&lexed), "{columns:?}");
        }
    }

    #[test]
    fn the_places_in_the_spill_folder_are_the_places_in_memory() {
        let b = b"id,name\n1,\"al \"\"ice\"\"\"\n2,bob\n";
        let layout = TableLayout { separator: b',', header: true, columns: 2, records: 3 };
        let cutting = cut_as(b, &ShapeSet::new(), layout).expect("cuts");
        let toks = cutting.flat_tokens();
        let folder = std::env::temp_dir().join(format!("trex-csv-places-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        let spilled = places_with(toks, b, layout, &Placement::Spill(folder.clone())).expect("places spilled");
        let in_memory = places_with(toks, b, layout, &Placement::Measured).expect("places in memory");
        assert!(std::fs::read_dir(&folder).expect("the folder reads").next().is_some(), "the places are spilled");
        let all = |p: &Places| (0..p.len()).map(|i| p.get(i)).collect::<Vec<_>>();
        assert_eq!(in_memory.len(), toks.len());
        assert_eq!(all(&spilled), all(&in_memory));
        assert!(all(&in_memory).iter().any(|p| p.as_ref().is_some_and(|p| p.line == Some(2))), "a field's token has its record's line");
        drop((spilled, in_memory));
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    /// The fields in a dump's record line: a JSON array of strings.
    fn dumped_fields(json: &str) -> Result<Vec<String>, String> {
        let doc = crate::json::parse(json.as_bytes())?;
        Ok(doc.nodes(json.as_bytes()).skip(1).filter_map(|n| n.text().map(std::borrow::Cow::into_owned)).collect())
    }

    /// Every table of the corpus, csv-spectrum's, loghub's and the skeleton
    /// suite's, and every table tools/csv_oracle.py writes from them, reads
    /// as Python's `csv` module reads it in its strict mode, per the oracle's
    /// dumps: the same records, starting on the same lines, with the same
    /// fields. Detection reads each table of two records or more as a table
    /// at the separator its format names, with a header exactly where the
    /// source says the file opens with one, and the cut makes a record of
    /// every row below it.
    #[test]
    fn every_table_of_the_corpus_reads_as_pythons_csv_module_reads_it() {
        let (mut checked, mut headed, mut bare) = (0usize, 0usize, 0usize);
        let mut problems: Vec<String> = Vec::new();
        for source in ["csv-spectrum", "loghub", "skeleton", "csv-written"] {
            for dump in crate::oracle::dumps_of(source, |format| format == "csv" || format == "tsv") {
                checked += 1;
                let name = format!("{source}/{}", dump.name);
                let bytes = dump.data();
                let sep = if dump.format == "tsv" { b'\t' } else { b',' };
                let records = match parse(&bytes, sep) {
                    Ok(records) => records,
                    Err(why) => {
                        if dump.error.is_none() {
                            problems.push(format!("{name}: refused ({why}) where Python reads it"));
                        }
                        continue;
                    }
                };
                if let Some(why) = &dump.error {
                    problems.push(format!("{name}: read where Python refuses it: {why}"));
                    continue;
                }
                let mut theirs: Vec<(u64, Vec<String>)> = Vec::new();
                for line in dump.lines.iter().filter_map(|l| l.strip_prefix("record\t")) {
                    let Some((at, fields)) = line.split_once('\t') else {
                        problems.push(format!("{name}: a record line with no fields: {line}"));
                        continue;
                    };
                    let at = match at.parse::<u64>() {
                        Ok(at) => at,
                        Err(why) => {
                            problems.push(format!("{name}: a record line whose start {at:?} is not a line number: {why}"));
                            continue;
                        }
                    };
                    let fields = match dumped_fields(fields) {
                        Ok(fields) => fields,
                        Err(why) => {
                            problems.push(format!("{name}: a record line whose fields do not read: {why}"));
                            continue;
                        }
                    };
                    theirs.push((at, fields));
                }
                let ours: Vec<(u64, Vec<String>)> = records.records.iter().map(|r| (r.line, records.fields(r).iter().map(|f| f.text(&bytes).into_owned()).collect())).collect();
                if let Some(at) = (0..ours.len().max(theirs.len())).find(|&k| ours.get(k) != theirs.get(k)) {
                    problems.push(format!("{name}: {} records where Python reads {}; record {at} is {:?} where Python's is {:?}", ours.len(), theirs.len(), ours.get(at), theirs.get(at)));
                }
                if records.len() < 2 {
                    continue;
                }
                match read_table(&bytes) {
                    Ok(Some(table)) => {
                        if table.layout.separator != sep {
                            problems.push(format!("{name}: detection reads the separator {:?}", table.layout.separator as char));
                        }
                        let header = table.layout.header;
                        match dump.field("header") {
                            Some("yes") if !header => problems.push(format!("{name}: detection reads no header: {}", table.evidence.join("; "))),
                            Some("no") if header => problems.push(format!("{name}: detection reads a header: {}", table.evidence.join("; "))),
                            Some("yes") => headed += 1,
                            Some("no") => bare += 1,
                            _ => {}
                        }
                        match cut_as(&bytes, &ShapeSet::new(), table.layout) {
                            Ok(cutting) => {
                                let rows = records.len() - usize::from(header);
                                if cutting.supertokens.len() != rows {
                                    problems.push(format!("{name}: {} records cut where {rows} rows are below the header", cutting.supertokens.len()));
                                }
                            }
                            Err(why) => problems.push(format!("{name}: the cut fails: {why}")),
                        }
                    }
                    Ok(None) => problems.push(format!("{name}: detection reads no table in {} records", records.len())),
                    Err(why) => problems.push(format!("{name}: detection fails: {why}")),
                }
            }
        }
        assert!(problems.is_empty(), "{} problems over {checked} tables:\n{}", problems.len(), problems.join("\n"));
        assert!(checked >= 100 && headed >= 40 && bare >= 40, "{checked} tables, {headed} with a header, {bare} without");
    }
}
