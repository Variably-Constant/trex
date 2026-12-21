//! A SQLite database read as a container: each table a member holding TREX's
//! record stream of its rows ([`crate::rows`]), each index a member of
//! references to the rows in index order, and the records recovered from
//! free space that fit no table a member of their own, all read from the
//! file itself: the header, the b-tree pages with their cells and overflow
//! chains, the record format, the schema table's `CREATE` statements for the
//! columns and keys, the freelist, the freeblocks and the unallocated tail
//! of every page.

use std::collections::{HashMap, HashSet};

use crate::archive::{Member, Opened};
use crate::detect::Field;
use crate::rows::{self, Column, Header, Origin, Page, StreamKind, Value, Writer};

/// The sixteen bytes a database opens with.
pub const MAGIC: &[u8; 16] = b"SQLite format 3\0";

/// Whether `head` opens a SQLite database.
#[must_use]
pub fn is_sqlite(head: &[u8]) -> bool {
    head.starts_with(MAGIC)
}

/// The text encoding the header names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
}

impl Encoding {
    /// The name detection shows.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Encoding::Utf8 => "utf-8",
            Encoding::Utf16Le => "utf-16le",
            Encoding::Utf16Be => "utf-16be",
        }
    }
}

/// The file header's hundred bytes, as far as reading the pages needs them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileHeader {
    pub page_size: usize,
    /// The bytes of a page the b-tree uses: the page size less the reserved
    /// bytes at its end.
    pub usable: usize,
    /// How many whole pages the file holds.
    pub pages: u32,
    pub encoding: Encoding,
    /// The first freelist trunk page; 0 for none.
    pub freelist_trunk: u32,
    pub freelist_pages: u32,
    /// Whether the file is in write-ahead log mode.
    pub wal: bool,
}

/// The big-endian halfword at `at`, which the caller has checked is inside
/// `b`.
fn be16(b: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([b[at], b[at + 1]])
}

/// The big-endian word at `at`, which the caller has checked is inside `b`.
fn be32(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn u16_be(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(*b.get(at..)?.first_chunk::<2>()?))
}

fn u32_be(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(*b.get(at..)?.first_chunk::<4>()?))
}

/// A count as a `u32`, the ceiling where it is past one.
fn clamped(n: usize) -> u32 {
    n.min(u32::MAX as usize) as u32
}

/// The rowid a recovered row gets where the freeblock header overwrote its
/// own.
const UNKNOWN_ROWID: i64 = 0;

/// The file header of `b`.
///
/// # Errors
///
/// Bytes that are no database, a header cut short, a page size SQLite never
/// writes, or an encoding code it never writes.
pub fn file_header(b: &[u8]) -> Result<FileHeader, String> {
    if !is_sqlite(b) {
        return Err("the bytes do not open with SQLite format 3".to_string());
    }
    if b.len() < 100 {
        return Err(format!("a header of {} bytes; SQLite's is 100", b.len()));
    }
    let page_size = match be16(b, 16) {
        1 => 65536,
        n if n >= 512 && n.is_power_of_two() => usize::from(n),
        n => return Err(format!("a page size of {n}; SQLite's is a power of two from 512 to 32768, or 1 for 65536")),
    };
    let reserved = usize::from(b[20]);
    let usable = match page_size.checked_sub(reserved) {
        Some(usable) if usable >= 480 => usable,
        _ => return Err(format!("{reserved} reserved bytes a page leave fewer than 480 usable")),
    };
    let encoding = match be32(b, 56) {
        0 | 1 => Encoding::Utf8,
        2 => Encoding::Utf16Le,
        3 => Encoding::Utf16Be,
        n => return Err(format!("a text encoding code of {n}; SQLite writes 1, 2 or 3")),
    };
    Ok(FileHeader { page_size, usable, pages: clamped(b.len() / page_size), encoding, freelist_trunk: be32(b, 32), freelist_pages: be32(b, 36), wal: b[18] == 2 })
}

/// A b-tree page's header.
#[derive(Clone, Copy, Debug)]
struct PageHeader {
    /// 2 interior index, 5 interior table, 10 leaf index, 13 leaf table.
    kind: u8,
    first_freeblock: u16,
    cells: u16,
    content_start: usize,
    fragmented: u8,
    right_child: u32,
    /// Where the cell pointer array begins.
    pointers: usize,
}

impl PageHeader {
    fn interior(self) -> bool {
        matches!(self.kind, 2 | 5)
    }

    fn table(self) -> bool {
        matches!(self.kind, 5 | 13)
    }
}

/// The database: its bytes and header, read page by page.
struct Db<'a> {
    b: &'a [u8],
    h: FileHeader,
}

/// A column as the `CREATE TABLE` statement declares it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ColumnDef {
    pub name: String,
    pub declared: String,
    /// The column's position in the primary key from 1; 0 where it is not in
    /// it.
    pub pk: u32,
    /// Whether the column is generated and not stored, so no record holds
    /// it.
    pub unstored: bool,
    /// The default a row stored before the column was added takes.
    pub default: Value,
}

/// A table as its `CREATE TABLE` statement declares it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TableDef {
    pub name: String,
    pub columns: Vec<ColumnDef>,
    pub without_rowid: bool,
    /// The column that is an alias of the rowid, so its stored cell is `NULL`
    /// and its value the rowid.
    pub rowid_alias: Option<usize>,
    /// Whether the statement declares a virtual table, which has no b-tree.
    pub virtual_table: bool,
    /// The column sets of the `UNIQUE` and `PRIMARY KEY` constraints in the
    /// order written, which number the automatic indexes.
    pub constraints: Vec<Vec<String>>,
}

impl TableDef {
    /// The columns a record holds, in record order: for a `WITHOUT ROWID`
    /// table the primary key columns first, then the rest in declared order;
    /// generated columns that are not stored left out.
    fn stored(&self) -> Vec<usize> {
        let mut order: Vec<usize> = Vec::with_capacity(self.columns.len());
        if self.without_rowid {
            order.extend(self.keys());
        }
        order.extend((0..self.columns.len()).filter(|&i| !self.columns[i].unstored && (!self.without_rowid || self.columns[i].pk == 0)));
        order
    }

    /// The primary key columns in key order.
    fn keys(&self) -> Vec<usize> {
        let mut keys: Vec<usize> = (0..self.columns.len()).filter(|&i| self.columns[i].pk > 0).collect();
        keys.sort_by_key(|&i| self.columns[i].pk);
        keys
    }
}

/// An index as its `CREATE INDEX` statement declares it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IndexDef {
    pub name: String,
    pub table: String,
    /// The indexed columns by name; an expression is none.
    pub columns: Vec<Option<String>>,
    pub unique: bool,
    pub partial: bool,
}

/// One token of a SQL statement, with its bytes in the statement.
#[derive(Clone, Debug, PartialEq)]
struct Tok {
    text: String,
    /// A string literal in single quotes.
    literal: bool,
    /// An identifier in double quotes, brackets or backticks.
    quoted: bool,
    start: usize,
    end: usize,
}

impl Tok {
    fn is(&self, keyword: &str) -> bool {
        !self.literal && !self.quoted && self.text.eq_ignore_ascii_case(keyword)
    }
}

/// The tokens of `sql`: identifiers and keywords, quoted identifiers with
/// their quotes removed, string literals, numbers, and each other character
/// on its own; comments left out.
fn sql_tokens(sql: &str) -> Vec<Tok> {
    let chars: Vec<(usize, char)> = sql.char_indices().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let (at, c) = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c == '-' && chars.get(i + 1).is_some_and(|&(_, n)| n == '-') {
            while i < chars.len() && chars[i].1 != '\n' {
                i += 1;
            }
        } else if c == '/' && chars.get(i + 1).is_some_and(|&(_, n)| n == '*') {
            i += 2;
            while i + 1 < chars.len() && !(chars[i].1 == '*' && chars[i + 1].1 == '/') {
                i += 1;
            }
            i = (i + 2).min(chars.len());
        } else if c == '"' || c == '`' || c == '\'' || c == '[' {
            let close = if c == '[' { ']' } else { c };
            let mut text = String::new();
            i += 1;
            while i < chars.len() {
                if chars[i].1 == close {
                    if close != ']' && chars.get(i + 1).is_some_and(|&(_, n)| n == close) {
                        text.push(close);
                        i += 2;
                        continue;
                    }
                    break;
                }
                text.push(chars[i].1);
                i += 1;
            }
            i += 1;
            let end = chars.get(i).map_or(sql.len(), |&(e, _)| e);
            out.push(Tok { text, literal: c == '\'', quoted: c != '\'', start: at, end });
        } else if c.is_alphanumeric() || c == '_' || c == '$' {
            let start = i;
            while i < chars.len() && (chars[i].1.is_alphanumeric() || chars[i].1 == '_' || chars[i].1 == '$' || (chars[i].1 == '.' && chars[start].1.is_ascii_digit())) {
                i += 1;
            }
            let end = chars.get(i).map_or(sql.len(), |&(e, _)| e);
            out.push(Tok { text: sql[at..end].to_string(), literal: false, quoted: false, start: at, end });
        } else {
            let end = chars.get(i + 1).map_or(sql.len(), |&(e, _)| e);
            out.push(Tok { text: c.to_string(), literal: false, quoted: false, start: at, end });
            i += 1;
        }
    }
    out
}

