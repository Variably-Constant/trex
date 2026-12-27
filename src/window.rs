//! The part of an input a head, a tail or a line range selects, and the
//! readers that fetch only that much of it.
//!
//! A head stops reading after the last record it keeps, a tail reads a file
//! backward from its end until it has the records it keeps, and a range
//! reads up to its last record. Lines are found with the vector byte search,
//! and paragraphs from the lines around them, so neither reads past what it
//! selects. An input whose mark declares UTF-16 or UTF-32 is read the same
//! way in whole code units, and only its window is decoded. Every other
//! record unit is cut from the whole input, since its records are found from
//! all of it. A window keeps its offset in its input's text, so a report
//! over it gives the text's own byte offsets and, where they were counted,
//! its own line numbers.

use std::io::{self, Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::Path;

use crate::byte_simd::{count_byte, count_byte_split, nth_byte, nth_byte_back};
use crate::encoding::{Encoding, Incremental, OffsetUnit, char_end, char_start, complete_prefix, decode_units};
use crate::records::RecordUnit;

/// Which records of an input a command reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Select {
    /// The first `n` records.
    Head(usize),
    /// The last `n` records.
    Tail(usize),
    /// Records `from` through `to`, counted from one with both ends
    /// included; an absent `from` starts at the first record, and an absent
    /// `to` runs to the last.
    Range { from: Option<usize>, to: Option<usize> },
}

impl Select {
    /// Every record, which reads the whole input as a window of it is read.
    pub const WHOLE: Select = Select::Range { from: None, to: None };

    /// The range `--lines` names: `A..B`, `A..`, `..B`, or `A` for record
    /// `A` alone.
    ///
    /// # Errors
    ///
    /// A bound that is not a whole number of one or more, no bound at all,
    /// or a start after the end.
    pub fn parse_range(s: &str) -> Result<Select, String> {
        let bound = |t: &str| -> Result<Option<usize>, String> {
            if t.is_empty() {
                return Ok(None);
            }
            match t.parse::<usize>() {
                Ok(0) => Err(format!("{s:?}: records count from 1, so 0 names none")),
                Ok(v) => Ok(Some(v)),
                Err(e) => Err(format!("{s:?}: {t:?} is not a record number ({e})")),
            }
        };
        let (from, to) = match s.trim().split_once("..") {
            Some((a, b)) => (bound(a.trim())?, bound(b.trim())?),
            None => {
                let one = bound(s.trim())?;
                (one, one)
            }
        };
        if from.is_none() && to.is_none() {
            return Err(format!("{s:?} names no record; write A..B, A.., ..B or A"));
        }
        if let (Some(a), Some(b)) = (from, to)
            && a > b
        {
            return Err(format!("{s:?}: the range starts at {a}, after its end at {b}"));
        }
        Ok(Select::Range { from, to })
    }

    /// Whether this keeps the last records of an input.
    #[must_use]
    pub fn is_tail(self) -> bool {
        match self {
            Select::Tail(..) => true,
            Select::Head(..) | Select::Range { .. } => false,
        }
    }

    /// Whether what this keeps runs to the input's end, so bytes appended to
    /// the input are inside it: a tail, and a range with no last record.
    #[must_use]
    pub fn runs_to_end(self) -> bool {
        match self {
            Select::Tail(..) | Select::Range { to: None, .. } => true,
            Select::Head(..) | Select::Range { to: Some(..), .. } => false,
        }
    }
}

/// What a read of a window is asked beyond the window itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Asked {
    /// Count the lines ahead of a file's tail, for a report that prints line
    /// numbers; a head, a range and a stream know theirs without it.
    pub numbers: bool,
    /// Place the tail of a file whose mark declares UTF-16 or UTF-32 in the
    /// text it decodes to, for a report that prints byte offsets or a follow
    /// that continues them: the text ahead of the tail is decoded in one pass
    /// across the cores. A tail whose lines are numbered is placed in the
    /// same pass, and every other window knows its position without it.
    pub offsets: bool,
    /// Read a window with a NUL byte as text, decoded as a full read of
    /// the input decodes it, rather than handing it back marked binary.
    pub binary: bool,
    /// Count the UTF-16 code units of the text ahead of the window, for a
    /// surface that indexes text in UTF-16; a file's tail read with it has
    /// the lines ahead of it counted in the same pass.
    pub units: bool,
    /// Read the input as the bytes it is: a byte order mark stays among them
    /// and nothing is decoded, so every offset is the input's own.
    pub undecoded: bool,
    /// Read a file that is followed as it grows: where its end cuts a
    /// character, the file is read up to that character, and
    /// [`Window::input_len`] is where the character begins, so a follow from
    /// there reads it whole. A file read undecoded has no characters to cut.
    pub growing: bool,
}

/// The bytes a selection took from an input, their offset in it, and
/// how many lines come before them where that was counted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Window {
    /// Whole records, the last with its newline where it has one.
    pub bytes: Vec<u8>,
    /// Where `bytes` begins in the input's text; `None` only for the tail of
    /// a file whose mark declares UTF-16 or UTF-32, where its position was
    /// not asked for.
    pub byte_base: Option<usize>,
    /// How many lines of the input come before `bytes`: always known for a
    /// head, a range and a stream, and for a file's tail where its lines
    /// were asked to be numbered.
    pub line_base: Option<usize>,
    /// How many UTF-16 code units the input's text has before `bytes`,
    /// where they were asked to be counted.
    pub unit_base: Option<usize>,
    /// Whether the bytes read contain a NUL byte and no byte order mark declares
    /// them text, which marks the input binary: the window's own bytes where
    /// it was read alone, the whole input's where it was read whole.
    pub binary: bool,
    /// How long the input was, in its own bytes, when it was read, which is
    /// where following it as it grows picks up: less a character its end cuts
    /// where [`Asked::growing`] was asked. For a stream, which is not
    /// followed, where the window ends in it.
    pub input_len: usize,
    /// The encoding the input's opening declared, which the bytes appended to
    /// it are decoded by.
    pub encoding: Encoding,
}

/// The byte range of `input` that `select` names under `unit`: whole
/// records, the last carrying its newline where it has one.
///
/// # Errors
///
/// What the unit's records report: see [`RecordUnit::records`].
pub fn range_of(input: &[u8], select: Select, unit: &RecordUnit) -> Result<Range<usize>, String> {
    Ok(if *unit == RecordUnit::Line {
        line_range(input, select)
    } else {
        record_range(input, select, &unit.records(input)?)
    })
}

/// `input`, a text already decoded, cut to what `select` names under `unit`,
/// with the lines and the UTF-16 code units before the cut counted.
///
/// # Errors
///
/// What the unit's records report: see [`RecordUnit::records`].
pub fn window_of(input: &[u8], select: Select, unit: &RecordUnit) -> Result<Window, String> {
    cut(input, select, unit, Count { units: true, chars: false }).map(|counted| counted.window)
}

/// The window `select` names under `unit` of `input`, a text already decoded,
/// which is bytes or a [`crate::lattice::Input`]: the window [`window_of`] cuts
/// from the bytes. Through an `Input`, a window of lines is found from the
/// readings its lattice keeps, each made on first need across the cores and
/// kept: the line feeds of each chunk say which chunk contains the line at
/// which a window starts or ends and how many lines come before it, and the
/// UTF-16 code units of each chunk say how many come before it, so only the
/// bytes of the chunks at the window's two ends are searched or counted.
/// Every other unit is cut from the bytes, since its records are found from
/// all of them.
///
/// # Errors
///
/// What the unit's records report: see [`RecordUnit::records`].
pub fn window_in(input: &(impl crate::lattice::AsInput + ?Sized), select: Select, unit: &RecordUnit) -> Result<Window, String> {
    use crate::lattice::input::sealed::{Given, Token};
    match crate::lattice::AsInput::given(input, Token(())) {
        Given::Bytes(bytes) => window_of(bytes, select, unit),
        Given::Input(input) if *unit == RecordUnit::Line => {
            let read = input.read();
            let bytes = read.bytes();
            let feeds = read.feeds();
            let r = kept_line_range(bytes, feeds, select);
            let ahead = &bytes[..r.start];
            // The kept counts are those of text, so where the bytes ahead are
            // not all UTF-8 they are counted here.
            let unit_base = if read.utf8().span(ahead, 0).whole() {
                let units = read.utf16_units();
                let chunks = (r.start / crate::lattice::CHUNK).min(units.chunks());
                units.prefix(chunks).0 as usize + crate::encoding::utf16_units(&ahead[chunks * crate::lattice::CHUNK..])
            } else {
                OffsetUnit::Utf16.count_lossy(ahead)
            };
            Ok(Window {
                line_base: Some(feeds.feeds_before(bytes, r.start) as usize),
                unit_base: Some(unit_base),
                byte_base: Some(r.start),
                bytes: bytes[r].to_vec(),
                binary: false,
                input_len: bytes.len(),
                encoding: Encoding::Utf8,
            })
        }
        Given::Input(input) => window_of(input.bytes(), select, unit),
    }
}

/// [`line_range`] over `input`, its line feeds found from `feeds`, the
/// pyramid of its line feeds.
fn kept_line_range(input: &[u8], feeds: &crate::lattice::Pyramid<crate::lattice::Feeds>, select: Select) -> Range<usize> {
    let after_line = |n: usize| {
        if n == 0 {
            return 0;
        }
        feeds.nth_feed(input, n as u64).map_or(input.len(), |at| at + 1)
    };
    match select {
        Select::Head(n) => 0..after_line(n),
        Select::Tail(n) => {
            if n == 0 {
                return input.len()..input.len();
            }
            // A newline ending the input ends its last line rather than
            // opening an empty one.
            let back = n + usize::from(input.last() == Some(&b'\n'));
            feeds.nth_feed_back(input, back as u64).map_or(0, |at| at + 1)..input.len()
        }
        Select::Range { from, to } => {
            let start = after_line(from.map_or(0, |a| a - 1));
            let end = to.map_or(input.len(), after_line);
            start..end.max(start)
        }
    }
}

/// [`window_of`], the text before the cut counted as `count` asks.
///
/// # Errors
///
/// What the unit's records report: see [`RecordUnit::records`].
fn cut(input: &[u8], select: Select, unit: &RecordUnit, count: Count) -> Result<Counted, String> {
    let r = range_of(input, select, unit)?;
    let (lines, gone) = ahead(&input[..r.start], count);
    Ok(Counted {
        window: Window {
            line_base: Some(lines),
            unit_base: gone.units,
            byte_base: Some(r.start),
            bytes: input[r].to_vec(),
            binary: false,
            input_len: input.len(),
            encoding: Encoding::Utf8,
        },
        chars: gone.chars,
    })
}

/// The newlines of `prefix`, the text ahead of a window of text kept in
/// memory whole, split across the cores from 4 MiB, and its UTF-16 code units
/// and characters where `count` asks for them.
fn ahead(prefix: &[u8], count: Count) -> (usize, Tally) {
    (count_byte_split(prefix, b'\n'), Tally::of(prefix, count))
}

/// The byte just past line `n` of `input`, its newline included, or the
/// input's end where it has fewer; 0 for `n` of 0.
fn after_line(input: &[u8], n: usize) -> usize {
    if n == 0 {
        return 0;
    }
    nth_byte(input, b'\n', n).map_or(input.len(), |at| at + 1)
}

