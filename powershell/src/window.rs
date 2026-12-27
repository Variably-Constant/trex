//! The part of each input a cmdlet reads: -Head, -Tail and -Lines, counted
//! in lines or in records of -Record, read from the end of a file nearest them
//! and no further, and placed at the input's own line numbers and UTF-16
//! offsets, or under a raw search at a file's or an array's byte offsets.

use std::path::Path;
use std::sync::Arc;

use pwrs::prelude::*;
use trex::files::ReadAs;

use crate::common::{Offsets, OffsetUnit, arg_err, read_err};

/// The window -Head, -Tail or -Lines names, where one of them names one.
///
/// -Lines is a range as the `trex` command's `--lines` takes one, `"100..200"`,
/// `"100.."`, `"..200"` or `"7"`, or PowerShell's own range of line numbers,
/// `100..200`, read from its first number to its last.
pub(crate) fn select_of(
    head: Option<u32>,
    tail: Option<u32>,
    lines: &Option<PsObject>,
) -> PsResult<Option<trex::window::Select>> {
    use trex::window::Select;
    let range = match lines {
        None => None,
        Some(given) => Some(range_of(given)?),
    };
    match (head, tail, range) {
        (None, None, None) => Ok(None),
        (Some(n), None, None) => Ok(Some(Select::Head(n as usize))),
        (None, Some(n), None) => Ok(Some(Select::Tail(n as usize))),
        (None, None, Some(r)) => Ok(Some(r)),
        _ => Err(arg_err("TrexWindow", "-Head, -Tail and -Lines each name the part read; give one")),
    }
}

/// The part of each input a cmdlet reads: the window -Head, -Tail or -Lines
/// names, counted in records of -Record, or the whole input, and how a raw
/// search reads a file, `None` for a token pattern.
#[derive(Clone)]
pub(crate) struct Part {
    pub(crate) select: Option<trex::window::Select>,
    pub(crate) unit: trex::records::RecordUnit,
    pub(crate) raw: Option<ReadAs>,
}

impl Default for Part {
    fn default() -> Self {
        Part { select: None, unit: trex::records::RecordUnit::Line, raw: None }
    }
}

impl Part {
    /// The part -Head, -Tail, -Lines and -Record name; -Record counts what the
    /// other three name, so it takes one of them.
    pub(crate) fn of(
        head: Option<u32>,
        tail: Option<u32>,
        lines: &Option<PsObject>,
        unit: &Option<String>,
    ) -> PsResult<Part> {
        let select = select_of(head, tail, lines)?;
        let unit = match unit {
            None => trex::records::RecordUnit::Line,
            Some(_) if select.is_none() => {
                return Err(arg_err("TrexUnit", "-Record says what -Head, -Tail and -Lines count; give one of them"));
            }
            Some(name) => {
                trex::records::RecordUnit::parse(name).map_err(|e| arg_err("TrexUnit", format!("-Record: {e}")))?
            }
        };
        Ok(Part { select, unit, raw: None })
    }

    /// This part for the raw search `raw` says, where the pattern is one.
    #[must_use]
    pub(crate) fn under(mut self, raw: Option<ReadAs>) -> Part {
        self.raw = raw;
        self
    }

    /// How a file's bytes are read as text, which a file's edits are written
    /// back through.
    pub(crate) fn read_as(&self) -> ReadAs {
        self.raw.unwrap_or(ReadAs::Decoded)
    }

    /// What a file's offsets count: bytes under a raw search, and UTF-16 code
    /// units otherwise.
    pub(crate) fn file_offsets(&self) -> OffsetUnit {
        if self.raw.is_some() { OffsetUnit::Bytes } else { OffsetUnit::Utf16 }
    }

    /// `text`, a string handed in whole, cut to this part.
    ///
    /// # Errors
    ///
    /// What the unit's records report: see [`trex::records::RecordUnit::records`].
    pub(crate) fn of_text(&self, text: &str) -> PsResult<Read> {
        Read::of_text(text, self.select, &self.unit)
    }

