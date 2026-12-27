//! The record stream in a member of a database: TREX's own layout of a
//! table's rows, which [`crate::sqlite`] writes from the b-tree pages of a
//! SQLite file and this module reads back, row by row and cell by cell, each
//! cell in SQLite's record form.
//!
//! A stream opens with a header: the magic `trexrows`, the version, the
//! stream's kind (a table, an index's references, or the records recovered
//! from free space that fit no table), the table's name, a flag for rows
//! that open with a rowid, the columns with their declared types and
//! primary-key positions, the indexes whose ranks each row carries, the
//! b-tree pages with their parent, kind, free bytes, freeblocks, fragmented
//! bytes and cells, and the row count. Each row then has its origin and key
//! flag, the page from which it was read, its rank in each index (0 for none),
//! its rowid where the stream has them, its cell count and its cells, each a
//! serial-type varint and the body SQLite's record format gives that serial,
//! text re-encoded as UTF-8. Every integer is a SQLite varint.
//!
//! The rows cut ([`cut`]) reads a stream into tokens and the units at every
//! scale over them: the cells, the standard cut's groupings inside the text
//! cells, the rows, the pages and the subtrees of the b-tree, or an index's
//! keys.

use std::borrow::Cow;

use crate::ast::UnitField;
use crate::custom::ShapeSet;
use crate::lens::{CutInput, Cutting, Layout};
use crate::lexer::LexScratch;
use crate::spill::{Bytes, Placement, ReadError, SpillError, Store, Writer as Stored, sorted};
use crate::supertoken::{self, Layer, Role, SuperToken, UnitFold, UnitsWriter, word_counts, words_written};
use crate::token::{Token, TokenKind};

/// The eight bytes a stream opens with.
pub const MAGIC: &[u8; 8] = b"trexrows";

/// The stream format's version.
pub const VERSION: u64 = 1;

/// What a stream contains.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamKind {
    /// A table's rows.
    Table,
    /// An index's entries as references to the table's rows: the rowid, or
    /// the primary-key cells of a `WITHOUT ROWID` table.
    Index,
    /// Records recovered from free space that fit no table, or several.
    Free,
}

impl StreamKind {
    fn code(self) -> u64 {
        match self {
            StreamKind::Table => 0,
            StreamKind::Index => 1,
            StreamKind::Free => 2,
        }
    }

    fn from_code(code: u64) -> Option<StreamKind> {
        match code {
            0 => Some(StreamKind::Table),
            1 => Some(StreamKind::Index),
            2 => Some(StreamKind::Free),
            _ => None,
        }
    }
}

/// How a row came to be in the stream.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// Read from the table's b-tree.
    Live,
    /// Recovered from a free page, a freeblock or a page's unallocated tail.
    Deleted,
    /// An index entry whose row the table does not contain.
    Orphan,
}

impl Origin {
    fn code(self) -> u64 {
        match self {
            Origin::Live => 0,
            Origin::Deleted => 1,
            Origin::Orphan => 2,
        }
    }

    fn from_code(code: u64) -> Option<Origin> {
        match code {
            0 => Some(Origin::Live),
            1 => Some(Origin::Deleted),
            2 => Some(Origin::Orphan),
            _ => None,
        }
    }
}

/// A cell's value, as SQLite stores it; `NULL` where nothing is said.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Value {
    #[default]
    Null,
    Int(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

/// The storage class of a cell, which its serial type names.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Storage {
    Null,
    Integer,
    Real,
    Text,
    Blob,
}

impl Storage {
    /// Every storage class, in the order of its code.
    pub const ALL: [Storage; 5] = [Storage::Null, Storage::Integer, Storage::Real, Storage::Text, Storage::Blob];

    #[must_use]
    pub fn code(self) -> u8 {
        match self {
            Storage::Null => 0,
            Storage::Integer => 1,
            Storage::Real => 2,
            Storage::Text => 3,
            Storage::Blob => 4,
        }
    }

    #[must_use]
    pub fn from_code(code: u8) -> Option<Storage> {
        Storage::ALL.get(usize::from(code)).copied()
    }

    /// The class's name, which is its token kind's name.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Storage::Null => "null",
            Storage::Integer => "integer",
            Storage::Real => "real",
            Storage::Text => "text",
            Storage::Blob => "blob",
        }
    }

    /// The class a name says.
    #[must_use]
    pub fn parse(name: &str) -> Option<Storage> {
        Storage::ALL.into_iter().find(|s| s.name() == name)
    }

    /// The storage class of a serial type; none for the two reserved codes.
    #[must_use]
    pub fn of_serial(serial: u64) -> Option<Storage> {
        match serial {
            0 => Some(Storage::Null),
            1..=6 | 8 | 9 => Some(Storage::Integer),
            7 => Some(Storage::Real),
            10 | 11 => None,
            n if n % 2 == 0 => Some(Storage::Blob),
            _ => Some(Storage::Text),
        }
    }
}

impl Value {
    #[must_use]
    pub fn storage(&self) -> Storage {
        match self {
            Value::Null => Storage::Null,
            Value::Int(_) => Storage::Integer,
            Value::Real(_) => Storage::Real,
            Value::Text(_) => Storage::Text,
            Value::Blob(_) => Storage::Blob,
        }
    }
}

/// One column of the table whose rows are in a stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    /// The declared type, as the CREATE TABLE statement wrote it; empty for
    /// none.
    pub declared: String,
    /// The column's position in the primary key from 1; 0 where it is not in
    /// it.
    pub pk: u32,
}

/// One b-tree page from which the rows were read. Its fields have a fixed
/// layout in memory, so a store of pages can go to a spill file.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Page {
    /// The page's number in the file, from 1.
    pub number: u32,
    /// The interior page above it; 0 for the root.
    pub parent: u32,
    /// Whether the page is interior, with pointers to pages below it, rather
    /// than a leaf with cells.
    pub interior: bool,
    /// The free bytes on the page: its unallocated region, its freeblocks and
    /// its fragmented bytes together.
    pub free: u32,
    /// How many freeblocks are in the page's list.
    pub freeblocks: u32,
    /// The fragmented free bytes the page header counts.
    pub fragmented: u32,
    /// How many cells are on the page.
    pub cells: u32,
}

/// A stream's header.
#[derive(Clone, Debug, PartialEq)]
pub struct Header {
    pub kind: StreamKind,
    /// The table's name; an index stream names its index.
    pub table: String,
    /// Whether each row opens with a rowid.
    pub rowids: bool,
    pub columns: Vec<Column>,
    /// The indexes whose ranks each row carries, in rank order.
    pub indexes: Vec<String>,
    /// The pages, in memory or in the spill folder.
    pub pages: Store<Page>,
    /// How many rows follow.
    pub rows: u64,
}

/// One row as the stream stores it.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub origin: Origin,
    /// Whether the row's key differs from the row before it; set on every
    /// first row, and on the entries of an index stream where the key
    /// changes.
    pub new_key: bool,
    /// The page from which the row was read.
    pub page: u32,
    /// The row's rank in each of the header's indexes, 0 for none.
    pub ranks: Vec<u32>,
    pub rowid: Option<i64>,
    pub cells: Vec<Value>,
}

/// Where a row's parts are in the stream.
#[derive(Clone, Debug, PartialEq)]
pub struct RowAt {
    pub row: Row,
    /// The row's bytes, from its first varint to its last cell.
    pub start: usize,
    pub end: usize,
    /// The rowid varint's bytes, where the row has one.
    pub rowid_at: Option<(usize, usize)>,
    /// Each cell's serial varint and body.
    pub cells_at: Vec<CellAt>,
}

/// Where one cell is in the stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellAt {
    /// The serial-type varint's first byte.
    pub start: usize,
    /// The body's first byte, right after the varint.
    pub body: usize,
    pub end: usize,
    pub storage: Storage,
}

/// Appends `v` as a SQLite varint: big-endian groups of seven bits with the
/// high bit set on every byte but the last, and a ninth byte carrying eight
/// bits where the value needs it.
pub fn write_varint(out: &mut Vec<u8>, v: u64) {
    if v >> 56 != 0 {
        write_varint9(out, v);
        return;
    }
    let mut groups = Vec::with_capacity(8);
    let mut rest = v;
    loop {
        groups.push((rest & 0x7F) as u8);
        rest >>= 7;
        if rest == 0 {
            break;
        }
    }
    for (i, g) in groups.iter().rev().enumerate() {
        out.push(if i + 1 == groups.len() { *g } else { 0x80 | g });
    }
}

/// Appends `v` as a nine-byte varint, so a slot can be written before its
/// value is known.
pub(crate) fn write_varint9(out: &mut Vec<u8>, v: u64) {
    for shift in (0..8).rev() {
        out.push(0x80 | ((v >> (shift * 7 + 8)) & 0x7F) as u8);
    }
    out.push((v & 0xFF) as u8);
}

/// The varint at `at`: its value and its length, 1 to 9 bytes; none where
/// the bytes end inside it.
#[must_use]
pub fn read_varint(b: &[u8], at: usize) -> Option<(u64, usize)> {
    let mut v: u64 = 0;
    for i in 0..8 {
        let byte = *b.get(at + i)?;
        v = (v << 7) | u64::from(byte & 0x7F);
        if byte & 0x80 == 0 {
            return Some((v, i + 1));
        }
    }
    let last = *b.get(at + 8)?;
    Some(((v << 8) | u64::from(last), 9))
}