/// Where the last `n` lines of `input` begin: after the newline ahead of
/// them, or at its start where it has no more than `n`. A newline ending
/// the input ends its last line rather than opening an empty one.
fn tail_start(input: &[u8], n: usize) -> usize {
    if n == 0 {
        return input.len();
    }
    let back = n + usize::from(input.last() == Some(&b'\n'));
    nth_byte_back(input, b'\n', back).map_or(0, |at| at + 1)
}

fn line_range(input: &[u8], select: Select) -> Range<usize> {
    match select {
        Select::Head(n) => 0..after_line(input, n),
        Select::Tail(n) => tail_start(input, n)..input.len(),
        Select::Range { from, to } => {
            let start = after_line(input, from.map_or(0, |a| a - 1));
            let end = to.map_or(input.len(), |b| after_line(input, b));
            start..end.max(start)
        }
    }
}

/// The span from the first record `select` keeps to the end of the last,
/// over `records` ascending by start, the last record's newline with it;
/// empty where it keeps none.
fn record_range(input: &[u8], select: Select, records: &[(usize, usize)]) -> Range<usize> {
    let count = records.len();
    let (first, last) = match select {
        Select::Head(n) => (0, n.min(count)),
        Select::Tail(n) => (count.saturating_sub(n), count),
        Select::Range { from, to } => (from.map_or(0, |a| a - 1).min(count), to.map_or(count, |b| b.min(count))),
    };
    if first >= last {
        let at = if select.is_tail() { input.len() } else { 0 };
        return at..at;
    }
    let start = records[first].0;
    let end = records[first..last].iter().map(|r| r.1).fold(start, usize::max);
    let end = if input.get(end) == Some(&b'\n') { end + 1 } else { end };
    start..end
}

/// How much of a file the readers take in their first read; each read after
/// it takes twice the one before, so reaching far into a file costs a number
/// of reads that grows with the logarithm of the distance.
const FIRST_READ: usize = 64 * 1024;

/// How much of a file a count of the lines ahead of a tail reads at a time,
/// each block read and counted on a core of its own.
const COUNT_READ: usize = 16 * 1024 * 1024;

/// What a reader counts of the text ahead of a window beside its newlines:
/// its UTF-16 code units, and its characters.
#[derive(Clone, Copy, Debug, Default)]
struct Count {
    units: bool,
    chars: bool,
}

/// The UTF-16 code units and the characters of text gone by, each where it
/// is counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Tally {
    units: Option<usize>,
    chars: Option<usize>,
}

impl Tally {
    /// Nothing gone by yet, counted as `count` asks.
    fn new(count: Count) -> Tally {
        Tally { units: count.units.then_some(0), chars: count.chars.then_some(0) }
    }

    /// What is in `bytes`, counted as `count` asks.
    fn of(bytes: &[u8], count: Count) -> Tally {
        let mut tally = Tally::new(count);
        tally.add(bytes);
        tally
    }

    /// Count in `bytes`, text gone by, neither end of it inside a character.
    /// Bytes that are no UTF-8 count as the U+FFFD they are shown as.
    fn add(&mut self, bytes: &[u8]) {
        if let Some(units) = self.units.as_mut() {
            *units += OffsetUnit::Utf16.count_lossy(bytes);
        }
        if let Some(chars) = self.chars.as_mut() {
            *chars += OffsetUnit::CodePoints.count_lossy(bytes);
        }
    }

    /// Count in `other`, the tally of text that went by after this one's.
    fn merge(&mut self, other: Tally) {
        if let (Some(units), Some(more)) = (self.units.as_mut(), other.units) {
            *units += more;
        }
        if let (Some(chars), Some(more)) = (self.chars.as_mut(), other.chars) {
            *chars += more;
        }
    }
}

/// How many bytes on either side of a block show where a character that an
/// end of the block cuts begins and ends: a character has at most four bytes.
const AROUND: usize = 3;

/// The part of `bytes` whose characters begin in `own`, a block of it, so a
/// character cut between two blocks is in the part of one of them alone.
/// `bytes` goes on for [`AROUND`] bytes past either end of the block, or to an
/// end of the text.
fn characters_of(bytes: &[u8], own: Range<usize>) -> Range<usize> {
    let edge = |at: usize| {
        let start = char_start(bytes, at);
        if start < at { char_end(bytes, start) } else { at }
    };
    edge(own.start)..edge(own.end)
}

/// What a read of a window is asked: what [`Asked`] asks, and whether the
/// characters of the text ahead of the window are counted.
#[derive(Clone, Copy, Debug, Default)]
struct Ask {
    asked: Asked,
    chars: bool,
}

impl Ask {
    /// What the text ahead of the window is counted for beside its newlines.
    fn count(self) -> Count {
        Count { units: self.asked.units, chars: self.chars }
    }

    /// Whether the file is followed as it grows, and so read only up to a
    /// character that its end cuts.
    fn grows(self) -> bool {
        self.asked.growing && !self.asked.undecoded
    }

    /// The most bytes a forward read of a file takes from `origin` on: those
    /// up to `len` where the file grows, and otherwise all there are.
    fn most(self, origin: usize, len: usize) -> u64 {
        if self.grows() { (len - origin) as u64 } else { u64::MAX }
    }

    /// The encoding an input is read in, from `opening`, its first bytes, and
    /// how long its mark is: the one the mark declares, or for an input read
    /// undecoded, none.
    fn declared(self, opening: &[u8]) -> (Encoding, usize) {
        if self.asked.undecoded { (Encoding::Utf8, 0) } else { Encoding::declared(opening) }
    }
}

/// A window, and the characters of its input's text ahead of it where they
/// were counted.
#[derive(Clone, Debug, Default)]
struct Counted {
    window: Window,
    chars: Option<usize>,
}

/// What an input has ahead of a window: its newlines where they were
/// counted, and its UTF-16 code units and characters where they were.
#[derive(Clone, Copy, Debug, Default)]
struct Ahead {
    lines: Option<usize>,
    gone: Tally,
}

impl Ahead {
    /// Nothing ahead: a window at the input's start.
    const NONE: Ahead = Ahead { lines: Some(0), gone: Tally { units: Some(0), chars: Some(0) } };

    /// What is in `prefix`, the text a reader read ahead of a window,
    /// counted in one pass as `count` asks.
    fn of(prefix: &[u8], count: Count) -> Ahead {
        Ahead { lines: Some(count_byte(prefix, b'\n')), gone: Tally::of(prefix, count) }
    }
}

/// A window of UTF-8 text at `byte_base` of it: a file's own bytes past any
/// mark, or a stream's text as it arrived.
fn local(bytes: Vec<u8>, byte_base: usize, before: Ahead, input_len: usize) -> Counted {
    Counted {
        window: Window {
            bytes,
            byte_base: Some(byte_base),
            line_base: before.lines,
            unit_base: before.gone.units,
            binary: false,
            input_len,
            encoding: Encoding::Utf8,
        },
        chars: before.gone.chars,
    }
}

/// The window `select` names under `unit` of `raw`, a whole input as read,
/// decoded as a full read decodes it, or left as it is where it is read
/// undecoded; nothing but the mark where the input is binary and is not to
/// be read as text.
///
/// # Errors
///
/// What the unit's records report, as an [`io::Error`] carrying its message:
/// see [`RecordUnit::records`].
fn whole(raw: Vec<u8>, select: Select, unit: &RecordUnit, ask: Ask) -> io::Result<Counted> {
    let binary = crate::files::is_binary(&raw);
    let encoding = ask.declared(&raw).0;
    let input_len = raw.len();
    if binary && !ask.asked.binary {
        return Ok(Counted { window: Window { binary, input_len, encoding, ..Window::default() }, chars: None });
    }
    let text = if ask.asked.undecoded { raw } else { crate::encoding::decode(raw) };
    let counted = cut(&text, select, unit, ask.count()).map_err(io::Error::other)?;
    Ok(Counted { window: Window { binary, input_len, encoding, ..counted.window }, chars: counted.chars })
}

/// Append up to `want` more bytes of `reader` to `buf`, fewer only at its
/// end, and give how many were appended.
fn read_more(reader: &mut impl Read, buf: &mut Vec<u8>, want: usize) -> io::Result<usize> {
    let before = buf.len();
    reader.by_ref().take(want as u64).read_to_end(buf)?;
    Ok(buf.len() - before)
}

/// The part of the file at `path` that `select` names under `unit`.
///
/// Lines and paragraphs are read from the end nearest the selection, and no
/// further than it needs: a head stops after its last record, a tail reads
/// backward from the file's end, and a range reads to its end. A file whose
/// mark declares UTF-8, or that opens with no mark, is read as UTF-8 this
/// way from past its mark; one whose mark declares UTF-16 or UTF-32 is read
/// the same way in whole code units, and only its window is decoded. Offsets
/// are those of the text, as a full read decodes it. `asked.numbers` asks for
/// a tail's line base, which counts every newline before the tail and so
/// reads the whole file ahead of it, across the cores and without scanning
/// it; a head and a range know theirs. `asked.units` counts the UTF-16 code
/// units ahead of the window in the same reads, and `asked.offsets` places a
/// UTF-16 or UTF-32 tail.
///
/// A unit whose records come from the whole input is read whole, decoded as
/// a full read decodes it, and cut in memory. A UTF-8 window with a NUL
/// byte is binary, or BOM-less UTF-16, every ASCII character of which carries
/// one, since only a UTF-16 or UTF-32 mark declares a NUL text: it comes back
/// marked binary, or, where `asked.binary` asks for such input as text, the
/// file is read whole and decoded. A file read undecoded is read the way a
/// file with no mark is, and a window with a NUL byte keeps its bytes and
/// comes back marked binary.
///
/// # Errors
///
/// The file cannot be opened, measured, positioned or read.
pub fn read_file(path: &Path, select: Select, unit: &RecordUnit, asked: Asked) -> io::Result<Window> {
    read_counted(path, select, unit, Ask { asked, chars: false }).map(|counted| counted.window)
}

/// [`read_file`], with the characters of the text ahead of the window counted
/// in the same reads, for a surface that indexes text by character: the
/// window, and the characters ahead of it, which a window handed back binary
/// and unread does not count. The window is placed in its text, as
/// `asked.offsets` places it, wherever its characters are counted.
///
/// # Errors
///
/// The file cannot be opened, measured, positioned or read.
pub fn read_file_with_chars(
    path: &Path,
    select: Select,
    unit: &RecordUnit,
    asked: Asked,
) -> io::Result<(Window, Option<usize>)> {
    read_counted(path, select, unit, Ask { asked, chars: true }).map(|counted| (counted.window, counted.chars))
}