    /// What a cmdlet was handed as its text, cut to this part: the
    /// `Trex.Input` given to -Input, read as [`Read::of_kept`] reads one; the
    /// string given to -InputObject, through the input the module made for it
    /// where the string was handed again; or the string piped in.
    ///
    /// # Errors
    ///
    /// The input was disposed; the string is a `Trex.Input`'s name, which
    /// -InputObject is handed when an input is named to it; or what the unit's
    /// records report.
    pub(crate) fn of_given(&self, text: crate::remembered::Handed<'_>, input: &Option<PsProxy<crate::input::TrexInput>>) -> PsResult<Read> {
        match crate::remembered::given_or_read(input, "InputObject", text)? {
            crate::remembered::Remembered::Kept(kept) => Read::of_kept(kept, self.select, &self.unit),
            crate::remembered::Remembered::Plain(own) => self.of_text(&own),
        }
    }

    /// This part of `bytes`, an array read as a file holding them is, as
    /// [`read_array`] reads it.
    pub(crate) fn of_array(&self, bytes: &[u8], binary: bool) -> Result<Option<Read>, PsError> {
        read_array(bytes, self.select, &self.unit, binary, self.raw)
    }

    /// This part of `src`, a file or a member of an archive, as
    /// [`read_source`] reads it.
    pub(crate) fn read(&self, src: &trex::files::Source, binary: bool, placed: bool) -> Result<Option<Read>, PsError> {
        read_source(src, self.select, &self.unit, binary, placed, self.raw)
    }

    /// This part of `src`, which -Follow reads on after it: a file as
    /// [`read_growing`] reads it, and a member of an archive, which is not
    /// followed, as [`Self::read`] does.
    pub(crate) fn read_to_follow(&self, src: &trex::files::Source, binary: bool, placed: bool) -> Result<Option<Read>, PsError> {
        match src {
            trex::files::Source::File(path) => read_growing(path, self.select, &self.unit, binary, placed, self.raw),
            trex::files::Source::Member { .. } | trex::files::Source::Stdin => self.read(src, binary, placed),
        }
    }
}

/// A line number -Lines names, which counts from one.
fn line_number(n: i64) -> PsResult<usize> {
    if n < 1 {
        return Err(arg_err("TrexLines", format!("-Lines counts lines from 1, and {n} names none")));
    }
    usize::try_from(n).map_err(|e| arg_err("TrexLines", format!("-Lines {n}: {e}")))
}

/// The range -Lines names: a string, or the numbers of PowerShell's range.
fn range_of(given: &PsObject) -> PsResult<trex::window::Select> {
    use trex::window::Select;
    if given.type_name()? == "System.String" {
        let text = String::from_ps(given)?;
        return Select::parse_range(&text).map_err(|e| arg_err("TrexLines", format!("-Lines {e}")));
    }
    let numbers = <Vec<i64> as FromPs>::from_ps(given)
        .map_err(|e| arg_err("TrexLines", format!("-Lines takes a range as 100..200 or \"100..\": {e}")))?;
    let (Some(&first), Some(&last)) = (numbers.first(), numbers.last()) else {
        return Err(arg_err("TrexLines", "-Lines names no line"));
    };
    let (from, to) = (line_number(first)?, line_number(last)?);
    if from > to {
        return Err(arg_err("TrexLines", format!("-Lines runs from {from} back to {to}; give it ascending")));
    }
    Ok(Select::Range { from: Some(from), to: Some(to) })
}

/// What holds the bytes of a part read: the module's own, or the text a
/// `Trex.Input` keeps, lent for as long as the read is held and never copied.
pub(crate) enum Lent {
    Own(Vec<u8>),
    Kept(Arc<crate::input::Kept>),
}

impl std::ops::Deref for Lent {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            Lent::Own(bytes) => bytes,
            Lent::Kept(kept) => kept.bytes(),
        }
    }
}

impl Lent {
    /// The bytes.
    pub(crate) fn as_slice(&self) -> &[u8] {
        self
    }
}

/// One input as a cmdlet reads it: what it read, and that part's offset in
/// the input.
pub(crate) struct Read {
    /// The part read: a string's or a kept text's UTF-8; a file's or an
    /// array's text as it was decoded, or its bytes under a raw search, UTF-8
    /// or not.
    pub(crate) bytes: Lent,
    /// Where `bytes` begins in the input's UTF-8 text or its bytes, where that
    /// was counted: a report placing nothing reads a UTF-16 or UTF-32 file's
    /// tail without it.
    pub(crate) byte_base: Option<usize>,
    /// How many lines of the input come before `bytes`, where they were
    /// counted: a report placing nothing reads a tail without them.
    pub(crate) line_base: Option<usize>,
    /// How many units of `offsets` come before `bytes` in the input, where
    /// they were counted.
    pub(crate) unit_base: Option<usize>,
    /// What the input's offsets count: UTF-16 code units, as .NET indexes a
    /// string, or bytes where a raw search read a file or an array.
    pub(crate) offsets: OffsetUnit,
    /// How much of the input was read, in its own bytes, from which a follow of
    /// it goes on.
    pub(crate) input_len: usize,
    /// The encoding the input's opening declared.
    pub(crate) encoding: trex::encoding::Encoding,
}