fn write_string(out: &mut Vec<u8>, s: &str) {
    write_varint(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

/// Appends a cell as SQLite's record format writes it: the serial type, then
/// the body.
pub fn write_cell(out: &mut Vec<u8>, value: &Value) {
    match value {
        Value::Null => write_varint(out, 0),
        Value::Int(0) => write_varint(out, 8),
        Value::Int(1) => write_varint(out, 9),
        Value::Int(i) => {
            let bytes = i.to_be_bytes();
            let (serial, width) = match *i {
                -128..=127 => (1, 1),
                -32768..=32767 => (2, 2),
                -8_388_608..=8_388_607 => (3, 3),
                -2_147_483_648..=2_147_483_647 => (4, 4),
                -140_737_488_355_328..=140_737_488_355_327 => (5, 6),
                _ => (6, 8),
            };
            write_varint(out, serial);
            out.extend_from_slice(&bytes[8 - width..]);
        }
        Value::Real(r) => {
            write_varint(out, 7);
            out.extend_from_slice(&r.to_be_bytes());
        }
        Value::Text(s) => {
            write_varint(out, 13 + 2 * s.len() as u64);
            out.extend_from_slice(s.as_bytes());
        }
        Value::Blob(bytes) => {
            write_varint(out, 12 + 2 * bytes.len() as u64);
            out.extend_from_slice(bytes);
        }
    }
}

/// The body length a serial type gives; none for the two reserved codes.
#[must_use]
pub fn serial_len(serial: u64) -> Option<usize> {
    Some(match serial {
        0 | 8 | 9 => 0,
        1 => 1,
        2 => 2,
        3 => 3,
        4 => 4,
        5 => 6,
        6 | 7 => 8,
        10 | 11 => return None,
        n => ((n - 12) / 2) as usize,
    })
}

/// The value a serial type and its body give, text read as UTF-8 with any
/// ill-formed sequence replaced.
#[must_use]
pub fn cell_value(serial: u64, body: &[u8]) -> Value {
    match serial {
        0 => Value::Null,
        8 => Value::Int(0),
        9 => Value::Int(1),
        1..=6 => {
            let mut v: i64 = if body.first().is_some_and(|&b| b & 0x80 != 0) { -1 } else { 0 };
            for &b in body {
                v = (v << 8) | i64::from(b);
            }
            Value::Int(v)
        }
        7 => Value::Real(body.first_chunk::<8>().map_or(0.0, |b| f64::from_be_bytes(*b))),
        n if n % 2 == 0 => Value::Blob(body.to_vec()),
        _ => Value::Text(String::from_utf8_lossy(body).into_owned()),
    }
}

/// Writes a stream: the header first, then each row.
pub struct Writer {
    bytes: Vec<u8>,
    rows: u64,
    count_at: usize,
    indexes: usize,
    rowids: bool,
}

impl Writer {
    /// A writer whose header is `header` with its row count left to
    /// [`Writer::finish`].
    #[must_use]
    pub fn new(header: &Header) -> Writer {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(MAGIC);
        write_varint(&mut bytes, VERSION);
        write_varint(&mut bytes, header.kind.code());
        write_string(&mut bytes, &header.table);
        write_varint(&mut bytes, u64::from(header.rowids));
        write_varint(&mut bytes, header.columns.len() as u64);
        for column in &header.columns {
            write_string(&mut bytes, &column.name);
            write_string(&mut bytes, &column.declared);
            write_varint(&mut bytes, u64::from(column.pk));
        }
        write_varint(&mut bytes, header.indexes.len() as u64);
        for index in &header.indexes {
            write_string(&mut bytes, index);
        }
        write_varint(&mut bytes, header.pages.len() as u64);
        for page in header.pages.iter() {
            write_varint(&mut bytes, u64::from(page.number));
            write_varint(&mut bytes, u64::from(page.parent));
            write_varint(&mut bytes, u64::from(page.interior));
            write_varint(&mut bytes, u64::from(page.free));
            write_varint(&mut bytes, u64::from(page.freeblocks));
            write_varint(&mut bytes, u64::from(page.fragmented));
            write_varint(&mut bytes, u64::from(page.cells));
        }
        let count_at = bytes.len();
        write_varint9(&mut bytes, 0);
        Writer { bytes, rows: 0, count_at, indexes: header.indexes.len(), rowids: header.rowids }
    }

    /// Appends one row; `ranks` has one entry per index of the header and
    /// `rowid` is given exactly where the header says rows open with one.
    pub fn row(&mut self, origin: Origin, new_key: bool, page: u32, ranks: &[u32], rowid: Option<i64>, cells: &[Value]) {
        debug_assert_eq!(ranks.len(), self.indexes);
        debug_assert_eq!(rowid.is_some(), self.rowids);
        write_varint(&mut self.bytes, origin.code() | if new_key { 4 } else { 0 });
        write_varint(&mut self.bytes, u64::from(page));
        for &rank in ranks {
            write_varint(&mut self.bytes, u64::from(rank));
        }
        if let Some(rowid) = rowid {
            write_varint(&mut self.bytes, rowid as u64);
        }
        write_varint(&mut self.bytes, cells.len() as u64);
        for cell in cells {
            write_cell(&mut self.bytes, cell);
        }
        self.rows += 1;
    }

    /// The stream, its row count written.
    #[must_use]
    pub fn finish(mut self) -> Vec<u8> {
        let mut slot = Vec::with_capacity(9);
        write_varint9(&mut slot, self.rows);
        self.bytes[self.count_at..self.count_at + 9].copy_from_slice(&slot);
        self.bytes
    }
}

/// Reads a stream: the header, then each row with where its parts are.
pub struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    header: Header,
}

fn cut_short(what: &str, at: usize) -> String {
    format!("the record stream ends inside {what} at byte {at}")
}

/// Why a header's reading stopped: the bytes are not a record stream, or the
/// spill store stopped it, which says nothing about the bytes.
enum Stop {
    Bytes(ReadError),
    Store(ReadError),
}

impl From<String> for Stop {
    fn from(why: String) -> Stop {
        Stop::Bytes(ReadError::Invalid(why))
    }
}

impl From<&str> for Stop {
    fn from(why: &str) -> Stop {
        Stop::Bytes(ReadError::Invalid(why.to_string()))
    }
}

impl<'a> Reader<'a> {
    /// A reader over `bytes`, its header read.
    ///
    /// # Errors
    ///
    /// Bytes that are not a record stream: another magic, another version, or
    /// a header cut short; or `TREX_SPILL` having a value it does not take, as
    /// [`ReadError::Invalid`]. The store of the header's pages in a spill file
    /// the system would not make or write, as [`ReadError::Refused`].
    pub fn new(bytes: &'a [u8]) -> Result<Reader<'a>, ReadError> {
        Reader::kept_separate(bytes)?
    }

    /// [`Reader::new`]'s reading, with what the bytes refuse kept separate
    /// from a failure of the spill store: the inner error says the bytes are
    /// not a record stream, and the outer one that the reading could not be
    /// made, which says nothing about the bytes.
    ///
    /// # Errors
    ///
    /// A setting the spill store does not take, a count it did not meet, or what
    /// the system refused it, as [`Reader::new`] says each.
    pub(crate) fn kept_separate(bytes: &'a [u8]) -> Result<Result<Reader<'a>, ReadError>, ReadError> {
        match Reader::read(bytes) {
            Ok(reader) => Ok(Ok(reader)),
            Err(Stop::Bytes(why)) => Ok(Err(why)),
            Err(Stop::Store(failed)) => Err(failed),
        }
    }

    /// The header of `bytes` read, and a reader over the rows after it.
    fn read(bytes: &'a [u8]) -> Result<Reader<'a>, Stop> {
        if !bytes.starts_with(MAGIC) {
            return Err("the bytes are not a record stream: they do not open with trexrows".into());
        }
        let mut at = MAGIC.len();
        let varint = |what: &str, at: &mut usize| -> Result<u64, String> {
            let (v, len) = read_varint(bytes, *at).ok_or_else(|| cut_short(what, *at))?;
            *at += len;
            Ok(v)
        };
        let string = |what: &str, at: &mut usize| -> Result<String, String> {
            let (len, used) = read_varint(bytes, *at).ok_or_else(|| cut_short(what, *at))?;
            let start = *at + used;
            let end = start + len as usize;
            let text = bytes.get(start..end).ok_or_else(|| cut_short(what, start))?;
            *at = end;
            Ok(String::from_utf8_lossy(text).into_owned())
        };
        let version = varint("the version", &mut at)?;
        if version != VERSION {
            return Err(format!("a record stream of version {version}; this TREX reads version {VERSION}").into());
        }
        let kind = StreamKind::from_code(varint("the kind", &mut at)?).ok_or("a record stream of an unknown kind")?;
        let table = string("the table name", &mut at)?;
        let rowids = varint("the rowid flag", &mut at)? != 0;
        let count = varint("the column count", &mut at)?;
        // A column takes three varints of a byte at least, so a count too
        // large for the bytes left is cut short before its store is made.
        if count > (bytes.len() - at) as u64 / 3 {
            return Err(cut_short("the columns", at).into());
        }
        let mut columns = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let name = string("a column name", &mut at)?;
            let declared = string("a declared type", &mut at)?;
            let pk = varint("a primary-key position", &mut at)? as u32;
            columns.push(Column { name, declared, pk });
        }
        let count = varint("the index count", &mut at)?;
        // An index takes a varint of a byte at least.
        if count > (bytes.len() - at) as u64 {
            return Err(cut_short("the indexes", at).into());
        }
        let mut indexes = Vec::with_capacity(count as usize);
        for _ in 0..count {
            indexes.push(string("an index name", &mut at)?);
        }
        let count = varint("the page count", &mut at)?;
        // A page takes seven varints of a byte at least, so a count too large
        // for the bytes left is cut short before its store is made.
        if count > (bytes.len() - at) as u64 / 7 {
            return Err(cut_short("the pages", at).into());
        }
        let mut pages: Stored<Page> = Stored::placed(count as usize, &Placement::Measured).map_err(|failed| Stop::Store(failed.into()))?;
        for _ in 0..count {
            let number = varint("a page number", &mut at)? as u32;
            let parent = varint("a parent page", &mut at)? as u32;
            let interior = varint("a page kind", &mut at)? != 0;
            let free = varint("a page's free bytes", &mut at)? as u32;
            let freeblocks = varint("a page's freeblocks", &mut at)? as u32;
            let fragmented = varint("a page's fragmented bytes", &mut at)? as u32;
            let cells = varint("a page's cells", &mut at)? as u32;
            pages.push(Page { number, parent, interior, free, freeblocks, fragmented, cells });
        }
        let pages = pages.finish().map_err(|failed| Stop::Store(failed.into()))?;
        let rows = varint("the row count", &mut at)?;
        Ok(Reader { bytes, at, header: Header { kind, table, rowids, columns, indexes, pages, rows } })
    }

    #[must_use]
    pub fn header(&self) -> &Header {
        &self.header
    }

    /// Where the first row begins: the byte after the header.
    #[must_use]
    pub fn body_start(&self) -> usize {
        self.at
    }

    /// The next row, or none at the end of the stream.
    ///
    /// # Errors
    ///
    /// A row cut short, or a cell of a reserved serial type.
    pub fn next_row(&mut self) -> Result<Option<RowAt>, String> {
        self.read_row(true)
    }

    /// The next row as [`Reader::next_row`] reads it, each cell's value made
    /// only where `values`; without them the row's `cells` are empty.
    fn read_row(&mut self, values: bool) -> Result<Option<RowAt>, String> {
        if self.at >= self.bytes.len() {
            return Ok(None);
        }
        let bytes = self.bytes;
        let start = self.at;
        let mut at = start;
        let varint = |what: &str, at: &mut usize| -> Result<u64, String> {
            let (v, len) = read_varint(bytes, *at).ok_or_else(|| cut_short(what, *at))?;
            *at += len;
            Ok(v)
        };
        let flags = varint("a row's flags", &mut at)?;
        let origin = Origin::from_code(flags & 3).ok_or_else(|| format!("a row of unknown origin {} at byte {start}", flags & 3))?;
        let new_key = flags & 4 != 0;
        let page = varint("a row's page", &mut at)? as u32;
        let mut ranks = Vec::with_capacity(self.header.indexes.len());
        for _ in 0..self.header.indexes.len() {
            ranks.push(varint("a row's rank", &mut at)? as u32);
        }
        let mut rowid_at = None;
        let mut rowid = None;
        if self.header.rowids {
            let from = at;
            rowid = Some(varint("a rowid", &mut at)? as i64);
            rowid_at = Some((from, at));
        }
        let count = varint("a row's cell count", &mut at)?;
        // A cell takes its serial type's varint, a byte at least.
        if count > (bytes.len() - at) as u64 {
            return Err(cut_short("a row's cells", at));
        }
        let mut cells = Vec::with_capacity(if values { count as usize } else { 0 });
        let mut cells_at = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let serial_start = at;
            let serial = varint("a cell's serial type", &mut at)?;
            let body = at;
            let (len, storage) = serial_len(serial).zip(Storage::of_serial(serial)).ok_or_else(|| format!("a cell of the reserved serial type {serial} at byte {serial_start}"))?;
            let end = body + len;
            let held = bytes.get(body..end).ok_or_else(|| cut_short("a cell", body))?;
            cells_at.push(CellAt { start: serial_start, body, end, storage });
            if values {
                cells.push(cell_value(serial, held));
            }
            at = end;
        }
        self.at = at;
        Ok(Some(RowAt { row: Row { origin, new_key, page, ranks, rowid, cells }, start, end: at, rowid_at, cells_at }))
    }
}

/// A whole stream read back: its header and every row.
///
/// # Errors
///
/// What [`Reader::new`] and [`Reader::next_row`] refuse.
pub fn parse(bytes: &[u8]) -> Result<(Header, Vec<RowAt>), ReadError> {
    let mut reader = Reader::new(bytes)?;
    // A row takes three varints of a byte at least, so the room made for the
    // rows is what fits in the bytes left, whatever count the header states.
    let room = ((bytes.len() - reader.body_start()) / 3) as u64;
    let mut rows = Vec::with_capacity(reader.header().rows.min(room) as usize);
    while let Some(row) = reader.next_row()? {
        rows.push(row);
    }
    Ok((reader.header, rows))
}

/// The layout of a database member a reading carries: the stream's kind,
/// whether its rows open with a rowid, and how many columns and indexes its
/// header names. The names themselves are in the header, which
/// [`RowsLayout::header`] reads again from the member's bytes where a
/// pattern needs them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowsLayout {
    pub kind: StreamKind,
    pub rowids: bool,
    pub columns: u32,
    pub indexes: u32,
}

impl RowsLayout {
    #[must_use]
    pub fn of(header: &Header) -> RowsLayout {
        RowsLayout { kind: header.kind, rowids: header.rowids, columns: header.columns.len() as u32, indexes: header.indexes.len() as u32 }
    }

    /// The member's header, read again from its bytes.
    ///
    /// # Errors
    ///
    /// What [`Reader::new`] refuses.
    pub fn header(bytes: &[u8]) -> Result<Header, ReadError> {
        Reader::new(bytes).map(|reader| reader.header)
    }

    /// [`RowsLayout::header`], with what the bytes refuse kept separate from
    /// a failure of the spill store, as [`Reader::kept_separate`] keeps them.
    ///
    /// # Errors
    ///
    /// A failure of the spill store, which says nothing about the bytes.
    pub(crate) fn header_kept_separate(bytes: &[u8]) -> Result<Result<Header, ReadError>, ReadError> {
        Ok(Reader::kept_separate(bytes)?.map(|reader| reader.header))
    }
}

/// The fold of a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellFold {
    /// The column, from 0 in declared order.
    pub column: u32,
    pub storage: Storage,
    /// The body's bytes.
    pub len: u32,
    /// The cell's bytes, serial type and body.
    pub bytes: u32,
    /// The row's rowid, where the row has one.
    pub rowid: Option<i64>,
    /// The row, from 0 in stream order.
    pub row: u32,
}

