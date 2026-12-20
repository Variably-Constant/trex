//! PLY files: elements of records, each record its properties' values.
//!
//! A PLY file opens with a text header: `ply`, a `format` line naming
//! `ascii`, `binary_little_endian` or `binary_big_endian` and a version, any
//! `comment` and `obj_info` lines, then for each element its line,
//! `element <name> <count>`, and its property lines,
//! `property <type> <name>`, a list property written as
//! `property list <count type> <item type> <name>`, and last `end_header`.
//! The body follows: each element's records in turn, each record its
//! properties' values in order, a list its count and then that many items. An
//! ASCII body writes the values as numbers between whitespace; a binary body
//! writes each value in its type's bytes, in the byte order the format names.
//! The types are `char`, `uchar`, `short`, `ushort`, `int`, `uint`, `float`
//! and `double`, or the same by their sizes, `int8` through `float64`.
//!
//! A mesh writes a `vertex` element whose `x`, `y` and `z` place each vertex
//! and a `face` element whose list property, `vertex_indices` or
//! `vertex_index`, names each face's vertices by their records.
//!
//! A reading keeps where each value is written and never a copy of it: a
//! binary record of scalars follows from its index, a binary record with
//! lists keeps where it starts, and an ASCII value keeps its span.

use crate::mesh::Written;
use crate::spill::ReadError;

/// How the body writes its values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Ascii,
    BinaryLittle,
    BinaryBig,
}

/// A value's type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scalar {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

impl Scalar {
    /// The type a header names, by its name or by its size.
    fn named(name: &[u8]) -> Option<Scalar> {
        Some(match name {
            b"char" | b"int8" => Scalar::I8,
            b"uchar" | b"uint8" => Scalar::U8,
            b"short" | b"int16" => Scalar::I16,
            b"ushort" | b"uint16" => Scalar::U16,
            b"int" | b"int32" => Scalar::I32,
            b"uint" | b"uint32" => Scalar::U32,
            b"float" | b"float32" => Scalar::F32,
            b"double" | b"float64" => Scalar::F64,
            _ => return None,
        })
    }

    /// The bytes a binary value of the type takes.
    #[must_use]
    pub fn bytes(self) -> usize {
        match self {
            Scalar::I8 | Scalar::U8 => 1,
            Scalar::I16 | Scalar::U16 => 2,
            Scalar::I32 | Scalar::U32 | Scalar::F32 => 4,
            Scalar::F64 => 8,
        }
    }

    /// Whether the type is an integer, as a list's count must be.
    #[must_use]
    pub fn is_integer(self) -> bool {
        !matches!(self, Scalar::F32 | Scalar::F64)
    }

    /// The binary value at `at` of `b`, big-endian where `big`; `None` where
    /// `b` ends before its last byte.
    #[must_use]
    pub fn read(self, b: &[u8], at: usize, big: bool) -> Option<Written<'static>> {
        let bytes = b.get(at..at + self.bytes())?;
        let mut raw = 0u64;
        if big {
            for &byte in bytes {
                raw = (raw << 8) | u64::from(byte);
            }
        } else {
            for &byte in bytes.iter().rev() {
                raw = (raw << 8) | u64::from(byte);
            }
        }
        Some(match self {
            Scalar::I8 => Written::Signed(i64::from(raw as u8 as i8)),
            Scalar::U8 | Scalar::U16 | Scalar::U32 => Written::Unsigned(raw),
            Scalar::I16 => Written::Signed(i64::from(raw as u16 as i16)),
            Scalar::I32 => Written::Signed(i64::from(raw as u32 as i32)),
            Scalar::F32 => Written::F32(raw as u32),
            Scalar::F64 => Written::F64(raw),
        })
    }
}

/// A property's content: one value, or a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Scalar(Scalar),
    List { count: Scalar, item: Scalar },
}

/// One property of an element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Property {
    pub name: String,
    pub kind: Kind,
}