impl Read {
    /// A string handed in whole, with nothing before it.
    pub(crate) fn whole(text: String) -> Read {
        Read {
            input_len: text.len(),
            bytes: Lent::Own(text.into_bytes()),
            byte_base: Some(0),
            line_base: Some(0),
            unit_base: Some(0),
            offsets: OffsetUnit::Utf16,
            encoding: trex::encoding::Encoding::Utf8,
        }
    }

    /// The whole of what a `Trex.Input` keeps, with nothing before it: the
    /// text, read as the string the input was made from, or a mapped file's
    /// bytes, read as bytes at their byte offsets. Its bytes are lent, and
    /// none is copied.
    pub(crate) fn of_input(kept: Arc<crate::input::Kept>) -> Read {
        let offsets = if kept.as_bytes() { OffsetUnit::Bytes } else { OffsetUnit::Utf16 };
        Read {
            input_len: kept.bytes().len(),
            bytes: Lent::Kept(kept),
            byte_base: Some(0),
            line_base: Some(0),
            unit_base: Some(0),
            offsets,
            encoding: trex::encoding::Encoding::Utf8,
        }
    }

    /// What a `Trex.Input` keeps, where this is the whole of one: an operation
    /// with a form that reads through an input's kept readings takes it.
    pub(crate) fn kept(&self) -> Option<&crate::input::Kept> {
        match &self.bytes {
            Lent::Own(_) => None,
            Lent::Kept(kept) => Some(kept),
        }
    }

    /// What a `Trex.Input` keeps, cut to the window `select` names in records
    /// of `unit` where it names one, as [`Self::of_text`] cuts the string the
    /// input was made from: the whole input lends its bytes, and a window of
    /// lines is found from the line feeds and the UTF-16 code units the input
    /// keeps of each chunk.
    ///
    /// # Errors
    ///
    /// What the unit's records report: see [`trex::records::RecordUnit::records`].
    pub(crate) fn of_kept(
        kept: Arc<crate::input::Kept>,
        select: Option<trex::window::Select>,
        unit: &trex::records::RecordUnit,
    ) -> PsResult<Read> {
        // A mapped file's window is held as a raw search's is, at its byte
        // offsets.
        let raw = kept.as_bytes().then_some(ReadAs::Bytes);
        Ok(match select {
            None => Read::of_input(kept),
            Some(select) => {
                from_window(trex::window::window_in(&kept.whole(), select, unit).map_err(crate::common::records_err)?, raw)
            }
        })
    }

    /// `bytes`, an input held whole, decoded from whatever UTF encoding its
    /// byte order mark declares, or under a raw search as `raw` reads it, at
    /// its byte offsets. A byte that is no part of a UTF-8 character stays as
    /// it is, so a pattern finds what the `trex` command finds.
    pub(crate) fn of_held(bytes: Vec<u8>, raw: Option<ReadAs>) -> Read {
        let input_len = bytes.len();
        let declared = trex::encoding::Encoding::declared(&bytes).0;
        let (bytes, encoding, offsets) = match raw {
            Some(ReadAs::Bytes) => (bytes, trex::encoding::Encoding::Utf8, OffsetUnit::Bytes),
            Some(ReadAs::Decoded | ReadAs::Lossy) => (trex::encoding::decode(bytes), declared, OffsetUnit::Bytes),
            None => (trex::encoding::decode(bytes), declared, OffsetUnit::Utf16),
        };
        Read {
            bytes: Lent::Own(bytes),
            byte_base: Some(0),
            line_base: Some(0),
            unit_base: Some(0),
            offsets,
            input_len,
            encoding,
        }
    }

    /// The line index a report over this text reads positions from, the
    /// input's own lines and offsets.
    pub(crate) fn index(&self) -> trex::files::LineIndex {
        trex::files::LineIndex::new(&self.bytes).within(self.byte_base, self.line_base)
    }