/// The items between the parentheses opening at `open`, split at the commas
/// at their own depth, and the index of the closing parenthesis.
fn parenthesized(toks: &[Tok], open: usize) -> Option<(Vec<Vec<Tok>>, usize)> {
    if !toks.get(open)?.is("(") {
        return None;
    }
    let mut items = Vec::new();
    let mut item = Vec::new();
    let mut depth = 0usize;
    let mut i = open + 1;
    while i < toks.len() {
        let t = &toks[i];
        if t.is("(") {
            depth += 1;
        } else if t.is(")") {
            if depth == 0 {
                if !item.is_empty() {
                    items.push(item);
                }
                return Some((items, i));
            }
            depth -= 1;
        } else if t.is(",") && depth == 0 {
            items.push(std::mem::take(&mut item));
            i += 1;
            continue;
        }
        item.push(t.clone());
        i += 1;
    }
    None
}

/// The text of a declared type: the statement's own text from its first
/// token to its last, each run of whitespace one space.
fn declared_text(sql: &str, toks: &[Tok]) -> String {
    let (Some(first), Some(last)) = (toks.first(), toks.last()) else { return String::new() };
    sql[first.start..last.end].split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The literal a `DEFAULT` clause gives, where it is one.
fn default_of(toks: &[Tok], at: usize) -> Value {
    let Some(first) = toks.get(at) else { return Value::Null };
    if first.literal {
        return Value::Text(first.text.clone());
    }
    if first.is("NULL") || first.is("(") {
        return Value::Null;
    }
    if first.is("TRUE") {
        return Value::Int(1);
    }
    if first.is("FALSE") {
        return Value::Int(0);
    }
    let (negative, number) = if first.is("-") || first.is("+") {
        match toks.get(at + 1) {
            Some(number) => (first.is("-"), number.text.as_str()),
            None => return Value::Null,
        }
    } else {
        (false, first.text.as_str())
    };
    match number.parse::<i64>() {
        Ok(i) => return Value::Int(if negative { -i } else { i }),
        Err(_not_an_integer) => {}
    }
    match number.parse::<f64>() {
        Ok(r) => Value::Real(if negative { -r } else { r }),
        Err(_not_a_number) => Value::Null,
    }
}

/// The column names an index or constraint lists, each item its first
/// identifier where it is one, none where it is an expression.
fn listed_columns(items: &[Vec<Tok>]) -> Vec<Option<String>> {
    items
        .iter()
        .map(|item| match item.as_slice() {
            [name, rest @ ..] if !name.literal && rest.iter().all(|t| t.text.chars().all(|c| c.is_alphanumeric() || c == '_')) => Some(name.text.clone()),
            _ => None,
        })
        .collect()
}

const COLUMN_CONSTRAINTS: [&str; 11] = ["CONSTRAINT", "PRIMARY", "NOT", "NULL", "UNIQUE", "CHECK", "DEFAULT", "COLLATE", "REFERENCES", "GENERATED", "AS"];

/// The table a `CREATE TABLE` statement declares, or none where `sql` is no
/// such statement.
#[must_use]
pub fn parse_create_table(sql: &str) -> Option<TableDef> {
    let toks = sql_tokens(sql);
    let mut i = 0;
    if !toks.get(i)?.is("CREATE") {
        return None;
    }
    i += 1;
    if toks.get(i)?.is("TEMP") || toks.get(i)?.is("TEMPORARY") {
        i += 1;
    }
    let virtual_table = toks.get(i)?.is("VIRTUAL");
    if virtual_table {
        i += 1;
    }
    if !toks.get(i)?.is("TABLE") {
        return None;
    }
    i += 1;
    if toks.get(i)?.is("IF") {
        i += 3;
    }
    let mut name = toks.get(i)?.text.clone();
    i += 1;
    if toks.get(i).is_some_and(|t| t.is(".")) {
        name = toks.get(i + 1)?.text.clone();
        i += 2;
    }
    let mut def = TableDef { name, virtual_table, ..TableDef::default() };
    if virtual_table {
        return Some(def);
    }
    let (items, close) = parenthesized(&toks, i)?;
    let mut table_keys: Vec<Vec<Tok>> = Vec::new();
    let mut desc_alias_quirk = false;
    for item in &items {
        let Some(first) = item.first() else { continue };
        let mut k = 0;
        if first.is("CONSTRAINT") {
            k = 2;
        }
        if item.get(k).is_some_and(|t| t.is("PRIMARY") || t.is("UNIQUE") || t.is("CHECK") || t.is("FOREIGN")) {
            if let Some(open) = item.iter().position(|t| t.is("("))
                && let Some((cols, _)) = parenthesized(item, open)
            {
                let names: Vec<String> = listed_columns(&cols).into_iter().flatten().collect();
                if item[k].is("PRIMARY") {
                    table_keys = cols;
                    def.constraints.push(names);
                } else if item[k].is("UNIQUE") {
                    def.constraints.push(names);
                }
            }
            continue;
        }
        let mut column = ColumnDef { name: first.text.clone(), ..ColumnDef::default() };
        let mut j = 1;
        let mut type_toks = Vec::new();
        let mut depth = 0usize;
        while j < item.len() {
            let t = &item[j];
            if depth == 0 && COLUMN_CONSTRAINTS.iter().any(|k| t.is(k)) {
                break;
            }
            if t.is("(") {
                depth += 1;
            } else if t.is(")") {
                depth = depth.saturating_sub(1);
            }
            type_toks.push(t.clone());
            j += 1;
        }
        column.declared = declared_text(sql, &type_toks);
        while j < item.len() {
            let t = &item[j];
            if t.is("PRIMARY") {
                column.pk = 1;
                def.constraints.push(vec![column.name.clone()]);
                if item.get(j + 2).is_some_and(|t| t.is("DESC")) {
                    desc_alias_quirk = true;
                }
                j += 2;
            } else if t.is("UNIQUE") {
                def.constraints.push(vec![column.name.clone()]);
                j += 1;
            } else if t.is("DEFAULT") {
                column.default = default_of(item, j + 1);
                j += 1;
            } else if t.is("GENERATED") || t.is("AS") {
                column.unstored = true;
                if let Some(open) = item[j..].iter().position(|t| t.is("("))
                    && let Some((_, close)) = parenthesized(item, j + open)
                {
                    if item.get(close + 1).is_some_and(|t| t.is("STORED")) {
                        column.unstored = false;
                    }
                    j = close + 1;
                } else {
                    j += 1;
                }
            } else if t.is("(") {
                match parenthesized(item, j) {
                    Some((_, close)) => j = close + 1,
                    None => j += 1,
                }
            } else {
                j += 1;
            }
        }
        def.columns.push(column);
    }
    if !table_keys.is_empty() {
        for column in &mut def.columns {
            column.pk = 0;
        }
        for (position, key) in listed_columns(&table_keys).into_iter().enumerate() {
            if let Some(key) = key
                && let Some(column) = def.columns.iter_mut().find(|c| c.name.eq_ignore_ascii_case(&key))
            {
                column.pk = position as u32 + 1;
            }
        }
    }
    let mut k = close + 1;
    while k < toks.len() {
        if toks[k].is("WITHOUT") && toks.get(k + 1).is_some_and(|t| t.is("ROWID")) {
            def.without_rowid = true;
        }
        k += 1;
    }
    let keys = def.keys();
    if !def.without_rowid && keys.len() == 1 && def.columns[keys[0]].declared.eq_ignore_ascii_case("INTEGER") && !desc_alias_quirk {
        def.rowid_alias = Some(keys[0]);
    }
    Some(def)
}

/// The index a `CREATE INDEX` statement declares, or none where `sql` is no
/// such statement.
#[must_use]
pub fn parse_create_index(sql: &str) -> Option<IndexDef> {
    let toks = sql_tokens(sql);
    let mut i = 0;
    if !toks.get(i)?.is("CREATE") {
        return None;
    }
    i += 1;
    let unique = toks.get(i)?.is("UNIQUE");
    if unique {
        i += 1;
    }
    if !toks.get(i)?.is("INDEX") {
        return None;
    }
    i += 1;
    if toks.get(i)?.is("IF") {
        i += 3;
    }
    let mut name = toks.get(i)?.text.clone();
    i += 1;
    if toks.get(i).is_some_and(|t| t.is(".")) {
        name = toks.get(i + 1)?.text.clone();
        i += 2;
    }
    if !toks.get(i)?.is("ON") {
        return None;
    }
    i += 1;
    let table = toks.get(i)?.text.clone();
    i += 1;
    let (items, close) = parenthesized(&toks, i)?;
    let partial = toks.get(close + 1).is_some_and(|t| t.is("WHERE"));
    Some(IndexDef { name, table, columns: listed_columns(&items), unique, partial })
}

/// The number of an automatic index, `sqlite_autoindex_<table>_<n>`.
fn autoindex_number(name: &str) -> Option<usize> {
    let (_, n) = name.strip_prefix("sqlite_autoindex_")?.rsplit_once('_')?;
    if n.is_empty() {
        return None;
    }
    n.bytes().try_fold(0usize, |acc, b| if b.is_ascii_digit() { acc.checked_mul(10)?.checked_add(usize::from(b - b'0')) } else { None })
}

/// The type affinity a declared type gives, by SQLite's rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Affinity {
    Integer,
    Text,
    Blob,
    Real,
    Numeric,
}

