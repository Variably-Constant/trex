//! STL files: a solid as a soup of triangles, written in binary or in ASCII.
//!
//! A binary STL is an 80-byte header, a little-endian count of facets, then
//! 50 bytes a facet: the normal and the three corners as twelve 32-bit floats,
//! little-endian, then two bytes the format calls the attribute byte count.
//! An ASCII STL is text: `solid NAME`, then for each facet `facet normal X Y
//! Z`, `outer loop`, three `vertex X Y Z`, `endloop` and `endfacet`, then
//! `endsolid NAME`; a file may hold several solids, and the keywords are read
//! in either case. Each facet writes its own corners, so two facets that meet
//! at a point both write it.
//!
//! A reading keeps where each value is written and never a copy of it: a
//! binary facet's place follows from its index, and an ASCII facet keeps the
//! spans of its twelve numbers, so a value reads as written, the bits of a
//! binary float or the text of an ASCII number.

use crate::mesh::Written;
use crate::spill::ReadError;

/// The bytes before a binary STL's first facet: the header and the count.
pub const HEAD: usize = 84;

/// The bytes one binary facet takes.
pub const FACET: usize = 50;

/// The numbers a facet writes: the normal's three, then each corner's three.
pub const NUMBERS: usize = 12;

/// How a file writes its facets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Binary,
    Ascii,
}

/// One solid: its bytes, its name's bytes and its facets. A binary file is
/// one solid over the whole file, its name the empty span at its start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Solid {
    pub start: usize,
    pub end: usize,
    pub name: (usize, usize),
    pub facets: std::ops::Range<usize>,
}

/// An STL file as read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stl {
    pub encoding: Encoding,
    pub solids: Vec<Solid>,
    /// How many facets the file holds.
    pub facets: usize,
    /// How many bytes the read covered: every byte where the file reads
    /// whole, else the end of the last whole facet.
    pub read: usize,
    /// An ASCII file's facets, each from `facet` to the end of `endfacet`;
    /// empty for a binary file.
    records: Vec<(usize, usize)>,
    /// An ASCII file's numbers, [`NUMBERS`] a facet, each the span of its
    /// text; empty for a binary file.
    numbers: Vec<(usize, usize)>,
}

impl Stl {
    /// The bytes of facet `k`: a binary facet's 50, an ASCII facet's from
    /// `facet` to the end of `endfacet`.
    #[must_use]
    pub fn record(&self, k: usize) -> (usize, usize) {
        match self.encoding {
            Encoding::Binary => (HEAD + k * FACET, HEAD + (k + 1) * FACET),
            Encoding::Ascii => self.records[k],
        }
    }

    /// Where number `n` of facet `k` is written, `n` below [`NUMBERS`]: the
    /// normal's three, then each corner's three.
    #[must_use]
    pub fn number_span(&self, k: usize, n: usize) -> (usize, usize) {
        match self.encoding {
            Encoding::Binary => {
                let at = HEAD + k * FACET + 4 * n;
                (at, at + 4)
            }
            Encoding::Ascii => self.numbers[k * NUMBERS + n],
        }
    }

    /// Number `n` of facet `k` of `b`, the bytes read, as written.
    #[must_use]
    pub fn number<'a>(&self, b: &'a [u8], k: usize, n: usize) -> Written<'a> {
        let (start, end) = self.number_span(k, n);
        match self.encoding {
            Encoding::Binary => Written::F32(u32::from_le_bytes([b[start], b[start + 1], b[start + 2], b[start + 3]])),
            Encoding::Ascii => Written::Text(&b[start..end]),
        }
    }

    /// The normal facet `k` writes.
    #[must_use]
    pub fn normal<'a>(&self, b: &'a [u8], k: usize) -> [Written<'a>; 3] {
        [self.number(b, k, 0), self.number(b, k, 1), self.number(b, k, 2)]
    }

    /// Corner `c` of facet `k`, `c` below 3.
    #[must_use]
    pub fn corner<'a>(&self, b: &'a [u8], k: usize, c: usize) -> [Written<'a>; 3] {
        let n = 3 + 3 * c;
        [self.number(b, k, n), self.number(b, k, n + 1), self.number(b, k, n + 2)]
    }

    /// A binary facet's attribute byte count; `None` for an ASCII facet,
    /// which writes none.
    #[must_use]
    pub fn attribute(&self, b: &[u8], k: usize) -> Option<u16> {
        match self.encoding {
            Encoding::Binary => {
                let at = HEAD + k * FACET + 48;
                Some(u16::from_le_bytes([b[at], b[at + 1]]))
            }
            Encoding::Ascii => None,
        }
    }
}