    /// [`Self::index`] placing offsets in the input's own unit, as a rule's
    /// message writes `${start}` and `${end}` in this module.
    pub(crate) fn placing_index(&self) -> trex::files::LineIndex {
        self.index().counting(&self.bytes, self.offsets, self.unit_base)
    }

    /// Byte offsets of this part read as the input's offsets.
    pub(crate) fn units(&self) -> Offsets<'_> {
        Offsets::new(&self.bytes, self.offsets)
    }

    /// Whether a raw search's span of this part has an offset wherever it
    /// starts and ends: a string has none inside a character.
    pub(crate) fn holds_any_span(&self) -> bool {
        self.offsets == OffsetUnit::Bytes
    }

    /// How many units of the input come before this part, which a match's
    /// Start adds to its own offset in it.
    ///
    /// # Errors
    ///
    /// They were not counted: a report placing its matches asks for them, so
    /// this is one placing a match it chose not to place.
    pub(crate) fn units_ahead(&self) -> PsResult<usize> {
        self.unit_base.ok_or_else(unplaced)
    }

    /// Where this part begins in the input's UTF-8 text or its bytes, which a
    /// match's byte offsets add to their own.
    ///
    /// # Errors
    ///
    /// It was not counted: a report placing its matches asks for it, so this
    /// is one placing a match it chose not to place.
    pub(crate) fn base(&self) -> PsResult<usize> {
        self.byte_base.ok_or_else(unplaced)
    }

    /// `text`, a string handed in whole, cut to the window `select` names in
    /// records of `unit` where it names one.
    ///
    /// # Errors
    ///
    /// What the unit's records report: see [`trex::records::RecordUnit::records`].
    pub(crate) fn of_text(text: &str, select: Option<trex::window::Select>, unit: &trex::records::RecordUnit) -> PsResult<Read> {
        Ok(match select {
            None => Read::whole(text.to_string()),
            Some(select) => {
                from_window(trex::window::window_of(text.as_bytes(), select, unit).map_err(crate::common::records_err)?, None)
            }
        })
    }
}

/// The error for a match placed in an input whose text ahead of the part
/// read was not counted: whatever places what it writes asks for them, so
/// this is one placing a match it chose not to place.
pub(crate) fn unplaced() -> PsError {
    PsError::new(
        ErrorCategory::InvalidOperation,
        "TrexUnplaced",
        "the text ahead of the part read was not counted, and this places what it writes",
    )
    .with_exception("System.InvalidOperationException")
}

/// A window as the module holds it: a raw search's at its byte offsets, and
/// any other's at its UTF-16 offsets, the bytes of each as they were read.
fn from_window(w: trex::window::Window, raw: Option<ReadAs>) -> Read {
    let (unit_base, offsets) = match raw {
        Some(_) => (w.byte_base, OffsetUnit::Bytes),
        None => (w.unit_base, OffsetUnit::Utf16),
    };
    Read {
        bytes: Lent::Own(w.bytes),
        byte_base: w.byte_base,
        line_base: w.line_base,
        unit_base,
        offsets,
        input_len: w.input_len,
        encoding: w.encoding,
    }
}

/// What a window of an input is asked for: `placed` counts the lines, the
/// offsets and the UTF-16 code units ahead of a tail, and a raw search reads
/// every input, as the bytes it is unless it decodes them.
fn asked_of(binary: bool, placed: bool, raw: Option<ReadAs>) -> trex::window::Asked {
    trex::window::Asked {
        numbers: placed,
        offsets: placed,
        binary: binary || raw.is_some(),
        units: placed && raw.is_none(),
        undecoded: raw == Some(ReadAs::Bytes),
        growing: false,
    }
}

/// The file at `path`, decoded from whatever UTF encoding its byte-order
/// mark declares, or under a raw search as `raw` reads it: the part `select`
/// names in records of `unit` where it names one, read from the end nearest
/// it, and the whole file where it does not; none for a binary file a token
/// pattern reads unless `binary` asks for those too. `placed` counts the
/// lines, the UTF-16 code units and, for a UTF-16 or UTF-32 file, the UTF-8
/// bytes ahead of a tail, for a report that places what it writes; a head and
/// a range know theirs without it.
pub(crate) fn read_file(
    path: &Path,
    select: Option<trex::window::Select>,
    unit: &trex::records::RecordUnit,
    binary: bool,
    placed: bool,
    raw: Option<ReadAs>,
) -> Result<Option<Read>, PsError> {
    let Some(select) = select else {
        let bytes = std::fs::read(path).map_err(|e| crate::common::read_io_err(&path.display().to_string(), &e))?;
        return Ok(whole_of(bytes, binary, raw));
    };
    part_of(path, select, unit, asked_of(binary, placed, raw), raw)
}