/// Where an element's records are.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Records {
    /// Binary records of scalars, record `k` at `start + k * stride`.
    Stride(usize),
    /// Binary records with lists: where each starts, and one more where the
    /// last ends.
    Starts(Vec<usize>),
    /// ASCII records: the index of each one's first value in the values
    /// table, and one more past the last.
    Values(Vec<usize>),
}

/// One element: its name, its records' count and properties, and its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Element {
    pub name: String,
    pub count: usize,
    pub properties: Vec<Property>,
    pub start: usize,
    pub end: usize,
    records: Records,
}

impl Element {
    /// The index of the property named `name`.
    #[must_use]
    pub fn property(&self, name: &str) -> Option<usize> {
        self.properties.iter().position(|p| p.name == name)
    }
}

/// A PLY file as read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ply {
    pub format: Format,
    pub version: String,
    /// Where the body starts, past `end_header` and its line end.
    pub body: usize,
    /// The text of each `comment` and `obj_info` line.
    pub comments: Vec<(usize, usize)>,
    pub elements: Vec<Element>,
    /// How many bytes the read covered.
    pub read: usize,
    /// An ASCII body's values, each the span of its text, in order.
    values: Vec<(usize, usize)>,
}

impl Ply {
    /// The element named `name`.
    #[must_use]
    pub fn element(&self, name: &str) -> Option<usize> {
        self.elements.iter().position(|e| e.name == name)
    }

    /// The bytes of record `k` of element `e`: a binary record's, or an ASCII
    /// record's from its first value to its last.
    #[must_use]
    pub fn record(&self, e: usize, k: usize) -> (usize, usize) {
        let element = &self.elements[e];
        match &element.records {
            Records::Stride(stride) => (element.start + k * stride, element.start + (k + 1) * stride),
            Records::Starts(starts) => (starts[k], starts[k + 1]),
            Records::Values(first) => match first[k + 1].checked_sub(1) {
                Some(last) if last >= first[k] => (self.values[first[k]].0, self.values[last].1),
                Some(_) | None => (element.start, element.start),
            },
        }
    }

    /// How many values record `k` of element `e` writes, a list's count among
    /// them.
    #[must_use]
    pub fn values_in(&self, b: &[u8], e: usize, k: usize) -> usize {
        let element = &self.elements[e];
        match &element.records {
            Records::Values(first) => first[k + 1] - first[k],
            Records::Stride(_) => element.properties.len(),
            Records::Starts(_) => (0..element.properties.len())
                .map(|p| match element.properties[p].kind {
                    Kind::Scalar(_) => 1,
                    Kind::List { .. } => 1 + self.list(b, e, k, p).len(),
                })
                .sum(),
        }
    }