fn affinity(declared: &str) -> Affinity {
    let d = declared.to_ascii_uppercase();
    if d.contains("INT") {
        Affinity::Integer
    } else if d.contains("CHAR") || d.contains("CLOB") || d.contains("TEXT") {
        Affinity::Text
    } else if d.contains("BLOB") || d.is_empty() {
        Affinity::Blob
    } else if d.contains("REAL") || d.contains("FLOA") || d.contains("DOUB") {
        Affinity::Real
    } else {
        Affinity::Numeric
    }
}

/// Whether a stored value can be a column of `declared`'s: a text column
/// never holds a number, since affinity would have made it text, and an
/// integer column never holds a real with no fraction, since affinity would
/// have made it an integer.
fn fits_column(declared: &str, value: &Value) -> bool {
    match (affinity(declared), value) {
        (Affinity::Text, Value::Int(_) | Value::Real(_)) => false,
        (Affinity::Integer | Affinity::Numeric, Value::Real(r)) => r.fract() != 0.0 || !r.is_finite() || r.abs() >= 9.2e18,
        _ => true,
    }
}

/// One table of the schema with what was read from its b-tree.
struct TableRead {
    def: TableDef,
    rootpage: u32,
    rows: Vec<RowRead>,
    pages: Vec<Page>,
    /// The indexes on the table, in schema order.
    indexes: Vec<usize>,
}

struct RowRead {
    origin: Origin,
    page: u32,
    rowid: Option<i64>,
    /// The cells in declared column order, the rowid alias filled in.
    cells: Vec<Value>,
}

/// One index of the schema with what was read from its b-tree.
struct IndexRead {
    def: IndexDef,
    rootpage: u32,
    /// Each entry's record and the leaf page it was read from.
    entries: Vec<(u32, Vec<Value>)>,
    pages: Vec<Page>,
}

/// A table or index b-tree walked: its cells in order with their pages.
#[derive(Default)]
struct Walked {
    /// Each cell: the page it is on, its rowid (table b-trees), its record.
    cells: Vec<(u32, Option<i64>, Vec<Value>)>,
    pages: Vec<Page>,
    /// Records recovered from the pages' freeblocks and unallocated tails,
    /// with the page they were found on and their rowid, [`UNKNOWN_ROWID`]
    /// where the freeblock header overwrote it.
    recovered: Vec<(u32, i64, Vec<Value>)>,
    errors: Vec<String>,
    visited: HashSet<u32>,
}