/// The facet count a binary STL's header gives, where `b` holds the header.
fn count(b: &[u8]) -> Option<u64> {
    let field = b.get(80..HEAD)?;
    Some(u64::from(u32::from_le_bytes([field[0], field[1], field[2], field[3]])))
}

/// Whether `b` is a binary STL: the header, the count, and exactly the bytes
/// that count of facets takes.
#[must_use]
pub fn is_binary(b: &[u8]) -> bool {
    count(b).is_some_and(|n| n.checked_mul(FACET as u64).and_then(|f| f.checked_add(HEAD as u64)) == Some(b.len() as u64))
}

/// Whether `b` opens as an ASCII STL: `solid` in either case after any
/// whitespace, then whitespace or the end.
#[must_use]
pub fn opens_as_ascii(b: &[u8]) -> bool {
    let at = b.iter().position(|c| !c.is_ascii_whitespace()).unwrap_or(b.len());
    b.get(at..at + 5).is_some_and(|w| w.eq_ignore_ascii_case(b"solid")) && b.get(at + 5).is_none_or(u8::is_ascii_whitespace)
}

/// `b` read as an STL: binary where it is as long as its count of facets
/// makes it, ASCII otherwise.
///
/// # Errors
///
/// Bytes that are neither: the byte where the ASCII grammar breaks and what
/// it expected there, as [`ReadError::Invalid`].
pub fn read(b: &[u8]) -> Result<Stl, ReadError> {
    if is_binary(b) {
        let facets = (b.len() - HEAD) / FACET;
        let solids = vec![Solid { start: 0, end: b.len(), name: (0, 0), facets: 0..facets }];
        return Ok(Stl { encoding: Encoding::Binary, solids, facets, read: b.len(), records: Vec::new(), numbers: Vec::new() });
    }
    let (stl, fault) = read_ascii(b);
    match fault {
        None => Ok(stl),
        Some(why) => Err(ReadError::Invalid(why)),
    }
}

/// What a reading of `b` carries of the STL it is: its `encoding`, `binary`
/// or `ascii`, how many `facets` it holds and how many `solids`.
///
/// # Errors
///
/// What [`read`] refuses.
pub fn fields(b: &[u8]) -> Result<Vec<crate::detect::Field>, ReadError> {
    Ok(read(b)?.fields())
}

impl Stl {
    /// The fields [`fields`] gives for the file read as `self`.
    #[must_use]
    pub fn fields(&self) -> Vec<crate::detect::Field> {
        use crate::detect::Field;
        let encoding = match self.encoding {
            Encoding::Binary => "binary",
            Encoding::Ascii => "ascii",
        };
        vec![Field::text("encoding", encoding), Field::int("facets", self.facets as u64), Field::int("solids", self.solids.len() as u64)]
    }
}

/// Whether `b` reads as a binary STL by more than its length: as long as its
/// count of one facet or more makes it, with every corner of every facet
/// three finite numbers. A facet's normal may be anything, since some
/// writers leave a degenerate facet's normal undefined; and a file of no
/// facet, whose 84 bytes say nothing a count of zero does not, reads as
/// none.
#[must_use]
pub fn reads_as_binary(b: &[u8]) -> bool {
    is_binary(b) && b.len() > HEAD && b[HEAD..].as_chunks::<FACET>().0.iter().all(corners_finite)
}

/// Whether the corners of the binary facet `facet` are nine finite numbers.
fn corners_finite(facet: &[u8; FACET]) -> bool {
    facet[12..48].as_chunks::<4>().0.iter().all(|n| f32::from_le_bytes(*n).is_finite())
}