    /// Scalar property `p` of record `k` of element `e`, as written.
    ///
    /// # Panics
    ///
    /// Property `p` is a list, or the record or the property is past the
    /// element's.
    #[must_use]
    pub fn value<'a>(&self, b: &'a [u8], e: usize, k: usize, p: usize) -> Written<'a> {
        let (at, items) = self.walk_to(b, e, k, p);
        assert!(items.is_none(), "property {p} is a list");
        at
    }

    /// The items of list property `p` of record `k` of element `e`, as
    /// written.
    ///
    /// # Panics
    ///
    /// Property `p` is a scalar, or the record or the property is past the
    /// element's.
    #[must_use]
    pub fn list<'a>(&self, b: &'a [u8], e: usize, k: usize, p: usize) -> Vec<Written<'a>> {
        let (_, items) = self.walk_to(b, e, k, p);
        items.expect("the property is a list")
    }

    /// Property `p` of record `k` of element `e`: a scalar's value, or a
    /// list's count with its items. The read checked every value it walks
    /// past, so a value missing here is a record or property past the
    /// element's.
    fn walk_to<'a>(&self, b: &'a [u8], e: usize, k: usize, p: usize) -> (Written<'a>, Option<Vec<Written<'a>>>) {
        let element = &self.elements[e];
        let big = self.format == Format::BinaryBig;
        let text = |i: usize| Written::Text(&b[self.values[i].0..self.values[i].1]);
        match &element.records {
            Records::Values(first) => {
                let mut v = first[k];
                for (q, property) in element.properties.iter().enumerate() {
                    match property.kind {
                        Kind::Scalar(_) if q == p => return (text(v), None),
                        Kind::Scalar(_) => v += 1,
                        Kind::List { .. } => {
                            let n = ascii_count(b, self.values[v]).expect("a list count the read checked");
                            if q == p {
                                return (text(v), Some((v + 1..v + 1 + n).map(text).collect()));
                            }
                            v += 1 + n;
                        }
                    }
                }
                panic!("property {p} is past element {e}'s");
            }
            Records::Stride(stride) => {
                let mut at = element.start + k * stride;
                for (q, property) in element.properties.iter().enumerate() {
                    let scalar = match property.kind {
                        Kind::Scalar(scalar) => scalar,
                        Kind::List { .. } => panic!("a stride is kept only for records of scalars"),
                    };
                    if q == p {
                        return (scalar.read(b, at, big).expect("a value the read checked"), None);
                    }
                    at += scalar.bytes();
                }
                panic!("property {p} is past element {e}'s");
            }
            Records::Starts(starts) => {
                let mut at = starts[k];
                for (q, property) in element.properties.iter().enumerate() {
                    match property.kind {
                        Kind::Scalar(scalar) => {
                            if q == p {
                                return (scalar.read(b, at, big).expect("a value the read checked"), None);
                            }
                            at += scalar.bytes();
                        }
                        Kind::List { count, item } => {
                            let written = count.read(b, at, big).expect("a list count the read checked");
                            let n = binary_count(written).expect("a list count the read checked");
                            if q == p {
                                let first = at + count.bytes();
                                let items = (0..n).map(|i| item.read(b, first + i * item.bytes(), big).expect("an item the read checked")).collect();
                                return (written, Some(items));
                            }
                            at += count.bytes() + n * item.bytes();
                        }
                    }
                }
                panic!("property {p} is past element {e}'s");
            }
        }
    }
}

/// A binary list count's value.
///
/// # Errors
///
/// A count that is negative, or past what fits in a `usize`, or not an integer.
fn binary_count(written: Written<'_>) -> Result<usize, String> {
    match written {
        Written::Unsigned(n) => usize::try_from(n).map_err(|why| format!("a list count of {n}: {why}")),
        Written::Signed(n) => usize::try_from(n).map_err(|why| format!("a list count of {n}: {why}")),
        Written::F32(_) | Written::F64(_) | Written::Text(_) => Err("a list count that is not an integer".to_string()),
    }
}

/// An ASCII list count's value.
///
/// # Errors
///
/// Text that is not a whole number.
fn ascii_count(b: &[u8], (start, end): (usize, usize)) -> Result<usize, String> {
    let text = std::str::from_utf8(&b[start..end]).map_err(|why| format!("a list count at byte {start} that is not UTF-8: {why}"))?;
    text.parse::<usize>().map_err(|why| format!("the list count {text:?} at byte {start} is not a whole number: {why}"))
}

/// Whether `b` opens as a PLY file: `ply` and a line end.
#[must_use]
pub fn opens_as_ply(b: &[u8]) -> bool {
    b.starts_with(b"ply\n") || b.starts_with(b"ply\r\n") || b.starts_with(b"ply\r")
}

/// Why a read stopped, and how far it got first: the end of the header
/// where only the body breaks, 0 where the header does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    pub why: String,
    pub reached: usize,
}

/// `b` read as a PLY file.
///
/// # Errors
///
/// No PLY header; a header line that does not read, a property before any
/// element, an unknown type, a list counted by a float; a body that ends
/// before the records the header counts, a value that is not a number, or a
/// list count that is not a whole number; each naming the byte where it
/// breaks, as [`ReadError::Invalid`].
pub fn read(b: &[u8]) -> Result<Ply, ReadError> {
    read_ply(b).map_err(|fault| ReadError::Invalid(fault.why))
}