impl<'a> Db<'a> {
    fn page(&self, n: u32) -> Result<&'a [u8], String> {
        if n == 0 {
            return Err("page 0, which is no page".to_string());
        }
        let beyond = || format!("page {n}, beyond the file's {} pages", self.h.pages);
        // A page whose offset does not fit a 32-bit `usize` is past the file
        // too, refused rather than read at a wrapped offset.
        let start = (n as usize - 1).checked_mul(self.h.page_size).ok_or_else(beyond)?;
        let end = start.checked_add(self.h.page_size).ok_or_else(beyond)?;
        self.b.get(start..end).ok_or_else(beyond)
    }

    fn page_header(&self, page: &[u8], number: u32) -> Result<PageHeader, String> {
        let at = if number == 1 { 100 } else { 0 };
        if page.len() < at + 12 {
            return Err(format!("page {number} is cut short"));
        }
        let kind = page[at];
        if !matches!(kind, 2 | 5 | 10 | 13) {
            return Err(format!("page {number} is of kind {kind}, not a b-tree page"));
        }
        let interior = matches!(kind, 2 | 5);
        let content_start = match be16(page, at + 5) {
            0 => 65536,
            n => usize::from(n),
        };
        Ok(PageHeader {
            kind,
            first_freeblock: be16(page, at + 1),
            cells: be16(page, at + 3),
            content_start,
            fragmented: page[at + 7],
            right_child: if interior { be32(page, at + 8) } else { 0 },
            pointers: at + if interior { 12 } else { 8 },
        })
    }

    /// The local part of a payload of `total` bytes: how many of its bytes
    /// the cell holds before the rest spills to overflow pages.
    fn local_len(&self, total: usize, table_leaf: bool) -> usize {
        let u = self.h.usable;
        let x = if table_leaf { u - 35 } else { ((u - 12) * 64 / 255) - 23 };
        if total <= x {
            return total;
        }
        let m = ((u - 12) * 32 / 255) - 23;
        let k = m + (total - m) % (u - 4);
        if k <= x { k } else { m }
    }

    /// The payload of `total` bytes starting at `at` on `page`, its overflow
    /// chain followed; how many bytes of the page the cell's payload part and
    /// overflow pointer take comes second.
    fn payload(&self, page: &[u8], at: usize, total: usize, table_leaf: bool) -> Result<(Vec<u8>, usize), String> {
        if total > self.b.len() {
            return Err(format!("a payload of {total} bytes, more than the file holds"));
        }
        let local = self.local_len(total, table_leaf);
        let held = page.get(at..at + local).ok_or_else(|| format!("a cell's payload runs past the page at {at}"))?;
        if local == total {
            return Ok((held.to_vec(), local));
        }
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(held);
        let mut next = u32_be(page, at + local).ok_or("an overflow pointer cut short")?;
        let mut followed = 0u32;
        while out.len() < total {
            if next == 0 || followed > self.h.pages {
                return Err(format!("an overflow chain ends after {} of {total} payload bytes", out.len()));
            }
            let overflow = self.page(next)?;
            let chunk = (self.h.usable - 4).min(total - out.len());
            out.extend_from_slice(&overflow[4..4 + chunk]);
            next = be32(overflow, 0);
            followed += 1;
        }
        Ok((out, local + 4))
    }

    fn text(&self, bytes: &[u8]) -> String {
        match self.h.encoding {
            Encoding::Utf8 => String::from_utf8_lossy(bytes).into_owned(),
            Encoding::Utf16Le | Encoding::Utf16Be => {
                let little = self.h.encoding == Encoding::Utf16Le;
                let (pairs, _) = bytes.as_chunks::<2>();
                let units = pairs.iter().map(|p| if little { u16::from_le_bytes(*p) } else { u16::from_be_bytes(*p) });
                char::decode_utf16(units)
                    .map(|unit| match unit {
                        Ok(c) => c,
                        Err(_unpaired_surrogate) => char::REPLACEMENT_CHARACTER,
                    })
                    .collect()
            }
        }
    }

    /// The cells of a record in SQLite's format: the header's serial types,
    /// then the bodies; how many bytes the record took comes second.
    fn record(&self, payload: &[u8]) -> Result<(Vec<Value>, usize), String> {
        let (header_len, used) = rows::read_varint(payload, 0).ok_or("a record with no header")?;
        let header_len = header_len as usize;
        if header_len < used || header_len > payload.len() {
            return Err(format!("a record header of {header_len} bytes in a payload of {}", payload.len()));
        }
        let mut at = used;
        let mut body = header_len;
        let mut out = Vec::new();
        while at < header_len {
            let (serial, n) = rows::read_varint(payload, at).ok_or("a serial type cut short")?;
            at += n;
            let len = rows::serial_len(serial).ok_or_else(|| format!("a cell of the reserved serial type {serial}"))?;
            let end = body.checked_add(len).ok_or_else(|| format!("a cell of {len} bytes runs past the record"))?;
            let bytes = payload.get(body..end).ok_or_else(|| format!("a cell of {len} bytes runs past the record"))?;
            out.push(if serial >= 13 && serial % 2 == 1 { Value::Text(self.text(bytes)) } else { rows::cell_value(serial, bytes) });
            body += len;
        }
        Ok((out, body))
    }

    /// Each freeblock of a page's list: its offset and its size.
    fn freeblocks(&self, page: &[u8], first: u16) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut at = usize::from(first);
        while at != 0 && out.len() < self.h.page_size / 4 {
            let Some(next) = u16_be(page, at) else { break };
            let Some(size) = u16_be(page, at + 2) else { break };
            if at + usize::from(size) > page.len() {
                break;
            }
            out.push((at, usize::from(size)));
            at = usize::from(next);
        }
        out
    }

    /// Walks the b-tree rooted at `root` in key order into `out`: the cells
    /// of each page, every page's statistics, and, for a table b-tree whose
    /// records hold `columns` cells, the records its free space still holds.
    fn walk(&self, root: u32, parent: u32, out: &mut Walked, columns: Option<usize>) {
        if !out.visited.insert(root) {
            out.errors.push(format!("page {root} is reached twice; the b-tree has a cycle"));
            return;
        }
        let page = match self.page(root) {
            Ok(page) => page,
            Err(e) => {
                out.errors.push(e);
                return;
            }
        };
        let header = match self.page_header(page, root) {
            Ok(header) => header,
            Err(e) => {
                out.errors.push(e);
                return;
            }
        };
        let pointers_end = header.pointers + 2 * usize::from(header.cells);
        let blocks = self.freeblocks(page, header.first_freeblock);
        let free = header.content_start.saturating_sub(pointers_end) + blocks.iter().map(|&(_, size)| size).sum::<usize>() + usize::from(header.fragmented);
        out.pages.push(Page {
            number: root,
            parent,
            interior: header.interior(),
            free: clamped(free),
            freeblocks: clamped(blocks.len()),
            fragmented: u32::from(header.fragmented),
            cells: u32::from(header.cells),
        });
        for k in 0..usize::from(header.cells) {
            let Some(at) = u16_be(page, header.pointers + 2 * k).map(usize::from) else {
                out.errors.push(format!("page {root}: cell pointer {k} is cut short"));
                break;
            };
            match (header.interior(), header.table()) {
                (true, true) => {
                    let (Some(child), Some(_key)) = (u32_be(page, at), rows::read_varint(page, at + 4)) else {
                        out.errors.push(format!("page {root}: interior cell {k} at {at} is cut short"));
                        continue;
                    };
                    self.walk(child, root, out, columns);
                }
                (true, false) => {
                    let Some(child) = u32_be(page, at) else {
                        out.errors.push(format!("page {root}: interior cell {k} at {at} is cut short"));
                        continue;
                    };
                    self.walk(child, root, out, columns);
                    match self.index_cell(page, at + 4) {
                        Ok(record) => out.cells.push((root, None, record)),
                        Err(e) => out.errors.push(format!("page {root}: cell {k}: {e}")),
                    }
                }
                (false, true) => match self.table_cell(page, at) {
                    Ok((rowid, record, _)) => out.cells.push((root, Some(rowid), record)),
                    Err(e) => out.errors.push(format!("page {root}: cell {k}: {e}")),
                },
                (false, false) => match self.index_cell(page, at) {
                    Ok(record) => out.cells.push((root, None, record)),
                    Err(e) => out.errors.push(format!("page {root}: cell {k}: {e}")),
                },
            }
        }
        if header.interior() {
            if header.right_child == 0 {
                out.errors.push(format!("page {root}: an interior page with no right child"));
            } else {
                self.walk(header.right_child, root, out, columns);
            }
        } else if header.table()
            && let Some(columns) = columns
        {
            self.recover_in_page(page, root, &header, pointers_end, &blocks, columns, out);
        }
    }

    /// The rowid, record and byte length of the table leaf cell at `at`.
    fn table_cell(&self, page: &[u8], at: usize) -> Result<(i64, Vec<Value>, usize), String> {
        let (total, n1) = rows::read_varint(page, at).ok_or("a payload length cut short")?;
        let (rowid, n2) = rows::read_varint(page, at + n1).ok_or("a rowid cut short")?;
        let total = match usize::try_from(total) {
            Ok(total) => total,
            Err(_past_the_address_space) => return Err(format!("a payload length of {total}")),
        };
        let (payload, took) = self.payload(page, at + n1 + n2, total, true)?;
        let (record, _) = self.record(&payload)?;
        Ok((rowid as i64, record, n1 + n2 + took))
    }

    /// The record of the index cell whose payload length is at `at`.
    fn index_cell(&self, page: &[u8], at: usize) -> Result<Vec<Value>, String> {
        let (total, n1) = rows::read_varint(page, at).ok_or("a payload length cut short")?;
        let total = match usize::try_from(total) {
            Ok(total) => total,
            Err(_past_the_address_space) => return Err(format!("a payload length of {total}")),
        };
        let (payload, _) = self.payload(page, at + n1, total, false)?;
        let (record, _) = self.record(&payload)?;
        Ok(record)
    }

    /// The records a leaf page's freeblocks and unallocated tail still hold,
    /// each with `columns` cells: in a freeblock the cell's first four bytes
    /// are the block's own header, so the record is found by trying each
    /// start after them and its rowid is unknown; in the unallocated tail a
    /// whole cell is taken where its payload length agrees with its record.
    #[allow(clippy::too_many_arguments)]
    fn recover_in_page(&self, page: &[u8], number: u32, header: &PageHeader, pointers_end: usize, blocks: &[(usize, usize)], columns: usize, out: &mut Walked) {
        for &(at, size) in blocks {
            let block = &page[at..at + size];
            for start in 2..size.min(20) {
                let (record, took) = match self.record(&block[start..]) {
                    Ok(read) => read,
                    Err(_no_record_at_this_start) => continue,
                };
                if record.len() == columns && took <= size - start {
                    out.recovered.push((number, UNKNOWN_ROWID, record));
                    break;
                }
            }
        }
        let end = header.content_start.min(page.len());
        let mut at = pointers_end;
        while at + 2 < end {
            match self.table_cell(&page[..end], at) {
                Ok((rowid, record, took)) if record.len() == columns && whole_cell(page, at, took) => {
                    out.recovered.push((number, rowid, record));
                    at += took;
                }
                Ok(_a_cell_of_another_shape) => at += 1,
                Err(_no_cell_at_this_byte) => at += 1,
            }
        }
    }

    /// The pages the freelist holds: every leaf page of every trunk.
    fn freelist(&self) -> (Vec<u32>, Vec<String>) {
        let mut pages = Vec::new();
        let mut errors = Vec::new();
        let mut trunk = self.h.freelist_trunk;
        let mut seen = HashSet::new();
        while trunk != 0 {
            if !seen.insert(trunk) {
                errors.push(format!("freelist trunk {trunk} is reached twice"));
                break;
            }
            let page = match self.page(trunk) {
                Ok(page) => page,
                Err(e) => {
                    errors.push(format!("freelist trunk: {e}"));
                    break;
                }
            };
            let next = be32(page, 0);
            let count = (be32(page, 4) as usize).min((self.h.usable - 8) / 4);
            for k in 0..count {
                pages.push(be32(page, 8 + 4 * k));
            }
            trunk = next;
        }
        (pages, errors)
    }

    /// The table-leaf records a free page still holds, where it still reads
    /// as a table leaf.
    fn recover_free_page(&self, number: u32) -> Vec<(u32, i64, Vec<Value>)> {
        let mut out = Vec::new();
        let page = match self.page(number) {
            Ok(page) => page,
            Err(_page_zero_or_beyond_the_file) => return out,
        };
        if page.first() != Some(&13) {
            return out;
        }
        let header = match self.page_header(page, number) {
            Ok(header) => header,
            Err(_no_leaf_header) => return out,
        };
        let pointers_end = header.pointers + 2 * usize::from(header.cells);
        if pointers_end > header.content_start.min(page.len()) {
            return out;
        }
        for k in 0..usize::from(header.cells) {
            let Some(at) = u16_be(page, header.pointers + 2 * k).map(usize::from) else { break };
            if at < pointers_end || at >= page.len() {
                continue;
            }
            match self.table_cell(page, at) {
                Ok((rowid, record, _)) => out.push((number, rowid, record)),
                Err(_a_stale_cell_that_no_longer_reads) => {}
            }
        }
        out
    }
}

/// Whether the cell at `at` taking `took` bytes is whole: its payload length
/// varint agrees with the record that follows its rowid.
fn whole_cell(page: &[u8], at: usize, took: usize) -> bool {
    let Some((total, n1)) = rows::read_varint(page, at) else { return false };
    let Some((_, n2)) = rows::read_varint(page, at + n1) else { return false };
    total >= 2 && took > n1 + n2 && total == (took - n1 - n2) as u64
}