/// The part `select` names in records of `unit` of the file at `path`, read
/// as `asked` asks; none for a binary file that is not asked for.
fn part_of(
    path: &Path,
    select: trex::window::Select,
    unit: &trex::records::RecordUnit,
    asked: trex::window::Asked,
    raw: Option<ReadAs>,
) -> Result<Option<Read>, PsError> {
    let window = trex::window::read_file(path, select, unit, asked)
        .map_err(|e| crate::common::read_io_err(&path.display().to_string(), &e))?;
    if window.binary && !asked.binary {
        return Ok(None);
    }
    Ok(Some(from_window(window, raw)))
}

/// [`read_file`] for a file that -Follow reads on after this part: where the
/// end of the file cuts a character, the part ends before that character, and
/// a follow from [`Read::input_len`] reads it whole.
pub(crate) fn read_growing(
    path: &Path,
    select: Option<trex::window::Select>,
    unit: &trex::records::RecordUnit,
    binary: bool,
    placed: bool,
    raw: Option<ReadAs>,
) -> Result<Option<Read>, PsError> {
    let asked = trex::window::Asked { growing: true, ..asked_of(binary, placed, raw) };
    match select {
        Some(select) => part_of(path, select, unit, asked, raw),
        None => part_of(path, trex::window::Select::WHOLE, &trex::records::RecordUnit::Line, asked, raw),
    }
}

/// [`read_file`] for any input a walk gives: a file as that reads it, and a
/// member of an archive from the bytes it carries, its part cut as a
/// stream's is.
pub(crate) fn read_source(
    src: &trex::files::Source,
    select: Option<trex::window::Select>,
    unit: &trex::records::RecordUnit,
    binary: bool,
    placed: bool,
    raw: Option<ReadAs>,
) -> Result<Option<Read>, PsError> {
    let bytes = match src {
        trex::files::Source::File(path) => return read_file(path, select, unit, binary, placed, raw),
        trex::files::Source::Member { bytes, .. } => bytes,
        trex::files::Source::Stdin => return Err(read_err(&src.name(), "the standard input is not walked")),
    };
    held_part(bytes, select, unit, binary, placed, raw).map_err(|e| read_err(&src.name(), e))
}

/// `bytes`, an array read as a file holding them is, every line and offset
/// placed.
pub(crate) fn read_array(
    bytes: &[u8],
    select: Option<trex::window::Select>,
    unit: &trex::records::RecordUnit,
    binary: bool,
    raw: Option<ReadAs>,
) -> Result<Option<Read>, PsError> {
    held_part(bytes, select, unit, binary, true, raw).map_err(|e| read_err("-InputBytes", e))
}

/// The part `select` names of `bytes`, an input held in memory, cut as a
/// stream's is, and the whole of it where `select` names none.
fn held_part(
    bytes: &[u8],
    select: Option<trex::window::Select>,
    unit: &trex::records::RecordUnit,
    binary: bool,
    placed: bool,
    raw: Option<ReadAs>,
) -> std::io::Result<Option<Read>> {
    let Some(select) = select else {
        return Ok(whole_of(bytes.to_vec(), binary, raw));
    };
    let asked = asked_of(binary, placed, raw);
    let window = trex::window::read_stream(bytes, select, unit, asked)?;
    if window.binary && !asked.binary {
        return Ok(None);
    }
    Ok(Some(from_window(window, raw)))
}

/// `bytes`, an input read whole, as [`Read::of_held`] reads it; none for a
/// binary input a token pattern reads unless `binary` asks for those too.
fn whole_of(bytes: Vec<u8>, binary: bool, raw: Option<ReadAs>) -> Option<Read> {
    if !binary && raw.is_none() && trex::files::is_binary(&bytes) {
        return None;
    }
    Some(Read::of_held(bytes, raw))
}