/// What a reading of `b` carries of the PLY file it is: its `encoding` in
/// the header's own word, `ascii`, `binary_little_endian` or
/// `binary_big_endian`, how many `vertices` and `faces` its `vertex` and
/// `face` elements count, and how many `elements` its header declares.
///
/// # Errors
///
/// What [`read`] refuses.
pub fn fields(b: &[u8]) -> Result<Vec<crate::detect::Field>, ReadError> {
    Ok(read(b)?.fields())
}

impl Ply {
    /// The fields [`fields`] gives for the file read as `self`.
    #[must_use]
    pub fn fields(&self) -> Vec<crate::detect::Field> {
        use crate::detect::Field;
        let encoding = match self.format {
            Format::Ascii => "ascii",
            Format::BinaryLittle => "binary_little_endian",
            Format::BinaryBig => "binary_big_endian",
        };
        let count = |name: &str| self.element(name).map_or(0, |e| self.elements[e].count as u64);
        vec![
            Field::text("encoding", encoding),
            Field::int("vertices", count("vertex")),
            Field::int("faces", count("face")),
            Field::int("elements", self.elements.len() as u64),
        ]
    }
}

/// How far a read of `b` gets: every byte where it reads whole, else the end
/// of the header where only the body breaks, and 0 where the header does.
#[must_use]
pub fn extent(b: &[u8]) -> usize {
    match read_ply(b) {
        Ok(ply) => ply.read,
        Err(fault) => fault.reached,
    }
}

/// What the header says: the format, the version, the comment lines, the
/// elements with their properties, and where the body starts.
struct Header {
    format: Format,
    version: String,
    comments: Vec<(usize, usize)>,
    elements: Vec<(String, usize, Vec<Property>)>,
    body: usize,
}

/// The header of `b`.
fn header(b: &[u8]) -> Result<Header, String> {
    if !opens_as_ply(b) {
        return Err("no `ply` line opens the file".to_string());
    }
    let mut at = 0usize;
    let mut format = None;
    let mut version = String::new();
    let mut comments = Vec::new();
    let mut elements: Vec<(String, usize, Vec<Property>)> = Vec::new();
    loop {
        let Some(line_end) = b[at..].iter().position(|&c| c == b'\n' || c == b'\r').map(|i| at + i) else {
            return Err(format!("the header has no `end_header` before the file ends at byte {}", b.len()));
        };
        let next = if b.get(line_end) == Some(&b'\r') && b.get(line_end + 1) == Some(&b'\n') { line_end + 2 } else { line_end + 1 };
        let line = &b[at..line_end];
        let words: Vec<&[u8]> = line.split(|&c| c == b' ' || c == b'\t').filter(|w| !w.is_empty()).collect();
        match words.first().copied() {
            Some(b"ply") if at == 0 => {}
            Some(b"format") => {
                format = Some(match words.get(1).copied() {
                    Some(b"ascii") => Format::Ascii,
                    Some(b"binary_little_endian") => Format::BinaryLittle,
                    Some(b"binary_big_endian") => Format::BinaryBig,
                    _ => return Err(format!("the format line at byte {at} names no format PLY writes")),
                });
                version = match words.get(2) {
                    Some(v) => String::from_utf8_lossy(v).into_owned(),
                    None => return Err(format!("the format line at byte {at} names no version")),
                };
            }
            Some(b"comment" | b"obj_info") => {
                let skip = line.iter().position(|&c| c == b' ' || c == b'\t').map_or(line.len(), |i| i + 1);
                comments.push((at + skip, line_end));
            }
            Some(b"element") => {
                let (Some(name), Some(count)) = (words.get(1), words.get(2)) else {
                    return Err(format!("the element line at byte {at} needs a name and a count"));
                };
                let count = std::str::from_utf8(count)
                    .map_err(|why| format!("the element count at byte {at} is not text: {why}"))?
                    .parse::<usize>()
                    .map_err(|why| format!("the element count at byte {at} is not a whole number: {why}"))?;
                elements.push((String::from_utf8_lossy(name).into_owned(), count, Vec::new()));
            }
            Some(b"property") => {
                let Some(last) = elements.last_mut() else {
                    return Err(format!("the property at byte {at} comes before any element"));
                };
                let type_of = |word: Option<&&[u8]>| -> Result<Scalar, String> {
                    let word = word.ok_or_else(|| format!("the property at byte {at} ends before its type"))?;
                    Scalar::named(word).ok_or_else(|| format!("the property at byte {at} names {:?}, which is not a PLY type", String::from_utf8_lossy(word)))
                };
                let property = if words.get(1).copied() == Some(b"list") {
                    let count = type_of(words.get(2))?;
                    let item = type_of(words.get(3))?;
                    if !count.is_integer() {
                        return Err(format!("the list at byte {at} is counted by a float"));
                    }
                    let name = words.get(4).ok_or_else(|| format!("the list at byte {at} has no name"))?;
                    Property { name: String::from_utf8_lossy(name).into_owned(), kind: Kind::List { count, item } }
                } else {
                    let scalar = type_of(words.get(1))?;
                    let name = words.get(2).ok_or_else(|| format!("the property at byte {at} has no name"))?;
                    Property { name: String::from_utf8_lossy(name).into_owned(), kind: Kind::Scalar(scalar) }
                };
                last.2.push(property);
            }
            Some(b"end_header") => {
                let format = format.ok_or_else(|| "the header names no format".to_string())?;
                return Ok(Header { format, version, comments, elements, body: next });
            }
            None => {}
            Some(other) => return Err(format!("`{}` at byte {at} is not a header keyword", String::from_utf8_lossy(other))),
        }
        at = next;
    }
}