/// A database's members: `sqlite_schema` first, then each table of the
/// schema as its record stream, each index as references in index order,
/// and `sqlite_free` where free space holds records fitting no table or
/// several; the errors name what did not read, beside what did.
///
/// # Errors
///
/// What [`file_header`] refuses, or a schema page that does not read.
pub fn members(b: &[u8]) -> Result<Opened, String> {
    let h = file_header(b)?;
    let db = Db { b, h };
    let mut opened = Opened { kind: "sqlite", ..Opened::default() };
    let db_fields = database_fields(&h);

    // The schema: every row of sqlite_schema, which is the table b-tree
    // rooted at page 1.
    let mut schema = Walked::default();
    db.walk(1, 0, &mut schema, Some(5));
    if schema.cells.is_empty() && !schema.errors.is_empty() {
        return Err(format!("the schema does not read: {}", schema.errors.join("; ")));
    }
    opened.errors.extend(schema.errors.iter().map(|e| format!("sqlite_schema: {e}")));
    let schema_def = TableDef {
        name: "sqlite_schema".to_string(),
        columns: ["type", "name", "tbl_name", "rootpage", "sql"]
            .iter()
            .map(|&name| ColumnDef { name: name.to_string(), declared: if name == "rootpage" { "INT".to_string() } else { "TEXT".to_string() }, ..ColumnDef::default() })
            .collect(),
        ..TableDef::default()
    };
    let mut tables: Vec<TableRead> = Vec::new();
    let mut indexes: Vec<IndexRead> = Vec::new();
    let mut by_table: HashMap<String, usize> = HashMap::new();
    for (_, _, cells) in &schema.cells {
        let text = |i: usize| match cells.get(i) {
            Some(Value::Text(s)) => s.clone(),
            _ => String::new(),
        };
        let rootpage = match cells.get(3) {
            Some(Value::Int(n)) if (0..=i64::from(u32::MAX)).contains(n) => *n as u32,
            _ => 0,
        };
        match text(0).as_str() {
            "table" => {
                let def = match parse_create_table(&text(4)) {
                    Some(def) => def,
                    None => {
                        opened.errors.push(format!("{}: its CREATE TABLE statement does not read; its columns are unnamed", text(1)));
                        TableDef { name: text(1), ..TableDef::default() }
                    }
                };
                if def.virtual_table || rootpage == 0 {
                    continue;
                }
                by_table.insert(def.name.clone(), tables.len());
                tables.push(TableRead { def, rootpage, rows: Vec::new(), pages: Vec::new(), indexes: Vec::new() });
            }
            "index" => {
                if rootpage == 0 {
                    continue;
                }
                let def = match parse_create_index(&text(4)) {
                    Some(def) => def,
                    None => IndexDef { name: text(1), table: text(2), ..IndexDef::default() },
                };
                indexes.push(IndexRead { def, rootpage, entries: Vec::new(), pages: Vec::new() });
            }
            _ => {}
        }
    }
    for (k, index) in indexes.iter_mut().enumerate() {
        let Some(&t) = by_table.get(&index.def.table) else {
            opened.errors.push(format!("{}: an index on {}, a table the schema does not hold", index.def.name, index.def.table));
            continue;
        };
        tables[t].indexes.push(k);
        // An automatic index names no columns in the schema: they are the
        // table's n-th `UNIQUE` or `PRIMARY KEY` constraint's.
        if index.def.columns.is_empty()
            && let Some(n) = autoindex_number(&index.def.name)
            && let Some(set) = tables[t].def.constraints.get(n.wrapping_sub(1))
        {
            index.def.columns = set.iter().map(|c| Some(c.clone())).collect();
            index.def.unique = true;
        }
    }

    // Every table's rows, with the records its own pages' free space holds.
    for table in &mut tables {
        let stored = table.def.stored();
        let mut walked = Walked::default();
        db.walk(table.rootpage, 0, &mut walked, Some(stored.len()));
        opened.errors.extend(walked.errors.iter().map(|e| format!("{}: {e}", table.def.name)));
        table.pages = walked.pages;
        for (page, rowid, record) in walked.cells {
            table.rows.push(RowRead { origin: Origin::Live, page, rowid, cells: placed(&table.def, &stored, rowid, record) });
        }
        for (page, rowid, record) in walked.recovered {
            table.rows.push(RowRead { origin: Origin::Deleted, page, rowid: Some(rowid), cells: placed(&table.def, &stored, Some(rowid), record) });
        }
    }

    // The freelist's pages: each record that still reads is a deleted row of
    // the one table it fits.
    let mut unmatched: Vec<(u32, i64, Vec<Value>)> = Vec::new();
    let (free_pages, errors) = db.freelist();
    opened.errors.extend(errors);
    for number in free_pages {
        for (page, rowid, record) in db.recover_free_page(number) {
            let fitting: Vec<usize> = tables
                .iter()
                .enumerate()
                .filter(|(_, t)| {
                    let stored = t.def.stored();
                    !t.def.without_rowid
                        && stored.len() == record.len()
                        && stored.iter().zip(&record).all(|(&c, v)| {
                            let column = &t.def.columns[c];
                            if t.def.rowid_alias == Some(c) { *v == Value::Null } else { fits_column(&column.declared, v) }
                        })
                })
                .map(|(i, _)| i)
                .collect();
            match fitting.as_slice() {
                [one] => {
                    let table = &mut tables[*one];
                    let stored = table.def.stored();
                    table.rows.push(RowRead { origin: Origin::Deleted, page, rowid: Some(rowid), cells: placed(&table.def, &stored, Some(rowid), record) });
                }
                _ => unmatched.push((page, rowid, record)),
            }
        }
    }

    // Every index's entries, each resolved to its row for the row's rank.
    let mut ranks: Vec<Vec<Vec<u32>>> = tables.iter().map(|t| vec![vec![0; t.indexes.len()]; t.rows.len()]).collect();
    let mut orphans: Vec<Vec<RowRead>> = tables.iter().map(|_| Vec::new()).collect();
    for (k, index) in indexes.iter_mut().enumerate() {
        let mut walked = Walked::default();
        db.walk(index.rootpage, 0, &mut walked, None);
        opened.errors.extend(walked.errors.iter().map(|e| format!("{}: {e}", index.def.name)));
        index.pages = walked.pages;
        index.entries = walked.cells.into_iter().map(|(page, _, record)| (page, record)).collect();
        let Some(&t) = by_table.get(&index.def.table) else { continue };
        let table = &tables[t];
        if table.def.without_rowid && index.def.columns.iter().any(Option::is_none) {
            opened.errors.push(format!("{}: an index over an expression on a WITHOUT ROWID table; its entries are not matched to rows", index.def.name));
            continue;
        }
        let slot = match table.indexes.iter().position(|&i| i == k) {
            Some(slot) => slot,
            None => continue,
        };
        let keyed: HashMap<Vec<u8>, usize> = table
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.origin == Origin::Live)
            .map(|(i, r)| (row_key(&table.def, r), i))
            .collect();
        let key_of = entry_key_of(&table.def, &index.def);
        for (rank, (page, record)) in index.entries.iter().enumerate() {
            let Some(key) = key_of(record) else { continue };
            match keyed.get(&key) {
                Some(&i) => ranks[t][i][slot] = clamped(rank + 1),
                None => {
                    let rowid = match (table.def.without_rowid, record.last()) {
                        (false, Some(Value::Int(i))) => Some(*i),
                        (false, _) => Some(0),
                        (true, _) => None,
                    };
                    orphans[t].push(RowRead { origin: Origin::Orphan, page: *page, rowid, cells: orphan_cells(&table.def, &index.def, record) });
                }
            }
        }
    }

    // The members: the schema with the rows its free space still holds, the
    // tables, the indexes, the unmatched records.
    let mut schema_rows: Vec<RowRead> = schema.cells.iter().map(|(page, rowid, record)| RowRead { origin: Origin::Live, page: *page, rowid: *rowid, cells: record.clone() }).collect();
    schema_rows.extend(schema.recovered.iter().map(|(page, rowid, record)| RowRead { origin: Origin::Deleted, page: *page, rowid: Some(*rowid), cells: record.clone() }));
    opened.members.push(table_member(&schema_def, 1, &schema_rows, &schema.pages, &[], &[], &db_fields));
    for (t, table) in tables.iter().enumerate() {
        let mut rows: Vec<RowRead> = table.rows.iter().map(|r| RowRead { origin: r.origin, page: r.page, rowid: r.rowid, cells: r.cells.clone() }).collect();
        let mut all_ranks: Vec<Vec<u32>> = ranks[t].clone();
        for orphan in &orphans[t] {
            rows.push(RowRead { origin: orphan.origin, page: orphan.page, rowid: orphan.rowid, cells: orphan.cells.clone() });
            all_ranks.push(vec![0; table.indexes.len()]);
        }
        let index_names: Vec<&str> = table.indexes.iter().map(|&k| indexes[k].def.name.as_str()).collect();
        opened.members.push(table_member(&table.def, table.rootpage, &rows, &table.pages, &index_names, &all_ranks, &db_fields));
    }
    for index in &indexes {
        let table = by_table.get(&index.def.table).map(|&t| &tables[t].def);
        opened.members.push(index_member(index, table, &db_fields));
    }
    if !unmatched.is_empty() {
        opened.members.push(free_member(&unmatched, &db_fields));
    }
    Ok(opened)
}

/// The cells of a record placed in declared column order: the rowid alias
/// filled from the rowid, a `WITHOUT ROWID` table's key columns moved back
/// from the front, a column the record predates given its default.
fn placed(def: &TableDef, stored: &[usize], rowid: Option<i64>, record: Vec<Value>) -> Vec<Value> {
    if def.columns.is_empty() {
        return record;
    }
    let mut cells: Vec<Value> = def.columns.iter().map(|c| c.default.clone()).collect();
    let mut values = record.into_iter();
    for &column in stored {
        match values.next() {
            Some(value) => cells[column] = value,
            None => break,
        }
    }
    if let Some(alias) = def.rowid_alias
        && let Some(rowid) = rowid
    {
        cells[alias] = Value::Int(rowid);
    }
    cells
}