/// Whether `head`, a file's first bytes, may open an STL: ASCII text opening
/// with `solid`, or a binary header counting one facet or more whose whole
/// facets among `head`, one at least, have finite corners. Only the whole
/// file says whether it is one.
#[must_use]
pub fn may_open(head: &[u8]) -> bool {
    if opens_as_ascii(head) {
        return true;
    }
    let whole = head.get(HEAD..).map_or(0, |body| body.len() / FACET);
    count(head).is_some_and(|n| n > 0) && whole > 0 && head[HEAD..HEAD + whole * FACET].as_chunks::<FACET>().0.iter().all(corners_finite)
}

/// The members of the STL file `b`: its corners welded into vertices two
/// ways, `mesh` the corners whose values are equal one vertex and
/// `mesh/writing` the corners that write the same one vertex, each a
/// primitive member the mesh cut reads ([`crate::mesh::primitive`]), its
/// coordinates 32-bit floats as a binary file writes them, or 64-bit ones
/// holding the numbers an ASCII file's text writes.
///
/// # Errors
///
/// What [`read`] refuses.
///
/// # Panics
///
/// A number the read checked that no longer reads, which bytes other than
/// the ones read would make.
pub fn members(b: &[u8]) -> Result<crate::archive::Opened, String> {
    use crate::archive::Member;
    let stl = read(b).map_err(|why| why.to_string())?;
    let value = |c: usize| -> [f64; 3] { stl.corner(b, c / 3, c % 3).map(|w| w.value().expect("a number the read checked")) };
    let (by_value, by_writing) = crate::mesh::weld_by_writing_first(3 * stl.facets, 3, |c| stl.corner(b, c / 3, c % 3), |c| crate::mesh::value_key(value(c)));
    let wide = stl.encoding == Encoding::Ascii;
    let (mut members, mut errors) = (Vec::with_capacity(2), Vec::new());
    for (path, mesh) in [("mesh", &by_value), ("mesh/writing", &by_writing)] {
        let vertices: Vec<[f64; 3]> = mesh.first.iter().map(|&c| value(c as usize)).collect();
        match crate::mesh::primitive(&vertices, wide, mesh) {
            Ok((bytes, fields)) => members.push(Member { path: path.to_string(), bytes: bytes.into(), fields }),
            Err(why) => errors.push(format!("{path}: {why}")),
        }
    }
    Ok(crate::archive::Opened { kind: "stl", members, errors })
}

/// How far a read of `b` gets: every byte where it reads whole; else, for a
/// binary header, the end of the last whole facet its bytes hold, and for
/// ASCII text the end of the last whole facet before the first fault; 0
/// where no facet is whole.
#[must_use]
pub fn extent(b: &[u8]) -> usize {
    if is_binary(b) {
        return b.len();
    }
    if !opens_as_ascii(b)
        && let Some(n) = count(b)
    {
        let whole = ((b.len() - HEAD) / FACET) as u64;
        return HEAD + (whole.min(n) as usize) * FACET;
    }
    read_ascii(b).0.read
}

/// Where the whole ASCII solids that open `b` end, the last one's `endsolid`
/// line with it, whatever comes after them; 0 where no solid is whole.
pub(crate) fn solids_end(b: &[u8]) -> usize {
    if opens_as_ascii(b) { read_ascii(b).0.solids.last().map_or(0, |solid| solid.end) } else { 0 }
}

/// `b` read as ASCII, as far as its grammar holds, and the fault that ended
/// the read where one did.
fn read_ascii(b: &[u8]) -> (Stl, Option<String>) {
    let mut words = Words { b, at: 0 };
    let mut solids = Vec::new();
    let mut records = Vec::new();
    let mut numbers = Vec::new();
    let fault = loop {
        words.skip_space();
        if words.at == b.len() {
            break None;
        }
        match solid(&mut words, &mut records, &mut numbers) {
            Ok(found) => solids.push(found),
            Err(why) => break Some(why),
        }
    };
    let read = if fault.is_none() { b.len() } else { records.last().map_or(0, |&(_, end)| end) };
    let facets = records.len();
    (Stl { encoding: Encoding::Ascii, solids, facets, read, records, numbers }, fault)
}