/// The fold of a row: a live row, a deleted row, an orphan, or an index
/// entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowFold<'a> {
    pub origin: Origin,
    pub rowid: Option<i64>,
    pub cells: u32,
    pub bytes: u32,
    pub page: u32,
    /// The row's rank in each index of the table, in the header's order; 0
    /// where the index does not contain it.
    pub ranks: &'a [u32],
    /// The row, from 0 in stream order.
    pub row: u32,
}

/// A cell's fold as its store keeps it. Its fields have a fixed layout in
/// memory, and its rowid is a number with a flag that says whether the row
/// has one.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CellRecord {
    pub(crate) rowid: i64,
    pub(crate) column: u32,
    pub(crate) len: u32,
    pub(crate) bytes: u32,
    pub(crate) row: u32,
    pub(crate) storage: Storage,
    pub(crate) has_rowid: bool,
}

impl CellRecord {
    /// The record that keeps `fold`.
    fn of(fold: CellFold) -> CellRecord {
        CellRecord {
            rowid: fold.rowid.unwrap_or(0),
            column: fold.column,
            len: fold.len,
            bytes: fold.bytes,
            row: fold.row,
            storage: fold.storage,
            has_rowid: fold.rowid.is_some(),
        }
    }

    /// The fold the record keeps.
    fn fold(&self) -> CellFold {
        CellFold { column: self.column, storage: self.storage, len: self.len, bytes: self.bytes, rowid: self.has_rowid.then_some(self.rowid), row: self.row }
    }
}

/// A row's fold as its store keeps it. Its fields have a fixed layout in
/// memory. The rowid is a number with a flag that says whether the row has
/// one, and the ranks are a span of every row's ranks, kept one row after
/// another.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RowRecord {
    pub(crate) rowid: i64,
    /// Where the row's ranks start among every row's.
    pub(crate) ranks_at: u64,
    /// How many ranks the row has.
    pub(crate) ranks: u32,
    pub(crate) cells: u32,
    pub(crate) bytes: u32,
    pub(crate) page: u32,
    pub(crate) row: u32,
    pub(crate) origin: Origin,
    pub(crate) has_rowid: bool,
}

/// The fold of a leaf page: the rows read from it, or recovered from it. The
/// fields of the folds of pages, subtrees and keys have a fixed layout in
/// memory, so a reading can keep them in a store.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageFold {
    pub page: u32,
    pub rows: u32,
    pub cells: u32,
    pub bytes: u32,
    pub free: u32,
    pub freeblocks: u32,
    pub fragmented: u32,
    /// Whether the page's rows are recovered ones.
    pub deleted: bool,
}

/// The fold of a subtree: an interior page with every page below it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TreeFold {
    pub page: u32,
    /// How many pages the subtree's root is below the b-tree's root, 1 for
    /// the root itself.
    pub depth: u32,
    pub pages: u32,
    pub rows: u32,
    pub cells: u32,
    pub bytes: u32,
}

/// The fold of a key group: the entries of an index sharing one key.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyFold {
    pub entries: u32,
    pub bytes: u32,
}

/// The fold of a unit the rows cut made.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fold<'a> {
    Cell(CellFold),
    Row(RowFold<'a>),
    Page(PageFold),
    Subtree(TreeFold),
    Key(KeyFold),
}

/// The folds of the rows, the partition of the rows cut, or of one of its
/// layers. The partition and each layer contain one kind of unit, so each
/// keeps one kind of fold.
#[derive(Clone, Debug)]
pub struct Folds {
    kept: Kept,
}

/// The records of one kind of fold.
#[derive(Clone, Debug)]
enum Kept {
    /// Each row's record, and every row's ranks one after another.
    Rows { records: Store<RowRecord>, ranks: Store<u32> },
    Cells(Store<CellRecord>),
    Pages(Store<PageFold>),
    Subtrees(Store<TreeFold>),
    Keys(Store<KeyFold>),
}

impl Folds {
    /// How many folds there are, one for each unit.
    #[must_use]
    pub fn len(&self) -> usize {
        match &self.kept {
            Kept::Rows { records, .. } => records.len(),
            Kept::Cells(store) => store.len(),
            Kept::Pages(store) => store.len(),
            Kept::Subtrees(store) => store.len(),
            Kept::Keys(store) => store.len(),
        }
    }

    /// Whether there is no fold.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The fold of unit `k`; `None` past the last.
    #[must_use]
    pub fn get(&self, k: usize) -> Option<Fold<'_>> {
        Some(match &self.kept {
            Kept::Rows { records, ranks } => {
                let record = records.get(k)?;
                let at = usize::try_from(record.ranks_at).expect("a row's ranks start inside the address space");
                Fold::Row(RowFold {
                    origin: record.origin,
                    rowid: record.has_rowid.then_some(record.rowid),
                    cells: record.cells,
                    bytes: record.bytes,
                    page: record.page,
                    ranks: &ranks[at..at + record.ranks as usize],
                    row: record.row,
                })
            }
            Kept::Cells(store) => Fold::Cell(store.get(k)?.fold()),
            Kept::Pages(store) => Fold::Page(*store.get(k)?),
            Kept::Subtrees(store) => Fold::Subtree(*store.get(k)?),
            Kept::Keys(store) => Fold::Key(*store.get(k)?),
        })
    }

    /// The folds of rows: each row's record, and every row's ranks.
    fn rows(records: Store<RowRecord>, ranks: Store<u32>) -> supertoken::Folds {
        supertoken::Folds::Rows(Folds { kept: Kept::Rows { records, ranks } })
    }

    /// The folds of cells.
    fn cells(records: Store<CellRecord>) -> supertoken::Folds {
        supertoken::Folds::Rows(Folds { kept: Kept::Cells(records) })
    }

    /// The folds of pages.
    fn pages(folds: Store<PageFold>) -> supertoken::Folds {
        supertoken::Folds::Rows(Folds { kept: Kept::Pages(folds) })
    }

    /// The folds of subtrees.
    fn subtrees(folds: Store<TreeFold>) -> supertoken::Folds {
        supertoken::Folds::Rows(Folds { kept: Kept::Subtrees(folds) })
    }

    /// The folds of key groups.
    fn keys(folds: Store<KeyFold>) -> supertoken::Folds {
        supertoken::Folds::Rows(Folds { kept: Kept::Keys(folds) })
    }
}

impl Fold<'_> {
    /// The fold's value for `field`, where the unit has it; a rank field is
    /// found among `indexes`, the header's names.
    #[must_use]
    pub fn field(&self, field: &UnitField, indexes: &[String]) -> Option<f64> {
        let v = match (self, field) {
            (Fold::Cell(c), UnitField::Len) => f64::from(c.len),
            (Fold::Cell(c), UnitField::Bytes) => f64::from(c.bytes),
            (Fold::Cell(c), UnitField::Rowid) => c.rowid? as f64,
            (Fold::Row(r), UnitField::Len | UnitField::Cells) => f64::from(r.cells),
            (Fold::Row(r), UnitField::Bytes) => f64::from(r.bytes),
            (Fold::Row(r), UnitField::Rowid) => r.rowid? as f64,
            (Fold::Row(r), UnitField::Page) => f64::from(r.page),
            (Fold::Row(r), UnitField::Named(name)) => {
                let k = indexes.iter().position(|n| n == name)?;
                f64::from(*r.ranks.get(k)?)
            }
            (Fold::Page(p), UnitField::Len | UnitField::Rows) => f64::from(p.rows),
            (Fold::Page(p), UnitField::Cells) => f64::from(p.cells),
            (Fold::Page(p), UnitField::Bytes) => f64::from(p.bytes),
            (Fold::Page(p), UnitField::Free) => f64::from(p.free),
            (Fold::Page(p), UnitField::Freeblocks) => f64::from(p.freeblocks),
            (Fold::Page(p), UnitField::Fragmented) => f64::from(p.fragmented),
            (Fold::Page(p), UnitField::Page) => f64::from(p.page),
            (Fold::Subtree(t), UnitField::Len | UnitField::Rows) => f64::from(t.rows),
            (Fold::Subtree(t), UnitField::Pages) => f64::from(t.pages),
            (Fold::Subtree(t), UnitField::Depth) => f64::from(t.depth),
            (Fold::Subtree(t), UnitField::Cells) => f64::from(t.cells),
            (Fold::Subtree(t), UnitField::Bytes) => f64::from(t.bytes),
            (Fold::Subtree(t), UnitField::Page) => f64::from(t.page),
            (Fold::Key(k), UnitField::Len | UnitField::Entries) => f64::from(k.entries),
            (Fold::Key(k), UnitField::Bytes) => f64::from(k.bytes),
            _ => return None,
        };
        Some(v)
    }
}

/// The name of the layer of the subtrees `depth` pages below the b-tree's
/// root, 1 for the root's: `subtrees`, then `subtrees 2` and on, one per depth.
fn subtree_layer(depth: u64) -> Cow<'static, str> {
    if depth == 1 { Cow::Borrowed("subtrees") } else { Cow::Owned(format!("subtrees {depth}")) }
}

/// No entry: a walk up through a page's parents ends here.
const NO_PAGE: u64 = u64::MAX;

/// A page of the b-tree as the rows cut walks up through its parents, in a
/// store sorted by page number. Its fields have a fixed layout in memory, so
/// the store can go to a spill file.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TreePage {
    pub(crate) number: u32,
    pub(crate) parent: u32,
    /// The parent's entry, or [`NO_PAGE`].
    pub(crate) up: u64,
    /// How many different entries the walk from this one up through its
    /// parents passes, this one among them.
    pub(crate) walk: u64,
    /// Where the live rows on the pages below it start and end.
    pub(crate) start: u64,
    pub(crate) end: u64,
    pub(crate) free: u32,
    pub(crate) freeblocks: u32,
    pub(crate) fragmented: u32,
    /// How many of the header's pages it is above.
    pub(crate) below: u32,
    /// The live rows on the pages below it, and their cells.
    pub(crate) rows: u32,
    pub(crate) cells: u32,
    /// Whether the header lists the page. An entry it does not list is a
    /// parent that a listed page names.
    pub(crate) listed: bool,
    /// Whether the entry is the page of the lowest number on a cycle to
    /// which walks up through the parents come round.
    pub(crate) closes: bool,
}

/// A subtree the rows cut lays out, kept to be sorted by its depth and then
/// by where it starts. Its fields have a fixed layout in memory, so a store
/// of them can go to a spill file.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Subtree {
    pub(crate) depth: u64,
    pub(crate) start: u64,
    pub(crate) end: u64,
    pub(crate) page: u32,
    pub(crate) pages: u32,
    pub(crate) rows: u32,
    pub(crate) cells: u32,
}