/// [`read_file`], the text ahead of the window counted as `ask` asks.
fn read_counted(path: &Path, select: Select, unit: &RecordUnit, ask: Ask) -> io::Result<Counted> {
    let mut file = std::fs::File::open(path)?;
    let len = usize::try_from(file.metadata()?.len())
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("{}: {e}", path.display())))?;
    let mut opening = Vec::with_capacity(4);
    read_more(&mut file, &mut opening, 4)?;
    if ask.grows() && crate::encoding::opens_a_longer_mark(&opening) {
        // No text has arrived yet, and the mark is read once it is whole.
        let window = Window { byte_base: Some(0), line_base: Some(0), unit_base: ask.asked.units.then_some(0), ..Window::default() };
        return Ok(Counted { window, chars: ask.chars.then_some(0) });
    }
    let (encoding, mark) = ask.declared(&opening);
    let len = if ask.grows() { through_whole_character(&file, len, encoding)? } else { len };
    if *unit == RecordUnit::Line || *unit == RecordUnit::Paragraph {
        if encoding != Encoding::Utf8 {
            return read_encoded(&mut file, len, encoding, mark, select, unit, ask);
        }
        file.seek(SeekFrom::Start(mark as u64))?;
        let mut counted = if *unit == RecordUnit::Line {
            read_lines(&mut file, mark, len, select, ask)?
        } else {
            read_paragraphs(&mut file, mark, len, select, ask)?
        };
        // Only a UTF-16 or UTF-32 mark declares a NUL text, as a full read
        // judges the file.
        if !counted.window.bytes.contains(&0) {
            return Ok(counted);
        }
        if !ask.asked.binary || ask.asked.undecoded {
            counted.window.binary = true;
            return Ok(counted);
        }
    }
    file.seek(SeekFrom::Start(0))?;
    let mut raw = Vec::with_capacity(len);
    file.take(ask.most(0, len)).read_to_end(&mut raw)?;
    whole(raw, select, unit, ask)
}

/// How much of an open file of `len` bytes, read in `encoding`, comes before
/// a character that its end cuts: all of it where it ends with a whole one.
fn through_whole_character(file: &std::fs::File, len: usize, encoding: Encoding) -> io::Result<usize> {
    let units = len / encoding.unit_width() * encoding.unit_width();
    let mut last = vec![0u8; units.min(4)];
    let from = units - last.len();
    read_exact_at(file, &mut last, from as u64)?;
    let cut = match encoding {
        Encoding::Utf8 => last.len() - complete_prefix(&last),
        // The first half of a surrogate pair waits for the second.
        Encoding::Utf16Le | Encoding::Utf16Be => {
            let high = if encoding == Encoding::Utf16Le { last.last() } else { last.iter().rev().nth(1) };
            if high.is_some_and(|byte| (0xD8..0xDC).contains(byte)) { 2 } else { 0 }
        }
        Encoding::Utf32Le | Encoding::Utf32Be => 0,
    };
    Ok(units - cut)
}

/// The lines of an open file `select` names; `file` is at `origin`, where
/// its UTF-8 text begins past any mark, and is `len` bytes long. Offsets are
/// the text's, counted from `origin`.
fn read_lines(file: &mut std::fs::File, origin: usize, len: usize, select: Select, ask: Ask) -> io::Result<Counted> {
    match select {
        Select::Head(n) => {
            let mut bytes = Vec::new();
            read_through_line(file, &mut bytes, n)?;
            Ok(local(bytes, 0, Ahead::NONE, len))
        }
        Select::Range { from, to } => {
            let skip = from.map_or(0, |a| a - 1);
            let mut text = file.take(ask.most(origin, len));
            let (byte_base, mut bytes, gone) = skip_lines(&mut text, skip, ask.count())?;
            let input_len = match to {
                Some(b) => {
                    read_through_line(&mut text, &mut bytes, b - skip)?;
                    len
                }
                None => {
                    text.read_to_end(&mut bytes)?;
                    origin + byte_base + bytes.len()
                }
            };
            Ok(local(bytes, byte_base, Ahead { lines: Some(skip), gone }, input_len))
        }
        Select::Tail(n) => {
            let (start, bytes) = read_tail_lines(file, origin, len, n)?;
            Ok(local(bytes, start - origin, ahead_of_tail(file, origin, start, ask)?, len))
        }
    }
}

/// What a file's text, from `origin` past any mark, has ahead of a tail
/// that begins at `end`: nothing counted unless `ask` asks for its lines,
/// its units or its characters, and all of them in one pass where it does.
fn ahead_of_tail(file: &std::fs::File, origin: usize, end: usize, ask: Ask) -> io::Result<Ahead> {
    let count = ask.count();
    if !ask.asked.numbers && !count.units && !count.chars {
        return Ok(Ahead::default());
    }
    let (lines, gone) = count_lines_in_blocks(file, origin, end, COUNT_READ, count)?;
    Ok(Ahead { lines: Some(lines), gone })
}

/// Read on into `bytes`, which has the start of the lines being read,
/// until it has `n` newlines, and cut it just past the `n`th; the whole
/// rest of the file where it has fewer.
fn read_through_line(file: &mut impl Read, bytes: &mut Vec<u8>, n: usize) -> io::Result<()> {
    if n == 0 {
        bytes.clear();
        return Ok(());
    }
    let mut seen = 0usize;
    let mut from = 0usize;
    let mut want = FIRST_READ;
    loop {
        if let Some(at) = nth_byte(&bytes[from..], b'\n', n - seen) {
            bytes.truncate(from + at + 1);
            return Ok(());
        }
        seen += count_byte(&bytes[from..], b'\n');
        from = bytes.len();
        if read_more(file, bytes, want)? == 0 {
            return Ok(());
        }
        want = want.saturating_mul(2);
    }
}

/// Read past the first `skip` lines of an open file at its start, giving
/// where the next line begins, the bytes already read of it and beyond, and
/// the UTF-16 code units and characters of the lines skipped where `count`
/// asks for them.
fn skip_lines(file: &mut impl Read, skip: usize, count: Count) -> io::Result<(usize, Vec<u8>, Tally)> {
    let mut offset = 0usize;
    let mut buf = Vec::new();
    let mut skipped = Tally::new(count);
    if skip == 0 {
        return Ok((0, buf, skipped));
    }
    let mut seen = 0usize;
    let mut want = FIRST_READ;
    loop {
        let got = read_more(file, &mut buf, want)?;
        if let Some(at) = nth_byte(&buf, b'\n', skip - seen) {
            skipped.add(&buf[..=at]);
            buf.drain(..=at);
            return Ok((offset + at + 1, buf, skipped));
        }
        seen += count_byte(&buf, b'\n');
        // The first bytes of a character wait for the read that completes it.
        let whole = if got == 0 { buf.len() } else { complete_prefix(&buf) };
        skipped.add(&buf[..whole]);
        offset += whole;
        buf.drain(..whole);
        if got == 0 {
            return Ok((offset, buf, skipped));
        }
        want = want.saturating_mul(2);
    }
}

/// The last `n` lines of the text in an open file `len` bytes long, from
/// `origin` past any mark, read backward from its end, and where they begin
/// in the file.
fn read_tail_lines(file: &mut std::fs::File, origin: usize, len: usize, n: usize) -> io::Result<(usize, Vec<u8>)> {
    if n == 0 || len <= origin {
        return Ok((len, Vec::new()));
    }
    let mut last = [0u8; 1];
    file.seek(SeekFrom::Start((len - 1) as u64))?;
    file.read_exact(&mut last)?;
    // A newline ending the file ends its last line rather than opening one.
    let want_newlines = n + usize::from(last[0] == b'\n');
    let mut start = len;
    let mut held: Vec<u8> = Vec::new();
    let mut seen = 0usize;
    let mut want = FIRST_READ;
    while start > origin {
        let from = start.saturating_sub(want).max(origin);
        let mut block = vec![0u8; start - from];
        file.seek(SeekFrom::Start(from as u64))?;
        file.read_exact(&mut block)?;
        if let Some(at) = nth_byte_back(&block, b'\n', want_newlines - seen) {
            block.drain(..=at);
            block.extend_from_slice(&held);
            return Ok((from + at + 1, block));
        }
        seen += count_byte(&block, b'\n');
        block.extend_from_slice(&held);
        held = block;
        start = from;
        want = want.saturating_mul(2);
    }
    Ok((origin, held))
}

/// How many newlines are in the bytes of an open file from `from` to `end`,
/// and their UTF-16 code units and characters where `count` asks, counted a
/// block of `block` bytes at a time across the cores.
fn count_lines_in_blocks(
    file: &std::fs::File,
    from: usize,
    end: usize,
    block: usize,
    count: Count,
) -> io::Result<(usize, Tally)> {
    let counts = in_blocks(file, from, end, block, "count lines before", |bytes, own| {
        (count_byte(&bytes[own.clone()], b'\n'), Tally::of(&bytes[characters_of(bytes, own)], count))
    })?;
    let mut lines = 0usize;
    let mut gone = Tally::new(count);
    for (l, tally) in counts {
        lines += l;
        gone.merge(tally);
    }
    Ok((lines, gone))
}

/// `each` over the bytes of an open file from `from` to `end`, cut into
/// blocks of `block` bytes, each block read at its own offset and taken on a
/// core of its own, so the reading splits across the cores with the work;
/// the answers in the order of the blocks. Each block is read with the
/// [`AROUND`] bytes on either side of it, and `each` gets the bytes read and
/// where the block is in them. `rung` names the split in the trace.
fn in_blocks<T: Default + Send>(
    file: &std::fs::File,
    from: usize,
    end: usize,
    block: usize,
    rung: &'static str,
    each: impl Fn(&[u8], Range<usize>) -> T + Sync,
) -> io::Result<Vec<T>> {
    let blocks = (end - from).div_ceil(block);
    if blocks <= 1 {
        let mut bytes = vec![0u8; end - from];
        read_exact_at(file, &mut bytes, from as u64)?;
        return Ok(vec![each(&bytes, 0..bytes.len())]);
    }
    crate::trace::rung(rung, "blocks", blocks);
    let mut answers: Vec<io::Result<T>> = (0..blocks).map(|_| Ok(T::default())).collect();
    // A block costs a read and one pass over its bytes, about a third of a
    // nanosecond a byte.
    let plan = crate::filled::plan_taking(blocks, block / 3);
    flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut answers, 1, |base, slots| {
        let mut held = vec![0u8; block + 2 * AROUND];
        for (k, slot) in slots.iter_mut().enumerate() {
            let lo = from + (base + k) * block;
            let hi = (lo + block).min(end);
            let first = lo.saturating_sub(AROUND).max(from);
            let bytes = &mut held[..(hi + AROUND).min(end) - first];
            *slot = read_exact_at(file, bytes, first as u64).map(|()| each(bytes, lo - first..hi - first));
        }
    });
    answers.into_iter().collect()
}

/// Fill `buf` from the file's bytes at `at`, without moving where another
/// reader of the same file reads from.
#[cfg(unix)]
fn read_exact_at(file: &std::fs::File, buf: &mut [u8], at: u64) -> io::Result<()> {
    use std::os::unix::fs::FileExt;
    file.read_exact_at(buf, at)
}