/// One solid, from `solid` to the end of its `endsolid` line, its facets
/// added to `records` and their numbers to `numbers`.
fn solid(words: &mut Words<'_>, records: &mut Vec<(usize, usize)>, numbers: &mut Vec<(usize, usize)>) -> Result<Solid, String> {
    let (start, _) = words.keyword("solid")?;
    let name = words.rest_of_line();
    let first = records.len();
    loop {
        let Some((at, end)) = words.next() else {
            return Err(format!("the file ends at byte {} inside the solid opened at byte {start}", words.b.len()));
        };
        let word = &words.b[at..end];
        if word.eq_ignore_ascii_case(b"endsolid") {
            let (_, line_end) = words.rest_of_line();
            let end = line_end.max(end);
            return Ok(Solid { start, end, name, facets: first..records.len() });
        }
        if !word.eq_ignore_ascii_case(b"facet") {
            return Err(format!("`{}` at byte {at} where `facet` or `endsolid` is expected", String::from_utf8_lossy(word)));
        }
        let kept = numbers.len();
        match facet(words, numbers) {
            Ok(facet_end) => records.push((at, facet_end)),
            Err(why) => {
                numbers.truncate(kept);
                return Err(why);
            }
        }
    }
}

/// The rest of a facet after its `facet` keyword, its twelve numbers added to
/// `numbers`: the end of its `endfacet`.
fn facet(words: &mut Words<'_>, numbers: &mut Vec<(usize, usize)>) -> Result<usize, String> {
    words.keyword("normal")?;
    for _axis in 0..3 {
        numbers.push(words.number()?);
    }
    words.keyword("outer")?;
    words.keyword("loop")?;
    for _corner in 0..3 {
        words.keyword("vertex")?;
        for _axis in 0..3 {
            numbers.push(words.number()?);
        }
    }
    words.keyword("endloop")?;
    let (_, end) = words.keyword("endfacet")?;
    Ok(end)
}

/// A reader of an ASCII file's words, each a run of bytes between whitespace.
struct Words<'a> {
    b: &'a [u8],
    at: usize,
}