/// The last of the entries numbered `number` among `len` entries sorted by
/// number, each read by `number_at`.
fn entry_of(len: usize, number_at: impl Fn(usize) -> u32, number: u32) -> Option<usize> {
    let (mut low, mut high) = (0, len);
    while low < high {
        let middle = low + (high - low) / 2;
        if number_at(middle) <= number {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    (low > 0 && number_at(low - 1) == number).then(|| low - 1)
}

/// The entry at `k` of `tree`, which is written.
fn tree_at(tree: &Stored<TreePage>, k: usize) -> TreePage {
    *tree.get(k).expect("every entry of the page tree is written before it is read")
}

/// The entry of page `number` in `tree`.
fn tree_entry(tree: &Stored<TreePage>, number: u32) -> Option<usize> {
    entry_of(tree.len(), |k| tree_at(tree, k).number, number)
}

/// How many different entries the walk from entry `from` up through its
/// parents passes, `from` among them, and, where the parents lead round in a
/// cycle, the cycle's entry of the lowest page number, the same whichever
/// entry the walk came in at. The cycle is found by Brent's method: the
/// hare runs ahead in stretches that double and the tortoise waits at each
/// stretch's start, so the walk keeps no entry it passed.
fn walk_from(tree: &Stored<TreePage>, from: usize) -> (u64, Option<usize>) {
    let up = |k: usize| -> Option<usize> {
        let up = tree_at(tree, k).up;
        (up != NO_PAGE).then_some(up as usize)
    };
    let to_the_end = || {
        let (mut steps, mut k) = (1u64, from);
        while let Some(next) = up(k) {
            steps += 1;
            k = next;
        }
        steps
    };
    let Some(mut hare) = up(from) else {
        return (1, None);
    };
    let (mut tortoise, mut power, mut length) = (from, 1u64, 1u64);
    while hare != tortoise {
        if power == length {
            tortoise = hare;
            power *= 2;
            length = 0;
        }
        let Some(next) = up(hare) else {
            return (to_the_end(), None);
        };
        hare = next;
        length += 1;
    }
    // A cycle of `length` entries, the first of them `ahead` steps from
    // `from`.
    let (mut tortoise, mut hare) = (from, from);
    for _ in 0..length {
        hare = up(hare).expect("a cycle's entries each have a parent");
    }
    let mut ahead = 0u64;
    while tortoise != hare {
        tortoise = up(tortoise).expect("a cycle's entries each have a parent");
        hare = up(hare).expect("a cycle's entries each have a parent");
        ahead += 1;
    }
    let (mut lowest, mut k) = (tortoise, tortoise);
    for _ in 1..length {
        k = up(k).expect("a cycle's entries each have a parent");
        if tree_at(tree, k).number < tree_at(tree, lowest).number {
            lowest = k;
        }
    }
    (ahead + length, Some(lowest))
}

/// Applies `change` to each entry the walk from entry `from` passes;
/// [`NO_PAGE`] passes none.
fn each_above(tree: &mut Stored<TreePage>, from: u64, mut change: impl FnMut(&mut TreePage)) {
    if from == NO_PAGE {
        return;
    }
    let mut k = from as usize;
    for _ in 0..tree_at(tree, k).walk {
        tree.update(k, |t| change(t));
        let up = tree_at(tree, k).up;
        if up == NO_PAGE {
            break;
        }
        k = up as usize;
    }
}

/// The pages of the b-tree in a store sorted by page number, for the walks
/// up through their parents. A parent a page names that the header does not
/// list has an entry of its own, where a walk ends as it ends at the root.
/// Where entries share a number, a walk reaches the last of them: a listed
/// page after a parent's entry, the last listed of two. Each entry has the
/// length of its walk, which ends before the first entry it passed already,
/// and the lowest-numbered page of each cycle is marked. Each of the header's
/// pages counts once in the `below` of every entry its parent's walk passes.
///
/// # Errors
///
/// `TREX_SPILL` has a value it does not take, or a store could not be made,
/// written or read.
fn page_tree(pages: &Store<Page>, place: &Placement) -> Result<Stored<TreePage>, SpillError> {
    let entry = |number: u32, parent: u32, page: Option<&Page>| TreePage {
        number,
        parent,
        up: NO_PAGE,
        walk: 0,
        start: 0,
        end: 0,
        free: page.map_or(0, |p| p.free),
        freeblocks: page.map_or(0, |p| p.freeblocks),
        fragmented: page.map_or(0, |p| p.fragmented),
        below: 0,
        rows: 0,
        cells: 0,
        listed: page.is_some(),
        closes: false,
    };
    let parents = pages.iter().filter(|p| p.parent != 0).count();
    let entries = pages.iter().map(|p| Ok::<_, SpillError>(entry(p.number, p.parent, Some(p)))).chain(pages.iter().filter(|p| p.parent != 0).map(|p| Ok(entry(p.parent, 0, None))));
    let by_number = sorted(pages.len() + parents, entries, place, |t| (t.number, t.listed))?;
    let mut tree: Stored<TreePage> = Stored::placed(by_number.len(), place)?;
    for t in by_number.iter() {
        let up = if t.parent == 0 { None } else { entry_of(by_number.len(), |k| by_number[k].number, t.parent) };
        tree.push(TreePage { up: up.map_or(NO_PAGE, |k| k as u64), ..*t });
    }
    drop(by_number);
    for k in 0..tree.len() {
        let (walk, closes) = walk_from(&tree, k);
        tree.update(k, |t| t.walk = walk);
        if let Some(c) = closes {
            tree.update(c, |t| t.closes = true);
        }
    }
    for k in 0..tree.len() {
        let t = tree_at(&tree, k);
        if t.listed {
            each_above(&mut tree, t.up, |above| above.below += 1);
        }
    }
    Ok(tree)
}

/// A run of rows read from one page, live or recovered, while the cut reads
/// them.
struct PageRun {
    page: u32,
    live: bool,
    start: usize,
    end: usize,
    rows: u32,
    cells: u32,
}

/// The unit and the fold of `run`, its page's free bytes from `tree`.
fn page_unit(tree: &Stored<TreePage>, run: &PageRun) -> (SuperToken, PageFold) {
    let (free, freeblocks, fragmented) = match tree_entry(tree, run.page).map(|k| tree_at(tree, k)).filter(|t| t.listed) {
        Some(t) => (t.free, t.freeblocks, t.fragmented),
        None => (0, 0, 0),
    };
    let fold = PageFold { page: run.page, rows: run.rows, cells: run.cells, bytes: (run.end - run.start) as u32, free, freeblocks, fragmented, deleted: !run.live };
    (SuperToken { start: run.start, end: run.end, depth: 0, role: Role::Page }, fold)
}

/// The rows cut as a lens: the member's bytes as its record stream.
///
/// # Errors
///
/// Bytes that are not a record stream, as [`Reader::new`] and
/// [`Reader::next_row`] refuse them, or a spill file the system would not
/// make, write or read.
pub fn cut(input: &CutInput) -> Result<Cutting, ReadError> {
    cut_as(input.bytes, input.shapes)
}

/// The cut over a record stream: a rowid token where a row opens with one;
/// one token over an integer, real, blob or `NULL` cell; a head token over
/// a text cell's serial type with the standard cut's tokens over its body;
/// the rows as the partition, each a live row, a deleted row or an orphan;
/// and the layers over them: the cells, the standard cut's own supertokens
/// inside the text cells, the pages, and the subtrees one layer per depth;
/// in an index stream the keys in place of the cells and the text. A row in
/// the stream with no token, which the decoder never writes, makes no unit.
///
/// # Errors
///
/// Bytes that are not a record stream, or a spill file the system would not
/// make, write or read.
pub fn cut_as(bytes: &[u8], shapes: &ShapeSet) -> Result<Cutting, ReadError> {
    cut_with(bytes, shapes, &Placement::Measured)
}

/// [`cut_as`], with `place` deciding where each structure is kept. The rows
/// are read twice: once to count the tokens and the units, then to write
/// them into stores made at those counts. A walk up through a page's parents
/// that comes back to a page it passed ends there, and the cut notes the
/// page that closes the cycle.
///
/// # Errors
///
/// What [`cut_as`] refuses, or `TREX_SPILL` having a value it does not
/// take.
pub(crate) fn cut_with(bytes: &[u8], shapes: &ShapeSet, place: &Placement) -> Result<Cutting, ReadError> {
    let mut reader = Reader::new(bytes)?;
    let body = reader.body_start();
    let header = reader.header().clone();
    let index = header.kind == StreamKind::Index;
    let mut tree = page_tree(&header.pages, place)?;
    let mut scratch = LexScratch::default();
    let (mut tokens, mut words, mut rows, mut ranks, mut cells, mut pages, mut keys) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    let mut on: Option<(u32, bool)> = None;
    while let Some(row) = reader.read_row(false)? {
        let mut held = usize::from(row.rowid_at.is_some());
        for cell in &row.cells_at {
            held += 1;
            if cell.storage == Storage::Text && cell.body < cell.end {
                let (t, u) = word_counts(&bytes[cell.body..cell.end], shapes, place, &mut scratch)?;
                held += t;
                words += u;
            }
        }
        if held == 0 {
            continue;
        }
        tokens += held;
        cells += row.cells_at.len();
        rows += 1;
        ranks += row.row.ranks.len();
        let run = (row.row.page, row.row.origin == Origin::Live);
        if on != Some(run) {
            pages += 1;
            on = Some(run);
        }
        keys += usize::from(index && row.row.new_key);
    }
    reader.at = body;
    let mut written: Stored<Token> = Stored::placed(tokens, place)?;
    let mut text: Stored<SuperToken> = Stored::placed(words, place)?;
    let mut row_units: UnitsWriter<RowRecord> = UnitsWriter::new(rows, place)?;
    // Every row's ranks, one row after another.
    let mut all_ranks: Stored<u32> = Stored::placed(ranks, place)?;
    let mut cell_units: UnitsWriter<CellRecord> = UnitsWriter::new(cells, place)?;
    let mut page_units: UnitsWriter<PageFold> = UnitsWriter::new(pages, place)?;
    let mut key_units: UnitsWriter<KeyFold> = UnitsWriter::new(keys, place)?;
    // The rows read from one page in a run, live rows and recovered rows
    // separately, and the entries of one key, each open until a row leaves it.
    let mut run: Option<PageRun> = None;
    let mut key: Option<(usize, usize, u32)> = None;
    let mut placed = 0u32;
    while let Some(row) = reader.read_row(false)? {
        let first = written.len();
        if let Some((s, e)) = row.rowid_at {
            written.push(Token::new(TokenKind::Rowid, s, e));
        }
        for (k, cell) in row.cells_at.iter().enumerate() {
            if cell.storage == Storage::Text {
                written.push(Token::new(TokenKind::Cell(Storage::Text), cell.start, cell.body));
                if cell.body < cell.end {
                    let at = cell.body;
                    words_written(&mut written, &mut text, &bytes[cell.body..cell.end], shapes, place, &mut scratch, |s, e| (s + at, e + at))?;
                }
            } else {
                written.push(Token::new(TokenKind::Cell(cell.storage), cell.start, cell.end));
            }
            cell_units.push(
                SuperToken { start: cell.start, end: cell.end, depth: 0, role: Role::Cell },
                CellRecord::of(CellFold {
                    column: k as u32,
                    storage: cell.storage,
                    len: (cell.end - cell.body) as u32,
                    bytes: (cell.end - cell.start) as u32,
                    rowid: row.row.rowid,
                    row: placed,
                }),
            );
        }
        if written.len() == first {
            continue;
        }
        let start = written.get(first).expect("the row's first token is written").start();
        let end = written.get(written.len() - 1).expect("the row's last token is written").end();
        let role = match row.row.origin {
            Origin::Live => Role::Row,
            Origin::Deleted => Role::Deleted,
            Origin::Orphan => Role::Orphan,
        };
        row_units.push(
            SuperToken { start, end, depth: 0, role },
            RowRecord {
                rowid: row.row.rowid.unwrap_or(0),
                ranks_at: all_ranks.len() as u64,
                ranks: row.row.ranks.len() as u32,
                cells: row.cells_at.len() as u32,
                bytes: (row.end - row.start) as u32,
                page: row.row.page,
                row: placed,
                origin: row.row.origin,
                has_rowid: row.row.rowid.is_some(),
            },
        );
        for &rank in &row.row.ranks {
            all_ranks.push(rank);
        }
        let (page, live, cells_on) = (row.row.page, row.row.origin == Origin::Live, row.cells_at.len() as u32);
        let same = run.as_ref().is_some_and(|r| r.page == page && r.live == live);
        if same {
            let open = run.as_mut().expect("the run is open");
            open.rows += 1;
            open.cells += cells_on;
            open.end = end;
        } else {
            if let Some(closed) = run.take() {
                let (unit, fold) = page_unit(&tree, &closed);
                page_units.push(unit, fold);
            }
            run = Some(PageRun { page, live, start, end, rows: 1, cells: cells_on });
        }
        if index {
            if row.row.new_key {
                if let Some((s, e, entries)) = key.take() {
                    key_units.push(SuperToken { start: s, end: e, depth: 0, role: Role::Key }, KeyFold { entries, bytes: (e - s) as u32 });
                }
                key = Some((start, end, 0));
            }
            if let Some((_, open_end, entries)) = &mut key {
                *open_end = end;
                *entries += 1;
            }
        }
        // Each interior page above a live row's page spans the row.
        if live && let Some(k) = tree_entry(&tree, page) {
            let (from, start, end) = (tree_at(&tree, k).up, start as u64, end as u64);
            each_above(&mut tree, from, |t| {
                if t.rows == 0 {
                    (t.start, t.end) = (start, end);
                } else {
                    (t.start, t.end) = (t.start.min(start), t.end.max(end));
                }
                t.rows += 1;
                t.cells += cells_on;
            });
        }
        placed += 1;
    }
    if let Some(closed) = run.take() {
        let (unit, fold) = page_unit(&tree, &closed);
        page_units.push(unit, fold);
    }
    if let Some((s, e, entries)) = key.take() {
        key_units.push(SuperToken { start: s, end: e, depth: 0, role: Role::Key }, KeyFold { entries, bytes: (e - s) as u32 });
    }
    // The subtrees: each interior page spans the live rows of the leaves
    // below it, one layer per depth since the levels nest, each layer in the
    // order of the bytes.
    let mut notes = Vec::new();
    let mut spanning = 0usize;
    for k in 0..tree.len() {
        let t = tree_at(&tree, k);
        spanning += usize::from(t.rows > 0);
        if t.closes {
            notes.push(format!("page {}'s parents lead back to it, a cycle in the page tree, so each walk up through the parents ends where it comes round", t.number));
        }
    }
    let subtrees = (0..tree.len()).map(|k| tree_at(&tree, k)).filter(|t| t.rows > 0).map(|t| {
        let depth = if t.up == NO_PAGE { 1 } else { 1 + tree_at(&tree, t.up as usize).walk };
        Ok::<_, SpillError>(Subtree { depth, start: t.start, end: t.end, page: t.number, pages: t.below, rows: t.rows, cells: t.cells })
    });
    let subtrees = sorted(spanning, subtrees, place, |s| (s.depth, s.start))?;
    let (units, folds) = page_units.finish()?;
    let pages = Layer::new("pages", units, Folds::pages(folds));
    let mut layers = if index {
        let (units, folds) = key_units.finish()?;
        vec![Layer::new("keys", units, Folds::keys(folds)), pages]
    } else {
        let (units, folds) = cell_units.finish()?;
        vec![Layer::new("cells", units, Folds::cells(folds)), Layer::new("text", text.finish()?, supertoken::Folds::None), pages]
    };
    let mut k = 0;
    while k < subtrees.len() {
        let depth = subtrees[k].depth;
        let level = subtrees[k..].partition_point(|s| s.depth == depth);
        let mut units: UnitsWriter<TreeFold> = UnitsWriter::new(level, place)?;
        for s in &subtrees[k..k + level] {
            let fold = TreeFold { page: s.page, depth: depth as u32, pages: s.pages, rows: s.rows, cells: s.cells, bytes: (s.end - s.start) as u32 };
            units.push(SuperToken { start: s.start as usize, end: s.end as usize, depth: 0, role: Role::Subtree }, fold);
        }
        let (units, folds) = units.finish()?;
        layers.push(Layer::new(subtree_layer(depth), units, Folds::subtrees(folds)));
        k += level;
    }
    let (supertokens, records) = row_units.finish()?;
    Ok(Cutting {
        tokens: crate::repeats::Grammar::flat(written.finish()?),
        supertokens,
        folds: Folds::rows(records, all_ranks.finish()?),
        layers,
        layout: Some(Layout::Rows(RowsLayout::of(&header))),
        axes: None,
        notes,
    })
}

/// What a listing says about a token's place in a database member: the row it
/// is in, by rowid where the row has one and by its number from 1 otherwise,
/// and the column of the cell it is in, by its index among the header's
/// columns, with the cell's storage class, where it is in one. The row and
/// the column are written out when read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub row: Option<i64>,
    pub column: Option<u32>,
    pub storage: Option<Storage>,
}

impl Place {
    /// The row written out: its rowid, or its number from 1.
    #[must_use]
    pub fn row_text(&self) -> Option<String> {
        self.row.map(|row| row.to_string())
    }

    /// The name `header` gives the column.
    #[must_use]
    pub fn column_name<'a>(&self, header: &'a Header) -> Option<&'a str> {
        self.column.and_then(|column| header.columns.get(column as usize)).map(|column| column.name.as_str())
    }
}