/// `b` read as a PLY file, or why it does not read and how far it got.
fn read_ply(b: &[u8]) -> Result<Ply, Fault> {
    let head = header(b).map_err(|why| Fault { why, reached: 0 })?;
    let body = head.body;
    let at_body = |why: String| Fault { why, reached: body };
    let big = head.format == Format::BinaryBig;
    let mut at = body;
    let mut values: Vec<(usize, usize)> = Vec::new();
    let mut elements = Vec::with_capacity(head.elements.len());
    let mut words = Words { b, at };
    for (name, count, properties) in head.elements {
        let start = if head.format == Format::Ascii { words.at } else { at };
        // Every record of an element with a property takes a byte at the
        // least, so a count the bytes left cannot hold is refused before a
        // store is made for it.
        let left = b.len() - start;
        if count > 0 && properties.is_empty() {
            return Err(at_body(format!("{name} counts {count} records and names no property")));
        }
        if count > left {
            return Err(at_body(format!("{name} counts {count} records, which the {left} bytes left cannot hold")));
        }
        let records = if head.format == Format::Ascii {
            let mut first = Vec::with_capacity(count + 1);
            for k in 0..count {
                first.push(values.len());
                for property in &properties {
                    match property.kind {
                        Kind::Scalar(_) => values.push(words.number(&name, k).map_err(at_body)?),
                        Kind::List { .. } => {
                            let span = words.number(&name, k).map_err(at_body)?;
                            let n = ascii_count(b, span).map_err(|why| at_body(format!("{name} record {k}: {why}")))?;
                            values.push(span);
                            for _item in 0..n {
                                values.push(words.number(&name, k).map_err(at_body)?);
                            }
                        }
                    }
                }
                // Each record is a line, and the values a line writes past
                // its record's properties, as MeshLab's writer leaves on a
                // face line, are the record's too.
                while let Some(span) = words.on_line(&name, k).map_err(at_body)? {
                    values.push(span);
                }
            }
            first.push(values.len());
            Records::Values(first)
        } else if properties.iter().all(|p| matches!(p.kind, Kind::Scalar(_))) {
            let stride: usize = properties
                .iter()
                .map(|p| match p.kind {
                    Kind::Scalar(s) => s.bytes(),
                    Kind::List { .. } => 0,
                })
                .sum();
            let length = stride.checked_mul(count).ok_or_else(|| at_body(format!("{name}'s {count} records of {stride} bytes overflow a length")))?;
            if b.len() < at + length {
                return Err(at_body(format!("the body ends at byte {} inside {name}, whose {count} records of {stride} bytes run to byte {}", b.len(), at + length)));
            }
            at += length;
            Records::Stride(stride)
        } else {
            let mut starts = Vec::with_capacity(count + 1);
            for k in 0..count {
                starts.push(at);
                for property in &properties {
                    match property.kind {
                        Kind::Scalar(scalar) => at += scalar.bytes(),
                        Kind::List { count: counted, item } => {
                            let written = counted.read(b, at, big).ok_or_else(|| at_body(format!("the body ends at byte {} inside {name} record {k}", b.len())))?;
                            let n = binary_count(written).map_err(|why| at_body(format!("{name} record {k} at byte {at}: {why}")))?;
                            at += counted.bytes() + n * item.bytes();
                        }
                    }
                    if at > b.len() {
                        return Err(at_body(format!("the body ends at byte {} inside {name} record {k}", b.len())));
                    }
                }
            }
            starts.push(at);
            Records::Starts(starts)
        };
        let end = if head.format == Format::Ascii { words.at } else { at };
        elements.push(Element { name, count, properties, start, end, records });
    }
    // An ASCII body's read takes in the whitespace after its last value, the
    // line end that closes the file.
    let read = if head.format == Format::Ascii {
        words.skip_space();
        words.at
    } else {
        at
    };
    Ok(Ply { format: head.format, version: head.version, body, comments: head.comments, elements, read, values })
}