impl Words<'_> {
    fn skip_space(&mut self) {
        while self.b.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
    }

    /// The next word's span; `None` at the end.
    fn next(&mut self) -> Option<(usize, usize)> {
        self.skip_space();
        let start = self.at;
        while self.b.get(self.at).is_some_and(|c| !c.is_ascii_whitespace()) {
            self.at += 1;
        }
        (self.at > start).then_some((start, self.at))
    }

    /// The rest of the line from here, the spaces around it left out, and the
    /// reader past it.
    fn rest_of_line(&mut self) -> (usize, usize) {
        while self.b.get(self.at).is_some_and(|&c| c == b' ' || c == b'\t') {
            self.at += 1;
        }
        let start = self.at;
        while self.b.get(self.at).is_some_and(|&c| c != b'\n' && c != b'\r') {
            self.at += 1;
        }
        let mut end = self.at;
        while end > start && self.b[end - 1].is_ascii_whitespace() {
            end -= 1;
        }
        (start, end)
    }

    /// The next word, which must be `keyword` in either case.
    fn keyword(&mut self, keyword: &str) -> Result<(usize, usize), String> {
        match self.next() {
            Some((start, end)) if self.b[start..end].eq_ignore_ascii_case(keyword.as_bytes()) => Ok((start, end)),
            Some((start, end)) => Err(format!("`{}` at byte {start} where `{keyword}` is expected", String::from_utf8_lossy(&self.b[start..end]))),
            None => Err(format!("the file ends at byte {} where `{keyword}` is expected", self.b.len())),
        }
    }

    /// The next word, which must be a number.
    fn number(&mut self) -> Result<(usize, usize), String> {
        let Some((start, end)) = self.next() else {
            return Err(format!("the file ends at byte {} where a number is expected", self.b.len()));
        };
        match crate::mesh::text_value(&self.b[start..end]) {
            Ok(_value) => Ok((start, end)),
            Err(why) => Err(format!("byte {start}: {why}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Encoding, HEAD, extent, read};
    use crate::mesh::Written;

    /// A binary STL of `facets`, each its twelve numbers, under `header`,
    /// every facet's attribute byte count 7.
    fn binary(header: &[u8; 80], facets: &[[f32; 12]]) -> Vec<u8> {
        let mut b = header.to_vec();
        b.extend_from_slice(&u32::try_from(facets.len()).expect("a test's facets").to_le_bytes());
        for facet in facets {
            for n in facet {
                b.extend_from_slice(&n.to_le_bytes());
            }
            b.extend_from_slice(&7u16.to_le_bytes());
        }
        b
    }

    /// A binary facet reads each number as its bits, a negative zero apart
    /// from a zero, with its attribute and its 50 bytes.
    #[test]
    fn a_binary_stl_reads_each_number_as_its_bits() {
        let b = binary(&[b' '; 80], &[[0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, -0.0, 0.0, 0.0]]);
        let stl = read(&b).expect("a binary STL");
        assert_eq!(stl.encoding, Encoding::Binary);
        assert_eq!(stl.facets, 1);
        assert_eq!(stl.corner(&b, 0, 2), [Written::F32((-0.0f32).to_bits()), Written::F32(0), Written::F32(0)]);
        assert_eq!(stl.normal(&b, 0), [Written::F32(0), Written::F32(0), Written::F32(1.0f32.to_bits())]);
        assert_eq!(stl.attribute(&b, 0), Some(7));
        assert_eq!(stl.record(0), (HEAD, HEAD + 50));
    }

    /// A binary file whose header opens with `solid`, as some writers make
    /// it, still reads as binary where its length is its facets'.
    #[test]
    fn a_binary_header_that_opens_with_solid_reads_as_binary() {
        let mut header = [b' '; 80];
        header[..11].copy_from_slice(b"solid model");
        let b = binary(&header, &[[0.0; 12], [1.0; 12]]);
        let stl = read(&b).expect("a binary STL");
        assert_eq!((stl.encoding, stl.facets), (Encoding::Binary, 2));
    }

    /// ASCII facets keep each number's text, in solids written in either
    /// case.
    #[test]
    fn an_ascii_stl_keeps_each_number_as_its_text() {
        let b = b"solid one\n facet normal 0 0 1\n  outer loop\n   vertex 1.0 0 0\n   vertex 0 1 0\n   vertex 0 0 0\n  endloop\n endfacet\nendsolid one\nSOLID two\nFACET NORMAL 0 0 1\nOUTER LOOP\nVERTEX 2e0 0 0\nVERTEX 0 2 0\nVERTEX 0 0 0\nENDLOOP\nENDFACET\nENDSOLID two\n";
        let stl = read(b).expect("an ASCII STL");
        assert_eq!((stl.encoding, stl.facets, stl.solids.len(), stl.read), (Encoding::Ascii, 2, 2, b.len()));
        assert_eq!(stl.corner(b, 0, 0), [Written::Text(b"1.0"), Written::Text(b"0"), Written::Text(b"0")]);
        assert_eq!(stl.corner(b, 1, 0)[0], Written::Text(b"2e0"));
        let (start, end) = stl.solids[1].name;
        assert_eq!(&b[start..end], b"two");
    }

    /// ASCII text cut short reads to the end of its last whole facet.
    #[test]
    fn ascii_cut_short_reaches_its_last_whole_facet() {
        let whole = b"solid one\nfacet normal 0 0 1\nouter loop\nvertex 1 0 0\nvertex 0 1 0\nvertex 0 0 0\nendloop\nendfacet\n";
        let mut b = whole.to_vec();
        b.extend_from_slice(b"facet normal 0 0");
        assert!(read(&b).is_err(), "a facet cut short");
        assert_eq!(extent(&b), whole.len() - 1);
    }
}