/// A token's place as a store keeps it: the row it is in, and the column and
/// the storage class of its cell, each with whether the token has one. Its
/// fields have a fixed layout in memory, so a store of them can go to a
/// spill file.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PlaceRecord {
    pub(crate) row: i64,
    pub(crate) column: u32,
    pub(crate) storage: Storage,
    pub(crate) has_row: bool,
    pub(crate) has_column: bool,
    pub(crate) has_storage: bool,
}

/// The place of each token of a database member's reading, kept in a store
/// of one entry per token, in memory or in a spill file.
#[derive(Clone, Debug)]
pub struct Places {
    records: Store<PlaceRecord>,
}

impl Places {
    /// How many tokens the places are for.
    #[must_use]
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Whether the places are for no token.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// The place of the token at `index`; one in no row and no cell has
    /// none of the three.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<Place> {
        let r = self.records.get(index)?;
        Some(Place { row: r.has_row.then_some(r.row), column: r.has_column.then_some(r.column), storage: r.has_storage.then_some(r.storage) })
    }
}

/// The place of each of `tokens` among the units a rows cut made over
/// `bytes`: the rows as `supertokens` with their `folds`, and the layers
/// over them. `header` names the columns. Tokens and units are both in
/// stream order, so one walk with a cursor into the rows and one into each
/// layer finds the row and the cell around every token.
///
/// # Errors
///
/// `TREX_SPILL` having a value it does not take, as
/// [`ReadError::Invalid`]; a store the system would not make or write, as
/// [`ReadError::Refused`].
pub fn places(tokens: &[Token], supertokens: &Store<SuperToken>, folds: &supertoken::Folds, layers: &[Layer], bytes: &Bytes, header: &Header) -> Result<Places, ReadError> {
    places_with(tokens, supertokens, folds, layers, bytes, header, &Placement::Measured)
}

/// [`places`], with `place` deciding where the store is kept.
///
/// # Errors
///
/// What [`places`] reports.
pub(crate) fn places_with(
    tokens: &[Token],
    supertokens: &Store<SuperToken>,
    folds: &supertoken::Folds,
    layers: &[Layer],
    bytes: &Bytes,
    header: &Header,
    place: &Placement,
) -> Result<Places, ReadError> {
    let mut out: Stored<PlaceRecord> = Stored::placed(tokens.len(), place)?;
    let mut row_at = 0usize;
    let mut layer_at = vec![0usize; layers.len()];
    for t in tokens {
        let mut record = PlaceRecord { row: 0, column: 0, storage: Storage::Null, has_row: false, has_column: false, has_storage: false };
        let mut take = |fold: Option<UnitFold<'_>>| match fold {
            Some(UnitFold::Rows(Fold::Row(row))) => {
                record.row = match row.rowid {
                    Some(rowid) => rowid,
                    None => i64::from(row.row) + 1,
                };
                record.has_row = true;
            }
            Some(UnitFold::Rows(Fold::Cell(cell))) => {
                record.column = cell.column;
                record.has_column = (cell.column as usize) < header.columns.len();
                record.storage = cell.storage;
                record.has_storage = true;
            }
            _ => {}
        };
        if let Some(k) = containing(supertokens, &mut row_at, t) {
            take(folds.get(k, bytes));
        }
        for (layer, at) in layers.iter().zip(layer_at.iter_mut()) {
            if let Some(k) = containing(&layer.units, at, t) {
                take(layer.folds.get(k, bytes));
            }
        }
        out.push(record);
    }
    Ok(Places { records: out.finish()? })
}

/// The unit of `units` containing `t`, the cursor `at` walking both in
/// stream order: the units that end before `t` are passed over, and the next
/// one contains it where its span contains `t`'s.
fn containing(units: &[SuperToken], at: &mut usize, t: &Token) -> Option<usize> {
    while *at < units.len() && units[*at].end <= t.start() {
        *at += 1;
    }
    (*at < units.len() && t.start() >= units[*at].start && t.end() <= units[*at].end).then_some(*at)
}

/// What a listing shows of a unit's fold, as name and value pairs: a cell's
/// column, storage class and value, a row's rowid, cells, bytes, page,
/// origin and ranks, a page's, a subtree's or a key's counts.
#[must_use]
pub fn fold_pairs(fold: &Fold<'_>, header: &Header, bytes: &[u8], start: usize) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut push = |name: &str, value: String| out.push((name.to_string(), value));
    match fold {
        Fold::Cell(c) => {
            if let Some(column) = header.columns.get(c.column as usize) {
                push("column", column.name.clone());
            }
            push("type", c.storage.name().to_string());
            if let Some((value, _)) = cell_at(bytes, start) {
                push("value", shown(&value));
            }
        }
        Fold::Row(r) => {
            if let Some(rowid) = r.rowid {
                push("rowid", rowid.to_string());
            }
            push("cells", r.cells.to_string());
            push("bytes", r.bytes.to_string());
            push("page", r.page.to_string());
            push(
                "origin",
                match r.origin {
                    Origin::Live => "live",
                    Origin::Deleted => "deleted",
                    Origin::Orphan => "orphan",
                }
                .to_string(),
            );
            for (name, rank) in header.indexes.iter().zip(r.ranks) {
                if *rank > 0 {
                    push(&format!("rank.{name}"), rank.to_string());
                }
            }
        }
        Fold::Page(p) => {
            push("page", p.page.to_string());
            push("rows", p.rows.to_string());
            push("cells", p.cells.to_string());
            push("bytes", p.bytes.to_string());
            push("free", p.free.to_string());
            push("freeblocks", p.freeblocks.to_string());
            push("fragmented", p.fragmented.to_string());
            if p.deleted {
                push("deleted", "1".to_string());
            }
        }
        Fold::Subtree(t) => {
            push("page", t.page.to_string());
            push("depth", t.depth.to_string());
            push("pages", t.pages.to_string());
            push("rows", t.rows.to_string());
            push("cells", t.cells.to_string());
            push("bytes", t.bytes.to_string());
        }
        Fold::Key(k) => {
            push("entries", k.entries.to_string());
            push("bytes", k.bytes.to_string());
        }
    }
    out
}

/// Where a cell token is in its stream: the stream's bytes and the token's
/// first byte, from which the cell, a text cell's body among them, is read.
#[derive(Clone, Copy, Debug)]
pub struct CellPlace<'a> {
    pub bytes: &'a [u8],
    pub at: usize,
}

/// The listing text of a cell's value: `null`, a number, text in quotes as
/// JSON writes it, or a blob's length and its first bytes in hex.
#[must_use]
pub fn shown(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Int(i) => i.to_string(),
        Value::Real(r) => r.to_string(),
        Value::Text(s) => format!("\"{}\"", crate::report::json_escape(s)),
        Value::Blob(b) => {
            let head: String = b.iter().take(8).map(|x| format!("{x:02x}")).collect();
            if b.len() > 8 { format!("{} bytes {head}..", b.len()) } else { format!("{} bytes {head}", b.len()) }
        }
    }
}