/// The bytes that identify a row: its rowid, or its primary-key cells in key
/// order for a `WITHOUT ROWID` table.
fn row_key(def: &TableDef, row: &RowRead) -> Vec<u8> {
    let mut out = Vec::new();
    if def.without_rowid {
        for k in def.keys() {
            if let Some(v) = row.cells.get(k) {
                rows::write_cell(&mut out, v);
            }
        }
    } else if let Some(rowid) = row.rowid {
        rows::write_cell(&mut out, &Value::Int(rowid));
    }
    out
}

/// How an index entry names its row: the rowid at the end of the record, or,
/// for a `WITHOUT ROWID` table, the primary-key cells, each taken from the
/// index's own columns where it is among them and from the record's tail
/// otherwise.
fn entry_key_of<'d>(def: &'d TableDef, index: &'d IndexDef) -> impl Fn(&[Value]) -> Option<Vec<u8>> + 'd {
    let keys = def.keys();
    move |record: &[Value]| {
        let mut out = Vec::new();
        if def.without_rowid {
            let mut tail = index.columns.len();
            for &k in &keys {
                let name = &def.columns[k].name;
                let value = match index.columns.iter().position(|c| c.as_deref().is_some_and(|c| c.eq_ignore_ascii_case(name))) {
                    Some(p) => record.get(p)?,
                    None => {
                        let v = record.get(tail)?;
                        tail += 1;
                        v
                    }
                };
                rows::write_cell(&mut out, value);
            }
        } else {
            match record.last()? {
                Value::Int(_) => rows::write_cell(&mut out, record.last()?),
                _ => return None,
            }
        }
        Some(out)
    }
}

/// An orphan entry as a row: the index's named columns placed, the rest
/// `NULL`.
fn orphan_cells(def: &TableDef, index: &IndexDef, record: &[Value]) -> Vec<Value> {
    let mut cells: Vec<Value> = def.columns.iter().map(|_| Value::Null).collect();
    for (p, column) in index.columns.iter().enumerate() {
        if let Some(name) = column
            && let Some(c) = def.columns.iter().position(|col| col.name.eq_ignore_ascii_case(name))
            && let Some(value) = record.get(p)
        {
            cells[c] = value.clone();
        }
    }
    cells
}

/// What the header says of the database, carried by every member.
fn database_fields(h: &FileHeader) -> Vec<Field> {
    vec![
        Field::int("page_size", h.page_size as u64),
        Field::text("encoding", h.encoding.name()),
        Field::text("journal", if h.wal { "wal" } else { "rollback" }),
        Field::int("pages", h.pages),
        Field::int("freelist", h.freelist_pages),
    ]
}

fn joined(names: impl Iterator<Item = String>) -> String {
    names.collect::<Vec<_>>().join(",")
}

/// The b-tree's depth: how many pages from the root to the deepest leaf.
fn depth_of(pages: &[Page]) -> u32 {
    let parents: HashMap<u32, u32> = pages.iter().map(|p| (p.number, p.parent)).collect();
    let mut deepest = 0;
    for leaf in pages.iter().filter(|p| !p.interior) {
        let mut depth = 1;
        let mut at = leaf.parent;
        while at != 0 && depth < 64 {
            depth += 1;
            let Some(&parent) = parents.get(&at) else { break };
            at = parent;
        }
        deepest = deepest.max(depth);
    }
    deepest
}

fn table_member(def: &TableDef, rootpage: u32, rows: &[RowRead], pages: &[Page], index_names: &[&str], ranks: &[Vec<u32>], db_fields: &[Field]) -> Member {
    let header = Header {
        kind: StreamKind::Table,
        table: def.name.clone(),
        rowids: !def.without_rowid,
        columns: def.columns.iter().map(|c| Column { name: c.name.clone(), declared: c.declared.clone(), pk: c.pk }).collect(),
        indexes: index_names.iter().map(|n| (*n).to_string()).collect(),
        pages: pages.to_vec().into(),
        rows: 0,
    };
    let mut writer = Writer::new(&header);
    let none = vec![0u32; index_names.len()];
    for (i, row) in rows.iter().enumerate() {
        let row_ranks = match ranks.get(i) {
            Some(ranks) => ranks,
            None => &none,
        };
        writer.row(row.origin, true, row.page, row_ranks, if def.without_rowid { None } else { row.rowid }, &row.cells);
    }
    let live = rows.iter().filter(|r| r.origin == Origin::Live).count();
    let deleted = rows.iter().filter(|r| r.origin == Origin::Deleted).count();
    let orphans = rows.iter().filter(|r| r.origin == Origin::Orphan).count();
    let mut fields = db_fields.to_vec();
    fields.push(Field::text("table", def.name.clone()));
    fields.push(Field::text("columns", joined(def.columns.iter().map(|c| c.name.clone()))));
    fields.push(Field::text("declared", joined(def.columns.iter().map(|c| c.declared.clone()))));
    fields.push(Field::int("rows", live as u64));
    fields.push(Field::int("deleted", deleted as u64));
    fields.push(Field::int("orphans", orphans as u64));
    fields.push(Field::text("indexes", index_names.join(",")));
    fields.push(Field::flag("without_rowid", def.without_rowid));
    fields.push(Field::int("rootpage", rootpage));
    fields.push(Field::int("tree_pages", pages.len() as u64));
    fields.push(Field::int("depth", depth_of(pages)));
    Member { path: def.name.clone(), bytes: writer.finish().into(), fields }
}

fn index_member(index: &IndexRead, table: Option<&TableDef>, db_fields: &[Field]) -> Member {
    let without_rowid = table.is_some_and(|t| t.without_rowid);
    let columns: Vec<Column> = match (without_rowid, table) {
        (true, Some(t)) => t.keys().into_iter().map(|k| Column { name: t.columns[k].name.clone(), declared: t.columns[k].declared.clone(), pk: t.columns[k].pk }).collect(),
        _ => Vec::new(),
    };
    let header = Header { kind: StreamKind::Index, table: index.def.name.clone(), rowids: !without_rowid, columns, indexes: Vec::new(), pages: index.pages.clone().into(), rows: 0 };
    let key_of = table.map(|t| entry_key_of(t, &index.def));
    let key_width = index.def.columns.len();
    let mut writer = Writer::new(&header);
    let mut previous: Option<Vec<u8>> = None;
    for (page, record) in &index.entries {
        let width = if key_width > 0 {
            key_width.min(record.len())
        } else if without_rowid {
            record.len()
        } else {
            record.len().saturating_sub(1)
        };
        let mut key = Vec::new();
        for v in record.iter().take(width) {
            rows::write_cell(&mut key, v);
        }
        let new_key = previous.as_ref() != Some(&key);
        previous = Some(key);
        if without_rowid {
            // The row's key cells; the whole entry where the key cannot be
            // read from the index's columns.
            let cells: Vec<Value> = match key_of.as_ref().and_then(|f| f(record)) {
                Some(bytes) => {
                    let mut out = Vec::new();
                    let mut at = 0;
                    while at < bytes.len() {
                        let Some((serial, n)) = rows::read_varint(&bytes, at) else { break };
                        let Some(len) = rows::serial_len(serial) else { break };
                        out.push(rows::cell_value(serial, &bytes[at + n..at + n + len]));
                        at += n + len;
                    }
                    out
                }
                None => record.clone(),
            };
            writer.row(Origin::Live, new_key, *page, &[], None, &cells);
        } else {
            let rowid = match record.last() {
                Some(Value::Int(i)) => *i,
                _ => 0,
            };
            writer.row(Origin::Live, new_key, *page, &[], Some(rowid), &[]);
        }
    }
    let mut fields = db_fields.to_vec();
    fields.push(Field::text("index", index.def.name.clone()));
    fields.push(Field::text("table", index.def.table.clone()));
    fields.push(Field::text("columns", joined(index.def.columns.iter().map(|c| c.clone().unwrap_or_else(|| "(expression)".to_string())))));
    fields.push(Field::int("entries", index.entries.len() as u64));
    fields.push(Field::flag("unique", index.def.unique));
    fields.push(Field::flag("partial", index.def.partial));
    fields.push(Field::int("rootpage", index.rootpage));
    fields.push(Field::int("tree_pages", index.pages.len() as u64));
    Member { path: index.def.name.clone(), bytes: writer.finish().into(), fields }
}