/// Fill `buf` from the file's bytes at `at`, each read naming its own offset,
/// so readers on several cores share one handle.
#[cfg(windows)]
fn read_exact_at(file: &std::fs::File, mut buf: &mut [u8], mut at: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        match file.seek_read(buf, at) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "the file ended before the lines ahead of its tail were counted",
                ));
            }
            Ok(n) => {
                buf = &mut buf[n..];
                at += n as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn read_exact_at(file: &std::fs::File, buf: &mut [u8], at: u64) -> io::Result<()> {
    compile_error!("counting the lines ahead of a tail reads a file at an offset, which trex reads on Unix and Windows")
}

/// The paragraphs of an open file `select` names; `file` is at
/// `origin`, where its UTF-8 text begins past any mark, and is `len` bytes
/// long. Offsets are the text's, counted from `origin`.
///
/// A head or a range reads forward until the records it has read include
/// one past its last, so the last it keeps is whole; a tail reads backward
/// from the file's end, from a line start, until it has one more record
/// than it keeps or a blank line ahead of its first, so the first it keeps
/// is whole.
fn read_paragraphs(file: &mut std::fs::File, origin: usize, len: usize, select: Select, ask: Ask) -> io::Result<Counted> {
    if let Select::Tail(n) = select {
        let mut start = len;
        let mut held: Vec<u8> = Vec::new();
        let mut want = FIRST_READ;
        loop {
            let from = start.saturating_sub(want).max(origin);
            let mut block = vec![0u8; start - from];
            file.seek(SeekFrom::Start(from as u64))?;
            file.read_exact(&mut block)?;
            block.extend_from_slice(&held);
            held = block;
            start = from;
            // From a line start, so no line is read in part.
            let cut = if start == origin { 0 } else { nth_byte(&held, b'\n', 1).map_or(held.len(), |at| at + 1) };
            let records = crate::records::paragraphs(&held[cut..]);
            let whole = start == origin
                || records.len() > n
                || (records.len() == n && records.first().is_some_and(|r| r.0 > 0));
            if whole {
                let r = record_range(&held[cut..], select, &records);
                let at = start + cut + r.start;
                let before = ahead_of_tail(file, origin, at, ask)?;
                return Ok(local(held[cut + r.start..cut + r.end].to_vec(), at - origin, before, len));
            }
            want = want.saturating_mul(2);
        }
    }
    let last = match select {
        Select::Head(n) | Select::Tail(n) => Some(n),
        Select::Range { to, .. } => to,
    };
    let mut text = file.take(ask.most(origin, len));
    let mut buf = Vec::new();
    let mut want = FIRST_READ;
    loop {
        let got = read_more(&mut text, &mut buf, want)?;
        let records = crate::records::paragraphs(&buf);
        if got == 0 || last.is_some_and(|b| records.len() > b) {
            let r = record_range(&buf, select, &records);
            let before = Ahead::of(&buf[..r.start], ask.count());
            // A file read to its end is as long as what was read of it.
            let input_len = if got == 0 { origin + buf.len() } else { len };
            return Ok(local(buf[r.clone()].to_vec(), r.start, before, input_len));
        }
        want = want.saturating_mul(2);
    }
}

/// A reader of the text of `inner`, code units in `encoding` read from past
/// any mark, handing on their UTF-8 as a full read decodes it, and counting
/// the bytes of `inner` it has taken.
struct Decoding<R> {
    inner: R,
    decoder: Incremental,
    piece: Vec<u8>,
    text: Vec<u8>,
    at: usize,
    taken: usize,
    ended: bool,
}

impl<R: Read> Decoding<R> {
    fn new(inner: R, encoding: Encoding) -> Self {
        Decoding {
            inner,
            decoder: Incremental::after(encoding),
            piece: vec![0u8; FIRST_READ],
            text: Vec::new(),
            at: 0,
            taken: 0,
            ended: false,
        }
    }
}

impl<R: Read> Read for Decoding<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        while self.at == self.text.len() {
            if self.ended {
                return Ok(0);
            }
            let got = self.inner.read(&mut self.piece)?;
            self.taken += got;
            self.text = if got == 0 {
                self.ended = true;
                self.decoder.finish()
            } else {
                self.decoder.decode(&self.piece[..got])
            };
            self.at = 0;
        }
        let n = buf.len().min(self.text.len() - self.at);
        buf[..n].copy_from_slice(&self.text[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

/// The lines or paragraphs `select` names of an open file `len` bytes long
/// whose opening `mark` declares `encoding`, UTF-16 or UTF-32. A head or a
/// range reads forward through the decoder to its last record, as a stream
/// is read; a tail reads backward from the file's end in whole code units,
/// and only its window is decoded. Offsets are those of the text the file
/// decodes to, which a tail learns only where `asked` asks for its position.
fn read_encoded(
    file: &mut std::fs::File,
    len: usize,
    encoding: Encoding,
    mark: usize,
    select: Select,
    unit: &RecordUnit,
    ask: Ask,
) -> io::Result<Counted> {
    let mut counted = if let Select::Tail(n) = select {
        tail_encoded(file, len, encoding, mark, n, unit, ask)?
    } else {
        file.seek(SeekFrom::Start(mark as u64))?;
        let mut text = Decoding::new(file.take(ask.most(mark, len)), encoding);
        let mut c = if *unit == RecordUnit::Line {
            stream_lines(&mut text, select, ask.count())?
        } else {
            stream_paragraphs(&mut text, select, ask.count())?
        };
        // A file read to its end is as long as what was read of it.
        c.window.input_len = if text.ended { mark + text.taken } else { len };
        c
    };
    counted.window.encoding = encoding;
    Ok(counted)
}

/// The last `n` records of an open file `len` bytes long whose opening
/// `mark` declares `encoding`, UTF-16 or UTF-32, read backward from the
/// file's end in whole code units and decoded alone. What the text ahead of
/// them decodes to is counted only where `ask` asks for their position, their
/// line numbers, their characters or, in UTF-32, their UTF-16 code units; a
/// UTF-16 tail's code units ahead are half its bytes ahead.
fn tail_encoded(
    file: &std::fs::File,
    len: usize,
    encoding: Encoding,
    mark: usize,
    n: usize,
    unit: &RecordUnit,
    ask: Ask,
) -> io::Result<Counted> {
    let width = encoding.unit_width();
    // A part of a unit at the end is not text, as a full read drops it.
    let end = mark + (len - mark) / width * width;
    let (start, bytes) = if *unit == RecordUnit::Line {
        let (start, raw) = tail_units(file, encoding, mark, end, n)?;
        (start, decode_units(&raw, encoding))
    } else {
        tail_paragraphs_encoded(file, encoding, mark, end, n)?
    };
    let asked = ask.asked;
    let decoded = if asked.numbers || asked.offsets || (asked.units && width == 4) || ask.chars {
        Some(count_encoded_ahead(file, encoding, mark, start, COUNT_READ)?)
    } else {
        None
    };
    let unit_base = match (asked.units, width) {
        (false, _) => None,
        (true, 2) => Some((start - mark) / 2),
        (true, _) => decoded.map(|d| d.units),
    };
    Ok(Counted {
        window: Window {
            bytes,
            byte_base: decoded.map(|d| d.bytes),
            line_base: decoded.map(|d| d.lines),
            unit_base,
            binary: false,
            input_len: len,
            encoding,
        },
        chars: if ask.chars { decoded.map(|d| d.chars) } else { None },
    })
}

/// The last `n` lines of the text in an open file from `mark` to `end`,
/// code units in `encoding` read backward from `end` in whole units, as the
/// file's bytes, and where they begin; a newline ending the text ends its
/// last line rather than opening one.
fn tail_units(file: &std::fs::File, encoding: Encoding, mark: usize, end: usize, n: usize) -> io::Result<(usize, Vec<u8>)> {
    let width = encoding.unit_width();
    let newline = encoding.newline();
    if n == 0 || end == mark {
        return Ok((end, Vec::new()));
    }
    let mut last = vec![0u8; width];
    read_exact_at(file, &mut last, (end - width) as u64)?;
    let want_newlines = n + usize::from(last == newline);
    let mut start = end;
    let mut held: Vec<u8> = Vec::new();
    let mut seen = 0usize;
    let mut want = FIRST_READ;
    while start > mark {
        let from = mark + (start.saturating_sub(want).max(mark) - mark) / width * width;
        let mut block = vec![0u8; start - from];
        read_exact_at(file, &mut block, from as u64)?;
        if let Some(at) = nth_unit_back(&block, newline, want_newlines - seen) {
            block.drain(..at + width);
            block.extend_from_slice(&held);
            return Ok((from + at + width, block));
        }
        seen += count_units(&block, newline);
        block.extend_from_slice(&held);
        held = block;
        start = from;
        want = want.saturating_mul(2);
    }
    Ok((mark, held))
}

/// The last `n` paragraphs of the text in an open file from `mark` to
/// `end`, code units in `encoding`, read backward from `end` in whole units
/// until what was read has one more paragraph than the tail keeps or a
/// blank line ahead of its first, as [`read_paragraphs`] reads UTF-8: where
/// the tail begins in the file, and its text decoded.
fn tail_paragraphs_encoded(
    file: &std::fs::File,
    encoding: Encoding,
    mark: usize,
    end: usize,
    n: usize,
) -> io::Result<(usize, Vec<u8>)> {
    let width = encoding.unit_width();
    let newline = encoding.newline();
    let mut start = end;
    let mut held: Vec<u8> = Vec::new();
    let mut want = FIRST_READ;
    loop {
        let from = mark + (start.saturating_sub(want).max(mark) - mark) / width * width;
        let mut block = vec![0u8; start - from];
        read_exact_at(file, &mut block, from as u64)?;
        block.extend_from_slice(&held);
        held = block;
        start = from;
        let text = decode_units(&held, encoding);
        // From a line start, so no line is read in part.
        let cut = if start == mark { 0 } else { nth_byte(&text, b'\n', 1).map_or(text.len(), |at| at + 1) };
        let records = crate::records::paragraphs(&text[cut..]);
        let whole = start == mark
            || records.len() > n
            || (records.len() == n && records.first().is_some_and(|r| r.0 > 0));
        if whole {
            let r = record_range(&text[cut..], Select::Tail(n), &records);
            // Each newline of the text is one newline unit of the bytes read,
            // so the tail's first line begins after the same count of them.
            let lines = count_byte(&text[..cut + r.start], b'\n');
            let at = if lines == 0 {
                start
            } else {
                let unit_at = nth_unit(&held, newline, lines)
                    .expect("each newline of the decoded text is a newline unit of the bytes read");
                start + unit_at + width
            };
            return Ok((at, text[cut + r.start..cut + r.end].to_vec()));
        }
        want = want.saturating_mul(2);
    }
}

/// What the text ahead of an encoded window decodes to.
#[derive(Clone, Copy, Debug, Default)]
struct Decoded {
    /// Its newlines.
    lines: usize,
    /// Its bytes as UTF-8.
    bytes: usize,
    /// Its UTF-16 code units.
    units: usize,
    /// Its characters.
    chars: usize,
}

/// What one block of code units decodes to on its own, and whether it ends
/// with a high surrogate or opens with a low one, which pair across the
/// boundary with the block beside it.
#[derive(Clone, Copy, Debug, Default)]
struct BlockText {
    decoded: Decoded,
    ends_high: bool,
    opens_low: bool,
}

/// What the text in an open file from `mark` to `end`, code units in
/// `encoding`, decodes to, counted a block of `block` bytes at a time across
/// the cores; `block` is a whole number of units.
fn count_encoded_ahead(file: &std::fs::File, encoding: Encoding, mark: usize, end: usize, block: usize) -> io::Result<Decoded> {
    let blocks = in_blocks(file, mark, end, block, "decode before", |bytes, own| block_text(bytes, own, encoding))?;
    let mut total = Decoded::default();
    let mut high_before = false;
    for b in blocks {
        total.lines += b.decoded.lines;
        total.bytes += b.decoded.bytes;
        total.units += b.decoded.units;
        total.chars += b.decoded.chars;
        // A pair cut between two blocks is one four-byte character, where
        // each block alone reads its half as a three-byte U+FFFD.
        if high_before && b.opens_low {
            total.bytes -= 2;
            total.chars -= 1;
        }
        high_before = b.ends_high;
    }
    Ok(total)
}

/// What the block `own` of `bytes`, whole code units in `encoding`, decodes to
/// on its own, as [`decode_units`] decodes it.
fn block_text(bytes: &[u8], own: Range<usize>, encoding: Encoding) -> BlockText {
    let block = &bytes[own.clone()];
    match encoding {
        Encoding::Utf16Le => utf16_block(block, u16::from_le_bytes),
        Encoding::Utf16Be => utf16_block(block, u16::from_be_bytes),
        Encoding::Utf32Le => utf32_block(block, u32::from_le_bytes),
        Encoding::Utf32Be => utf32_block(block, u32::from_be_bytes),
        Encoding::Utf8 => {
            let text = &bytes[characters_of(bytes, own)];
            BlockText {
                decoded: Decoded {
                    lines: count_byte(block, b'\n'),
                    bytes: block.len(),
                    units: OffsetUnit::Utf16.count_lossy(text),
                    chars: OffsetUnit::CodePoints.count_lossy(text),
                },
                ..BlockText::default()
            }
        }
    }
}

/// What `bytes`, whole UTF-16 code units in the byte order `unit` reads,
/// decode to on their own. Each byte order is its own loop, so `unit` is
/// inlined.
fn utf16_block(bytes: &[u8], unit: impl Fn([u8; 2]) -> u16) -> BlockText {
    let units = bytes.as_chunks::<2>().0;
    let high = |u: u16| (0xD800..0xDC00).contains(&u);
    let low = |u: u16| (0xDC00..0xE000).contains(&u);
    let mut decoded = Decoded { units: units.len(), chars: units.len(), ..Decoded::default() };
    // Outside the surrogates a unit is one character of one, two or three
    // bytes, counted without a branch; a block with a surrogate is walked
    // unit by unit below, a pair being one character and a lone one U+FFFD.
    let mut surrogates = 0usize;
    for u in units.iter().map(|c| unit(*c)) {
        decoded.bytes += 1 + usize::from(u >= 0x80) + usize::from(u >= 0x800);
        decoded.lines += usize::from(u == 0x0A);
        surrogates += usize::from((0xD800..0xE000).contains(&u));
    }
    if surrogates == 0 {
        return BlockText { decoded, ends_high: false, opens_low: false };
    }
    decoded = Decoded { units: units.len(), ..Decoded::default() };
    let mut i = 0;
    while i < units.len() {
        let u = unit(units[i]);
        let paired = high(u) && units.get(i + 1).is_some_and(|next| low(unit(*next)));
        // A surrogate pair is one four-byte character, and a surrogate with no
        // partner reads as U+FFFD, three bytes, as String::from_utf16_lossy
        // reads it.
        decoded.bytes += if paired {
            4
        } else if u < 0x80 {
            1
        } else if u < 0x800 {
            2
        } else {
            3
        };
        decoded.lines += usize::from(u == 0x0A);
        decoded.chars += 1;
        i += if paired { 2 } else { 1 };
    }
    BlockText {
        decoded,
        ends_high: units.last().is_some_and(|u| high(unit(*u))),
        opens_low: units.first().is_some_and(|u| low(unit(*u))),
    }
}

/// What `bytes`, whole UTF-32 code units in the byte order `unit` reads,
/// decode to on their own, a value that is not a character dropped. Each byte
/// order is its own loop, so `unit` is inlined.
fn utf32_block(bytes: &[u8], unit: impl Fn([u8; 4]) -> u32) -> BlockText {
    let mut decoded = Decoded::default();
    for c in bytes.as_chunks::<4>().0.iter().filter_map(|u| char::from_u32(unit(*u))) {
        decoded.bytes += c.len_utf8();
        decoded.units += c.len_utf16();
        decoded.lines += usize::from(c == '\n');
        decoded.chars += 1;
    }
    BlockText { decoded, ..BlockText::default() }
}

/// Where the newline unit whose newline byte is at `at` in `bytes`,
/// whole code units as wide as `newline`, begins: none where that byte is
/// part of a unit that is not a newline.
fn newline_unit_at(bytes: &[u8], newline: &[u8], at: usize) -> Option<usize> {
    let width = newline.len();
    let start = at.checked_sub(newline.iter().position(|&b| b == b'\n')?)?;
    (start.is_multiple_of(width) && bytes.get(start..start + width) == Some(newline)).then_some(start)
}

/// Where in `bytes`, whole code units as wide as `newline`, the `k`th newline
/// unit from the start is: each newline byte found by the vector search,
/// and kept if it is in a whole newline unit.
fn nth_unit(bytes: &[u8], newline: &[u8], k: usize) -> Option<usize> {
    let mut left = k;
    let mut from = 0;
    while left > 0 {
        let at = from + nth_byte(&bytes[from..], b'\n', 1)?;
        from = at + 1;
        if let Some(unit) = newline_unit_at(bytes, newline, at) {
            left -= 1;
            if left == 0 {
                return Some(unit);
            }
        }
    }
    None
}

/// Where in `bytes`, whole code units as wide as `newline`, the `k`th newline
/// unit from the end is, found as [`nth_unit`] finds one from the start.
fn nth_unit_back(bytes: &[u8], newline: &[u8], k: usize) -> Option<usize> {
    let mut left = k;
    let mut end = bytes.len();
    while left > 0 {
        let at = nth_byte_back(&bytes[..end], b'\n', 1)?;
        end = at;
        if let Some(unit) = newline_unit_at(bytes, newline, at) {
            left -= 1;
            if left == 0 {
                return Some(unit);
            }
        }
    }
    None
}

/// How many newline units are in `bytes`, whole code units as wide as
/// `newline`, found as [`nth_unit`] finds them.
fn count_units(bytes: &[u8], newline: &[u8]) -> usize {
    let mut count = 0;
    let mut from = 0;
    while let Some(at) = nth_byte(&bytes[from..], b'\n', 1) {
        let at = from + at;
        from = at + 1;
        count += usize::from(newline_unit_at(bytes, newline, at).is_some());
    }
    count
}

/// The part of a stream `select` names under `unit`, reading no more of it
/// than a head or a range needs; a tail keeps only the lines or paragraphs
/// it may still keep as the stream goes by, at the offsets of its text past
/// any mark. A stream whose mark declares UTF-16 or UTF-32 is decoded as it
/// arrives, as a full read decodes it. A unit other than a line or a
/// paragraph, whose records are found from all of the input, reads the whole
/// stream. A UTF-8 window with a NUL byte comes back marked binary, and
/// with no mark is decoded where `asked.binary` asks for such input as text;
/// the stream behind it has gone by, so only the window itself is decoded. A
/// stream read undecoded is read the way one with no mark is, and a window
/// with a NUL byte keeps its bytes and comes back marked binary.
///
/// # Errors
///
/// The stream cannot be read.
pub fn read_stream(mut reader: impl Read, select: Select, unit: &RecordUnit, asked: Asked) -> io::Result<Window> {
    let ask = Ask { asked, chars: false };
    let mut opening = Vec::with_capacity(4);
    read_more(&mut reader, &mut opening, 4)?;
    let (encoding, mark) = ask.declared(&opening);
    if *unit != RecordUnit::Line && *unit != RecordUnit::Paragraph {
        let mut raw = opening;
        reader.read_to_end(&mut raw)?;
        return whole(raw, select, unit, ask).map(|counted| counted.window);
    }
    let past_mark = opening.split_off(mark);
    if encoding != Encoding::Utf8 {
        let mut text = Decoding::new(past_mark.as_slice().chain(reader), encoding);
        let mut window = if *unit == RecordUnit::Line {
            stream_lines(&mut text, select, ask.count())?
        } else {
            stream_paragraphs(&mut text, select, ask.count())?
        }
        .window;
        window.encoding = encoding;
        return Ok(window);
    }
    let mut reader = past_mark.as_slice().chain(reader);
    let mut window = if *unit == RecordUnit::Line {
        stream_lines(&mut reader, select, ask.count())?
    } else {
        stream_paragraphs(&mut reader, select, ask.count())?
    }
    .window;
    if window.bytes.contains(&0) {
        window.binary = true;
        // Text a UTF-8 mark declared stays the bytes it is, as a full read
        // decodes it.
        if asked.binary && !asked.undecoded && mark == 0 {
            window.bytes = crate::encoding::decode(std::mem::take(&mut window.bytes));
        }
    }
    Ok(window)
}

/// The paragraphs of a stream `select` names. A head or a range stops once
/// it has read one paragraph past its last; a tail keeps the last `n + 1`
/// paragraphs of what has arrived, since the last may still be growing. The
/// UTF-16 code units and the characters ahead of the window are counted
/// where `count` asks.
fn stream_paragraphs(reader: &mut impl Read, select: Select, count: Count) -> io::Result<Counted> {
    let last = match select {
        Select::Head(n) => Some(n),
        Select::Range { to, .. } => to,
        Select::Tail(..) => None,
    };
    let mut held = Vec::new();
    let mut dropped = 0usize;
    let mut dropped_lines = 0usize;
    let mut gone = Tally::new(count);
    loop {
        let got = read_more(reader, &mut held, FIRST_READ)?;
        let records = crate::records::paragraphs(&held);
        if got == 0 || last.is_some_and(|b| records.len() > b) {
            let r = record_range(&held, select, &records);
            let line_base = dropped_lines + count_byte(&held[..r.start], b'\n');
            gone.add(&held[..r.start]);
            let before = Ahead { lines: Some(line_base), gone };
            return Ok(local(held[r.clone()].to_vec(), dropped + r.start, before, dropped + r.end));
        }
        if let Select::Tail(n) = select
            && records.len() > n + 1
        {
            let keep_from = records[records.len() - n - 1].0;
            dropped_lines += count_byte(&held[..keep_from], b'\n');
            gone.add(&held[..keep_from]);
            dropped += keep_from;
            held.drain(..keep_from);
        }
    }
}

/// The lines of a stream `select` names, the UTF-16 code units and the
/// characters ahead of the window counted where `count` asks.
fn stream_lines(reader: &mut impl Read, select: Select, count: Count) -> io::Result<Counted> {
    let mut gone = Tally::new(count);
    match select {
        Select::Head(n) => {
            let mut bytes = Vec::new();
            stream_through_line(reader, &mut bytes, n)?;
            let end = bytes.len();
            Ok(local(bytes, 0, Ahead::NONE, end))
        }
        Select::Range { from, to } => {
            let skip = from.map_or(0, |a| a - 1);
            let mut offset = 0usize;
            let mut bytes = Vec::new();
            let mut seen = 0usize;
            while seen < skip {
                if read_more(reader, &mut bytes, FIRST_READ)? == 0 {
                    let lines = seen + count_byte(&bytes, b'\n');
                    gone.add(&bytes);
                    let end = offset + bytes.len();
                    return Ok(local(Vec::new(), end, Ahead { lines: Some(lines), gone }, end));
                }
                if let Some(at) = nth_byte(&bytes, b'\n', skip - seen) {
                    gone.add(&bytes[..=at]);
                    bytes.drain(..=at);
                    offset += at + 1;
                    seen = skip;
                } else {
                    seen += count_byte(&bytes, b'\n');
                    // The first bytes of a character wait for the read that
                    // completes it.
                    let whole = complete_prefix(&bytes);
                    gone.add(&bytes[..whole]);
                    offset += whole;
                    bytes.drain(..whole);
                }
            }
            match to {
                Some(b) => stream_through_line(reader, &mut bytes, b - skip)?,
                None => {
                    reader.read_to_end(&mut bytes)?;
                }
            }
            let end = offset + bytes.len();
            Ok(local(bytes, offset, Ahead { lines: Some(skip), gone }, end))
        }
        Select::Tail(n) => {
            let mut held = Vec::new();
            let mut dropped = 0usize;
            let mut dropped_lines = 0usize;
            loop {
                let got = read_more(reader, &mut held, FIRST_READ)?;
                // The last `n` lines of what has arrived are the most the tail
                // can still keep, whatever arrives after.
                let keep_from = tail_start(&held, n);
                if keep_from > 0 {
                    dropped_lines += count_byte(&held[..keep_from], b'\n');
                    gone.add(&held[..keep_from]);
                    dropped += keep_from;
                    held.drain(..keep_from);
                }
                if got == 0 {
                    let end = dropped + held.len();
                    return Ok(local(held, dropped, Ahead { lines: Some(dropped_lines), gone }, end));
                }
            }
        }
    }
}

/// Read a stream into `bytes`, which has the start of the lines being
/// read, until it has `n` newlines, cut just past the `n`th; the whole
/// stream where it has fewer.
fn stream_through_line(reader: &mut impl Read, bytes: &mut Vec<u8>, n: usize) -> io::Result<()> {
    if n == 0 {
        bytes.clear();
        return Ok(());
    }
    let mut seen = 0usize;
    let mut from = 0usize;
    loop {
        if let Some(at) = nth_byte(&bytes[from..], b'\n', n - seen) {
            bytes.truncate(from + at + 1);
            return Ok(());
        }
        seen += count_byte(&bytes[from..], b'\n');
        from = bytes.len();
        if read_more(reader, bytes, FIRST_READ)? == 0 {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines of every length, blank lines among them, and characters past ASCII,
    /// `lines` of them from `seed`, ending in a newline or not.
    fn lines_of(lines: usize, seed: u64, last_newline: bool) -> Vec<u8> {
        let words = ["a", "the whale", "caf\u{e9} \u{20ac}", "\u{1f600} x", "", "a long line of words, numbers 12 and 3.4"];
        let mut state = seed;
        let mut out = String::new();
        for k in 0..lines {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            out.push_str(&words[(state >> 59) as usize % words.len()].repeat(1 + (state >> 61) as usize));
            if k + 1 < lines || last_newline {
                out.push('\n');
            }
        }
        out.into_bytes()
    }

    /// A window of lines read through an input's lattice is the window cut from
    /// its bytes, with the same position and the same lines and UTF-16 units before
    /// it, for heads, tails and ranges of every size, across chunk edges and past
    /// the input's ends, and so is a window of another unit.
    #[test]
    fn a_window_through_the_lattice_is_the_window_of_the_bytes() {
        for (lines, last_newline) in [(0, false), (1, true), (3, false), (400, true), (5_000, false), (5_000, true)] {
            let text = lines_of(lines, lines as u64 + 1, last_newline);
            let input = crate::lattice::Input::new(&text);
            let mut selects = Vec::new();
            for n in [0, 1, 2, 7, 99, 1_000, 4_999, 5_000, 5_001, 9_000] {
                selects.push(Select::Head(n));
                selects.push(Select::Tail(n));
                selects.push(Select::Range { from: Some(n.max(1)), to: None });
                selects.push(Select::Range { from: None, to: Some(n.max(1)) });
                selects.push(Select::Range { from: Some(n.max(1)), to: Some(n.max(1) + 37) });
            }
            for select in selects {
                let want = window_of(&text, select, &RecordUnit::Line).expect("lines cut");
                let through = window_in(&input, select, &RecordUnit::Line).expect("lines cut through the lattice");
                assert_eq!(through, want, "{lines} lines: {select:?}");
                let of_bytes = window_in(text.as_slice(), select, &RecordUnit::Line).expect("lines cut from the bytes");
                assert_eq!(of_bytes, want, "{lines} lines, bytes: {select:?}");
            }
            let paragraphs = window_of(&text, Select::Head(3), &RecordUnit::Paragraph).expect("paragraphs cut");
            let through = window_in(&input, Select::Head(3), &RecordUnit::Paragraph).expect("paragraphs cut through the lattice");
            assert_eq!(through, paragraphs, "{lines} lines, paragraphs");
        }
    }

    /// The window `select` names under `unit` of `input`, cut as
    /// [`window_of`] cuts it.
    fn cut_of(input: &[u8], select: Select, unit: &RecordUnit) -> Window {
        window_of(input, select, unit).expect("the unit's records read")
    }

    fn text(input: &[u8], select: Select, unit: &RecordUnit) -> String {
        String::from_utf8_lossy(&cut_of(input, select, unit).bytes).into_owned()
    }

    #[test]
    fn a_head_and_a_tail_take_whole_lines_as_head_and_tail_print_them() {
        let input = b"one\ntwo\nthree\nfour\n";
        assert_eq!(text(input, Select::Head(2), &RecordUnit::Line), "one\ntwo\n");
        assert_eq!(text(input, Select::Tail(2), &RecordUnit::Line), "three\nfour\n");
        assert_eq!(text(input, Select::Head(9), &RecordUnit::Line), "one\ntwo\nthree\nfour\n");
        assert_eq!(text(input, Select::Tail(9), &RecordUnit::Line), "one\ntwo\nthree\nfour\n");
        assert_eq!(text(input, Select::Head(0), &RecordUnit::Line), "");
        assert_eq!(text(input, Select::Tail(0), &RecordUnit::Line), "");
        // With no newline at its end, the last line is still a line.
        assert_eq!(text(b"one\ntwo", Select::Tail(1), &RecordUnit::Line), "two");
        assert_eq!(text(b"one\ntwo", Select::Head(2), &RecordUnit::Line), "one\ntwo");
        // An empty line before the end is a line of its own.
        assert_eq!(text(b"a\nb\n\n", Select::Tail(1), &RecordUnit::Line), "\n");
    }

    #[test]
    fn a_range_takes_its_lines_and_knows_the_lines_before_it() {
        let input = b"one\ntwo\nthree\nfour\n";
        let w = cut_of(input, Select::parse_range("2..3").expect("a range"), &RecordUnit::Line);
        assert_eq!(w.bytes, b"two\nthree\n");
        assert_eq!((w.byte_base, w.line_base), (Some(4), Some(1)));
        let w = cut_of(input, Select::parse_range("3..").expect("a range"), &RecordUnit::Line);
        assert_eq!(w.bytes, b"three\nfour\n");
        assert_eq!(w.line_base, Some(2));
        let w = cut_of(input, Select::parse_range("..1").expect("a range"), &RecordUnit::Line);
        assert_eq!(w.bytes, b"one\n");
        let w = cut_of(input, Select::parse_range("9..").expect("a range"), &RecordUnit::Line);
        assert!(w.bytes.is_empty());
        let w = cut_of(input, Select::Tail(1), &RecordUnit::Line);
        assert_eq!((w.byte_base, w.line_base), (Some(14), Some(3)));
    }

    #[test]
    fn a_range_that_names_nothing_or_runs_backward_is_refused() {
        for bad in ["", "..", "0..3", "3..2", "a..3", "2..b"] {
            assert!(Select::parse_range(bad).is_err(), "{bad:?} was accepted");
        }
        assert_eq!(Select::parse_range("4"), Ok(Select::Range { from: Some(4), to: Some(4) }));
    }

    #[test]
    fn a_record_unit_selects_whole_records() {
        let input = b"a one\na two\n\nb one\n\n\nc one\nc two\n";
        assert_eq!(text(input, Select::Head(1), &RecordUnit::Paragraph), "a one\na two\n");
        assert_eq!(text(input, Select::Tail(1), &RecordUnit::Paragraph), "c one\nc two\n");
        assert_eq!(text(input, Select::Range { from: Some(2), to: Some(2) }, &RecordUnit::Paragraph), "b one\n");
        let w = cut_of(input, Select::Tail(2), &RecordUnit::Paragraph);
        assert_eq!(w.line_base, Some(3));
    }

    /// A file read through the readers gives the window that an in-memory
    /// cut of the whole file gives, for every selection over lines and
    /// paragraphs, with reads that must grow past the first one.
    #[test]
    fn a_file_read_from_either_end_gives_what_the_whole_file_gives() {
        let dir = std::env::temp_dir().join(format!("trex-window-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create the directory");
        let path = dir.join("lines.txt");
        let mut body = String::new();
        for i in 0..40_000 {
            body.push_str(&format!("line {i} of the file\n"));
            if i % 7 == 6 {
                body.push('\n');
            }
        }
        std::fs::write(&path, &body).expect("write the file");
        let input = body.as_bytes();
        let selects = [
            Select::Head(0),
            Select::Head(3),
            Select::Head(30_000),
            Select::Tail(1),
            Select::Tail(5_000),
            Select::Tail(50_000),
            Select::Range { from: Some(10), to: Some(20) },
            Select::Range { from: Some(35_000), to: None },
            Select::Range { from: None, to: Some(7) },
        ];
        let counted = Asked { numbers: true, units: true, ..Asked::default() };
        for unit in [RecordUnit::Line, RecordUnit::Paragraph] {
            for select in selects {
                let whole = cut_of(input, select, &unit);
                let read = read_file(&path, select, &unit, counted).expect("read the file");
                assert_eq!(read, whole, "{select:?} over {unit:?}");
                // A stream is not measured, so it says where its window ends
                // rather than how long it was.
                let streamed = read_stream(input, select, &unit, counted).expect("read the stream");
                assert_eq!(
                    (&streamed.bytes, streamed.byte_base, streamed.line_base, streamed.unit_base),
                    (&whole.bytes, whole.byte_base, whole.line_base, whole.unit_base),
                    "{select:?} over {unit:?} from a stream"
                );
            }
        }
        let unnumbered = read_file(&path, Select::Tail(3), &RecordUnit::Line, Asked::default()).expect("read the file");
        assert_eq!(unnumbered.line_base, None);
        std::fs::remove_dir_all(&dir).expect("remove the directory");
    }

    /// The lines ahead of a tail, counted a block at a time on the cores, are
    /// the newlines a count of the whole prefix finds, whatever the blocks'
    /// size and wherever the prefix begins and ends.
    #[test]
    fn the_lines_counted_in_blocks_are_the_lines_in_the_prefix() {
        let dir = std::env::temp_dir().join(format!("trex-window-count-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create the directory");
        let path = dir.join("lines.txt");
        let body: Vec<u8> = (0..20_000u32).flat_map(|i| format!("{i}\n{}", " ".repeat((i % 13) as usize)).into_bytes()).collect();
        std::fs::write(&path, &body).expect("write the file");
        let file = std::fs::File::open(&path).expect("open the file");
        for from in [0, 3, 1000] {
            for end in [1000, 1001, 65_537, body.len()] {
                for block in [1000, 4096, 1 << 20] {
                    let both = Count { units: true, chars: true };
                    let counted = count_lines_in_blocks(&file, from, end, block, both).expect("count the lines");
                    let prefix = &body[from..end];
                    let chars = std::str::from_utf8(prefix).expect("the body is ASCII").chars().count();
                    let expected = (
                        count_byte(prefix, b'\n'),
                        Tally { units: Some(crate::encoding::utf16_units(prefix)), chars: Some(chars) },
                    );
                    assert_eq!(counted, expected, "{from}..{end} in blocks of {block}");
                }
            }
        }
        drop(file);
        std::fs::remove_dir_all(&dir).expect("remove the directory");
    }

    /// The text of `body` as a file opening with the mark of `encoding`.
    fn marked(body: &str, encoding: Encoding) -> Vec<u8> {
        match encoding {
            Encoding::Utf8 => [&[0xEF, 0xBB, 0xBF][..], body.as_bytes()].concat(),
            Encoding::Utf16Le => [0xFF, 0xFE].into_iter().chain(body.encode_utf16().flat_map(u16::to_le_bytes)).collect(),
            Encoding::Utf16Be => [0xFE, 0xFF].into_iter().chain(body.encode_utf16().flat_map(u16::to_be_bytes)).collect(),
            Encoding::Utf32Le => {
                [0xFF, 0xFE, 0x00, 0x00].into_iter().chain(body.chars().flat_map(|c| (c as u32).to_le_bytes())).collect()
            }
            Encoding::Utf32Be => {
                [0x00, 0x00, 0xFE, 0xFF].into_iter().chain(body.chars().flat_map(|c| (c as u32).to_be_bytes())).collect()
            }
        }
    }

    const MARKED: [Encoding; 5] =
        [Encoding::Utf8, Encoding::Utf16Le, Encoding::Utf16Be, Encoding::Utf32Le, Encoding::Utf32Be];

    /// A file opening with any mark, read from the end nearest its window,
    /// gives the window that the whole file decoded and cut gives, at the
    /// same position in its text, for every selection over lines and
    /// paragraphs and with reads that must grow past the first; a stream of
    /// it gives the same window.
    #[test]
    fn a_marked_file_read_from_either_end_gives_what_the_whole_file_decoded_gives() {
        let dir = std::env::temp_dir().join(format!("trex-window-marked-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create the directory");
        let mut body = String::new();
        for i in 0..12_000 {
            body.push_str(&format!("line {i} caf\u{E9} \u{4E2D}\u{6587} \u{1F600}\n"));
            if i % 7 == 6 {
                body.push('\n');
            }
        }
        let selects = [
            Select::Head(0),
            Select::Head(3),
            Select::Head(9_000),
            Select::Tail(1),
            Select::Tail(1_500),
            Select::Tail(20_000),
            Select::Range { from: Some(10), to: Some(20) },
            Select::Range { from: Some(11_000), to: None },
            Select::Range { from: None, to: Some(7) },
        ];
        let placed = Asked { numbers: true, offsets: true, units: true, ..Asked::default() };
        for encoding in MARKED {
            let raw = marked(&body, encoding);
            let path = dir.join(format!("{encoding:?}.txt"));
            std::fs::write(&path, &raw).expect("write the file");
            for unit in [RecordUnit::Line, RecordUnit::Paragraph] {
                for select in selects {
                    let whole = whole(raw.clone(), select, &unit, Ask { asked: placed, chars: false }).expect("the whole input cuts").window;
                    let read = read_file(&path, select, &unit, placed).expect("read the file");
                    assert_eq!(read, whole, "{encoding:?}: {select:?} over {unit:?}");
                    let streamed = read_stream(raw.as_slice(), select, &unit, placed).expect("read the stream");
                    assert_eq!(
                        (&streamed.bytes, streamed.byte_base, streamed.line_base, streamed.unit_base, streamed.encoding),
                        (&whole.bytes, whole.byte_base, whole.line_base, whole.unit_base, whole.encoding),
                        "{encoding:?}: {select:?} over {unit:?} from a stream"
                    );
                }
            }
            // A tail not asked for its position has the same text and knows
            // its position only where its text is UTF-8 or its units were
            // asked for in UTF-32.
            let tail = whole(raw.clone(), Select::Tail(5), &RecordUnit::Line, Ask { asked: placed, chars: false }).expect("the whole input cuts").window;
            let bare = read_file(&path, Select::Tail(5), &RecordUnit::Line, Asked::default()).expect("read the file");
            assert_eq!(bare.bytes, tail.bytes, "{encoding:?}");
            let known = encoding == Encoding::Utf8;
            assert_eq!(bare.byte_base.is_some(), known, "{encoding:?}");
            let units = Asked { units: true, ..Asked::default() };
            let counted = read_file(&path, Select::Tail(5), &RecordUnit::Line, units).expect("read the file");
            assert_eq!(counted.unit_base, tail.unit_base, "{encoding:?}");
        }
        std::fs::remove_dir_all(&dir).expect("remove the directory");
    }

    /// What the text ahead of an encoded tail decodes to, counted a block at
    /// a time, is what the whole prefix decodes to, wherever a surrogate
    /// pair or a lone surrogate is relative to the blocks' edges.
    #[test]
    fn the_text_ahead_counted_in_blocks_is_the_prefix_decoded_whole() {
        let dir = std::env::temp_dir().join(format!("trex-window-decode-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create the directory");
        let body = "a\u{1F600}b\n\u{1F600}\u{1F600}\nc\u{E9}\u{4E2D}\n\u{10FFFF}d\n";
        for encoding in MARKED {
            let mut raw = marked(body, encoding);
            let width = encoding.unit_width();
            if width == 2 {
                // A high surrogate with no partner, and a low one.
                let (lone_high, lone_low) = if encoding == Encoding::Utf16Le {
                    ([0x00, 0xD8], [0x00, 0xDC])
                } else {
                    ([0xD8, 0x00], [0xDC, 0x00])
                };
                raw.extend(lone_high);
                raw.extend(encoding.newline());
                raw.extend(lone_low);
                raw.extend(encoding.newline());
            }
            let path = dir.join(format!("{encoding:?}.txt"));
            std::fs::write(&path, &raw).expect("write the file");
            let file = std::fs::File::open(&path).expect("open the file");
            let mark = Encoding::declared(&raw).1;
            for end in (mark..=raw.len()).step_by(width) {
                let text = decode_units(&raw[mark..end], encoding);
                let expected = (
                    count_byte(&text, b'\n'),
                    text.len(),
                    // A UTF-8 prefix may end inside a character, which reads
                    // as one U+FFFD.
                    String::from_utf8_lossy(&text).encode_utf16().count(),
                    String::from_utf8_lossy(&text).chars().count(),
                );
                for block in [width, 2 * width, 3 * width, 5 * width, 1 << 20] {
                    let counted = count_encoded_ahead(&file, encoding, mark, end, block).expect("count the text");
                    assert_eq!(
                        (counted.lines, counted.bytes, counted.units, counted.chars),
                        expected,
                        "{encoding:?}: {mark}..{end} in blocks of {block}"
                    );
                }
            }
            drop(file);
        }
        std::fs::remove_dir_all(&dir).expect("remove the directory");
    }

    /// An input that ends with a surrogate still waiting for its pair, or
    /// with part of a unit, reads at its end as a whole read reads it.
    #[test]
    fn an_encoded_stream_ends_as_the_whole_stream_decoded_ends() {
        for (raw, encoding) in [
            (vec![0xFF, 0xFE, b'a', 0x00, 0x3D, 0xD8], Encoding::Utf16Le),
            (vec![0xFF, 0xFE, b'a', 0x00, b'b'], Encoding::Utf16Le),
            (vec![0xFE, 0xFF, 0x00, b'a', 0xD8, 0x3D], Encoding::Utf16Be),
            (vec![0xFF, 0xFE, 0x00, 0x00, b'a', 0, 0, 0, b'b', 0], Encoding::Utf32Le),
        ] {
            let mark = Encoding::declared(&raw).1;
            let mut text = Vec::new();
            Decoding::new(&raw[mark..], encoding).read_to_end(&mut text).expect("read the stream");
            assert_eq!(text, crate::encoding::decode(raw.clone()), "{raw:02X?}");
        }
    }

    /// Ahead of a window of text beyond ASCII, the UTF-16 code units counted
    /// are those of the text in a UTF-16 string of the whole input up to there,
    /// read from either end of a file or from a stream.
    #[test]
    fn the_units_ahead_of_a_window_are_the_whole_text_s() {
        let dir = std::env::temp_dir().join(format!("trex-window-units-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create the directory");
        let path = dir.join("wide.txt");
        let body = "caf\u{E9} one\n\u{4E2D}\u{6587} two\n\u{1F600} three\nplain four\nlast five\n";
        std::fs::write(&path, body).expect("write the file");
        let asked = Asked { units: true, ..Asked::default() };
        for select in [Select::Tail(2), Select::Range { from: Some(3), to: None }, Select::Head(1)] {
            let read = read_file(&path, select, &RecordUnit::Line, asked).expect("read the file");
            let prefix = &body[..read.byte_base.expect("a UTF-8 window knows its position")];
            assert_eq!(read.unit_base, Some(prefix.encode_utf16().count()), "{select:?}");
            let streamed = read_stream(body.as_bytes(), select, &RecordUnit::Line, asked).expect("read the stream");
            assert_eq!(streamed.unit_base, read.unit_base, "{select:?} from a stream");
        }
        std::fs::remove_dir_all(&dir).expect("remove the directory");
    }

    /// A file read for a follow ends before a character, a code unit or a mark
    /// that the file's end cuts, whatever part of it is read, and what the
    /// file gains from there on, a byte at a time, is the rest of its text.
    #[test]
    fn a_growing_file_is_read_up_to_what_its_end_cuts() {
        let dir = std::env::temp_dir().join(format!("trex-window-growing-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create the directory");
        let path = dir.join("growing.log");
        let body = "one caf\u{E9}\ntwo \u{1F600}\nthree \u{4E2D}\u{1F600}\n";
        let growing = Asked { growing: true, numbers: true, offsets: true, units: true, ..Asked::default() };
        let mut files: Vec<Vec<u8>> = MARKED.iter().map(|&encoding| marked(body, encoding)).collect();
        files.push(body.as_bytes().to_vec());
        for raw in &files {
            let text = crate::encoding::decode(raw.clone());
            for end in 0..=raw.len() {
                std::fs::write(&path, &raw[..end]).expect("write the file");
                for select in [Select::WHOLE, Select::Tail(1), Select::Tail(0), Select::Range { from: Some(2), to: None }] {
                    let read = read_file(&path, select, &RecordUnit::Line, growing).expect("read the file");
                    let at = format!("{:02X?} read to byte {end}: {select:?}", &raw[..4]);
                    let from = read.byte_base.expect("a growing file's window is placed");
                    let ahead = std::str::from_utf8(&text[..from]).expect("a window begins with a whole character");
                    assert_eq!(read.unit_base, Some(ahead.encode_utf16().count()), "{at}");
                    let mut decoder = Incremental::resuming(read.encoding, read.input_len);
                    let mut shown = read.bytes;
                    for byte in raw[read.input_len..].chunks(1) {
                        assert!(std::str::from_utf8(&shown).is_ok(), "{at}: whole characters");
                        shown.extend(decoder.decode_whole(byte));
                    }
                    assert_eq!(shown, text[from..], "{at}");
                }
            }
        }
        std::fs::remove_dir_all(&dir).expect("remove the directory");
    }

    /// Ahead of a window of a file with bytes that are no UTF-8, the units and
    /// the characters counted are those of the text the bytes are shown as,
    /// one U+FFFD for each broken run: read from either end of the file, from
    /// a stream, through the kept readings, and in blocks of any size.
    #[test]
    fn broken_bytes_ahead_of_a_window_count_as_the_text_they_are_shown_as() {
        let dir = std::env::temp_dir().join(format!("trex-window-broken-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create the directory");
        let path = dir.join("broken.txt");
        let runs: [&[u8]; 5] = [b"\xFF", b"\x80\x80", b"\xE2\x82", b"\xF0\x9F\x98", b"\xED\xA0\x80"];
        let selects = [
            Select::Tail(2),
            Select::Tail(3_000),
            Select::Range { from: Some(6_000), to: None },
            Select::Range { from: Some(3), to: Some(5) },
        ];
        // The first bytes move every line along, so a read ends at each place
        // in a character and in a broken run.
        for before in 0..9 {
            let mut body = vec![b'x'; before];
            for i in 0..7_000 {
                body.extend(format!("line {i} caf\u{E9} \u{1F600}").into_bytes());
                body.extend(runs[i % runs.len()]);
                body.push(b'\n');
            }
            std::fs::write(&path, &body).expect("write the file");
            let shown = |at: usize| String::from_utf8_lossy(&body[..at]).into_owned();
            let input = crate::lattice::Input::new(&body[..]);
            for select in selects {
                let asked = Asked { units: true, ..Asked::default() };
                let read = read_file(&path, select, &RecordUnit::Line, asked).expect("read the file");
                let ahead = shown(read.byte_base.expect("a UTF-8 window knows its position"));
                assert_eq!(read.unit_base, Some(ahead.encode_utf16().count()), "{select:?} after {before}");
                let streamed = read_stream(&body[..], select, &RecordUnit::Line, asked).expect("read the stream");
                assert_eq!(streamed.unit_base, read.unit_base, "{select:?} after {before}, from a stream");
                let kept = window_in(&input, select, &RecordUnit::Line).expect("lines cut through the lattice");
                assert_eq!(kept.unit_base, read.unit_base, "{select:?} after {before}, through the lattice");
                let (_, chars) = read_file_with_chars(&path, select, &RecordUnit::Line, Asked::default()).expect("read the file");
                assert_eq!(chars, Some(ahead.chars().count()), "{select:?} after {before}");
            }
            let file = std::fs::File::open(&path).expect("open the file");
            for end in 200..230 {
                let ahead = shown(end);
                let expected = Tally { units: Some(ahead.encode_utf16().count()), chars: Some(ahead.chars().count()) };
                for block in [1, 2, 3, 5, 64] {
                    let (_, gone) = count_lines_in_blocks(&file, 0, end, block, Count { units: true, chars: true }).expect("count the lines");
                    assert_eq!(gone, expected, "..{end} after {before} in blocks of {block}");
                }
            }
        }
        std::fs::remove_dir_all(&dir).expect("remove the directory");
    }

    /// Ahead of a window of a file opening with any mark, read from either
    /// end, the characters counted are those of the whole file decoded, up
    /// to there, and the window is the one a read that counts none gives.
    #[test]
    fn the_characters_ahead_of_a_window_are_the_whole_text_s() {
        let dir = std::env::temp_dir().join(format!("trex-window-chars-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create the directory");
        let mut body = String::new();
        for i in 0..3_000 {
            body.push_str(&format!("line {i} caf\u{E9} \u{4E2D}\u{6587} \u{1F600}\n"));
            if i % 7 == 6 {
                body.push('\n');
            }
        }
        let selects = [
            Select::Head(3),
            Select::Tail(1),
            Select::Tail(500),
            Select::Range { from: Some(10), to: Some(20) },
            Select::Range { from: Some(2_000), to: None },
        ];
        for encoding in MARKED {
            let raw = marked(&body, encoding);
            let text = crate::encoding::decode(raw.clone());
            let path = dir.join(format!("{encoding:?}.txt"));
            std::fs::write(&path, &raw).expect("write the file");
            for unit in [RecordUnit::Line, RecordUnit::Paragraph] {
                for select in selects {
                    let (window, chars) =
                        read_file_with_chars(&path, select, &unit, Asked::default()).expect("read the file");
                    let at = window.byte_base.expect("a window whose characters are counted is placed");
                    let expected = std::str::from_utf8(&text[..at]).expect("decoded text is UTF-8").chars().count();
                    assert_eq!(chars, Some(expected), "{encoding:?}: {select:?} over {unit:?}");
                    let plain = read_file(&path, select, &unit, Asked::default()).expect("read the file");
                    assert_eq!(window.bytes, plain.bytes, "{encoding:?}: {select:?} over {unit:?}");
                }
            }
        }
        std::fs::remove_dir_all(&dir).expect("remove the directory");
    }

    /// A window with a NUL byte comes back marked binary without the rest
    /// of the file read, or read whole and decoded where binary input is read
    /// as text; a file opening with a byte order mark is read as the text it
    /// declares, its tail placed in that text only where it is asked to be,
    /// and says which encoding its mark declared.
    #[test]
    fn a_nul_marks_a_window_binary_and_a_mark_is_read_as_the_text_it_declares() {
        let dir = std::env::temp_dir().join(format!("trex-window-enc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create the directory");
        let bin = dir.join("tail.bin");
        std::fs::write(&bin, b"text\nmore\nzero\0here\n").expect("write the file");
        let marked = read_file(&bin, Select::Tail(1), &RecordUnit::Line, Asked::default()).expect("read the file");
        assert!(marked.binary);
        assert_eq!(marked.bytes, b"zero\0here\n");
        let as_text = Asked { binary: true, ..Asked::default() };
        let read = read_file(&bin, Select::Tail(1), &RecordUnit::Line, as_text).expect("read the file");
        assert!(read.binary);
        assert_eq!((read.bytes.as_slice(), read.line_base), (&b"zero\0here\n"[..], Some(2)));
        // A NUL outside the window is not read, so it marks nothing.
        let clean = read_file(&bin, Select::Head(2), &RecordUnit::Line, Asked::default()).expect("read the file");
        assert!(!clean.binary);

        let utf16 = dir.join("log.txt");
        let text = "one\ntwo \u{4E2D}\nthree\n";
        let mut raw = vec![0xFF, 0xFE];
        raw.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        std::fs::write(&utf16, &raw).expect("write the file");
        let w = read_file(&utf16, Select::Tail(2), &RecordUnit::Line, Asked::default()).expect("read the file");
        assert_eq!(w.bytes, "two \u{4E2D}\nthree\n".as_bytes());
        assert_eq!((w.byte_base, w.line_base, w.binary), (None, None, false));
        assert_eq!((w.encoding, w.input_len), (Encoding::Utf16Le, raw.len()));
        let placed = Asked { offsets: true, ..Asked::default() };
        let w = read_file(&utf16, Select::Tail(2), &RecordUnit::Line, placed).expect("read the file");
        assert_eq!((w.byte_base, w.line_base), (Some(4), Some(1)));
        let streamed = read_stream(raw.as_slice(), Select::Head(1), &RecordUnit::Line, Asked::default())
            .expect("read the stream");
        assert_eq!(streamed.bytes, b"one\n");
        std::fs::remove_dir_all(&dir).expect("remove the directory");
    }

    #[test]
    fn a_tail_and_an_open_range_run_to_the_end() {
        assert!(Select::Tail(3).runs_to_end());
        assert!(Select::Range { from: Some(4), to: None }.runs_to_end());
        assert!(!Select::Head(3).runs_to_end());
        assert!(!Select::Range { from: None, to: Some(9) }.runs_to_end());
    }

    /// The newline units the byte search finds are the ones a walk over every
    /// unit finds, in text whose other units contain the newline byte, whole or
    /// straddling two of them.
    #[test]
    fn the_newline_units_found_by_the_byte_search_are_those_a_walk_finds() {
        let text = "a\n\u{0A41}\u{4E00}\n\u{010A}\u{0A0A}\n\n\u{10A0A}x\u{0A00}\n\u{0A}";
        for encoding in [Encoding::Utf16Le, Encoding::Utf16Be, Encoding::Utf32Le, Encoding::Utf32Be] {
            let bytes = crate::encoding::encode(text.as_bytes(), encoding).into_owned();
            let newline = encoding.newline();
            let width = newline.len();
            let walked: Vec<usize> =
                bytes.chunks_exact(width).enumerate().filter(|(_, u)| *u == newline).map(|(i, _)| i * width).collect();
            assert_eq!(walked.len(), 6, "{encoding:?}");
            assert_eq!(count_units(&bytes, newline), walked.len(), "{encoding:?}");
            assert_eq!(nth_unit(&bytes, newline, 0), None);
            assert_eq!(nth_unit_back(&bytes, newline, 0), None);
            for k in 1..=walked.len() + 1 {
                assert_eq!(nth_unit(&bytes, newline, k), walked.get(k - 1).copied(), "{encoding:?} {k}");
                assert_eq!(nth_unit_back(&bytes, newline, k), walked.iter().rev().nth(k - 1).copied(), "{encoding:?} {k}");
            }
        }
    }

    /// One round of what a window of a file's last ten lines costs, for a
    /// runner that calls it once a round: over each file `TREX_WINDOW_FILES`
    /// lists, separated by `;`, the window [`window_of`] cuts, the count of the
    /// newlines ahead of it and the count of the UTF-16 code units ahead of it,
    /// each five times, the files in an order the round `TREX_ROUND` names
    /// rotates. Each line gives the median of the five in milliseconds, and a
    /// line for each file gives the lines and units ahead of its window, which
    /// every build gives alike.
    #[test]
    #[ignore = "a timing round over the files TREX_WINDOW_FILES lists, by TREX_ROUND"]
    fn where_a_tail_of_ten_lines_spends_its_time() {
        let files = match std::env::var("TREX_WINDOW_FILES") {
            Ok(files) => files,
            Err(why) => panic!("TREX_WINDOW_FILES names the files to time: {why}"),
        };
        let round: usize = match std::env::var("TREX_ROUND") {
            Ok(round) => match round.parse() {
                Ok(round) => round,
                Err(why) => panic!("TREX_ROUND is a count, not {round:?}: {why}"),
            },
            Err(why) => panic!("TREX_ROUND names the round: {why}"),
        };
        let paths: Vec<&str> = files.split(';').filter(|path| !path.is_empty()).collect();
        // The median of five runs of `run`, in milliseconds.
        let median = |run: &dyn Fn()| {
            let mut times = [0.0f64; 5];
            for time in &mut times {
                let clock = std::time::Instant::now();
                run();
                *time = clock.elapsed().as_secs_f64() * 1e3;
            }
            times.sort_by(f64::total_cmp);
            times[2]
        };
        for k in 0..paths.len() {
            let path = paths[(round + k) % paths.len()];
            let bytes = match std::fs::read(path) {
                Ok(bytes) => bytes,
                Err(why) => panic!("{path}: {why}"),
            };
            let name = Path::new(path).file_name().map_or_else(|| path.to_string(), |name| name.to_string_lossy().into_owned());
            let window = match window_of(&bytes, Select::Tail(10), &RecordUnit::Line) {
                Ok(window) => window,
                Err(why) => panic!("{path}: the tail was not cut: {why}"),
            };
            let ahead = &bytes[..window.byte_base.expect("a window of text in memory says where it starts")];
            println!("found\ttail 10 {name}\t{:?} lines and {:?} units ahead", window.line_base, window.unit_base);
            let tail = median(&|| {
                std::hint::black_box(window_of(std::hint::black_box(&bytes), Select::Tail(10), &RecordUnit::Line).is_ok());
            });
            let newlines = median(&|| {
                std::hint::black_box(count_byte_split(std::hint::black_box(ahead), b'\n'));
            });
            let units = median(&|| {
                std::hint::black_box(crate::encoding::utf16_units(std::hint::black_box(ahead)));
            });
            println!("arm\ttail 10 {name}\t{tail:.3}");
            println!("arm\tnewlines ahead {name}\t{newlines:.3}");
            println!("arm\tunits ahead {name}\t{units:.3}");
        }
    }
}