/// The rows of a stream as texts for a search. A row is one line, with a tab
/// between two cells.
pub(crate) struct RowTexts {
    /// Whether the stream is of an index, whose entries are rows of its table: the
    /// number of the row, or the cells of its key.
    pub(crate) of_index: bool,
    /// Each text with the ending that it adds to the stream's own name. The one with
    /// no ending has the rows of the table, `/deleted` those that were deleted from
    /// it, and `/orphans` those of which only an index still has an entry; the last
    /// two are there where they have a row. The rows recovered from free space that
    /// fit no table are one text.
    pub(crate) texts: Vec<(&'static str, Vec<u8>)>,
}

/// The rows of the stream `bytes` as texts for a search.
///
/// # Errors
///
/// What [`Reader::new`] and [`Reader::next_row`] refuse.
pub(crate) fn texts(bytes: &[u8]) -> Result<RowTexts, ReadError> {
    let mut reader = Reader::new(bytes)?;
    let kind = reader.header().kind;
    let (mut own, mut deleted, mut orphans) = (Vec::new(), Vec::new(), Vec::new());
    while let Some(RowAt { row, .. }) = reader.next_row()? {
        let text = match row.origin {
            Origin::Deleted if kind == StreamKind::Table => &mut deleted,
            Origin::Orphan => &mut orphans,
            Origin::Live | Origin::Deleted => &mut own,
        };
        if let (Some(number), []) = (row.rowid, row.cells.as_slice()) {
            push_cell_text(text, &Value::Int(number));
        }
        for (k, cell) in row.cells.iter().enumerate() {
            if k > 0 {
                text.push(b'\t');
            }
            push_cell_text(text, cell);
        }
        text.push(b'\n');
    }
    let others = [("/deleted", deleted), ("/orphans", orphans)].into_iter().filter(|(_ending, text)| !text.is_empty());
    Ok(RowTexts { of_index: kind == StreamKind::Index, texts: std::iter::once(("", own)).chain(others).collect() })
}

/// Appends a cell as a search reads it: nothing for `NULL`, a number, and a text
/// with each tab, line end and NUL in it written as `\t`, `\n`, `\r` and `\0`. A
/// blob that is text is read as one, and any other as [`shown`] writes it.
fn push_cell_text(out: &mut Vec<u8>, value: &Value) {
    let escaped = |out: &mut Vec<u8>, text: &[u8]| {
        for &b in text {
            match b {
                b'\t' => out.extend_from_slice(b"\\t"),
                b'\n' => out.extend_from_slice(b"\\n"),
                b'\r' => out.extend_from_slice(b"\\r"),
                0 => out.extend_from_slice(b"\\0"),
                _ => out.push(b),
            }
        }
    };
    match value {
        Value::Null => {}
        Value::Int(i) => out.extend_from_slice(i.to_string().as_bytes()),
        Value::Real(r) => out.extend_from_slice(format!("{r:?}").as_bytes()),
        Value::Text(text) => escaped(out, text.as_bytes()),
        Value::Blob(blob) if is_text(blob) => escaped(out, blob),
        Value::Blob(_) => out.extend_from_slice(shown(value).as_bytes()),
    }
}

/// Whether `blob` is text: UTF-8 with no control character but tabs and line ends.
fn is_text(blob: &[u8]) -> bool {
    let is_binary = |c: char| c.is_control() && !matches!(c, '\t' | '\n' | '\r');
    blob.utf8_chunks().all(|part| part.invalid().is_empty() && !part.valid().chars().any(is_binary))
}

/// The cell whose serial type is at `at` in a stream: its value and where
/// its body ends; none where no cell reads there.
#[must_use]
pub fn cell_at(bytes: &[u8], at: usize) -> Option<(Value, usize)> {
    let (serial, n) = read_varint(bytes, at)?;
    let len = serial_len(serial)?;
    let body = bytes.get(at + n..at + n + len)?;
    Some((cell_value(serial, body), at + n + len))
}

/// The rowid whose varint is at `at`.
#[must_use]
pub fn rowid_at(bytes: &[u8], at: usize) -> Option<i64> {
    read_varint(bytes, at).map(|(v, _)| v as i64)
}

#[cfg(test)]
mod tests {
    use super::{Column, Fold, Header, Origin, Page, Place, Reader, Storage, StreamKind, Value, Writer, cut_as, cut_with, parse, places, places_with, read_varint, shown, write_varint};
    use crate::ast::UnitField;
    use crate::lens::{Cutting, Layout};
    use crate::spill::{Forced, Placement, ReadError, Refused};
    use crate::supertoken::{Layer, Role, UnitFold};
    use crate::token::TokenKind;

    #[test]
    fn varints_round_trip_at_every_width() {
        for v in [0u64, 1, 127, 128, 16_383, 16_384, 1 << 35, (1 << 56) - 1, 1 << 56, u64::MAX, (-5i64) as u64] {
            let mut out = Vec::new();
            write_varint(&mut out, v);
            assert!(out.len() <= 9, "{v}");
            assert_eq!(read_varint(&out, 0), Some((v, out.len())), "{v}");
        }
        assert_eq!(read_varint(&[0x80], 0), None, "a varint cut short reads as none");
    }

    #[test]
    fn the_rows_of_a_stream_are_lines_of_text_the_deleted_ones_in_a_text_of_their_own() {
        let stream = |kind: StreamKind, rows: &[(Origin, Vec<Value>)]| {
            let header = Header { kind, table: "t".to_string(), rowids: true, columns: Vec::new(), indexes: Vec::new(), pages: Vec::new().into(), rows: 0 };
            let mut writer = Writer::new(&header);
            for (origin, cells) in rows {
                writer.row(*origin, true, 2, &[], Some(1), cells);
            }
            let read = super::texts(&writer.finish()).expect("a stream");
            assert_eq!(read.of_index, kind == StreamKind::Index);
            read.texts.into_iter().map(|(ending, text)| (ending, String::from_utf8(text).expect("text"))).collect::<Vec<_>>()
        };
        let text = |s: &str| Value::Text(s.to_string());
        let rows = [
            (Origin::Live, vec![Value::Int(-1), text("Berg"), text("a\tb\nc\r\0\\n"), Value::Null, Value::Real(1.0)]),
            (Origin::Deleted, vec![text("gone")]),
            (Origin::Live, vec![Value::Real(1e300), Value::Blob(b"note".to_vec()), Value::Blob(vec![0, 1, 2]), text("")]),
            (Origin::Orphan, vec![Value::Null, text("key")]),
        ];
        let own = "-1\tBerg\ta\\tb\\nc\\r\\0\\n\t\t1.0\n1e300\tnote\t3 bytes 000102\t\n".to_string();
        assert_eq!(stream(StreamKind::Table, &rows), [("", own), ("/deleted", "gone\n".to_string()), ("/orphans", "\tkey\n".to_string())]);
        assert_eq!(stream(StreamKind::Table, &[]), [("", String::new())]);
        assert_eq!(stream(StreamKind::Index, &[(Origin::Live, Vec::new())]), [("", "1\n".to_string())], "the number of the row");
        assert_eq!(stream(StreamKind::Free, &rows[1..2]), [("", "gone\n".to_string())]);
    }