/// A reader of an ASCII body's values, each a run of bytes between
/// whitespace.
struct Words<'a> {
    b: &'a [u8],
    at: usize,
}

impl Words<'_> {
    /// The reader past the whitespace from here.
    fn skip_space(&mut self) {
        while self.b.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
    }

    /// The next value's span, which must be a number, for record `k` of
    /// element `name`.
    fn number(&mut self, name: &str, k: usize) -> Result<(usize, usize), String> {
        self.skip_space();
        let start = self.at;
        while self.b.get(self.at).is_some_and(|c| !c.is_ascii_whitespace()) {
            self.at += 1;
        }
        if self.at == start {
            return Err(format!("the body ends at byte {} inside {name} record {k}", self.b.len()));
        }
        match crate::mesh::text_value(&self.b[start..self.at]) {
            Ok(_value) => Ok((start, self.at)),
            Err(why) => Err(format!("byte {start} of {name} record {k}: {why}")),
        }
    }

    /// The next value's span where the line the reader is on has one
    /// more, which must be a number, for record `k` of element `name`;
    /// `None` at the line's end.
    fn on_line(&mut self, name: &str, k: usize) -> Result<Option<(usize, usize)>, String> {
        let mut at = self.at;
        while self.b.get(at).is_some_and(|&c| c == b' ' || c == b'\t') {
            at += 1;
        }
        match self.b.get(at) {
            Some(c) if !c.is_ascii_whitespace() => self.number(name, k).map(Some),
            Some(_) | None => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Format, extent, read};
    use crate::mesh::Written;

    /// The header of a triangle: three vertices of float coordinates and
    /// one face listing them, the body written as `format` names.
    fn header(format: &str) -> Vec<u8> {
        format!(
            "ply\nformat {format} 1.0\ncomment made by a test\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nelement face 1\nproperty list uchar int vertex_indices\nend_header\n"
        )
        .into_bytes()
    }

    /// The triangle in a binary body, little- or big-endian.
    fn binary(big: bool) -> Vec<u8> {
        let mut b = header(if big { "binary_big_endian" } else { "binary_little_endian" });
        for vertex in [[0.0f32, 0.0, 0.0], [1.5, 0.0, 0.0], [0.0, -2.0, 0.0]] {
            for c in vertex {
                b.extend_from_slice(&if big { c.to_be_bytes() } else { c.to_le_bytes() });
            }
        }
        b.push(3);
        for i in [0i32, 1, 2] {
            b.extend_from_slice(&if big { i.to_be_bytes() } else { i.to_le_bytes() });
        }
        b
    }

    /// An ASCII body keeps each value as the text it writes.
    #[test]
    fn an_ascii_body_keeps_each_value_as_its_text() {
        let mut b = header("ascii");
        b.extend_from_slice(b"0 0 0\n1.5 0 0\n0 -2 0\n3 0 1 2\n");
        let ply = read(&b).expect("an ASCII PLY");
        assert_eq!(ply.format, Format::Ascii);
        assert_eq!(ply.read, b.len());
        let v = ply.element("vertex").expect("a vertex element");
        assert_eq!(ply.value(&b, v, 1, 0), Written::Text(b"1.5"));
        assert_eq!(ply.value(&b, v, 2, 1), Written::Text(b"-2"));
        let f = ply.element("face").expect("a face element");
        assert_eq!(ply.list(&b, f, 0, 0), vec![Written::Text(b"0"), Written::Text(b"1"), Written::Text(b"2")]);
    }

    /// The values a line writes past its record's properties, as a MeshLab
    /// face line's, are the record's, and the next record starts on the next
    /// line.
    #[test]
    fn the_values_past_a_records_properties_on_its_line_are_the_records() {
        let mut b = header("ascii");
        b.extend_from_slice(b"0 0 0 \n1.5 0 0\n0 -2 0 7 7\n3 0 1 2 9 1 1\n");
        let ply = read(&b).expect("an ASCII PLY");
        assert_eq!(ply.read, b.len());
        let v = ply.element("vertex").expect("a vertex element");
        assert_eq!(ply.value(&b, v, 2, 1), Written::Text(b"-2"));
        assert_eq!(ply.values_in(&b, v, 2), 5);
        let f = ply.element("face").expect("a face element");
        assert_eq!(ply.list(&b, f, 0, 0), vec![Written::Text(b"0"), Written::Text(b"1"), Written::Text(b"2")]);
        assert_eq!(ply.record(f, 0).1, b.len() - 1);
    }

    /// A binary body in either byte order reads each value as its bits, and
    /// each record of lists where it starts.
    #[test]
    fn a_binary_body_reads_each_value_as_its_bits_in_either_order() {
        for big in [false, true] {
            let b = binary(big);
            let ply = read(&b).expect("a binary PLY");
            assert_eq!(ply.read, b.len());
            assert_eq!(ply.value(&b, 0, 1, 0), Written::F32(1.5f32.to_bits()));
            assert_eq!(ply.value(&b, 0, 2, 1), Written::F32((-2.0f32).to_bits()));
            assert_eq!(ply.list(&b, 1, 0, 0), vec![Written::Signed(0), Written::Signed(1), Written::Signed(2)]);
            assert_eq!(ply.record(1, 0), (b.len() - 13, b.len()));
        }
    }

    /// A count of records the bytes left cannot hold is refused before a
    /// store is made for it, and the read reaches the header's end.
    #[test]
    fn a_count_the_bytes_cannot_hold_is_refused() {
        let b = b"ply\nformat ascii 1.0\nelement vertex 4000000000\nproperty float x\nend_header\n1\n";
        let why = read(b).expect_err("four billion records in two bytes").to_string();
        assert!(why.contains("cannot hold"), "{why}");
        assert_eq!(extent(b), b.len() - 2);
    }

    /// A body cut short inside its last record reads to the header's end.
    #[test]
    fn a_body_cut_short_reaches_its_header_end() {
        let mut b = binary(false);
        b.truncate(b.len() - 3);
        let body = b.len() - (36 + 13 - 3);
        assert!(read(&b).is_err(), "a face whose indices are cut short");
        assert_eq!(extent(&b), body);
    }
}