fn free_member(records: &[(u32, i64, Vec<Value>)], db_fields: &[Field]) -> Member {
    let header = Header { kind: StreamKind::Free, table: "sqlite_free".to_string(), rowids: true, columns: Vec::new(), indexes: Vec::new(), pages: Vec::new().into(), rows: 0 };
    let mut writer = Writer::new(&header);
    for (page, rowid, record) in records {
        writer.row(Origin::Deleted, true, *page, &[], Some(*rowid), record);
    }
    let mut fields = db_fields.to_vec();
    fields.push(Field::int("rows", records.len() as u64));
    Member { path: "sqlite_free".to_string(), bytes: writer.finish().into(), fields }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::PathBuf;

    use super::{members, parse_create_index, parse_create_table, sql_tokens};
    use crate::rows::{self, Origin, StreamKind, Value};

    #[test]
    fn sql_tokens_read_quotes_comments_and_punctuation() {
        let toks = sql_tokens("CREATE TABLE \"a b\"(x INT, -- note\n [y] VARCHAR(20) DEFAULT 'it''s') /* c */ WITHOUT ROWID");
        let texts: Vec<&str> = toks.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(texts, ["CREATE", "TABLE", "a b", "(", "x", "INT", ",", "y", "VARCHAR", "(", "20", ")", "DEFAULT", "it's", ")", "WITHOUT", "ROWID"]);
        assert!(toks[2].quoted && !toks[2].literal);
        assert!(toks[13].literal);
    }

    #[test]
    fn a_create_table_statement_gives_its_columns_keys_and_alias() {
        let def = parse_create_table("CREATE TABLE user(uid INTEGER PRIMARY KEY, login TEXT UNIQUE, pw TEXT, cap TEXT, score REAL DEFAULT -1.5, n INT DEFAULT 3)").expect("a table");
        assert_eq!(def.name, "user");
        let names: Vec<&str> = def.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["uid", "login", "pw", "cap", "score", "n"]);
        assert_eq!(def.columns[0].declared, "INTEGER");
        assert_eq!(def.columns[0].pk, 1);
        assert_eq!(def.rowid_alias, Some(0));
        assert!(!def.without_rowid);
        assert_eq!(def.columns[4].default, Value::Real(-1.5));
        assert_eq!(def.columns[5].default, Value::Int(3));
        assert_eq!(def.constraints, [vec!["uid".to_string()], vec!["login".to_string()]]);
    }

    #[test]
    fn a_without_rowid_table_puts_its_key_first_in_the_record() {
        let def = parse_create_table("CREATE TABLE config(\n  name TEXT PRIMARY KEY NOT NULL,\n  value CLOB,\n  mtime DATE,\n  CHECK( typeof(name)='text' AND length(name)>=1 )\n) WITHOUT ROWID").expect("a table");
        assert!(def.without_rowid);
        assert_eq!(def.rowid_alias, None);
        assert_eq!(def.stored(), [0, 1, 2]);
        let two = parse_create_table("CREATE TABLE plink(pid INTEGER, cid INTEGER, isprim BOOLEAN, mtime DATETIME, baseid INTEGER, PRIMARY KEY(pid, cid)) WITHOUT ROWID").expect("a table");
        assert_eq!(two.keys(), [0, 1]);
        assert_eq!(two.stored(), [0, 1, 2, 3, 4]);
        let tail = parse_create_table("CREATE TABLE t(a, b, c, PRIMARY KEY(c, a)) WITHOUT ROWID").expect("a table");
        assert_eq!(tail.stored(), [2, 0, 1], "key columns first, in key order, then the rest");
    }

    #[test]
    fn quirks_of_the_rowid_alias_and_generated_columns_are_read() {
        let desc = parse_create_table("CREATE TABLE t(id INTEGER PRIMARY KEY DESC, x)").expect("a table");
        assert_eq!(desc.rowid_alias, None, "a column-level DESC key is no alias");
        let int = parse_create_table("CREATE TABLE t(id INT PRIMARY KEY, x)").expect("a table");
        assert_eq!(int.rowid_alias, None, "only the type INTEGER itself is an alias");
        let table_level = parse_create_table("CREATE TABLE t(id INTEGER, x, PRIMARY KEY(id))").expect("a table");
        assert_eq!(table_level.rowid_alias, Some(0));
        let generated = parse_create_table("CREATE TABLE t(a INT, b INT GENERATED ALWAYS AS (a*2) VIRTUAL, c INT AS (a+1) STORED, d TEXT)").expect("a table");
        assert_eq!(generated.stored(), [0, 2, 3]);
        assert_eq!(generated.columns[1].declared, "INT");
        let typed = parse_create_table("CREATE TABLE t(v VARCHAR(20) NOT NULL, u UNSIGNED BIG INT, d DECIMAL(10, 5))").expect("a table");
        assert_eq!(typed.columns[0].declared, "VARCHAR(20)");
        assert_eq!(typed.columns[1].declared, "UNSIGNED BIG INT");
        assert_eq!(typed.columns[2].declared, "DECIMAL(10, 5)");
        assert!(parse_create_table("CREATE VIRTUAL TABLE ftsidx USING fts4(content=\"ftscontent\", title, body)").expect("a table").virtual_table);
        assert_eq!(parse_create_table("CREATE INDEX i ON t(a)"), None);
    }

    #[test]
    fn a_create_index_statement_gives_its_columns() {
        let index = parse_create_index("CREATE UNIQUE INDEX IF NOT EXISTS main.event_i1 ON event(objid, mtime DESC) WHERE objid > 0").expect("an index");
        assert_eq!(index.name, "event_i1");
        assert_eq!(index.table, "event");
        assert_eq!(index.columns, [Some("objid".to_string()), Some("mtime".to_string())]);
        assert!(index.unique && index.partial);
        let expression = parse_create_index("CREATE INDEX i ON t(lower(name), b)").expect("an index");
        assert_eq!(expression.columns, [None, Some("b".to_string())]);
        assert_eq!(parse_create_index("CREATE TABLE t(a)"), None);
    }

    /// The corpus's directory: `TREX_CORPUS`, or target/corpus under the
    /// crate, where tools/fetch_corpus.py puts it.
    fn corpus_dir() -> PathBuf {
        match std::env::var_os("TREX_CORPUS") {
            Some(dir) => PathBuf::from(dir),
            None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("corpus"),
        }
    }

    /// The databases the corpus holds: the source, its directory, the file
    /// inside it.
    const DATABASES: [(&str, &str, &str); 10] = [
        ("file-type", "file-type-7702ad1", "fixture/fixture.sqlite"),
        ("sqlite-demo01", "sqlite-demo01-c87c1f6575", "demo01.db"),
        ("sqlite-multilinetext", "sqlite-multilinetext-c87c1f6575", "multilinetext.db"),
        ("sqlite-ssb", "sqlite-ssb-c87c1f6575", "ssb-small.db"),
        ("sqlite-kjv-u8", "sqlite-kjv-u8-c87c1f6575", "kjvbible-u8.db"),
        ("sqlite-kjv-u16be", "sqlite-kjv-u16be-c87c1f6575", "kjvbible-u16be.db"),
        ("sqlite-manyblobs", "sqlite-manyblobs-c87c1f6575", "manyblobs-512.db"),
        ("sqlite-wal-be", "sqlite-wal-be-c87c1f6575", "bigendianwal.db"),
        ("sqlite-wal-le", "sqlite-wal-le-c87c1f6575", "littleendianwal.db"),
        ("chinook", "chinook-v1.4.5", "Chinook_Sqlite.sqlite"),
    ];

    /// A corpus database and the engine's dump of it, from
    /// tools/sqlite_oracle.py; either absent, the test fails naming the
    /// fetch step.
    fn database(source: &str, dir: &str, file: &str) -> (Vec<u8>, String) {
        let root = corpus_dir();
        let path = root.join(dir).join(file);
        let name = file.rsplit('/').next().expect("a file name");
        let dump = root.join("oracle").join(source).join(format!("{name}.dump"));
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) => panic!("{}: {e}; run `python tools/fetch_corpus.py`", path.display()),
        };
        let text = match std::fs::read_to_string(&dump) {
            Ok(text) => text,
            Err(e) => panic!("{}: {e}; run `python tools/fetch_corpus.py`", dump.display()),
        };
        (bytes, text)
    }

    /// A cell as the dump writes it.
    #[derive(Debug, PartialEq)]
    enum Cell {
        Null,
        Int(i64),
        Real(u64),
        Text(String),
        Blob(usize, u32),
    }

    fn unescaped(s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        let mut chars = s.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        }
        out
    }

    fn cell(field: &str) -> Cell {
        match field.as_bytes().first() {
            Some(b'n') => Cell::Null,
            Some(b'i') => Cell::Int(field[1..].parse().expect("an integer")),
            Some(b'r') => Cell::Real(u64::from_str_radix(&field[1..], 16).expect("the bits of a real")),
            Some(b't') => Cell::Text(unescaped(&field[1..])),
            Some(b'b') => {
                let (len, crc) = field[1..].split_once(':').expect("a length and a CRC");
                Cell::Blob(len.parse().expect("a length"), u32::from_str_radix(crc, 16).expect("a CRC"))
            }
            _ => panic!("{field:?}: no dump cell"),
        }
    }

    fn same(cell: &Cell, value: &Value) -> bool {
        match (cell, value) {
            (Cell::Null, Value::Null) => true,
            (Cell::Int(a), Value::Int(b)) => a == b,
            (Cell::Real(bits), Value::Real(r)) => *bits == r.to_bits(),
            (Cell::Text(a), Value::Text(b)) => a == b,
            (Cell::Blob(len, crc), Value::Blob(b)) => b.len() == *len && crate::inflate::crc32(b) == *crc,
            _ => false,
        }
    }

    struct DumpIndex {
        name: String,
        entries: Vec<Vec<Cell>>,
    }

    struct DumpTable {
        name: String,
        without_rowid: bool,
        virtual_table: bool,
        columns: Vec<(String, String, u32)>,
        rows: Vec<(Option<i64>, Vec<Cell>)>,
        indexes: Vec<DumpIndex>,
    }

    fn parse_dump(text: &str) -> Vec<DumpTable> {
        let mut tables: Vec<DumpTable> = Vec::new();
        for line in text.lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            match fields[0] {
                "db" | "indexcolumn" => {}
                "table" => tables.push(DumpTable {
                    name: unescaped(fields[1]),
                    without_rowid: fields[2] == "without_rowid=1",
                    virtual_table: fields[5] == "virtual=1",
                    columns: Vec::new(),
                    rows: Vec::new(),
                    indexes: Vec::new(),
                }),
                "column" => {
                    let pk = if fields[3] == "-" { 0 } else { fields[3].parse().expect("a key position") };
                    tables.last_mut().expect("a table").columns.push((unescaped(fields[1]), unescaped(fields[2]), pk));
                }
                "row" => {
                    let rowid = if fields[1] == "-" { None } else { Some(fields[1].parse().expect("a rowid")) };
                    tables.last_mut().expect("a table").rows.push((rowid, fields[2..].iter().map(|f| cell(f)).collect()));
                }
                "index" => tables.last_mut().expect("a table").indexes.push(DumpIndex { name: unescaped(fields[1]), entries: Vec::new() }),
                "entry" => tables.last_mut().expect("a table").indexes.last_mut().expect("an index").entries.push(fields[1..].iter().map(|f| cell(f)).collect()),
                other => panic!("{other:?}: an unknown dump line"),
            }
        }
        tables
    }

    /// Every database the corpus holds reads as Python's sqlite3 reads it:
    /// each table's columns and rows cell for cell, in the b-tree's order,
    /// each index's entries in index order, and each row's rank in each
    /// index; no index entry is an orphan.
    #[test]
    fn every_corpus_database_reads_as_the_engine_reads_it() {
        for (source, dir, file) in DATABASES {
            let (bytes, text) = database(source, dir, file);
            let opened = members(&bytes).unwrap_or_else(|e| panic!("{file}: {e}"));
            assert!(opened.errors.is_empty(), "{file}: {}", opened.errors.join("\n"));
            let by_path: HashMap<&str, &crate::archive::Member> = opened.members.iter().map(|m| (m.path.as_str(), m)).collect();
            let (schema_header, schema_rows) = rows::parse(&by_path["sqlite_schema"].bytes).expect("the schema stream reads");
            assert_eq!(schema_header.kind, StreamKind::Table);
            let named: Vec<String> = schema_rows.iter().filter(|r| r.row.origin == Origin::Live).map(|r| match &r.row.cells[1] {
                Value::Text(name) => name.clone(),
                other => panic!("{file}: a schema name of {other:?}"),
            }).collect();
            let dump = parse_dump(&text);
            let mut checked = 0;
            for table in dump.iter().filter(|t| !t.virtual_table) {
                assert!(named.contains(&table.name), "{file}: the schema member names no {}", table.name);
                let member = by_path.get(table.name.as_str()).unwrap_or_else(|| panic!("{file}: no member {}", table.name));
                let (header, read) = rows::parse(&member.bytes).unwrap_or_else(|e| panic!("{file}/{}: {e}", table.name));
                assert_eq!(header.kind, StreamKind::Table);
                assert_eq!(header.rowids, !table.without_rowid, "{file}/{}", table.name);
                let columns: Vec<(String, String, u32)> = header.columns.iter().map(|c| (c.name.clone(), c.declared.clone(), c.pk)).collect();
                assert_eq!(columns, table.columns, "{file}/{}: the columns", table.name);
                let live: Vec<&rows::RowAt> = read.iter().filter(|r| r.row.origin == Origin::Live).collect();
                assert_eq!(live.len(), table.rows.len(), "{file}/{}: the row count", table.name);
                for (i, (row, (rowid, cells))) in live.iter().zip(&table.rows).enumerate() {
                    assert_eq!(row.row.rowid, *rowid, "{file}/{}: row {i}'s rowid", table.name);
                    assert_eq!(row.row.cells.len(), cells.len(), "{file}/{}: row {i}'s cell count", table.name);
                    for (k, (want, got)) in cells.iter().zip(&row.row.cells).enumerate() {
                        assert!(same(want, got), "{file}/{}: row {i} cell {k} ({}): {want:?} against {got:?}", table.name, table.columns[k].0);
                    }
                }
                assert!(read.iter().all(|r| r.row.origin != Origin::Orphan), "{file}/{}: an orphan index entry", table.name);
                let rows_field = member.fields.iter().find(|f| f.name == "rows").expect("a rows field");
                assert_eq!(rows_field.shown(), format!("rows={}", table.rows.len()));
                assert_eq!(header.indexes.len(), table.indexes.len(), "{file}/{}: the index count", table.name);
                for index in &table.indexes {
                    let slot = header.indexes.iter().position(|n| *n == index.name).unwrap_or_else(|| panic!("{file}/{}: no rank slot for {}", table.name, index.name));
                    let member = by_path.get(index.name.as_str()).unwrap_or_else(|| panic!("{file}: no member {}", index.name));
                    let (index_header, entries) = rows::parse(&member.bytes).unwrap_or_else(|e| panic!("{file}/{}: {e}", index.name));
                    assert_eq!(index_header.kind, StreamKind::Index);
                    assert_eq!(entries.len(), index.entries.len(), "{file}/{}: the entry count", index.name);
                    let mut rank_of: HashMap<Vec<u8>, u32> = HashMap::new();
                    for (rank, (entry, want)) in entries.iter().zip(&index.entries).enumerate() {
                        let mut key = Vec::new();
                        if table.without_rowid {
                            assert_eq!(entry.row.cells.len(), want.len(), "{file}/{}: entry {rank}", index.name);
                            for (w, g) in want.iter().zip(&entry.row.cells) {
                                assert!(same(w, g), "{file}/{}: entry {rank}: {w:?} against {g:?}", index.name);
                                rows::write_cell(&mut key, g);
                            }
                        } else {
                            let rowid = entry.row.rowid.expect("a reference carries a rowid");
                            assert!(same(&want[0], &Value::Int(rowid)), "{file}/{}: entry {rank}: {:?} against {rowid}", index.name, want[0]);
                            rows::write_cell(&mut key, &Value::Int(rowid));
                        }
                        rank_of.insert(key, rank as u32 + 1);
                    }
                    for row in &live {
                        let mut key = Vec::new();
                        if table.without_rowid {
                            for (c, column) in header.columns.iter().enumerate() {
                                if column.pk > 0 {
                                    rows::write_cell(&mut key, &row.row.cells[c]);
                                }
                            }
                        } else {
                            rows::write_cell(&mut key, &Value::Int(row.row.rowid.expect("a rowid")));
                        }
                        let want = match rank_of.get(&key) {
                            Some(&rank) => rank,
                            None => 0,
                        };
                        assert_eq!(row.row.ranks[slot], want, "{file}/{}: the rank of row {:?} in {}", table.name, row.row.rowid, index.name);
                    }
                }
                checked += 1;
            }
            assert!(checked > 0 || file.ends_with("wal.db"), "{file}: no table checked");
        }
    }

    /// The same text in UTF-8 and in UTF-16BE reads to the same cells.
    #[test]
    fn the_bible_reads_the_same_in_utf8_and_utf16be() {
        let (u8_bytes, _) = database("sqlite-kjv-u8", "sqlite-kjv-u8-c87c1f6575", "kjvbible-u8.db");
        let (u16_bytes, _) = database("sqlite-kjv-u16be", "sqlite-kjv-u16be-c87c1f6575", "kjvbible-u16be.db");
        let a = members(&u8_bytes).expect("reads");
        let b = members(&u16_bytes).expect("reads");
        let names: Vec<&str> = a.members.iter().map(|m| m.path.as_str()).collect();
        assert_eq!(names, b.members.iter().map(|m| m.path.as_str()).collect::<Vec<_>>());
        let mut compared = 0;
        // The schema's root pages and the selftest table's checks differ
        // between the files; the text's live rows do not.
        for (x, y) in a.members.iter().zip(&b.members).filter(|(x, _)| x.path != "sqlite_schema" && x.path != "selftest") {
            let (_, all_x) = rows::parse(&x.bytes).expect("reads");
            let (_, all_y) = rows::parse(&y.bytes).expect("reads");
            let rows_x: Vec<&rows::RowAt> = all_x.iter().filter(|r| r.row.origin == Origin::Live).collect();
            let rows_y: Vec<&rows::RowAt> = all_y.iter().filter(|r| r.row.origin == Origin::Live).collect();
            assert_eq!(rows_x.len(), rows_y.len(), "{}", x.path);
            for (r, s) in rows_x.iter().zip(&rows_y) {
                assert_eq!(r.row.rowid, s.row.rowid, "{}", x.path);
                assert_eq!(r.row.cells, s.row.cells, "{}", x.path);
                compared += 1;
            }
        }
        assert!(compared > 31_000, "{compared} rows compared; the text has 31102 verses");
    }
}