    #[test]
    fn a_stream_reads_back_its_header_and_rows_with_their_places() {
        let header = Header {
            kind: StreamKind::Table,
            table: "users".to_string(),
            rowids: true,
            columns: vec![
                Column { name: "id".to_string(), declared: "INTEGER".to_string(), pk: 1 },
                Column { name: "name".to_string(), declared: "TEXT".to_string(), pk: 0 },
                Column { name: "score".to_string(), declared: String::new(), pk: 0 },
            ],
            indexes: vec!["idx_name".to_string()],
            pages: vec![Page { number: 2, parent: 0, interior: false, free: 3000, freeblocks: 0, fragmented: 0, cells: 2 }].into(),
            rows: 0,
        };
        let mut writer = Writer::new(&header);
        writer.row(Origin::Live, true, 2, &[2], Some(1), &[Value::Int(1), Value::Text("alice".to_string()), Value::Real(1.5)]);
        writer.row(Origin::Live, true, 2, &[1], Some(-7), &[Value::Int(-7), Value::Text(String::new()), Value::Null]);
        writer.row(Origin::Deleted, true, 9, &[0], Some(300), &[Value::Int(300), Value::Blob(vec![1, 2, 3]), Value::Int(0)]);
        let bytes = writer.finish();
        let (read, rows) = parse(&bytes).expect("the stream reads back");
        assert_eq!(read, Header { rows: 3, ..header });
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].row.rowid, Some(1));
        assert_eq!(rows[0].row.cells, [Value::Int(1), Value::Text("alice".to_string()), Value::Real(1.5)]);
        assert_eq!(rows[0].row.ranks, [2]);
        assert_eq!(rows[1].row.rowid, Some(-7), "a negative rowid is a nine-byte varint");
        assert_eq!(rows[1].row.cells, [Value::Int(-7), Value::Text(String::new()), Value::Null]);
        assert_eq!(rows[2].row.origin, Origin::Deleted);
        assert_eq!(rows[2].row.cells, [Value::Int(300), Value::Blob(vec![1, 2, 3]), Value::Int(0)]);
        // Each cell's place: the text cell's body is the five bytes of
        // "alice" right after its one-byte serial type.
        let name = rows[0].cells_at[1];
        assert_eq!(name.body - name.start, 1);
        assert_eq!(&bytes[name.body..name.end], b"alice");
        // An empty text cell and a NULL are their serial byte alone.
        assert_eq!(rows[1].cells_at[1].end - rows[1].cells_at[1].start, 1);
        assert_eq!(rows[1].cells_at[2].end - rows[1].cells_at[2].start, 1);
        // The rows tile the bytes after the header.
        assert_eq!(rows[0].start, Reader::new(&bytes).expect("reads").body_start());
        assert_eq!(rows[0].end, rows[1].start);
        assert_eq!(rows[2].end, bytes.len());
    }

    fn users() -> Vec<u8> {
        let header = Header {
            kind: StreamKind::Table,
            table: "users".to_string(),
            rowids: true,
            columns: vec![
                Column { name: "id".to_string(), declared: "INTEGER".to_string(), pk: 1 },
                Column { name: "name".to_string(), declared: "TEXT".to_string(), pk: 0 },
                Column { name: "score".to_string(), declared: String::new(), pk: 0 },
            ],
            indexes: vec!["idx_name".to_string()],
            pages: vec![
                Page { number: 2, parent: 0, interior: true, free: 4000, freeblocks: 0, fragmented: 0, cells: 1 },
                Page { number: 3, parent: 2, interior: false, free: 3000, freeblocks: 1, fragmented: 2, cells: 2 },
                Page { number: 4, parent: 2, interior: false, free: 3500, freeblocks: 0, fragmented: 0, cells: 1 },
            ]
            .into(),
            rows: 0,
        };
        let mut writer = Writer::new(&header);
        writer.row(Origin::Live, true, 3, &[2], Some(1), &[Value::Int(1), Value::Text("alice smith".to_string()), Value::Real(1.5)]);
        writer.row(Origin::Live, true, 3, &[1], Some(2), &[Value::Int(2), Value::Text(String::new()), Value::Null]);
        writer.row(Origin::Live, true, 4, &[3], Some(3), &[Value::Int(3), Value::Text("f(x)".to_string()), Value::Int(0)]);
        writer.row(Origin::Deleted, true, 9, &[0], Some(0), &[Value::Int(0), Value::Text("old".to_string()), Value::Blob(vec![1, 2, 3])]);
        writer.finish()
    }

    #[test]
    fn a_place_keeps_its_row_and_column_as_numbers_and_writes_them_when_read() {
        let bytes = users();
        let cutting = cut_as(&bytes, &crate::custom::ShapeSet::new()).expect("cuts");
        let (header, _) = parse(&bytes).expect("the stream reads back");
        let placed = places(cutting.flat_tokens(), &cutting.supertokens, &cutting.folds, &cutting.layers, &bytes.as_slice().into(), &header).expect("places");
        assert_eq!(placed.len(), cutting.flat_tokens().len());
        let first = |kind: &str| cutting.flat_tokens().iter().position(|t| t.kind.name() == kind).expect(kind);
        let shown = |i: usize| {
            let place = placed.get(i).expect("every token has a place");
            (place.row_text(), place.column_name(&header), place.storage)
        };
        // The places in the spill folder are those in memory.
        let folder = std::env::temp_dir().join(format!("trex-rows-places-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        let spilled = places_with(cutting.flat_tokens(), &cutting.supertokens, &cutting.folds, &cutting.layers, &bytes.as_slice().into(), &header, &Placement::Spill(folder.clone()))
            .expect("places spilled");
        assert!(spilled.records.is_spilled(), "the places are spilled");
        assert!((0..placed.len()).all(|i| spilled.get(i) == placed.get(i)));
        drop(spilled);
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
        // A rowid is in its row and in no cell.
        assert_eq!(shown(first("rowid")), (Some("1".to_string()), None, None));
        assert_eq!(shown(first("real")), (Some("1".to_string()), Some("score"), Some(Storage::Real)));
        // A word inside a text cell is in the cell's column.
        assert_eq!(shown(first("word")), (Some("1".to_string()), Some("name"), Some(Storage::Text)));
        // The recovered row keeps its rowid, 0.
        assert_eq!(shown(first("blob")), (Some("0".to_string()), Some("score"), Some(Storage::Blob)));
        // A row with no rowid is numbered from 1, and a column the header
        // does not name has no name.
        let numbered = Place { row: Some(3), column: Some(7), storage: None };
        assert_eq!((numbered.row_text(), numbered.column_name(&header)), (Some("3".to_string()), None));
    }

    #[test]
    fn the_cut_makes_tokens_and_units_at_every_scale() {
        let bytes = users();
        let cutting = cut_as(&bytes, &crate::custom::ShapeSet::new()).expect("cuts");
        let kinds: Vec<&str> = cutting.flat_tokens().iter().filter(|t| t.kind != TokenKind::Whitespace).map(|t| t.kind.name()).collect();
        assert_eq!(
            kinds,
            [
                "rowid", "integer", "text", "word", "word", "real", "rowid", "integer", "text", "null", "rowid", "integer", "text", "word", "open", "word", "close", "integer",
                "rowid", "integer", "text", "word", "blob"
            ]
        );
        // The rows are the partition, each live row a row and the recovered
        // one deleted, and every token is in a row.
        let roles: Vec<Role> = cutting.supertokens.iter().map(|u| u.role).collect();
        assert_eq!(roles, [Role::Row, Role::Row, Role::Row, Role::Deleted]);
        let ctx = crate::supertoken::SuperContext::from_units(cutting.supertokens.clone(), cutting.flat_tokens())
            .with_folds(cutting.folds.clone(), bytes.as_slice().into())
            .with_layers(cutting.layers.clone(), cutting.flat_tokens());
        assert!((0..cutting.flat_tokens().len()).all(|i| ctx.unit_of(i).is_some()));
        let names: Vec<&str> = cutting.layers.iter().map(|l| l.name.as_ref()).collect();
        assert_eq!(names, ["cells", "text", "pages", "subtrees"]);
        assert_eq!(cutting.layers[0].units.len(), 12, "three cells a row");
        assert!(cutting.layers[1].units.iter().any(|u| u.role == Role::Plain), "the text inside a cell has its groupings");
        assert!(cutting.layers[1].units.iter().any(|u| u.role == Role::Call), "f(x) is a call");
        let pages: Vec<(Role, usize)> = cutting.layers[2].units.iter().map(|u| (u.role, u.end - u.start)).collect();
        assert_eq!(pages.len(), 3, "two live pages and the recovered rows' page");
        assert!(pages.iter().all(|(r, _)| *r == Role::Page));
        let Some(UnitFold::Rows(Fold::Page(first))) = cutting.layers[2].folds.get(0, &bytes) else { panic!("a page fold") };
        assert_eq!((first.page, first.rows, first.cells, first.free, first.freeblocks, first.deleted), (3, 2, 6, 3000, 1, false));
        let Some(UnitFold::Rows(Fold::Page(last))) = cutting.layers[2].folds.get(2, &bytes) else { panic!("a page fold") };
        assert!(last.deleted && last.page == 9);
        let Some(UnitFold::Rows(Fold::Subtree(root))) = cutting.layers[3].folds.get(0, &bytes) else { panic!("a subtree fold") };
        assert_eq!((root.page, root.depth, root.pages, root.rows, root.cells), (2, 1, 2, 3, 9));
        // The folds answer a body's fields; a rank by its index's name.
        let indexes = vec!["idx_name".to_string()];
        let Some(UnitFold::Rows(row)) = cutting.folds.get(0, &bytes) else { panic!("a row fold") };
        assert_eq!(row.field(&UnitField::Cells, &indexes), Some(3.0));
        assert_eq!(row.field(&UnitField::Rowid, &indexes), Some(1.0));
        assert_eq!(row.field(&UnitField::Named("idx_name".to_string()), &indexes), Some(2.0));
        assert_eq!(row.field(&UnitField::Named("other".to_string()), &indexes), None);
        // Each row's ranks are its own span of the ranks every row keeps.
        let ranks: Vec<Vec<u32>> = cutting.folds.iter(&bytes).map(|f| if let UnitFold::Rows(Fold::Row(r)) = f { r.ranks.to_vec() } else { panic!("a row fold") }).collect();
        assert_eq!(ranks, [[2], [1], [3], [0]]);
        let Some(UnitFold::Rows(cell)) = cutting.layers[0].folds.get(1, &bytes) else { panic!("a cell fold") };
        assert_eq!(cell.field(&UnitField::Len, &indexes), Some(11.0), "the text body's bytes");
        assert_eq!(cell.field(&UnitField::Rowid, &indexes), Some(1.0));
        assert_eq!(cutting.layout.and_then(Layout::rows).map(|l| (l.rowids, l.columns, l.indexes)), Some((true, 3, 1)));
    }

    /// The spans a pattern matches over the users stream read through the
    /// rows lens, as `(start, end)` pairs.
    fn spans(pattern: &str) -> Vec<(usize, usize)> {
        let bytes = users();
        let reading = crate::lens::read(&bytes, &crate::lens::parse("rows").expect("a lens")).expect("reads");
        let parsed = crate::parse(pattern).expect(pattern);
        crate::engine::scan_reading(&parsed, &reading).expect(pattern).into_iter().map(|s| (s.start as usize, s.end as usize)).collect()
    }

    #[test]
    fn patterns_read_cells_rows_and_units_over_a_rows_reading() {
        let bytes = users();
        let cutting = cut_as(&bytes, &crate::custom::ShapeSet::new()).expect("cuts");
        let rows: Vec<(usize, usize)> = cutting.supertokens.iter().map(|u| (u.start, u.end)).collect();
        let cells: Vec<(usize, usize)> = cutting.layers[0].units.iter().map(|u| (u.start, u.end)).collect();
        // A unit atom takes the whole unit: the row by its rowid, the cell
        // by its column and text, with a glob or whole.
        assert_eq!(spans("\\{row}{rowid=2}"), [rows[1]]);
        assert_eq!(spans("\\{cell}{column=name,text:alice*}"), [cells[1]]);
        assert_eq!(spans("\\{cell}{column=name,text=f(x)}"), [cells[7]]);
        assert_eq!(spans("\\{cell}{type=real}"), [cells[2]]);
        assert_eq!(spans("\\{cell}{column=score,value>1}"), [cells[2]]);
        assert_eq!(spans("\\{deleted}"), [rows[3]]);
        assert_eq!(spans("\\{row}{origin=live,cells=3}").len(), 3);
        // The tokens inside: a text cell's head carries the whole value, the
        // words follow it, a number cell is its number.
        assert_eq!(spans("\\{text}{=alice smith}").len(), 1);
        assert_eq!(spans("\\{text}{:*smith}").len(), 1);
        assert_eq!(spans("\\{integer}{>1}").len(), 2, "2 and 3; 0 and 1 are not over one");
        assert_eq!(spans("\\{rowid}{=3}").len(), 1);
        assert_eq!(spans("\"alice\" \\{word}").len(), 1);
        assert_eq!(spans("\\{null}").len(), 1);
        assert_eq!(spans("\\{blob}{len=3}").len(), 1);
        // A row's rank in an index by the index's name, on the anchor and on
        // the atom; the page's and the subtree's folds.
        assert_eq!(spans("@super:row{idx_name=1} \\{rowid}").len(), 1);
        assert_eq!(spans("\\{row}{rank.idx_name<=2}").len(), 2);
        assert_eq!(spans("\\{page}{rows=2,free=3000}").len(), 1);
        assert_eq!(spans("\\{page}{deleted=1}").len(), 1);
        assert_eq!(spans("\\{subtree}{depth=1,pages=2}").len(), 1);
        assert_eq!(spans("@super:cell{len>5} \\{word}").len(), 2, "both words of the one text cell longer than five bytes");
        // Two cells in a row, as two steps.
        assert_eq!(spans("\\{rowid} \\{cell}{column=id} \\{cell}{column=name,text=f(x)}"), [(rows[2].0, cells[7].1)]);
        // Over text, a cell atom is refused, naming the file it is for.
        let text = crate::lens::read(b"alice smith", &crate::lens::parse("standard").expect("a lens")).expect("reads");
        let refused = crate::engine::scan_reading(&crate::parse("\\{cell}").expect("parses"), &text).expect_err("no layout");
        assert_eq!(refused, "the pattern is for a database, and the input was read as text; to read such a file, use the lens rows");
        // A rank clause on a role that has none, and a unit atom on the
        // patch, are refused at parse.
        assert!(crate::parse("\\{page}{rank.x>1}").expect_err("no rank on a page").msg.contains("no field `rank`"));
        assert!(crate::parse("\\{patch}").is_err());
    }

    #[test]
    fn an_index_stream_cuts_into_references_with_their_keys() {
        let header = Header { kind: StreamKind::Index, table: "idx_name".to_string(), rowids: true, columns: Vec::new(), indexes: Vec::new(), pages: Vec::new().into(), rows: 0 };
        let mut writer = Writer::new(&header);
        writer.row(Origin::Live, true, 5, &[], Some(2), &[]);
        writer.row(Origin::Live, false, 5, &[], Some(7), &[]);
        writer.row(Origin::Live, true, 5, &[], Some(1), &[]);
        let bytes = writer.finish();
        let cutting = cut_as(&bytes, &crate::custom::ShapeSet::new()).expect("cuts");
        assert!(cutting.flat_tokens().iter().all(|t| t.kind == TokenKind::Rowid));
        assert_eq!(cutting.tokens.len(), 3);
        let names: Vec<&str> = cutting.layers.iter().map(|l| l.name.as_ref()).collect();
        assert_eq!(names, ["keys", "pages"]);
        let keys: Vec<u32> = cutting.layers[0].folds.iter(&bytes).map(|f| match f {
            UnitFold::Rows(Fold::Key(k)) => k.entries,
            other => panic!("{other:?}"),
        }).collect();
        assert_eq!(keys, [2, 1], "two entries share the first key");
        assert_eq!(shown(&Value::Text("a\"b".to_string())), "\"a\\\"b\"");
        assert_eq!(shown(&Value::Blob(vec![0xAB; 10])), "10 bytes abababababababab..");
        assert_eq!(shown(&Value::Real(1.5)), "1.5");
    }

    /// A page tree of ten levels lays out a subtree layer for each of the
    /// nine above its leaf. Parents that lead round in a cycle end each walk
    /// where it comes round, with one note naming the cycle's lowest page.
    /// The cut made in the spill folder is the cut made in memory.
    #[test]
    fn subtrees_lay_out_at_every_depth_and_a_cycle_ends_the_walks() {
        let columns = vec![Column { name: "n".to_string(), declared: String::new(), pk: 0 }, Column { name: "body".to_string(), declared: "TEXT".to_string(), pk: 0 }];
        let stream = |pages: Vec<Page>, leaf: u32| {
            let header = Header { kind: StreamKind::Table, table: "t".to_string(), rowids: true, columns: columns.clone(), indexes: Vec::new(), pages: pages.into(), rows: 0 };
            let mut writer = Writer::new(&header);
            writer.row(Origin::Live, true, leaf, &[], Some(1), &[Value::Int(5), Value::Text("hello (big) world".to_string())]);
            writer.row(Origin::Live, false, leaf, &[], Some(2), &[Value::Int(6), Value::Text("x".to_string())]);
            writer.finish()
        };
        let page = |number: u32, parent: u32, interior: bool| Page { number, parent, interior, free: number, freeblocks: 0, fragmented: 0, cells: 1 };
        // Each subtree of a layer, its page and its depth.
        let subtrees_of = |layer: &Layer, bytes: &[u8]| -> Vec<(u32, u32)> {
            layer
                .folds
                .iter(bytes)
                .map(|f| match f {
                    UnitFold::Rows(Fold::Subtree(t)) => (t.page, t.depth),
                    other => panic!("{other:?} is not a subtree's fold"),
                })
                .collect()
        };
        // Pages 2 to 11 in a chain, page 2 the root and page 11 the leaf.
        let deep = stream((2..=11).map(|n| page(n, if n == 2 { 0 } else { n - 1 }, n < 11)).collect(), 11);
        let cutting = cut_as(&deep, &crate::custom::ShapeSet::new()).expect("cuts");
        let names: Vec<&str> = cutting.layers.iter().map(|l| l.name.as_ref()).collect();
        let subtrees: Vec<String> = (1..=9).map(|d| if d == 1 { "subtrees".to_string() } else { format!("subtrees {d}") }).collect();
        assert_eq!(names[3..], subtrees.iter().map(String::as_str).collect::<Vec<_>>()[..]);
        assert_eq!(subtrees_of(cutting.layers.last().expect("a layer"), &deep), [(10, 9)], "page 10, nine below the root");
        assert!(cutting.notes.is_empty());
        // Pages 20 and 21 each the other's parent, page 22 the leaf below 20.
        let round = stream(vec![page(20, 21, true), page(21, 20, true), page(22, 20, false)], 22);
        let cutting = cut_as(&round, &crate::custom::ShapeSet::new()).expect("cuts");
        assert_eq!(cutting.notes, ["page 20's parents lead back to it, a cycle in the page tree, so each walk up through the parents ends where it comes round"]);
        assert_eq!(subtrees_of(cutting.layers.last().expect("a layer"), &round), [(20, 3), (21, 3)], "each page of the cycle spans the leaf's rows once");
        let folder = std::env::temp_dir().join(format!("trex-rows-cut-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        for bytes in [&deep, &round] {
            let spilled = cut_with(bytes, &crate::custom::ShapeSet::new(), &Placement::Spill(folder.clone())).expect("cuts spilled");
            let in_memory = cut_with(bytes, &crate::custom::ShapeSet::new(), &Placement::Measured).expect("cuts in memory");
            assert!(spilled.tokens.is_spilled() && spilled.supertokens.is_spilled(), "the tokens and the rows are spilled");
            assert_eq!(spilled.tokens.as_flat(), in_memory.tokens.as_flat());
            assert_eq!((&spilled.supertokens, &spilled.notes), (&in_memory.supertokens, &in_memory.notes));
            let folds = |cut: &Cutting| -> Vec<String> {
                std::iter::once((&cut.folds, cut.supertokens.len()))
                    .chain(cut.layers.iter().map(|layer| (&layer.folds, layer.units.len())))
                    .flat_map(|(folds, len)| (0..len).map(move |k| format!("{:?}", folds.get(k, bytes))))
                    .collect()
            };
            for (a, b) in spilled.layers.iter().zip(&in_memory.layers) {
                assert_eq!((&a.name, &a.units), (&b.name, &b.units));
            }
            assert_eq!(folds(&spilled), folds(&in_memory));
        }
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    #[test]
    fn bytes_that_are_not_a_stream_are_refused_naming_why() {
        let no_magic = parse(b"plain text").expect_err("no magic");
        assert!(matches!(&no_magic, ReadError::Invalid(why) if why.contains("do not open with trexrows")), "{no_magic}");
        let mut cut = Writer::new(&Header {
            kind: StreamKind::Free,
            table: String::new(),
            rowids: false,
            columns: Vec::new(),
            indexes: Vec::new(),
            pages: Vec::new().into(),
            rows: 0,
        })
        .finish();
        cut.push(0);
        cut.push(5);
        let short = parse(&cut).expect_err("a row cut short");
        assert!(matches!(&short, ReadError::Invalid(why) if why.contains("ends inside")), "{short}");
    }

    /// A count too large for the bytes left is refused as cut short before a
    /// store is made for it: the columns, the indexes and a row's cells, each
    /// stated as 2^64 - 1 in a stream of a few bytes. A row count too large
    /// for the bytes reads the rows there are.
    #[test]
    fn a_count_too_large_for_the_bytes_left_is_cut_short_before_its_store() {
        let refused = |what: &str, bytes: &[u8], read: Result<(), ReadError>| match read {
            Ok(()) => panic!("{what}: a stream of {} bytes read", bytes.len()),
            Err(why) => assert!(matches!(&why, ReadError::Invalid(text) if *text == format!("the record stream ends inside {what} at byte {}", bytes.len())), "{what}: {why}"),
        };
        // A table stream of no name and no rowids, up to its column count.
        let mut opening = super::MAGIC.to_vec();
        for v in [super::VERSION, StreamKind::Table.code(), 0, 0] {
            write_varint(&mut opening, v);
        }
        let mut columns = opening.clone();
        write_varint(&mut columns, u64::MAX);
        refused("the columns", &columns, Reader::new(&columns).map(|_| ()));
        let mut indexes = opening;
        write_varint(&mut indexes, 0);
        write_varint(&mut indexes, u64::MAX);
        refused("the indexes", &indexes, Reader::new(&indexes).map(|_| ()));
        let empty = Header { kind: StreamKind::Free, table: String::new(), rowids: false, columns: Vec::new(), indexes: Vec::new(), pages: Vec::new().into(), rows: 0 };
        // A live row on page 2 stating its cells.
        let mut cells = Writer::new(&empty).finish();
        for v in [0, 2, u64::MAX] {
            write_varint(&mut cells, v);
        }
        refused("a row's cells", &cells, parse(&cells).map(|_| ()));
        let mut writer = Writer::new(&empty);
        writer.row(Origin::Live, false, 2, &[], None, &[Value::Int(5)]);
        writer.rows = u64::MAX;
        let stated = writer.finish();
        match parse(&stated) {
            Ok((header, rows)) => assert_eq!((header.rows, rows.len(), &rows[0].row.cells), (u64::MAX, 1, &vec![Value::Int(5)])),
            Err(why) => panic!("a stream of one row stating 2^64 - 1: {why}"),
        }
    }

    /// A stream whose store the system refuses is read as refused, naming
    /// the spill file, where the reader keeps the header's pages, where the
    /// cut writes its tokens, and where the places are kept; a scan over a
    /// reading whose header it reads again says so; nothing is left in the
    /// folder.
    #[test]
    fn a_stream_whose_store_the_system_refuses_is_read_as_refused() {
        let missing = std::env::temp_dir().join(format!("trex-rows-refused-{}", std::process::id())).join("missing");
        let refused = |why: &ReadError| matches!(why, ReadError::Refused { refused: Refused::Store { path, .. }, .. } if path.starts_with(&missing));
        let shapes = crate::custom::ShapeSet::new();
        let paged = users();
        let mut writer = Writer::new(&Header { kind: StreamKind::Free, table: String::new(), rowids: false, columns: Vec::new(), indexes: Vec::new(), pages: Vec::new().into(), rows: 0 });
        writer.row(Origin::Live, false, 2, &[], None, &[Value::Text("a b".to_string())]);
        let unpaged = writer.finish();
        let cutting = cut_as(&paged, &shapes).expect("cuts");
        let (header, _) = parse(&paged).expect("the stream reads back");
        let reading = crate::lens::read(&paged, &crate::lens::parse("rows").expect("a lens")).expect("reads");
        let cell = crate::parse("\\{cell}").expect("parses");
        let forced = Forced::to(missing.clone());
        match parse(&paged) {
            Ok(_) => panic!("the header's pages were kept in a folder that is not there"),
            Err(why) => assert!(refused(&why), "{why}"),
        }
        match cut_as(&unpaged, &shapes) {
            Ok(_) => panic!("the cut's tokens were kept in a folder that is not there"),
            Err(why) => assert!(refused(&why), "{why}"),
        }
        match places(cutting.flat_tokens(), &cutting.supertokens, &cutting.folds, &cutting.layers, &paged.as_slice().into(), &header) {
            Ok(_) => panic!("the places were kept in a folder that is not there"),
            Err(why) => assert!(refused(&why), "{why}"),
        }
        match crate::engine::scan_reading(&cell, &reading) {
            Ok(spans) => panic!("a scan found {} spans where the system refused the header's store", spans.len()),
            Err(why) => assert!(why.starts_with(&format!("the system refused the spill store at {}", missing.display())), "{why}"),
        }
        drop(forced);
        assert!(!missing.exists(), "the refused stores make no folder");
    }

    /// The header detection reads keeps what the bytes refuse separate from a
    /// failure of the spill store: a header cut short is refused inside, as
    /// bytes that are not a record stream, and a store of its pages the
    /// system would not make outside, which says nothing about the bytes.
    #[test]
    fn the_header_detection_reads_keeps_a_cut_separate_from_a_refused_store() {
        use super::{MAGIC, RowsLayout};
        let paged = users();
        match RowsLayout::header_kept_separate(&paged[..MAGIC.len() + 1]) {
            Ok(Err(ReadError::Invalid(why))) => assert!(why.starts_with("the record stream ends inside "), "{why}"),
            Ok(Err(why)) => panic!("a header cut short refused by the system: {why}"),
            Ok(Ok(_)) => panic!("a header cut short read"),
            Err(failed) => panic!("a header cut short read as the store's failure: {failed}"),
        }
        let missing = std::env::temp_dir().join(format!("trex-rows-separate-{}", std::process::id())).join("missing");
        let forced = Forced::to(missing.clone());
        let stopped = RowsLayout::header_kept_separate(&paged);
        drop(forced);
        match stopped {
            Err(ReadError::Refused { refused: Refused::Store { path, .. }, .. }) => assert!(path.starts_with(&missing), "{}", path.display()),
            Err(failed) => panic!("not refused by the system: {failed}"),
            Ok(Ok(_)) => panic!("the header's pages were kept in a folder that is not there"),
            Ok(Err(why)) => panic!("the store's refusal read as bytes that are not a record stream: {why}"),
        }
        assert!(!missing.exists(), "the refused store makes no folder");
    }

    /// A stream for whose stores the system refuses the memory is read as
    /// that refusal: by parse, by the header detection reads, and by the cut,
    /// never as bytes of another kind; once the memory is given each reads.
    #[test]
    fn a_stream_whose_memory_the_system_refuses_is_read_as_refused() {
        use super::RowsLayout;
        use crate::spill::Ceiling;
        let shapes = crate::custom::ShapeSet::new();
        let paged = users();
        let memory = |what: &str, why: ReadError| assert!(matches!(&why, ReadError::Refused { refused: Refused::Memory { bytes }, .. } if *bytes > 16), "{what}: {why}");
        let ceiling = Ceiling::vectors(16);
        let parsed = parse(&paged);
        let header = RowsLayout::header(&paged);
        let cut = cut_as(&paged, &shapes);
        drop(ceiling);
        match parsed {
            Ok(_) => panic!("the stream read whole under a ceiling of 16 bytes"),
            Err(why) => memory("parse", why),
        }
        match header {
            Ok(_) => panic!("the header read under a ceiling of 16 bytes"),
            Err(why) => memory("the header", why),
        }
        match cut {
            Ok(_) => panic!("the stream was cut under a ceiling of 16 bytes"),
            Err(why) => memory("the cut", why),
        }
        parse(&paged).expect("reads once the memory is given");
        RowsLayout::header(&paged).expect("the header reads once the memory is given");
        cut_as(&paged, &shapes).expect("cuts once the memory is given");
    }
}
