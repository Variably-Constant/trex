//! The analysis axes: readings of an input's structure that need no pattern,
//! one cmdlet an axis, carrying what the `trex` command's analysis commands
//! print.
//!
//! Each cmdlet writes one report an input: a string piped in, or each file
//! -Path names. A report has the axis's summary readings and the points it
//! marks, each point the frame of its token or byte, so a point carries its
//! reading; -Detail adds every frame. Offsets are UTF-16 code units, as a
//! match's are, and a point inside a character is reported at the
//! character's offset. The readings are TREX's own, as the
//! single-precision numbers it computes them in.
//!
//! An axis that reads tokens lexes with the atoms in force, the session's or
//! -Library's, so a declared shape or kind is one token of its own; with no
//! atoms declared its readings are the `trex` command's.

use pwrs::prelude::*;

use crate::atoms::{TrexLibrary, atoms_for};
use crate::common::{OffsetUnit, arg_err, file_reading_err, reading_err};
use crate::matching::{next_file, resolved, walk_of, warn_unread};

/// What holds the bytes an axis reads: the module's own text; a text file's
/// bytes, as [`decoded`] reads them; what a `Trex.Input` keeps, lent for as
/// long as the axis reads it and never copied: its text, or the bytes of a
/// file it maps; or the bytes of a binary file a lens reads too.
pub(crate) enum Text {
    Own(String),
    Decoded(Vec<u8>),
    Kept(std::sync::Arc<crate::input::Kept>),
    File(trex::spill::Bytes),
}

impl Text {
    /// The bytes the axis reads: the text as UTF-8, or a file's bytes.
    pub(crate) fn bytes(&self) -> &[u8] {
        match self {
            Text::Own(text) => text.as_bytes(),
            Text::Decoded(bytes) => bytes,
            Text::Kept(kept) => kept.bytes(),
            Text::File(bytes) => bytes,
        }
    }

    /// The bytes with the unit the axis's offsets count in them: UTF-16 code
    /// units of a text, bytes of a mapped or a binary file.
    pub(crate) fn shown(&self) -> Shown<'_> {
        let unit = match self {
            Text::Own(_) | Text::Decoded(_) => OffsetUnit::Utf16,
            Text::Kept(kept) if kept.text().is_some() => OffsetUnit::Utf16,
            Text::Kept(_) | Text::File(_) => OffsetUnit::Bytes,
        };
        Shown { bytes: self.bytes(), unit }
    }
}

/// The bytes of a text file as the `trex` command reads them: decoded where
/// they are UTF-16 or UTF-32, a UTF-8 mark left out. A byte that is no part of
/// a UTF-8 character stays as it is, and a report shows it as U+FFFD. `None`
/// for a binary file.
pub(crate) fn decoded(source: &trex::files::Source) -> Result<Option<Vec<u8>>, PsError> {
    let raw = trex::files::read_source(source).map_err(|e| crate::common::read_err(&source.name(), e))?;
    Ok((!trex::files::is_binary(&raw)).then(|| trex::encoding::decode(raw)))
}

/// One input an axis reads: the file it came from, empty for a string, its
/// text, and the file's own bytes, where a lens reads them.
pub(crate) struct Input {
    pub(crate) path: String,
    pub(crate) text: Text,
    pub(crate) file: Option<FileBytes>,
}

/// A file's own bytes, with what the container it is a member of says of it.
pub(crate) struct FileBytes {
    bytes: trex::spill::Bytes,
    fields: Vec<trex::detect::Field>,
}

/// Bytes an axis read, beside the unit its offsets count: UTF-16 code units
/// of a text, or bytes of a mapped or a binary file, which answers as bytes.
#[derive(Clone, Copy)]
pub(crate) struct Shown<'a> {
    pub(crate) bytes: &'a [u8],
    pub(crate) unit: OffsetUnit,
}

impl Input {
    /// The input's length in the units its offsets count: UTF-16 code units
    /// of a text, bytes of a mapped file.
    pub(crate) fn length(&self) -> i64 {
        let shown = self.text.shown();
        shown.unit.count_lossy(shown.bytes) as i64
    }

    /// What a `Trex.Input` keeps, where the axis was handed one: an axis with
    /// a form that reads through an input's kept readings takes it.
    pub(crate) fn kept(&self) -> Option<&crate::input::Kept> {
        match &self.text {
            Text::Own(_) | Text::Decoded(_) | Text::File(_) => None,
            Text::Kept(kept) => Some(kept),
        }
    }
}

/// How a cmdlet reads the files a walk finds.
#[derive(Clone, Copy)]
pub(crate) struct ReadFile {
    /// What the walk hands over of a compressed file and of a table.
    contents: trex::files::Contents,
    /// The input the cmdlet makes of a file, or `None` for a file it passes over.
    read: fn(&trex::files::Source) -> Result<Option<Input>, PsError>,
}

impl ReadFile {
    /// Text files, the text inside a compressed file among them.
    pub(crate) const AS_TEXT: ReadFile = ReadFile { contents: trex::files::Contents::Text, read: as_text };
    /// Every file with its own bytes, which a lens reads.
    pub(crate) const WITH_ITS_BYTES: ReadFile = ReadFile { contents: trex::files::Contents::Stored, read: with_its_bytes };
}

/// A text file, as [`decoded`] reads one; `None` for a binary file.
fn as_text(source: &trex::files::Source) -> Result<Option<Input>, PsError> {
    Ok(decoded(source)?.map(|bytes| Input { path: source.name(), text: Text::Decoded(bytes), file: None }))
}

/// A file and its own bytes, which a lens reads: its text decoded, or the
/// bytes where they are binary.
fn with_its_bytes(source: &trex::files::Source) -> Result<Option<Input>, PsError> {
    let path = source.name();
    let bytes = trex::files::read_bytes(source).map_err(|e| crate::common::read_err(&path, e))?;
    let text = if trex::files::is_binary(&bytes) {
        Text::File(bytes.clone())
    } else {
        Text::Decoded(trex::encoding::text_of(&bytes).into_owned())
    };
    let fields = match source {
        trex::files::Source::Member { fields, .. } => fields.clone(),
        trex::files::Source::File(_) | trex::files::Source::Stdin => Vec::new(),
    };
    Ok(Some(Input { path, text, file: Some(FileBytes { bytes, fields }) }))
}

/// The inputs a cmdlet was given, handed to `each` one at a time: the string
/// piped in, or every file -Path or -LiteralPath names, walked and decoded as
/// a scan reads one. A file that cannot be read is an error record, and the
/// rest are still read.
pub(crate) fn each_input(
    ps: &Pipeline<'_>,
    text: &str,
    path: &[String],
    literal_path: &[String],
    read: ReadFile,
    mut each: impl FnMut(Input) -> PsResult<()>,
) -> PsResult<()> {
    inputs_while(ps, text, path, literal_path, read, |input| each(input).map(|()| true))
}

/// [`each_input`] for a cmdlet that also takes -Input: the `Trex.Input`
/// given there is handed to `each` as it keeps its text, none of it copied,
/// and so is the input the module made for a string handed it again.
///
/// # Errors
///
/// The input was disposed, or a string -InputObject, -Path or -LiteralPath
/// was handed is a `Trex.Input`'s name, which each is handed when an input
/// is named to it or lands on it by position.
pub(crate) fn each_given(
    ps: &Pipeline<'_>,
    text: crate::remembered::Handed<'_>,
    input: &Option<PsProxy<crate::input::TrexInput>>,
    path: &[String],
    literal_path: &[String],
    each: impl FnMut(Input) -> PsResult<()>,
) -> PsResult<()> {
    each_given_read(ps, text, input, path, literal_path, ReadFile::AS_TEXT, each)
}

/// [`each_given`] with each file read as `read` reads one.
pub(crate) fn each_given_read(
    ps: &Pipeline<'_>,
    text: crate::remembered::Handed<'_>,
    input: &Option<PsProxy<crate::input::TrexInput>>,
    path: &[String],
    literal_path: &[String],
    read: ReadFile,
    mut each: impl FnMut(Input) -> PsResult<()>,
) -> PsResult<()> {
    if input.is_some() || (path.is_empty() && literal_path.is_empty()) {
        let text = match crate::remembered::given_or_read(input, "InputObject", text)? {
            crate::remembered::Remembered::Kept(kept) => Text::Kept(kept),
            crate::remembered::Remembered::Plain(own) => Text::Own(own),
        };
        return each(Input { path: String::new(), text, file: None });
    }
    for named in path {
        crate::input::refuse_named("Path", named)?;
    }
    for named in literal_path {
        crate::input::refuse_named("LiteralPath", named)?;
    }
    each_input(ps, "", path, literal_path, read, each)
}

/// [`each_input`], until `each` answers that no later input is wanted.
pub(crate) fn inputs_while(
    ps: &Pipeline<'_>,
    text: &str,
    path: &[String],
    literal_path: &[String],
    read: ReadFile,
    mut each: impl FnMut(Input) -> PsResult<bool>,
) -> PsResult<()> {
    if path.is_empty() && literal_path.is_empty() {
        return each(Input { path: String::new(), text: Text::Own(text.to_string()), file: None }).map(|_| ());
    }
    let (given, literal) = if literal_path.is_empty() { (path, false) } else { (literal_path, true) };
    let named = resolved(ps, given, literal)?;
    let opts = trex::files::WalkOptions { contents: read.contents, ..trex::files::WalkOptions::default() };
    let mut inputs = walk_of(ps, &named, &opts)?;
    while let Some(source) = next_file(ps, &mut inputs)? {
        if ps.stopping() {
            break;
        }
        if source == trex::files::Source::Stdin {
            continue;
        }
        match (read.read)(&source) {
            Ok(Some(input)) => {
                if !each(input)? {
                    break;
                }
            }
            Ok(None) => warn_unread(ps, &source, &named, crate::common::binary_file_notice)?,
            Err(e) => ps.write_error(&crate::common::going_on(e))?,
        }
    }
    Ok(())
}

/// From this many bytes a cmdlet lexes its input across the cores, as the
/// commands do.
const LEX_ACROSS_FROM: usize = 1 << 20;

/// The tokens of `bytes` as the atoms in `shapes` lex them: every token, or
/// only the significant ones, which leaves out whitespace.
pub(crate) fn lexed(bytes: &[u8], shapes: &trex::ShapeSet, significant: bool) -> Vec<trex::token::Token> {
    let toks = if shapes.is_empty() && bytes.len() < LEX_ACROSS_FROM {
        trex::lexer::lex(bytes)
    } else if shapes.is_empty() {
        trex::lattice::whole_lex(bytes)
    } else {
        trex::lexer::lex_with_shapes(bytes, &trex::lexer::blob_runs(bytes), shapes, 0)
    };
    if significant { toks.into_iter().filter(|t| t.is_significant()).collect() } else { toks }
}

pub(crate) use trex::encoding::{char_end, char_start};

/// UTF-16 offsets of byte offsets given in any order, found in one pass over
/// the text; a byte inside a character takes the character's offset, and
/// bytes that are no UTF-8 count as the U+FFFD that shows them.
pub(crate) fn utf16_offsets(bytes: &[u8], offsets: &[usize]) -> Vec<i64> {
    let starts: Vec<usize> = offsets.iter().map(|&b| char_start(bytes, b)).collect();
    let mut order: Vec<usize> = (0..starts.len()).collect();
    order.sort_by_key(|&i| starts[i]);
    let mut units = crate::common::units_of(bytes);
    let mut out = vec![0i64; starts.len()];
    for i in order {
        out[i] = units.at(starts[i]) as i64;
    }
    out
}

/// The offsets of byte offsets given in any order, in the unit `shown`'s
/// offsets count: UTF-16 code units of a text, as [`utf16_offsets`] finds
/// them, or the bytes themselves of a mapped file.
pub(crate) fn offsets_in(shown: Shown<'_>, offsets: &[usize]) -> Vec<i64> {
    match shown.unit {
        OffsetUnit::Bytes => offsets.iter().map(|&b| b as i64).collect(),
        OffsetUnit::Utf16 | OffsetUnit::CodePoints => utf16_offsets(shown.bytes, offsets),
    }
}

/// The text of a byte span.
pub(crate) fn text_of(bytes: &[u8], (s, e): (usize, usize)) -> String {
    String::from_utf8_lossy(&bytes[s..e]).into_owned()
}

/// The index of the token that begins at byte `at`, among spans sorted by
/// where they begin. A point an axis marks is where a token begins, so a
/// byte that begins none is a reading this cannot place, reported rather
/// than dropped.
pub(crate) fn token_at<S: ByteSpan>(spans: &[S], at: usize) -> PsResult<usize> {
    let i = spans.partition_point(|span| span.range().0 < at);
    match spans.get(i).map(|span| span.range()) {
        Some((s, _)) if s == at => Ok(i),
        _ => Err(PsError::new(
            ErrorCategory::InvalidResult,
            "TrexAxisPoint",
            format!("trex marked byte {at}, which begins no token the axis read"),
        )
        .with_exception("System.InvalidOperationException")),
    }
}

/// The indices of the tokens `points` mark, in the order given.
pub(crate) fn tokens_at<S: ByteSpan>(spans: &[S], points: &[usize]) -> PsResult<Vec<usize>> {
    points.iter().map(|&b| token_at(spans, b)).collect()
}

/// The frames of the tokens at `indices`, each built by `frame` from the
/// token's index, its offset in the unit `shown`'s offsets count, and its
/// text.
pub(crate) fn frames_at<F, S: ByteSpan>(
    shown: Shown<'_>,
    spans: &[S],
    indices: &[usize],
    frame: impl Fn(usize, i64, String) -> F,
) -> Vec<F> {
    let starts: Vec<usize> = indices.iter().map(|&i| spans[i].range().0).collect();
    let offsets = offsets_in(shown, &starts);
    indices.iter().zip(offsets).map(|(&i, offset)| frame(i, offset, text_of(shown.bytes, spans[i].range()))).collect()
}

/// A unit a frame reads, by where it begins and ends: a byte span as a field
/// keeps it, a token, or a supertoken.
pub(crate) trait ByteSpan {
    /// Where the unit begins and ends.
    fn range(&self) -> (usize, usize);
}

impl ByteSpan for (usize, usize) {
    fn range(&self) -> (usize, usize) {
        *self
    }
}

impl ByteSpan for trex::token::Token {
    fn range(&self) -> (usize, usize) {
        (self.start(), self.end())
    }
}

impl ByteSpan for trex::supertoken::SuperToken {
    fn range(&self) -> (usize, usize) {
        (self.start, self.end)
    }
}

/// The significant tokens of an input and the field `kept` hands back over
/// them: through the readings a Trex.Input keeps, where it keeps them, else
/// lexed here and read by `read`, the way the library reads bytes.
pub(crate) fn field_over<F>(
    input: &Input,
    bytes: &[u8],
    kept: impl Fn(&trex::lattice::Input<'_>) -> std::sync::Arc<F>,
    read: impl Fn(&[trex::token::Token]) -> F,
) -> (std::sync::Arc<Vec<trex::token::Token>>, std::sync::Arc<F>) {
    match input.kept() {
        Some(held) => {
            let whole = held.whole();
            let toks = std::sync::Arc::clone(whole.read().significant_tokens());
            (toks, kept(&whole))
        }
        None => {
            let toks = trex::lattice::significant_lex(bytes);
            let f = read(toks.as_slice());
            (std::sync::Arc::new(toks), std::sync::Arc::new(f))
        }
    }
}

/// The units a flow was read over: the significant tokens, or the
/// supertokens.
enum FlowUnits {
    Tokens(std::sync::Arc<Vec<trex::token::Token>>),
    Supers(Vec<trex::supertoken::SuperToken>),
}

impl FlowUnits {
    /// The frames of the units at `indices`, as [`frames_at`] builds them.
    fn frames<F>(&self, shown: Shown<'_>, indices: &[usize], frame: impl Fn(usize, i64, String) -> F) -> Vec<F> {
        match self {
            FlowUnits::Tokens(toks) => frames_at(shown, toks.as_slice(), indices, frame),
            FlowUnits::Supers(units) => frames_at(shown, units.as_slice(), indices, frame),
        }
    }

    /// The indices of the units `points` mark, as [`tokens_at`] finds them.
    fn at(&self, points: &[usize]) -> PsResult<Vec<usize>> {
        match self {
            FlowUnits::Tokens(toks) => tokens_at(toks.as_slice(), points),
            FlowUnits::Supers(units) => tokens_at(units.as_slice(), points),
        }
    }
}

/// The stream an axis reads: the bytes, the significant tokens, or the
/// supertokens they group into, named as a pattern's grain suffix names them.
#[psenum(name = "Trex.Grain")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TrexGrain {
    /// The bytes.
    #[default]
    Byte,
    /// The significant tokens, whitespace left out.
    Token,
    /// The supertokens: runs of tokens read as one unit with a structural role.
    Super,
}

/// The units the Super grain reads, named as -Layer names them.
#[psenum(name = "Trex.Layer")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TrexLayer {
    /// The role cut's units: runs of tokens read as one unit with a
    /// structural role.
    #[default]
    Role,
    /// The lines: a line end ends a unit.
    Line,
    /// The sentences, each ended as -SentenceMarks and -LineEnds read; a
    /// blank line ends one too.
    Sentence,
    /// The clauses: each ends where its sentence ends, or at a mark
    /// -ClauseMarks names.
    Clause,
    /// The paragraphs: a blank line ends one.
    Paragraph,
    /// The input as one unit, from its first token to its last.
    Document,
    /// The caller's own units, the spans -Partition gives.
    Partition,
    /// The records of the cut detection reads the input through, such as a
    /// table's rows past its header.
    Record,
}

impl TrexLayer {
    /// The layer's name as the library spells it.
    fn name(self) -> &'static str {
        match self {
            TrexLayer::Role => "role",
            TrexLayer::Line => "line",
            TrexLayer::Sentence => "sentence",
            TrexLayer::Clause => "clause",
            TrexLayer::Paragraph => "paragraph",
            TrexLayer::Document => "document",
            TrexLayer::Partition => "partition",
            TrexLayer::Record => "record",
        }
    }

    /// The layer `layer` is, named by its name.
    pub(crate) fn of(layer: &trex::supertoken::UnitLayer) -> TrexLayer {
        match layer.name() {
            "line" => TrexLayer::Line,
            "sentence" => TrexLayer::Sentence,
            "clause" => TrexLayer::Clause,
            "paragraph" => TrexLayer::Paragraph,
            "document" => TrexLayer::Document,
            "partition" => TrexLayer::Partition,
            "record" => TrexLayer::Record,
            _ => TrexLayer::Role,
        }
    }
}

/// The marks a sentence or a clause ends at, named as -SentenceMarks names
/// them.
#[psenum(name = "Trex.SentenceMarks")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TrexSentenceMarks {
    /// Every run of `.`, `!` or `?` where space follows.
    Marks,
    /// Such a run before a word that does not begin in lowercase.
    #[default]
    NoLowercase,
    /// As NoLowercase, but no `.` right after a single capital letter or an
    /// abbreviation.
    NotAbbreviated,
}

/// Whether a line end ends a sentence or a clause, named as -LineEnds names
/// it.
#[psenum(name = "Trex.LineEnds")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TrexLineEnds {
    /// A line end ends none.
    Never,
    /// A line end ends one before a line that does not begin in lowercase.
    #[default]
    NoLowercase,
}

/// The marks a clause ends at beside its sentence's end, named as
/// -ClauseMarks names them.
#[psenum(name = "Trex.ClauseMarks")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TrexClauseMarks {
    /// A `,`, `;`, `:` or a dash that does not open a line, where space
    /// follows.
    #[default]
    Every,
    /// Every one of those but a comma.
    Strong,
}

/// The units the Super grain reads over `shown`, from the parameters a cmdlet
/// takes: -Layer names the layer, Record the records of the cut detection
/// reads the input through; -SentenceMarks, -LineEnds and -ClauseMarks the
/// rules a sentence's and a clause's ends are read by; and -Partition the
/// caller's own units, each unit's start and end in turn, in the input's
/// offsets. At the Super grain with none of them given, the layer is the one
/// `UnitLayer::by_what_is_read` reads the input at; at another grain, the
/// role cut.
///
/// # Errors
///
/// Any of them at a grain other than Super, a rule given for a layer that
/// reads no unit by it, a partition beside a layer other than Partition, a
/// rule beside a partition, an odd count of offsets, an offset outside the
/// input, and spans out of order, as a System.ArgumentException.
pub(crate) fn unit_layer(
    grain: TrexGrain,
    layer: Option<TrexLayer>,
    sentence_marks: Option<TrexSentenceMarks>,
    line_ends: Option<TrexLineEnds>,
    clause_marks: Option<TrexClauseMarks>,
    partition: Option<&[i64]>,
    shown: Shown<'_>,
) -> PsResult<trex::supertoken::UnitLayer> {
    let rules = sentence_marks.is_some() || line_ends.is_some() || clause_marks.is_some();
    if (layer.is_some() || rules || partition.is_some()) && grain != TrexGrain::Super {
        return Err(arg_err("TrexLayer", "-Layer, -Partition and the layers' rules read the Super grain: give -Grain Super"));
    }
    if grain != TrexGrain::Super {
        return Ok(trex::supertoken::UnitLayer::Role);
    }
    let Some(offsets) = partition else {
        let marks = sentence_marks.map(|m| match m {
            TrexSentenceMarks::Marks => "marks",
            TrexSentenceMarks::NoLowercase => "no_lowercase",
            TrexSentenceMarks::NotAbbreviated => "not_abbreviated",
        });
        let lines = line_ends.map(|l| match l {
            TrexLineEnds::Never => "never",
            TrexLineEnds::NoLowercase => "no_lowercase",
        });
        let clauses = clause_marks.map(|c| match c {
            TrexClauseMarks::Every => "every",
            TrexClauseMarks::Strong => "strong",
        });
        return trex::supertoken::UnitLayer::named_over(layer.map(TrexLayer::name), marks, lines, clauses, shown.bytes)
            .map_err(|e| arg_err("TrexLayer", e));
    };
    if layer.is_some_and(|l| l != TrexLayer::Partition) {
        return Err(arg_err("TrexLayer", "-Partition gives the caller's own units: give -Layer Partition or no -Layer"));
    }
    if rules {
        return Err(arg_err("TrexLayer", "a partition's units are the caller's own: the layers' rules read none of them"));
    }
    if offsets.len() % 2 != 0 {
        return Err(arg_err("TrexLayer", format!("-Partition takes each unit's start and end in turn, and {} offsets were given", offsets.len())));
    }
    let at = bytes_at(shown, offsets)?;
    let spans = at.chunks(2).map(|pair| (pair[0], pair[1])).collect();
    trex::supertoken::UnitLayer::partition(spans, shown.bytes.len()).map_err(|e| arg_err("TrexLayer", e))
}

/// What a report names as the layer `layer` read at `grain`: the layer as
/// -Layer names it at the Super grain, empty at another.
pub(crate) fn layer_named(grain: TrexGrain, layer: &trex::supertoken::UnitLayer) -> String {
    if grain == TrexGrain::Super { format!("{:?}", TrexLayer::of(layer)) } else { String::new() }
}

/// The byte offsets of offsets in the unit `shown`'s offsets count, given in
/// any order: UTF-16 code units of a text, bytes of a mapped file. An offset
/// between the two units of a surrogate pair takes the byte after the
/// character.
///
/// # Errors
///
/// An offset before the input's start or past its end, as a
/// System.ArgumentException.
fn bytes_at(shown: Shown<'_>, at: &[i64]) -> PsResult<Vec<usize>> {
    let length = shown.unit.count_lossy(shown.bytes);
    let mut given = Vec::with_capacity(at.len());
    for &offset in at {
        match usize::try_from(offset) {
            Ok(o) if o <= length => given.push(o),
            _ => return Err(arg_err("TrexLayer", format!("offset {offset} is outside the input, which is {length} long"))),
        }
    }
    if shown.unit == OffsetUnit::Bytes {
        return Ok(given);
    }
    let mut order: Vec<usize> = (0..given.len()).collect();
    order.sort_by_key(|&i| given[i]);
    let text = shown.bytes;
    let (mut byte, mut units) = (0usize, 0usize);
    let mut out = vec![0usize; given.len()];
    for i in order {
        while units < given[i] && byte < text.len() {
            // Only a character of four bytes takes two units.
            let end = char_end(text, byte);
            units += if end - byte == 4 { 2 } else { 1 };
            byte = end;
        }
        out[i] = byte;
    }
    Ok(out)
}

/// A cut given to a parameter, or `default` where none is: a cut must be a
/// finite number, since `NaN` passes no point and an infinite cut every
/// point or none.
pub(crate) fn cut(parameter: &str, given: Option<f32>, default: f32) -> PsResult<f32> {
    match given {
        Some(v) if !v.is_finite() => Err(arg_err("TrexCut", format!("-{parameter} takes a finite number, not {v}"))),
        Some(v) => Ok(v),
        None => Ok(default),
    }
}

/// The frame at one index as a report's single-frame reading, `$null` where
/// there is none.
pub(crate) fn one<F: IntoPs>(frame: Option<F>) -> PsResult<PsObject> {
    match frame {
        Some(f) => f.into_ps(),
        None => Ok(PsObject::default()),
    }
}

/// One token's magnitude reading.
#[psclass(name = "Trex.MagnitudeFrame", show = "{Text} at {Offset}")]
#[derive(Clone, Default)]
pub struct TrexMagnitudeFrame {
    /// Where the token starts, in UTF-16 code units.
    pub offset: i64,
    /// The token's text.
    pub text: String,
    /// The token's order of magnitude: log10 of the absolute value of a number
    /// or of a value with a unit, log2 of any other token's length in bytes. A
    /// duration counts in milliseconds, a size in bytes.
    pub magnitude: f32,
    /// The change in magnitude from the token before.
    pub gradient: f32,
    /// The sum of squared magnitudes over the 16 tokens ending at this one.
    pub energy: f32,
}

/// One supertoken's magnitude, read over its tile: the supertoken and the
/// bytes back to the one before it.
#[psclass(name = "Trex.MagnitudeSupertoken", show = "{Text} at {Offset}, mean {Mean}")]
#[derive(Clone, Default)]
pub struct TrexMagnitudeSupertoken {
    /// Where the supertoken starts, in UTF-16 code units.
    pub offset: i64,
    /// The supertoken's text.
    pub text: String,
    /// The tile's tokens, whitespace left out.
    pub tokens: i64,
    /// The tile's mean magnitude, 0 for no tokens.
    pub mean: f32,
    /// The tile's largest magnitude; $null for no tokens.
    pub max: Option<f32>,
    /// The tile's energy, the sum of its squared magnitudes.
    pub energy: f32,
    /// How many of the tile's number tokens read as a number, with -Numbers;
    /// $null without it.
    pub numbers: Option<i64>,
}

/// The magnitude axis over one input: the order of magnitude each token
/// carries, where it jumps, and the tokens far from the input's mean.
#[psclass(name = "Trex.MagnitudeReport")]
#[derive(Clone, Default)]
pub struct TrexMagnitudeReport {
    /// The file read, empty for a string.
    pub path: String,
    /// The input's length in UTF-16 code units.
    pub length: i64,
    /// How many tokens the axis read, whitespace left out.
    pub tokens: i64,
    /// The sum of squared magnitudes over the whole input.
    pub total_energy: f32,
    /// The token of greatest magnitude, a Trex.MagnitudeFrame; `$null` for an
    /// input with no tokens.
    pub peak: PsObject,
    /// The tokens whose magnitude differs from the one before by at least
    /// -JumpThreshold orders, three by default.
    pub jumps: Vec<TrexMagnitudeFrame>,
    /// The tokens whose magnitude is at least -OutlierSigma standard
    /// deviations from the input's mean, two and a half by default.
    pub outliers: Vec<TrexMagnitudeFrame>,
    /// Every token's frame, with -Detail.
    pub frames: Vec<TrexMagnitudeFrame>,
    /// What the numbers share below their values, a Trex.NumberReport, with
    /// -Numbers; `$null` without it.
    pub numbers: PsObject,
    /// The numbers of each supertoken of the reading -Lens names, over its
    /// tile, with -Grain Super; empty without -Lens.
    pub number_tiles: Vec<TrexNumberTile>,
    /// The stream read: Token, Byte or Super for the supertokens.
    pub grain: TrexGrain,
    /// The layer the supertokens are at the Super grain, as -Layer names it;
    /// empty at another grain.
    pub layer: String,
    /// Each supertoken's reading over its tile, with -Grain Super.
    pub supertokens: Vec<TrexMagnitudeSupertoken>,
}

/// What the numbers of an input share below their values: the finest decimal
/// place at which a digit is written, the largest step of which every value is
/// a whole multiple, and how often each digit leads one, against the
/// leading-digit law.
#[psclass(name = "Trex.NumberReport", show = "{Count} numbers, step {Step}")]
#[derive(Clone, Default)]
pub struct TrexNumberReport {
    /// How many numbers were read, the unread ones among them: number tokens,
    /// or with -Lens the values the units of its cut carry.
    pub count: i64,
    /// How many of them do not read as a number.
    pub unread: i64,
    /// How many numbers read as zero.
    pub zeros: i64,
    /// The most decimal places a number writes.
    pub decimals: i64,
    /// The power of ten of the finest digit a number writes, its trailing
    /// zeros among its digits; `$null` where no number reads.
    pub finest: Option<i64>,
    /// The largest value of which every number is a whole multiple, as text
    /// exact at any size, such as `0.05` or `1e-1000`; `$null` where every number
    /// that reads is zero, or none reads.
    pub step: PsObject,
    /// How many nonzero numbers lead with each digit, 1 to 9 in order.
    pub leading: Vec<i64>,
    /// The mean distance between each leading digit's share of the nonzero
    /// numbers and the share the leading-digit law gives it; `$null` where no
    /// number is nonzero.
    pub law_distance: Option<f64>,
    /// How many numbers were read from each kind of unit that is not text, an
    /// ordered dictionary such as `@{ sample = 54024 }`; empty where every
    /// number was of text.
    pub kinds: PsObject,
    /// The OR of the magnitudes of the integers read from units that are not
    /// text; `$null` where no such integer is nonzero.
    pub or_bits: Option<u64>,
    /// The low bits zero in every nonzero integer of those units; `$null` where
    /// none was read.
    pub low_zero_bits: Option<i64>,
    /// The bits the largest magnitude of those integers takes; `$null` where
    /// none was read.
    pub high_bits: Option<i64>,
    /// The number of bits in which an integer of the cut's units is stored,
    /// where the cut declares one width for all of them; `$null` otherwise.
    pub width: Option<i64>,
}

/// The numbers of one supertoken of a lens's reading, over its tile: the
/// supertoken and the units back to the one before it.
#[psclass(name = "Trex.NumberTile", show = "{Count} numbers at {Start}")]
#[derive(Clone, Default)]
pub struct TrexNumberTile {
    /// Where the tile starts, in the cut's positions: samples, pixels or atoms
    /// where the cut counts them, else bytes of what it read.
    pub start: i64,
    /// How many of those positions it spans.
    pub length: i64,
    /// How many numbers the tile reads.
    pub count: i64,
    /// How many of them read as zero.
    pub zeros: i64,
}

/// The module's reading of a number profile, `width` the number of bits in
/// which the integers of its units are stored, where the cut declares one
/// width for all of them.
fn number_report(n: &trex::numbers::NumberProfile, width: Option<u32>) -> PsResult<TrexNumberReport> {
    let kinds = PsHashtable(PsType::from_name("System.Collections.Specialized.OrderedDictionary").new(&[])?);
    for kind in trex::numbers::NumberKind::ALL {
        let count = n.of_kind(kind);
        if kind != trex::numbers::NumberKind::Text && count > 0 {
            kinds.set(kind.name(), (count as i64).into_ps()?)?;
        }
    }
    Ok(TrexNumberReport {
        count: n.count as i64,
        unread: n.unread as i64,
        zeros: n.zeros() as i64,
        decimals: n.decimals() as i64,
        finest: n.finest,
        step: one(n.step.as_ref().map(trex::numbers::Step::to_text))?,
        leading: n.leading.iter().map(|&c| c as i64).collect(),
        law_distance: n.leading_law_distance(),
        kinds: kinds.into_ps()?,
        or_bits: (n.or_bits() != 0).then(|| n.or_bits()),
        low_zero_bits: n.low_zero_bits().map(i64::from),
        high_bits: n.high_bits().map(i64::from),
        width: width.map(i64::from),
    })
}

/// Reads the magnitude axis: each token's order of magnitude, its change
/// from the token before, and the energy of the window behind it.
///
/// The magnitude of a number is log10 of its value, and so is that of a
/// duration in milliseconds, a size in bytes, a percentage, an amount of money
/// and a quantity; any other token's is log2 of its length. Jumps are the
/// tokens where it changes by at least
/// -JumpThreshold orders from the token before, three by default; outliers
/// are the tokens at least -OutlierSigma standard deviations from the
/// input's mean, two and a half by default. The whole input reads the same
/// at every grain; -Grain Super adds each supertoken's reading over its tile,
/// the supertoken and the bytes back to the one before it.
///
/// With -Numbers, -Lens reads the numbers through a lens instead of the
/// input's default lex: the values the units of its cut carry, of a file's own
/// bytes, which may be binary. A file the lens does not read is an error
/// record, and the rest are still read.
///
/// # Examples
/// Measure-TrexMagnitude 'size 12 then 12000000 then 3'
/// Measure-TrexMagnitude -Path ./metrics.log | Select-Object -ExpandProperty Jumps
/// (Measure-TrexMagnitude -Path ./metrics.log -Detail).Frames | Sort-Object Energy -Descending | Select-Object -First 3
/// Measure-TrexMagnitude -Path ./metrics.log -JumpThreshold 1.5 | Select-Object -ExpandProperty Jumps
/// (Measure-TrexMagnitude -Path ./prices.csv -Numbers).Numbers
/// (Measure-TrexMagnitude -Path ./voice.wav -Numbers -Lens detect).Numbers
/// (Measure-TrexMagnitude -Path ./metrics.log -Grain Super).Supertokens | Sort-Object Mean -Descending | Select-Object -First 3
#[cmdlet(verb = "Measure", noun = "TrexMagnitude", alias = "Measure-TxMagnitude", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/axes/#measure-trexmagnitude", default_parameter_set = "Piped", output = ["Trex.MagnitudeReport"])]
#[derive(Default)]
pub struct MeasureTrexMagnitude {
    /// The text to read; each string piped in is read on its own.
    #[param(mandatory, position = 0, set = "Text", attribute(type = "System.Management.Automation.AllowEmptyStringAttribute"))]
    pub input_object: PsString,
    /// A string piped in, read as the text -InputObject takes.
    #[param(mandatory, set = "Piped", value_from_pipeline, dont_show, allow_empty_string)]
    pub piped_line: String,
    /// A Trex.Input from New-TrexInput to read, as the string it was made
    /// from: its text is not copied, and the axis reads the field the input
    /// keeps and keeps the one it makes. Each input piped in is read on its
    /// own.
    #[param(mandatory, position = 0, set = "Input", value_from_pipeline)]
    pub input: Option<PsProxy<crate::input::TrexInput>>,
    /// Files or directories to read; wildcards expand.
    #[param(mandatory, set = "Path", supports_wildcards)]
    pub path: Vec<String>,
    /// Files or directories to read, as written, as Get-ChildItem pipes them.
    #[param(mandatory, set = "LiteralPath", literal_path)]
    pub literal_path: Vec<String>,
    /// Adds every token's frame to the report.
    #[param]
    pub detail: bool,
    /// The change in orders of magnitude from the token before that makes a
    /// jump: three when absent.
    #[param]
    pub jump_threshold: Option<f32>,
    /// The standard deviations from the input's mean that make an outlier:
    /// two and a half when absent.
    #[param]
    pub outlier_sigma: Option<f32>,
    /// Adds what the numbers share below their values: the finest decimal
    /// place at which a digit is written, the largest step of which every value
    /// is a whole multiple, and how often each digit leads one, against the
    /// leading-digit law.
    #[param]
    pub numbers: bool,
    /// The lens expression through which the numbers are read in place of
    /// the input's default lex, such as `samples` or `rows`, with -Numbers.
    #[param]
    pub lens: Option<String>,
    /// The stream read: Token when absent, Byte, or Super, which adds each
    /// supertoken's reading over its tile.
    #[param]
    pub grain: Option<TrexGrain>,
    /// At the Super grain, the units read: when absent, Line where
    /// detection reads the input as a log, Sentence where it reads prose and
    /// Role otherwise; Role, the role cut's;
    /// Line, Sentence, Clause, Paragraph or Document, the text's; Record, the
    /// records of the cut detection reads the input through; or Partition,
    /// the units -Partition gives.
    #[param]
    pub layer: Option<TrexLayer>,
    /// The marks a sentence or a clause ends at: NoLowercase when absent.
    #[param]
    pub sentence_marks: Option<TrexSentenceMarks>,
    /// Whether a line end ends a sentence or a clause: NoLowercase when
    /// absent.
    #[param]
    pub line_ends: Option<TrexLineEnds>,
    /// The marks a clause ends at beside its sentence's end: Every when
    /// absent.
    #[param]
    pub clause_marks: Option<TrexClauseMarks>,
    /// The caller's own units at the Super grain, each unit's start and end
    /// in turn, in the input's offsets.
    #[param]
    pub partition: Option<Vec<i64>>,
    /// The atoms that decide the lex, in place of the session's.
    #[param]
    pub library: Option<PsProxy<TrexLibrary>>,
    shapes: Option<trex::ShapeSet>,
    expr: Option<trex::lens::Expr>,
}

impl MeasureTrexMagnitude {
    /// The numbers of `input` read through the lens: a file's own bytes, or
    /// the bytes of any other input. `None` where no lens reads them.
    fn lensed(&self, input: &Input, shapes: &trex::ShapeSet) -> PsResult<Option<trex::numbers::LensNumbers>> {
        let Some(expr) = &self.expr else {
            return Ok(None);
        };
        let tiles = self.grain == Some(TrexGrain::Super);
        let read = match (&input.file, input.kept()) {
            (Some(file), _) => trex::numbers::of_lens(&file.bytes, expr, shapes, &file.fields, tiles),
            (None, Some(held)) => trex::numbers::of_lens_in(&held.whole(), expr, shapes, &[], tiles),
            (None, None) => trex::numbers::of_lens_in(input.text.bytes(), expr, shapes, &[], tiles),
        };
        // What is wrong with a file's reading is said of the file.
        let of_file = input.file.is_some();
        let read = read.map_err(|e| if of_file { file_reading_err("TrexLens", &input.path, e) } else { reading_err("TrexLens", e) })?;
        if tiles && read.tiles.is_none() {
            let cut = read.path.last().copied().unwrap_or("cut");
            let refused = format!("the {cut} cut makes no supertokens, so -Grain Super has none to read; -Grain Byte or Token reads it");
            return Err(arg_err("TrexMagnitudeSuper", if of_file { format!("{}: {refused}", input.path) } else { refused }));
        }
        Ok(Some(read))
    }

    fn report(&self, input: Input, lensed: Option<trex::numbers::LensNumbers>, shapes: &trex::ShapeSet) -> PsResult<TrexMagnitudeReport> {
        let defaults = trex::magnitude::MagnitudeConfig::default();
        let cfg = trex::magnitude::MagnitudeConfig {
            jump_threshold: cut("JumpThreshold", self.jump_threshold, defaults.jump_threshold)?,
            outlier_sigma: cut("OutlierSigma", self.outlier_sigma, defaults.outlier_sigma)?,
            ..defaults
        };
        let shown = input.text.shown();
        let bytes = shown.bytes;
        // The field a Trex.Input keeps, or one read from the bytes; declared
        // atoms decide the lex, which no input keeps.
        let (toks, f) = if shapes.is_empty() {
            field_over(&input, bytes, |whole| trex::magnitude::analyze_in(whole, &cfg), |toks| {
                trex::magnitude::analyze_across_cores_with(toks, bytes, &cfg)
            })
        } else {
            let toks = lexed(bytes, shapes, true);
            let f = trex::magnitude::analyze_with(&toks, bytes, &cfg);
            (std::sync::Arc::new(toks), std::sync::Arc::new(f))
        };
        let toks = toks.as_slice();
        let frame = |i: usize, offset: i64, text: String| {
            let r = &f.frames[i];
            TrexMagnitudeFrame { offset, text, magnitude: r.magnitude, gradient: r.gradient, energy: r.energy }
        };
        let peak = f.frames.iter().enumerate().max_by(|a, b| a.1.magnitude.total_cmp(&b.1.magnitude)).map(|(i, _)| i);
        let peak = frames_at(shown, toks, &peak.into_iter().collect::<Vec<_>>(), frame).pop();
        let all: Vec<usize> = if self.detail { (0..f.frames.len()).collect() } else { Vec::new() };
        // A Trex.Input keeps the numbers it reads, unless declared atoms
        // decide the lex; a lens's are its reading's.
        let text_numbers = self.numbers && lensed.is_none();
        let numbers = match (&lensed, text_numbers, input.kept()) {
            (Some(read), _, _) => Some(number_report(&read.profile, read.width)?),
            (None, false, _) => None,
            (None, true, Some(held)) if shapes.is_empty() => Some(number_report(&held.whole().read().numbers(), None)?),
            (None, true, _) => Some(number_report(&trex::numbers::of_tokens(bytes, toks), None)?),
        };
        let number_tiles = lensed
            .iter()
            .flat_map(|read| read.tiles.iter().flatten())
            .map(|tile| TrexNumberTile {
                start: tile.start as i64,
                length: (tile.end - tile.start) as i64,
                count: tile.numbers.count as i64,
                zeros: tile.numbers.zeros() as i64,
            })
            .collect();
        let grain = self.grain.unwrap_or(TrexGrain::Token);
        let layered = unit_layer(grain, self.layer, self.sentence_marks, self.line_ends, self.clause_marks, self.partition.as_deref(), shown)?;
        let mut supertokens = Vec::new();
        if grain == TrexGrain::Super {
            // Each supertoken with its magnitudes and its numbers over its
            // tile: the kept ones of a Trex.Input for the role cut or a text
            // layer, else folded here.
            let (units, readings) = match input.kept().filter(|_| shapes.is_empty()).zip(trex::lattice::Rung::of_layer(&layered)) {
                Some((held, rung)) => {
                    let whole = held.whole();
                    let read = whole.read();
                    let units = std::sync::Arc::clone(match rung {
                        trex::lattice::Rung::Text(layer) => read.text_units(layer),
                        _ => read.supertokens(),
                    });
                    let magnitudes = read.magnitude_profiles(rung);
                    let counts = text_numbers.then(|| read.number_profiles(rung));
                    let readings: Vec<_> = (0..units.len()).map(|k| (magnitudes.run(k, k + 1), counts.map(|p| p.run(k, k + 1)))).collect();
                    (units, readings)
                }
                _ => {
                    let full = lexed(bytes, shapes, false);
                    let units = std::sync::Arc::new(layered.units(&full, bytes));
                    let ctx = trex::profile::AxisCtx::new(bytes);
                    let magnitudes: Vec<trex::profile::MagnitudeProfile> = trex::profile::fold_tiles_across_cores(&units, &full, bytes.len(), &ctx);
                    let mut counts: Option<Vec<trex::numbers::NumberProfile>> =
                        text_numbers.then(|| trex::profile::fold_tiles_across_cores(&units, &full, bytes.len(), &ctx));
                    let readings: Vec<_> =
                        magnitudes.into_iter().enumerate().map(|(k, m)| (m, counts.as_mut().map(|c| std::mem::take(&mut c[k])))).collect();
                    (units, readings)
                }
            };
            let all: Vec<usize> = (0..readings.len()).collect();
            supertokens = frames_at(shown, &units[..readings.len()], &all, |k, offset, text| {
                let (m, n) = &readings[k];
                TrexMagnitudeSupertoken {
                    offset,
                    text,
                    tokens: i64::from(m.count),
                    mean: m.mean(),
                    max: (m.count > 0).then_some(m.max),
                    energy: m.energy(),
                    numbers: n.as_ref().map(|n| n.read() as i64),
                }
            });
        }
        Ok(TrexMagnitudeReport {
            length: input.length(),
            path: input.path,
            tokens: f.n_tokens as i64,
            total_energy: f.total_energy,
            peak: one(peak)?,
            jumps: frames_at(shown, toks, &tokens_at(toks, &f.jumps)?, frame),
            outliers: frames_at(shown, toks, &f.outliers(), frame),
            frames: frames_at(shown, toks, &all, frame),
            numbers: one(numbers)?,
            number_tiles,
            grain,
            layer: layer_named(grain, &layered),
            supertokens,
        })
    }
}

impl Cmdlet for MeasureTrexMagnitude {
    fn begin(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        if self.lens.is_some() && !self.numbers {
            return Err(arg_err("TrexMagnitudeLens", "-Lens reads the numbers, which -Numbers asks for"));
        }
        let shapes = atoms_for(ps, &self.library)?;
        let lens = self.lens.as_deref().or(trex::numbers::NUMBERS_LENS).filter(|_| self.numbers);
        self.expr = lens.map(|src| trex::lens::parse_with(src, &shapes)).transpose().map_err(|e| arg_err("TrexLens", e))?;
        self.shapes = Some(shapes);
        Ok(())
    }

    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let Some(shapes) = &self.shapes else {
            return Err(arg_err("TrexNoAtoms", "the atoms were not read"));
        };
        // A lens reads a file's own bytes, beside the text the axis reads.
        let read = if self.expr.is_some() { ReadFile::WITH_ITS_BYTES } else { ReadFile::AS_TEXT };
        let text = crate::remembered::Handed::of(&self.input_object, &self.piped_line);
        each_given_read(ps, text, &self.input, &self.path, &self.literal_path, read, |input| {
            let lensed = match self.lensed(&input, shapes) {
                Ok(lensed) => lensed,
                // A file the lens does not read is an error record, as a file
                // that cannot be read is, and the rest are still read.
                Err(e) if input.file.is_some() => return ps.write_error(&crate::common::going_on(e)),
                Err(e) => return Err(e),
            };
            ps.write(self.report(input, lensed, shapes)?)
        })
    }
}

/// One token's stress reading.
#[psclass(name = "Trex.StressFrame", show = "{Text} at {Offset}, depth {Depth}")]
#[derive(Clone, Default)]
pub struct TrexStressFrame {
    /// Where the token starts, in UTF-16 code units.
    pub offset: i64,
    /// The token's text.
    pub text: String,
    /// How many paired brackets enclose the token.
    pub depth: i32,
    /// How many tokens the innermost open bracket has been held open.
    pub strain: f32,
    /// How many tokens every open bracket has been held open, summed.
    pub load: f32,
}

/// The stress axis over one input: how deeply the brackets nest at each
/// token, the peaks of that nesting, and where it releases at once.
#[psclass(name = "Trex.StressReport")]
#[derive(Clone, Default)]
pub struct TrexStressReport {
    /// The file read, empty for a string.
    pub path: String,
    /// The input's length in UTF-16 code units.
    pub length: i64,
    /// How many tokens the axis read, whitespace left out.
    pub tokens: i64,
    /// The deepest nesting reached.
    pub max_depth: i32,
    /// The token carrying the greatest load, a Trex.StressFrame; `$null` for
    /// an input with no tokens.
    pub peak_load: PsObject,
    /// The tokens at a local maximum of depth, at least -PeakMinDepth deep,
    /// two by default.
    pub peaks: Vec<TrexStressFrame>,
    /// The tokens where the depth starts to fall from a level at least
    /// -FractureMinDepth deep, two by default: where a nested structure
    /// begins to close.
    pub fractures: Vec<TrexStressFrame>,
    /// Every token's frame, with -Detail.
    pub frames: Vec<TrexStressFrame>,
    /// The nesting the lines' indentation writes, a Trex.Indentation, with
    /// -Indentation; `$null` without.
    pub indentation: PsObject,
    /// The brackets the lexer left unpaired, a Trex.UnpairedBrackets, with
    /// -Unpaired; `$null` without.
    pub unpaired: PsObject,
    /// The stream read: Token, Byte or Super for the supertokens.
    pub grain: TrexGrain,
    /// The layer the supertokens are at the Super grain, as -Layer names it;
    /// empty at another grain.
    pub layer: String,
    /// Each supertoken's reading over its tile, with -Grain Super.
    pub supertokens: Vec<TrexStressSupertoken>,
}

/// One supertoken's stress, read over its tile: the supertoken and the bytes
/// back to the one before it.
#[psclass(name = "Trex.StressSupertoken", show = "{Text} at {Offset}, depth {MaxDepth}")]
#[derive(Clone, Default)]
pub struct TrexStressSupertoken {
    /// Where the supertoken starts, in UTF-16 code units.
    pub offset: i64,
    /// The supertoken's text.
    pub text: String,
    /// The tile's tokens, whitespace left out.
    pub tokens: i64,
    /// How many paired brackets enclose the tile's deepest token.
    pub max_depth: i64,
    /// The tile's tokens' mean depth, 0 for no tokens.
    pub mean_depth: f32,
    /// The lines that start in the tile, with -Indentation; $null without.
    pub lines: Option<i64>,
    /// Of them, the ones that are not blank and are indented, with
    /// -Indentation; $null without.
    pub indented: Option<i64>,
    /// The widest indentation of those lines, in bytes, with -Indentation;
    /// $null without.
    pub widest: Option<i64>,
    /// The brackets in the tile the lexer left unpaired, with -Unpaired;
    /// $null without.
    pub unpaired: Option<i64>,
}

/// How an input's lines are indented: a line's indentation is the spaces and
/// tabs at its start, in bytes, and a line with nothing after them is blank.
#[psclass(name = "Trex.Indentation", show = "{Lines} lines, {Indented} indented, step {Step}")]
#[derive(Clone, Default)]
pub struct TrexIndentation {
    /// The input's lines.
    pub lines: i64,
    /// Of them, the blank lines.
    pub blank: i64,
    /// The lines that are not blank and are indented.
    pub indented: i64,
    /// The lines that are not blank whose indentation contains a tab.
    pub tabbed: i64,
    /// The lines that are not blank whose indentation contains both a tab and
    /// a space.
    pub mixed: i64,
    /// The largest width of which every indented line's width is a whole
    /// multiple, in bytes: 0 where no line is indented.
    pub step: i64,
    /// The widest indentation of a line that is not blank, in bytes.
    pub widest: i64,
    /// How many steps deep the widest line is: 0 where no line is indented.
    pub deepest: i64,
    /// The sum of the widths of the lines that are not blank.
    pub width_sum: i64,
    /// How far the indentation rises from one line that is not blank to the
    /// next, in bytes: the levels it opens.
    pub rise: i64,
    /// How far it falls: the levels it closes.
    pub fall: i64,
}

/// One kind of bracket in an input.
#[psclass(name = "Trex.Brackets", show = "{Kind}: {UnpairedOpens} opens and {UnpairedCloses} closes unpaired")]
#[derive(Clone, Default)]
pub struct TrexBrackets {
    /// The kind as its open and its close: `()`, `[]` or `{}`.
    pub kind: String,
    /// The opens.
    pub opens: i64,
    /// The closes.
    pub closes: i64,
    /// The opens the lexer paired with no close.
    pub unpaired_opens: i64,
    /// The closes the lexer paired with no open.
    pub unpaired_closes: i64,
    /// The closes no open of the kind meets, the kind read on its own.
    pub unmet_closes: i64,
    /// The opens no close of the kind meets, the kind read on its own.
    pub unmet_opens: i64,
}

/// The brackets of an input the lexer left unpaired, for which the stress axis
/// reads no level. The lexer pairs a close only with the nearest open,
/// and only where that open is of its kind, so a kind read on its own may meet
/// what the lexer leaves unpaired.
#[psclass(name = "Trex.UnpairedBrackets", show = "{Count} of {Brackets} brackets unpaired")]
#[derive(Clone, Default)]
pub struct TrexUnpairedBrackets {
    /// How many brackets the lexer left unpaired.
    pub count: i64,
    /// How many brackets the input has.
    pub brackets: i64,
    /// Each kind's brackets: parentheses, square brackets and braces.
    pub kinds: Vec<TrexBrackets>,
    /// Each unpaired bracket's frame, in the order of the input.
    pub at: Vec<TrexStressFrame>,
}

/// Reads the stress axis: how deeply the paired brackets nest at each
/// token, how long the innermost has been held open, and how long all of
/// them together.
///
/// Peaks are the local maxima of depth at least -PeakMinDepth deep, and
/// fractures the tokens where the depth starts to fall from a level at least
/// -FractureMinDepth deep, both two by default. An unpaired bracket is a
/// character of the text and opens no level. -Indentation adds the nesting the
/// lines' indentation writes, and -Unpaired the brackets the lexer left
/// unpaired, each kind's counts and where each unpaired bracket is. The whole
/// input reads the same at every grain; -Grain Super adds each supertoken's
/// reading over its tile, the supertoken and the bytes back to the one before
/// it, with the lines -Indentation reads and the brackets -Unpaired counts that
/// start in the tile.
///
/// # Examples
/// Measure-TrexStress '{"a": [1, {"b": [2, 3]}]}'
/// Measure-TrexStress -Path ./broken.json -Unpaired | Select-Object -ExpandProperty Unpaired
/// Measure-TrexStress -Path ./config.json | Select-Object MaxDepth, PeakLoad
/// Measure-TrexStress -Path ./config.json -PeakMinDepth 4 | Select-Object -ExpandProperty Peaks
/// (Measure-TrexStress -Path ./app.py -Grain Super -Indentation).Supertokens | Sort-Object MaxDepth -Descending | Select-Object -First 3
#[cmdlet(verb = "Measure", noun = "TrexStress", alias = "Measure-TxStress", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/axes/#measure-trexstress", default_parameter_set = "Piped", output = ["Trex.StressReport"])]
#[derive(Default)]
pub struct MeasureTrexStress {
    /// The text to read; each string piped in is read on its own.
    #[param(mandatory, position = 0, set = "Text", attribute(type = "System.Management.Automation.AllowEmptyStringAttribute"))]
    pub input_object: PsString,
    /// A string piped in, read as the text -InputObject takes.
    #[param(mandatory, set = "Piped", value_from_pipeline, dont_show, allow_empty_string)]
    pub piped_line: String,
    /// A Trex.Input from New-TrexInput to read, as the string it was made
    /// from: its text is not copied, and the axis reads the field the input
    /// keeps and keeps the one it makes. Each input piped in is read on its
    /// own.
    #[param(mandatory, position = 0, set = "Input", value_from_pipeline)]
    pub input: Option<PsProxy<crate::input::TrexInput>>,
    /// Files or directories to read; wildcards expand.
    #[param(mandatory, set = "Path", supports_wildcards)]
    pub path: Vec<String>,
    /// Files or directories to read, as written, as Get-ChildItem pipes them.
    #[param(mandatory, set = "LiteralPath", literal_path)]
    pub literal_path: Vec<String>,
    /// Adds every token's frame to the report.
    #[param]
    pub detail: bool,
    /// The depth a local maximum must reach to be a peak: two when absent.
    #[param]
    pub peak_min_depth: Option<u32>,
    /// The depth from which a fall must start to be a fracture: two when
    /// absent.
    #[param]
    pub fracture_min_depth: Option<u32>,
    /// Adds the nesting the lines' indentation writes.
    #[param]
    pub indentation: bool,
    /// Adds the brackets the lexer left unpaired.
    #[param]
    pub unpaired: bool,
    /// The stream read: Token when absent, Byte, or Super, which adds each
    /// supertoken's reading over its tile.
    #[param]
    pub grain: Option<TrexGrain>,
    /// At the Super grain, the units read: when absent, Line where
    /// detection reads the input as a log, Sentence where it reads prose and
    /// Role otherwise; Role, the role cut's;
    /// Line, Sentence, Clause, Paragraph or Document, the text's; Record, the
    /// records of the cut detection reads the input through; or Partition,
    /// the units -Partition gives.
    #[param]
    pub layer: Option<TrexLayer>,
    /// The marks a sentence or a clause ends at: NoLowercase when absent.
    #[param]
    pub sentence_marks: Option<TrexSentenceMarks>,
    /// Whether a line end ends a sentence or a clause: NoLowercase when
    /// absent.
    #[param]
    pub line_ends: Option<TrexLineEnds>,
    /// The marks a clause ends at beside its sentence's end: Every when
    /// absent.
    #[param]
    pub clause_marks: Option<TrexClauseMarks>,
    /// The caller's own units at the Super grain, each unit's start and end
    /// in turn, in the input's offsets.
    #[param]
    pub partition: Option<Vec<i64>>,
    /// The atoms that decide the lex, in place of the session's.
    #[param]
    pub library: Option<PsProxy<TrexLibrary>>,
    shapes: Option<trex::ShapeSet>,
}

/// A depth given to a parameter, or `default` where none is, within the
/// range in which a nesting depth is counted.
fn depth(parameter: &str, given: Option<u32>, default: u16) -> PsResult<u16> {
    match given {
        Some(v) => u16::try_from(v).map_err(|_| arg_err("TrexDepth", format!("-{parameter} {v} is deeper than any nesting is counted, {}", u16::MAX))),
        None => Ok(default),
    }
}

impl MeasureTrexStress {
    fn report(&self, input: Input, shapes: &trex::ShapeSet) -> PsResult<TrexStressReport> {
        let defaults = trex::stress::StressConfig::default();
        let cfg = trex::stress::StressConfig {
            peak_min_depth: depth("PeakMinDepth", self.peak_min_depth, defaults.peak_min_depth)?,
            fracture_min_depth: depth("FractureMinDepth", self.fracture_min_depth, defaults.fracture_min_depth)?,
        };
        let shown = input.text.shown();
        let bytes = shown.bytes;
        // The field a Trex.Input keeps, or one read from the bytes; declared
        // atoms decide the lex, which no input keeps.
        let (toks, f) = if shapes.is_empty() {
            field_over(&input, bytes, |whole| trex::stress::analyze_in(whole, &cfg), |toks| {
                trex::stress::analyze_across_cores_with(toks, bytes, &cfg)
            })
        } else {
            let toks = lexed(bytes, shapes, true);
            let f = trex::stress::analyze_with(&toks, bytes, &cfg);
            (std::sync::Arc::new(toks), std::sync::Arc::new(f))
        };
        let toks = toks.as_slice();
        let frame = |i: usize, offset: i64, text: String| {
            let r = &f.frames[i];
            TrexStressFrame { offset, text, depth: i32::from(r.depth), strain: r.strain, load: r.load }
        };
        let peak = f.frames.iter().enumerate().max_by(|a, b| a.1.load.total_cmp(&b.1.load)).map(|(i, _)| i);
        let peak = frames_at(shown, toks, &peak.into_iter().collect::<Vec<_>>(), frame).pop();
        let all: Vec<usize> = if self.detail { (0..f.frames.len()).collect() } else { Vec::new() };
        // A Trex.Input keeps the indentation and the brackets it reads, unless
        // declared atoms decide the lex.
        let kept = input.kept().filter(|_| shapes.is_empty());
        let indentation = self.indentation.then(|| {
            let p = match kept {
                Some(held) => held.whole().read().indentation(),
                None => trex::nesting::IndentProfile::of_lines(bytes, 0, bytes.len()),
            };
            TrexIndentation {
                lines: p.lines as i64,
                blank: p.blank as i64,
                indented: p.indented as i64,
                tabbed: p.tabbed as i64,
                mixed: p.mixed as i64,
                step: p.step as i64,
                widest: p.widest as i64,
                deepest: p.depth_of(p.widest) as i64,
                width_sum: p.width_sum as i64,
                rise: p.rise as i64,
                fall: p.fall as i64,
            }
        });
        let unpaired = self.unpaired.then(|| {
            let p = match kept {
                Some(held) => held.whole().read().brackets(),
                None => trex::profile::fold_tokens(0, toks, &trex::profile::AxisCtx::new(bytes)),
            };
            let kinds = ["()", "[]", "{}"]
                .iter()
                .enumerate()
                .map(|(k, kind)| TrexBrackets {
                    kind: (*kind).to_string(),
                    opens: p.opens[k] as i64,
                    closes: p.closes[k] as i64,
                    unpaired_opens: p.unpaired_opens[k] as i64,
                    unpaired_closes: p.unpaired_closes[k] as i64,
                    unmet_closes: p.balance[k].closes as i64,
                    unmet_opens: p.balance[k].opens as i64,
                })
                .collect();
            let places: Vec<usize> = trex::nesting::unpaired(toks).collect();
            let brackets: u64 = p.opens.iter().chain(&p.closes).sum();
            TrexUnpairedBrackets { count: p.unpaired() as i64, brackets: brackets as i64, kinds, at: frames_at(shown, toks, &places, frame) }
        });
        let grain = self.grain.unwrap_or(TrexGrain::Token);
        let layered = unit_layer(grain, self.layer, self.sentence_marks, self.line_ends, self.clause_marks, self.partition.as_deref(), shown)?;
        let mut supertokens = Vec::new();
        if grain == TrexGrain::Super {
            // Each supertoken with its depths, its lines and its brackets over
            // its tile: the kept ones of a Trex.Input for the role cut or a
            // text layer, else folded here.
            let (units, readings) = match kept.zip(trex::lattice::Rung::of_layer(&layered)) {
                Some((held, rung)) => {
                    let whole = held.whole();
                    let read = whole.read();
                    let units = std::sync::Arc::clone(match rung {
                        trex::lattice::Rung::Text(layer) => read.text_units(layer),
                        _ => read.supertokens(),
                    });
                    let depths = read.stress_profiles(rung);
                    let lines = self.indentation.then(|| read.indent_profiles(rung));
                    let brackets = self.unpaired.then(|| read.bracket_profiles(rung));
                    let readings: Vec<_> =
                        (0..units.len()).map(|k| (depths.run(k, k + 1), lines.map(|p| p.run(k, k + 1)), brackets.map(|p| p.run(k, k + 1)))).collect();
                    (units, readings)
                }
                None => {
                    let full = lexed(bytes, shapes, false);
                    let units = std::sync::Arc::new(layered.units(&full, bytes));
                    let ctx = trex::profile::AxisCtx { stress: Some((&*f, toks)), ..trex::profile::AxisCtx::new(bytes) };
                    let depths: Vec<trex::profile::StressProfile> = trex::profile::fold_tiles_across_cores(&units, &full, bytes.len(), &ctx);
                    let mut brackets: Option<Vec<trex::nesting::BracketProfile>> =
                        self.unpaired.then(|| trex::profile::fold_tiles_across_cores(&units, &full, bytes.len(), &trex::profile::AxisCtx::new(bytes)));
                    let spans: Vec<(usize, usize)> = trex::supertoken::tile_spans(&units, bytes.len()).collect();
                    let readings: Vec<_> = depths
                        .into_iter()
                        .enumerate()
                        .map(|(k, d)| {
                            let lines = self.indentation.then(|| trex::nesting::IndentProfile::of_lines(bytes, spans[k].0, spans[k].1));
                            (d, lines, brackets.as_mut().map(|b| std::mem::take(&mut b[k])))
                        })
                        .collect();
                    (units, readings)
                }
            };
            let every: Vec<usize> = (0..readings.len()).collect();
            supertokens = frames_at(shown, &units[..readings.len()], &every, |k, offset, text| {
                let (d, lines, brackets) = &readings[k];
                TrexStressSupertoken {
                    offset,
                    text,
                    tokens: i64::from(d.count),
                    max_depth: i64::from(d.max_depth),
                    mean_depth: d.mean_depth(),
                    lines: lines.map(|l| l.lines as i64),
                    indented: lines.map(|l| l.indented as i64),
                    widest: lines.map(|l| l.widest as i64),
                    unpaired: brackets.map(|b| b.unpaired() as i64),
                }
            });
        }
        Ok(TrexStressReport {
            length: input.length(),
            path: input.path,
            tokens: f.n_tokens as i64,
            max_depth: i32::from(f.max_depth),
            peak_load: one(peak)?,
            peaks: frames_at(shown, toks, &tokens_at(toks, &f.peaks)?, frame),
            fractures: frames_at(shown, toks, &tokens_at(toks, &f.fractures)?, frame),
            frames: frames_at(shown, toks, &all, frame),
            indentation: one(indentation)?,
            unpaired: one(unpaired)?,
            grain,
            layer: layer_named(grain, &layered),
            supertokens,
        })
    }
}

impl Cmdlet for MeasureTrexStress {
    fn begin(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        self.shapes = Some(atoms_for(ps, &self.library)?);
        Ok(())
    }

    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let Some(shapes) = &self.shapes else {
            return Err(arg_err("TrexNoAtoms", "the atoms were not read"));
        };
        each_given(ps, crate::remembered::Handed::of(&self.input_object, &self.piped_line),&self.input, &self.path, &self.literal_path, |input| {
            ps.write(self.report(input, shapes)?)
        })
    }
}

/// The per-token signal whose trend the flow axis reads.
#[psenum(name = "Trex.FlowSignal")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FlowSignal {
    /// Each token's order of magnitude, as the magnitude axis reads it.
    #[default]
    Magnitude,
    /// Each token's nesting depth, as the stress axis reads it.
    Stress,
    /// Each token's length in bytes.
    Length,
}

impl FlowSignal {
    fn trex(self) -> trex::flow::Signal {
        match self {
            FlowSignal::Magnitude => trex::flow::Signal::Magnitude,
            FlowSignal::Stress => trex::flow::Signal::StressDepth,
            FlowSignal::Length => trex::flow::Signal::Length,
        }
    }
}

/// Which way a flow's trend runs at a token.
#[psenum(name = "Trex.FlowDirection")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FlowDirection {
    /// Neither rising nor falling.
    #[default]
    Steady,
    /// Rising.
    Rising,
    /// Falling.
    Falling,
}

/// One token's flow reading.
#[psclass(name = "Trex.FlowFrame", show = "{Text} at {Offset}, {Direction}")]
#[derive(Clone, Default)]
pub struct TrexFlowFrame {
    /// Where the token starts, in UTF-16 code units.
    pub offset: i64,
    /// The token's text.
    pub text: String,
    /// The signal's change per unit, averaged over the -Window units ending
    /// at this one, four by default.
    pub slope: f32,
    /// Which way the trend runs: Steady where the slope is within
    /// -SteadyBand of zero, 0.05 by default.
    pub direction: FlowDirection,
    /// How many consecutive tokens have held the same direction, rising or
    /// falling.
    pub momentum: i32,
}

/// One unit's analytic reading: the signal's position in its swing.
#[psclass(name = "Trex.AnalyticFrame", show = "{Text} at {Offset}, amplitude {Amplitude}")]
#[derive(Clone, Default)]
pub struct TrexAnalyticFrame {
    /// Where the unit starts, in UTF-16 code units.
    pub offset: i64,
    /// The unit's text.
    pub text: String,
    /// The envelope of the signal's swing around its running mean.
    pub amplitude: f32,
    /// The unit's position in the swing, in radians from -pi to pi.
    pub phase: f32,
    /// How fast the swing runs, in radians a unit: the phase's advance from
    /// the unit before.
    pub frequency: f32,
}

/// The flow axis over one input: the trend of a per-unit signal, how long
/// each run of it lasts, and where it turns.
#[psclass(name = "Trex.FlowReport")]
#[derive(Clone, Default)]
pub struct TrexFlowReport {
    /// The file read, empty for a string.
    pub path: String,
    /// The input's length in UTF-16 code units.
    pub length: i64,
    /// How many tokens the input has, whitespace left out.
    pub tokens: i64,
    /// The stream over which the trend was read: Token, or Super for the
    /// supertokens.
    pub grain: TrexGrain,
    /// The layer the supertokens are at the Super grain, as -Layer names it;
    /// empty at another grain.
    pub layer: String,
    /// How many units the axis read at that grain.
    pub units: i64,
    /// The signal whose trend was read.
    pub signal: FlowSignal,
    /// The unit with the longest run, a Trex.FlowFrame; `$null` for an input
    /// with no units.
    pub peak_momentum: PsObject,
    /// The units where the trend turns between rising and falling.
    pub reversals: Vec<TrexFlowFrame>,
    /// Every unit's frame, with -Detail.
    pub frames: Vec<TrexFlowFrame>,
    /// How many units past a unit its analytic reading uses, with
    /// -Analytic; `$null` without it. The last Latency units have no
    /// reading.
    pub latency: Option<i64>,
    /// Every unit's analytic reading that has one, with -Analytic.
    pub analytic: Vec<TrexAnalyticFrame>,
}

/// Reads the flow axis: the trend of a per-token signal, the magnitude by
/// default, how long it has run one way, and where it reverses.
///
/// -Signal Stress reads the trend of the nesting depth instead, and -Signal
/// Length that of the token lengths. -Grain Super reads it from supertoken to
/// supertoken. -Analytic adds the signal's position in its swing: its
/// envelope, its phase and how fast the swing runs.
///
/// # Examples
/// Measure-TrexFlow '1 10 100 1000 10 1'
/// Measure-TrexFlow -Path ./trace.log -Signal Stress | Select-Object -ExpandProperty Reversals
/// (Measure-TrexFlow -Path ./latency.txt -Analytic).Analytic | Sort-Object Amplitude -Descending | Select-Object -First 3
#[cmdlet(verb = "Measure", noun = "TrexFlow", alias = "Measure-TxFlow", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/axes/#measure-trexflow", default_parameter_set = "Piped", output = ["Trex.FlowReport"])]
#[derive(Default)]
pub struct MeasureTrexFlow {
    /// The text to read; each string piped in is read on its own.
    #[param(mandatory, position = 0, set = "Text", attribute(type = "System.Management.Automation.AllowEmptyStringAttribute"))]
    pub input_object: PsString,
    /// A string piped in, read as the text -InputObject takes.
    #[param(mandatory, set = "Piped", value_from_pipeline, dont_show, allow_empty_string)]
    pub piped_line: String,
    /// A Trex.Input from New-TrexInput to read, as the string it was made
    /// from: its text is not copied, and the token grain's trend is read from
    /// the field the input keeps, which it keeps once made. Each input piped
    /// in is read on its own.
    #[param(mandatory, position = 0, set = "Input", value_from_pipeline)]
    pub input: Option<PsProxy<crate::input::TrexInput>>,
    /// Files or directories to read; wildcards expand.
    #[param(mandatory, set = "Path", supports_wildcards)]
    pub path: Vec<String>,
    /// Files or directories to read, as written, as Get-ChildItem pipes them.
    #[param(mandatory, set = "LiteralPath", literal_path)]
    pub literal_path: Vec<String>,
    /// The signal whose trend is read: Magnitude when absent.
    #[param]
    pub signal: Option<FlowSignal>,
    /// The stream over which the trend is read: Token when absent, or Super.
    #[param]
    pub grain: Option<TrexGrain>,
    /// At the Super grain, the units read: when absent, Line where
    /// detection reads the input as a log, Sentence where it reads prose and
    /// Role otherwise; Role, the role cut's;
    /// Line, Sentence, Clause, Paragraph or Document, the text's; Record, the
    /// records of the cut detection reads the input through; or Partition,
    /// the units -Partition gives.
    #[param]
    pub layer: Option<TrexLayer>,
    /// The marks a sentence or a clause ends at: NoLowercase when absent.
    #[param]
    pub sentence_marks: Option<TrexSentenceMarks>,
    /// Whether a line end ends a sentence or a clause: NoLowercase when
    /// absent.
    #[param]
    pub line_ends: Option<TrexLineEnds>,
    /// The marks a clause ends at beside its sentence's end: Every when
    /// absent.
    #[param]
    pub clause_marks: Option<TrexClauseMarks>,
    /// The caller's own units at the Super grain, each unit's start and end
    /// in turn, in the input's offsets.
    #[param]
    pub partition: Option<Vec<i64>>,
    /// Adds every unit's frame to the report.
    #[param]
    pub detail: bool,
    /// Adds every unit's analytic reading and the latency it carries.
    #[param]
    pub analytic: bool,
    /// The number of units over which the slope is averaged: four when absent.
    #[param]
    pub window: Option<u32>,
    /// How far from zero a slope reads as steady: 0.05 when absent.
    #[param]
    pub steady_band: Option<f32>,
    /// The atoms that decide the lex, in place of the session's.
    #[param]
    pub library: Option<PsProxy<TrexLibrary>>,
    shapes: Option<trex::ShapeSet>,
}

impl MeasureTrexFlow {
    fn report(&self, input: Input, shapes: &trex::ShapeSet) -> PsResult<TrexFlowReport> {
        let signal = match self.signal {
            Some(s) => s,
            None => FlowSignal::Magnitude,
        };
        let grain = match self.grain {
            Some(TrexGrain::Byte) => {
                return Err(arg_err("TrexFlowGrain", "the flow axis reads tokens or supertokens; -Grain takes Token or Super"));
            }
            Some(g) => g,
            None => TrexGrain::Token,
        };
        let defaults = trex::flow::FlowConfig::default();
        let cfg = trex::flow::FlowConfig {
            window: self.window.map_or(defaults.window, |w| w as usize),
            steady_band: cut("SteadyBand", self.steady_band, defaults.steady_band)?,
        };
        let shown = input.text.shown();
        let bytes = shown.bytes;
        let layered = unit_layer(grain, self.layer, self.sentence_marks, self.line_ends, self.clause_marks, self.partition.as_deref(), shown)?;
        // The field, the swing where it is asked for, and how many significant
        // tokens the input has. The token grain's field with no swing is the
        // one a Trex.Input keeps, or one read from the bytes; a swing, the
        // supertoken grain and declared atoms lex here.
        let (units, f, analytic, tokens) = match grain {
            TrexGrain::Super => {
                let tokens = lexed(bytes, shapes, true).len();
                let toks = lexed(bytes, shapes, false);
                let units = layered.units(&toks, bytes);
                let f = trex::flow::analyze_supertokens_with(&toks, &units, bytes, signal.trex(), &cfg);
                let swing = self.analytic.then(|| trex::flow::analytic_supertokens(&toks, &units, bytes, signal.trex()));
                (FlowUnits::Supers(units), std::sync::Arc::new(f), swing, tokens)
            }
            TrexGrain::Byte | TrexGrain::Token if !self.analytic && shapes.is_empty() => {
                let read = signal.trex();
                let (toks, f) = field_over(&input, bytes, |whole| trex::flow::analyze_in(whole, read, &cfg), |toks| match read {
                    trex::flow::Signal::Magnitude => trex::flow::analyze_across_cores_with(toks, bytes, &cfg),
                    trex::flow::Signal::StressDepth | trex::flow::Signal::Length => trex::flow::analyze_with(toks, bytes, read, &cfg),
                });
                let tokens = f.n_tokens;
                (FlowUnits::Tokens(toks), f, None, tokens)
            }
            TrexGrain::Byte | TrexGrain::Token => {
                let sig = lexed(bytes, shapes, true);
                let f = trex::flow::analyze_with(&sig, bytes, signal.trex(), &cfg);
                let swing = self.analytic.then(|| trex::flow::analytic(&sig, bytes, signal.trex()));
                let tokens = sig.len();
                (FlowUnits::Tokens(std::sync::Arc::new(sig)), std::sync::Arc::new(f), swing, tokens)
            }
        };
        let frame = |i: usize, offset: i64, text: String| {
            let r = &f.frames[i];
            let direction = match r.direction {
                1 => FlowDirection::Rising,
                -1 => FlowDirection::Falling,
                _ => FlowDirection::Steady,
            };
            TrexFlowFrame { offset, text, slope: r.slope, direction, momentum: i32::from(r.momentum) }
        };
        let peak = f.frames.iter().enumerate().max_by_key(|(_, r)| r.momentum).map(|(i, _)| i);
        let peak = units.frames(shown, &peak.into_iter().collect::<Vec<_>>(), frame).pop();
        let all: Vec<usize> = if self.detail { (0..f.frames.len()).collect() } else { Vec::new() };
        // A unit's reading uses the signal `latency` units past it, so the
        // last `latency` units have none and carry no frame.
        let analytic_frames = match &analytic {
            Some(a) => {
                let read: Vec<usize> = (0..f.n_tokens.saturating_sub(a.latency)).collect();
                units.frames(shown, &read, |i, offset, text| TrexAnalyticFrame {
                    offset,
                    text,
                    amplitude: a.amplitude[i],
                    phase: a.phase[i],
                    frequency: a.frequency[i],
                })
            }
            None => Vec::new(),
        };
        Ok(TrexFlowReport {
            length: input.length(),
            path: input.path,
            tokens: tokens as i64,
            grain,
            layer: layer_named(grain, &layered),
            units: f.n_tokens as i64,
            signal,
            peak_momentum: one(peak)?,
            reversals: units.frames(shown, &units.at(&f.reversals)?, frame),
            frames: units.frames(shown, &all, frame),
            latency: analytic.as_ref().map(|a| a.latency as i64),
            analytic: analytic_frames,
        })
    }
}

impl Cmdlet for MeasureTrexFlow {
    fn begin(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        self.shapes = Some(atoms_for(ps, &self.library)?);
        Ok(())
    }

    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let Some(shapes) = &self.shapes else {
            return Err(arg_err("TrexNoAtoms", "the atoms were not read"));
        };
        each_given(ps, crate::remembered::Handed::of(&self.input_object, &self.piped_line),&self.input, &self.path, &self.literal_path, |input| {
            ps.write(self.report(input, shapes)?)
        })
    }
}

/// How the timestamps of the lines that start in one span of an input move.
#[psclass(name = "Trex.ClockSpan", show = "{Stamps} timestamps, {Forward} forward, {Back} back")]
#[derive(Clone, Default)]
pub struct TrexClockSpan {
    /// Where the span starts: UTF-16 code units of a string, bytes of a
    /// mapped file.
    pub start: i64,
    /// Where the span ends.
    pub end: i64,
    /// The lines with a dated timestamp that start in the span.
    pub stamps: i64,
    /// The steps from one timestamp to the next that go forward.
    pub forward: i64,
    /// The steps that go to the same time.
    pub same_time: i64,
    /// The steps back: a timestamp earlier than the one before it.
    pub back: i64,
    /// The average of the steps forward in milliseconds; $null where no step
    /// goes forward.
    pub mean_gap_ms: Option<f64>,
    /// The coefficient of variation of the steps forward: near 0 for a steady
    /// beat, near 1 for gaps at random, above 1 for bursts.
    pub gap_variation: Option<f64>,
    /// The longest step forward in milliseconds.
    pub longest_gap_ms: Option<f64>,
    /// The line, from 1, where the longest step forward ends; the first such
    /// line where two steps are as long.
    pub longest_gap_line: Option<i64>,
    /// The largest step back in milliseconds; $null where no step goes
    /// back.
    pub largest_back_ms: Option<f64>,
    /// The line, from 1, where the largest step back ends.
    pub largest_back_line: Option<i64>,
    /// The time from the earliest timestamp to the latest, in seconds;
    /// $null where the span has no dated timestamp.
    pub span_seconds: Option<f64>,
    /// The timestamps a second over that time; $null where it is zero.
    pub per_second: Option<f64>,
}

/// The clock axis over one input: how the timestamps of its lines move.
#[psclass(name = "Trex.ClockReport", show = "{Stamps} dated timestamps")]
#[derive(Clone, Default)]
pub struct TrexClockReport {
    /// The file read, empty for a string.
    pub path: String,
    /// The input's length: UTF-16 code units of a string, bytes of a mapped
    /// file.
    pub length: i64,
    /// The lines with a dated timestamp.
    pub stamps: i64,
    /// The lines whose timestamp has no date, such as a time of day alone.
    pub undated: i64,
    /// The reading of every stamp, a Trex.ClockSpan.
    pub whole: PsObject,
    /// The reading of each of the equal spans of the input's bytes -Spans
    /// asks for.
    pub spans: Vec<TrexClockSpan>,
    /// The stream read: Byte, Token or Super for the supertokens.
    pub grain: TrexGrain,
    /// The layer the supertokens are at the Super grain, as -Layer names it;
    /// empty at another grain.
    pub layer: String,
    /// Each supertoken's reading over its tile, with -Grain Super.
    pub supertokens: Vec<TrexClockSupertoken>,
}

/// One supertoken's timestamps, read over its tile: the supertoken and the
/// bytes back to the one before it.
#[psclass(name = "Trex.ClockSupertoken", show = "{Text} at {Offset}, {Stamps} timestamps")]
#[derive(Clone, Default)]
pub struct TrexClockSupertoken {
    /// Where the supertoken starts, in UTF-16 code units.
    pub offset: i64,
    /// The supertoken's text.
    pub text: String,
    /// The lines with a dated timestamp that start in the tile.
    pub stamps: i64,
    /// The steps from one of those timestamps to the next that go forward.
    pub forward: i64,
    /// The steps that go to the same time.
    pub same_time: i64,
    /// The steps back: a timestamp earlier than the one before it.
    pub back: i64,
    /// The average of the steps forward in milliseconds; $null where no step
    /// goes forward.
    pub mean_gap_ms: Option<f64>,
}

/// `run`, the reading of the stamps of the lines of `input` that start in
/// its bytes `start..end`, as the object PowerShell reads.
fn clock_span(
    input: &Input,
    times: &trex::event_time::EventTimes,
    (start, end): (usize, usize),
    run: &trex::event_time::EventTime,
) -> TrexClockSpan {
    let bytes = input.text.bytes();
    // The line, from 1, of the run's stamp numbered `k` from its first, 0.
    let first = times.starts.partition_point(|&s| s < start);
    let line_of = |k: u64| (trex::byte_simd::count_byte(&bytes[..times.starts[first + k as usize]], b'\n') + 1) as i64;
    let ms = |ns: u64| ns as f64 / 1e6;
    let bounds = offsets_in(input.text.shown(), &[start, end]);
    TrexClockSpan {
        start: bounds[0],
        end: bounds[1],
        stamps: run.stamps as i64,
        forward: run.forward as i64,
        same_time: run.same_time as i64,
        back: run.back as i64,
        mean_gap_ms: run.mean_gap().map(|ns| ns / 1e6),
        gap_variation: run.gap_variation(),
        longest_gap_ms: (run.forward > 0).then(|| ms(run.longest_gap.0)),
        longest_gap_line: (run.forward > 0).then(|| line_of(run.longest_gap.1)),
        largest_back_ms: (run.back > 0).then(|| ms(run.largest_back.0)),
        largest_back_line: (run.back > 0).then(|| line_of(run.largest_back.1)),
        span_seconds: run.span_seconds(),
        per_second: run.per_second(),
    }
}

/// Reads the clock axis: how the timestamps of an input's lines move, in the
/// order in which the input writes them.
///
/// It counts the steps from one timestamp to the next that go forward, to the
/// same time and back, and gives the average of the steps forward, their
/// variation and the longest, the largest step back, and the timestamps per
/// second from the earliest to the latest. A line's first timestamp counts,
/// and one with no date is counted separately. -Spans adds the same counts
/// over each of that many equal spans of the input's bytes. The whole input reads the same at
/// every grain; -Grain Super adds each supertoken's reading over its tile, the
/// supertoken and the bytes back to the one before it.
///
/// # Examples
/// Measure-TrexClock -Path ./app.log
/// Measure-TrexClock -Path ./app.log -Spans 10 | Select-Object -ExpandProperty Spans
/// (Measure-TrexClock -Path ./app.log -Grain Super).Supertokens | Where-Object Back -gt 0
#[cmdlet(verb = "Measure", noun = "TrexClock", alias = "Measure-TxClock", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/axes/#measure-trexclock", default_parameter_set = "Piped", output = ["Trex.ClockReport"])]
#[derive(Default)]
pub struct MeasureTrexClock {
    /// The text to read; each string piped in is read on its own.
    #[param(mandatory, position = 0, set = "Text", attribute(type = "System.Management.Automation.AllowEmptyStringAttribute"))]
    pub input_object: PsString,
    /// A string piped in, read as the text -InputObject takes.
    #[param(mandatory, set = "Piped", value_from_pipeline, dont_show, allow_empty_string)]
    pub piped_line: String,
    /// A Trex.Input from New-TrexInput to read, as the string it was made
    /// from: its text is not copied, and the axis reads the reading the input
    /// keeps and keeps the one it makes. Each input piped in is read on its
    /// own.
    #[param(mandatory, position = 0, set = "Input", value_from_pipeline)]
    pub input: Option<PsProxy<crate::input::TrexInput>>,
    /// Files or directories to read; wildcards expand.
    #[param(mandatory, set = "Path", supports_wildcards)]
    pub path: Vec<String>,
    /// Files or directories to read, as written, as Get-ChildItem pipes them.
    #[param(mandatory, set = "LiteralPath", literal_path)]
    pub literal_path: Vec<String>,
    /// How many equal spans of the input's bytes over which to read the clock
    /// as well; none when absent.
    #[param]
    pub spans: Option<u32>,
    /// The stream read: Byte when absent, Token, or Super, which adds each
    /// supertoken's reading over its tile.
    #[param]
    pub grain: Option<TrexGrain>,
    /// At the Super grain, the units read: when absent, Line where
    /// detection reads the input as a log, Sentence where it reads prose and
    /// Role otherwise; Role, the role cut's;
    /// Line, Sentence, Clause, Paragraph or Document, the text's; Record, the
    /// records of the cut detection reads the input through; or Partition,
    /// the units -Partition gives.
    #[param]
    pub layer: Option<TrexLayer>,
    /// The marks a sentence or a clause ends at: NoLowercase when absent.
    #[param]
    pub sentence_marks: Option<TrexSentenceMarks>,
    /// Whether a line end ends a sentence or a clause: NoLowercase when
    /// absent.
    #[param]
    pub line_ends: Option<TrexLineEnds>,
    /// The marks a clause ends at beside its sentence's end: Every when
    /// absent.
    #[param]
    pub clause_marks: Option<TrexClauseMarks>,
    /// The caller's own units at the Super grain, each unit's start and end
    /// in turn, in the input's offsets.
    #[param]
    pub partition: Option<Vec<i64>>,
}

impl MeasureTrexClock {
    fn report(&self, input: Input) -> PsResult<TrexClockReport> {
        let bytes = input.text.bytes();
        let now = trex::typed::Clock::current();
        // The reading a Trex.Input keeps, or one read from the bytes.
        let times = match input.kept() {
            Some(kept) => kept.whole().read().event_times(now),
            None => trex::event_time::EventTimes::read(bytes, now).map(std::sync::Arc::new),
        }
        .map_err(|why| arg_err("TrexClock", why))?;
        let spans = match self.spans {
            Some(n) => u128::from(n),
            None => 0,
        };
        let len = bytes.len() as u128;
        let parts = (0..spans)
            .map(|k| {
                let (start, end) = ((len * k / spans) as usize, (len * (k + 1) / spans) as usize);
                clock_span(&input, &times, (start, end), &times.span(start, end))
            })
            .collect();
        let grain = self.grain.unwrap_or(TrexGrain::Byte);
        let layered =
            unit_layer(grain, self.layer, self.sentence_marks, self.line_ends, self.clause_marks, self.partition.as_deref(), input.text.shown())?;
        let mut supertokens = Vec::new();
        if grain == TrexGrain::Super {
            // Each supertoken with the timestamps of the lines that start in
            // its tile: the role cut's or the text layer's a Trex.Input keeps,
            // else read here.
            let units = match input.kept().zip(trex::lattice::Rung::of_layer(&layered)) {
                Some((held, rung)) => {
                    let whole = held.whole();
                    let read = whole.read();
                    std::sync::Arc::clone(match rung {
                        trex::lattice::Rung::Text(layer) => read.text_units(layer),
                        _ => read.supertokens(),
                    })
                }
                None => std::sync::Arc::new(layered.units(&lexed(bytes, &trex::ShapeSet::new(), false), bytes)),
            };
            let tiles: Vec<(usize, usize)> = trex::supertoken::tile_spans(&units, bytes.len()).collect();
            let every: Vec<usize> = (0..units.len()).collect();
            supertokens = frames_at(input.text.shown(), units.as_slice(), &every, |k, offset, text| {
                let run = times.span(tiles[k].0, tiles[k].1);
                TrexClockSupertoken {
                    offset,
                    text,
                    stamps: run.stamps as i64,
                    forward: run.forward as i64,
                    same_time: run.same_time as i64,
                    back: run.back as i64,
                    mean_gap_ms: run.mean_gap().map(|ns| ns / 1e6),
                }
            });
        }
        Ok(TrexClockReport {
            length: input.length(),
            stamps: times.instants.len() as i64,
            undated: times.undated as i64,
            whole: clock_span(&input, &times, (0, bytes.len()), &times.whole()).into_ps()?,
            spans: parts,
            grain,
            layer: layer_named(grain, &layered),
            supertokens,
            path: input.path,
        })
    }
}

impl Cmdlet for MeasureTrexClock {
    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        each_given(ps, crate::remembered::Handed::of(&self.input_object, &self.piped_line), &self.input, &self.path, &self.literal_path, |input| {
            ps.write(self.report(input)?)
        })
    }
}

/// One unit's observation reading: the entropy of the classes around it,
/// seen from behind, from ahead and from both sides.
#[psclass(name = "Trex.ObservationFrame", show = "at {Offset}, disagreement {Disagreement}")]
#[derive(Clone, Default)]
pub struct TrexObservationFrame {
    /// The unit's offset, in UTF-16 code units; each byte of a character
    /// written in several has a frame at the character's offset.
    pub offset: i64,
    /// The unit's text: at the byte grain the character the byte begins,
    /// empty for a byte inside a character written in several; the token or
    /// the supertoken otherwise.
    pub text: String,
    /// The class entropy of the window before the unit, from 0 to 1.
    pub causal: f32,
    /// The class entropy of the window after the unit, from 0 to 1.
    pub anticausal: f32,
    /// The class entropy of the window centered on the unit, from 0 to 1.
    pub centered: f32,
    /// How far the two sides differ: Causal less Anticausal, unsigned.
    pub disagreement: f32,
}

/// The observation axis over one input: where the text behind a point and
/// the text ahead of it read differently.
#[psclass(name = "Trex.ObservationReport")]
#[derive(Clone, Default)]
pub struct TrexObservationReport {
    /// The file read, empty for a string.
    pub path: String,
    /// The input's length in UTF-16 code units.
    pub length: i64,
    /// The stream read: Byte, Token or Super for the supertokens.
    pub grain: TrexGrain,
    /// The layer the supertokens are at the Super grain, as -Layer names it;
    /// empty at another grain.
    pub layer: String,
    /// How many units the axis read at that grain.
    pub units: i64,
    /// The contested unit where the two sides differ most, a
    /// Trex.ObservationFrame; `$null` where none is contested.
    pub peak: PsObject,
    /// The units where the two sides differ most: local maxima of
    /// Disagreement at least -ContestedThreshold, 0.2 by default; at the
    /// byte grain at least -ContestedMinGap bytes apart, 8 by default, the
    /// stronger of two closer maxima kept.
    pub contested: Vec<TrexObservationFrame>,
    /// Every unit's frame, with -Detail.
    pub frames: Vec<TrexObservationFrame>,
}

/// Reads the observation axis: the entropy of the classes behind each unit,
/// ahead of it and around it, and the points where behind and ahead differ
/// most.
///
/// At the byte grain the entropies are of five byte classes, digits,
/// letters, whitespace, other characters and bytes that are not part of a
/// well-formed UTF-8 character, so they read the texture of the text and not
/// its words; a letter outside ASCII is a letter, and any other character
/// outside ASCII counts once. -Grain Token reads the sequence of
/// token kinds instead, and -Grain Super the sequence of supertoken roles,
/// each lexed with the atoms in force, the session's or -Library's; the byte
/// reading takes no atoms.
///
/// # Examples
/// Measure-TrexObservation 'key=value; key=other; odd'
/// Measure-TrexObservation -Path ./app.log | Select-Object -ExpandProperty Contested
/// Measure-TrexObservation -Path ./app.log -ContestedThreshold 0.4 | Select-Object -ExpandProperty Contested
#[cmdlet(verb = "Measure", noun = "TrexObservation", alias = "Measure-TxObservation", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/axes/#measure-trexobservation", default_parameter_set = "Piped", output = ["Trex.ObservationReport"])]
#[derive(Default)]
pub struct MeasureTrexObservation {
    /// The text to read; each string piped in is read on its own.
    #[param(mandatory, position = 0, set = "Text", attribute(type = "System.Management.Automation.AllowEmptyStringAttribute"))]
    pub input_object: PsString,
    /// A string piped in, read as the text -InputObject takes.
    #[param(mandatory, set = "Piped", value_from_pipeline, dont_show, allow_empty_string)]
    pub piped_line: String,
    /// A Trex.Input from New-TrexInput to read, as the string it was made
    /// from: its text is not copied, and the byte grain is read from the
    /// field the input keeps, which it keeps once made. Each input piped in
    /// is read on its own.
    #[param(mandatory, position = 0, set = "Input", value_from_pipeline)]
    pub input: Option<PsProxy<crate::input::TrexInput>>,
    /// Files or directories to read; wildcards expand.
    #[param(mandatory, set = "Path", supports_wildcards)]
    pub path: Vec<String>,
    /// Files or directories to read, as written, as Get-ChildItem pipes them.
    #[param(mandatory, set = "LiteralPath", literal_path)]
    pub literal_path: Vec<String>,
    /// The stream read: Byte when absent, Token or Super.
    #[param]
    pub grain: Option<TrexGrain>,
    /// At the Super grain, the units read: when absent, Line where
    /// detection reads the input as a log, Sentence where it reads prose and
    /// Role otherwise; Role, the role cut's;
    /// Line, Sentence, Clause, Paragraph or Document, the text's; Record, the
    /// records of the cut detection reads the input through; or Partition,
    /// the units -Partition gives.
    #[param]
    pub layer: Option<TrexLayer>,
    /// The marks a sentence or a clause ends at: NoLowercase when absent.
    #[param]
    pub sentence_marks: Option<TrexSentenceMarks>,
    /// Whether a line end ends a sentence or a clause: NoLowercase when
    /// absent.
    #[param]
    pub line_ends: Option<TrexLineEnds>,
    /// The marks a clause ends at beside its sentence's end: Every when
    /// absent.
    #[param]
    pub clause_marks: Option<TrexClauseMarks>,
    /// The caller's own units at the Super grain, each unit's start and end
    /// in turn, in the input's offsets.
    #[param]
    pub partition: Option<Vec<i64>>,
    /// Adds every unit's frame to the report.
    #[param]
    pub detail: bool,
    /// The disagreement a contested point must reach, from 0 to 1: 0.2 when
    /// absent.
    #[param]
    pub contested_threshold: Option<f32>,
    /// The bytes between two contested points at the byte grain: 8 when
    /// absent.
    #[param]
    pub contested_min_gap: Option<u32>,
    /// The atoms that decide the lex at the Token and Super grains, in place
    /// of the session's; the byte grain reads bytes and takes none.
    #[param]
    pub library: Option<PsProxy<TrexLibrary>>,
    shapes: Option<trex::ShapeSet>,
}

/// Each byte's span as the character holding it, so a byte's frame is
/// reported at its character's offset; a mapped file's bytes, which answer as
/// bytes, each a span of its own.
pub(crate) fn character_spans(shown: Shown<'_>) -> Vec<(usize, usize)> {
    let length = shown.bytes.len();
    if shown.unit == OffsetUnit::Bytes {
        return (0..length).map(|b| (b, b + 1)).collect();
    }
    let mut spans = Vec::with_capacity(length);
    while spans.len() < length {
        let start = spans.len();
        let end = char_end(shown.bytes, start);
        spans.extend(std::iter::repeat_n((start, end), end - start));
    }
    spans
}

impl MeasureTrexObservation {
    fn report(&self, input: Input, shapes: &trex::ShapeSet) -> PsResult<TrexObservationReport> {
        let grain = match self.grain {
            Some(g) => g,
            None => TrexGrain::Byte,
        };
        if grain == TrexGrain::Byte && self.library.is_some() {
            return Err(arg_err(
                "TrexObservationLibrary",
                "atoms decide how tokens are read, and the byte grain reads bytes; -Grain Token or Super reads them",
            ));
        }
        let defaults = trex::observation::ObservationConfig::default();
        let threshold = cut("ContestedThreshold", self.contested_threshold, defaults.contested_threshold)?;
        if !(0.0..=1.0).contains(&threshold) {
            return Err(arg_err(
                "TrexCut",
                format!("-ContestedThreshold {threshold} names no disagreement: a disagreement runs 0 to 1"),
            ));
        }
        if self.contested_min_gap.is_some() && grain != TrexGrain::Byte {
            return Err(arg_err(
                "TrexObservationGap",
                "-ContestedMinGap spaces the byte grain's contested points; the Token and Super grains keep every local maximum",
            ));
        }
        let cfg = trex::observation::ObservationConfig {
            contested_threshold: threshold,
            contested_min_gap: self.contested_min_gap.map_or(defaults.contested_min_gap, |g| g as usize),
            ..defaults
        };
        let shown = input.text.shown();
        let bytes = shown.bytes;
        let layered = unit_layer(grain, self.layer, self.sentence_marks, self.line_ends, self.clause_marks, self.partition.as_deref(), shown)?;
        // The byte grain's field is the one a Trex.Input keeps, or one read
        // from the bytes; the token and supertoken grains lex here.
        let (f, spans) = match grain {
            TrexGrain::Byte => {
                let f = match input.kept() {
                    Some(kept) => trex::observation::analyze_in(&kept.whole(), &cfg),
                    None => trex::observation::analyze_in(bytes, &cfg),
                };
                (f, character_spans(shown))
            }
            TrexGrain::Token => {
                let sig = lexed(bytes, shapes, true);
                let f = trex::observation::analyze_tokens(&sig, &cfg);
                (std::sync::Arc::new(f), sig.iter().map(|t| (t.start(), t.end())).collect())
            }
            TrexGrain::Super => {
                let units = layered.units(&lexed(bytes, shapes, false), bytes);
                let f = trex::observation::analyze_supertokens(&units, &cfg);
                (std::sync::Arc::new(f), units.iter().map(|u| (u.start, u.end)).collect())
            }
        };
        let frame = |i: usize, offset: i64, text: String| {
            let r = &f.frames[i];
            let begins = grain != TrexGrain::Byte || spans[i].0 == i;
            TrexObservationFrame {
                offset,
                text: if begins { text } else { String::new() },
                causal: r.causal,
                anticausal: r.anticausal,
                centered: r.centered,
                disagreement: r.disagreement,
            }
        };
        let contested = frames_at(shown, &spans, &f.contested, frame);
        let peak = contested.iter().max_by(|a, b| a.disagreement.total_cmp(&b.disagreement)).cloned();
        let all: Vec<usize> = if self.detail { (0..f.frames.len()).collect() } else { Vec::new() };
        Ok(TrexObservationReport {
            length: input.length(),
            path: input.path,
            grain,
            layer: layer_named(grain, &layered),
            units: spans.len() as i64,
            peak: one(peak)?,
            frames: frames_at(shown, &spans, &all, frame),
            contested,
        })
    }
}

impl Cmdlet for MeasureTrexObservation {
    fn begin(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        self.shapes = Some(atoms_for(ps, &self.library)?);
        Ok(())
    }

    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let Some(shapes) = &self.shapes else {
            return Err(arg_err("TrexNoAtoms", "the atoms were not read"));
        };
        each_given(ps, crate::remembered::Handed::of(&self.input_object, &self.piped_line),&self.input, &self.path, &self.literal_path, |input| {
            ps.write(self.report(input, shapes)?)
        })
    }
}

/// One unit's gravity reading: how its past pushes it away, how strongly the
/// input holds together across the cut before it, and its type's class.
#[psclass(name = "Trex.GravityFrame", show = "{Text} at {Offset}")]
#[derive(Clone, Default)]
pub struct TrexGravityFrame {
    /// The unit's offset, in UTF-16 code units; each byte of a character
    /// written in several has a frame at the character's offset.
    pub offset: i64,
    /// The unit's text: at the byte grain the character the byte begins,
    /// empty for a byte inside a character written in several; the token or
    /// the supertoken otherwise.
    pub text: String,
    /// The unit's mean potential against each unit before it within the
    /// field's reach, in bits: high where what came before pushes it away.
    /// `$null` at the first unit, which has nothing before it.
    pub strain: Option<f32>,
    /// The share of the input's strain readings below this one, in percent.
    pub strain_percentile: Option<f64>,
    /// The attraction across the cut before the unit, the mean log2 g over
    /// the pairs straddling it within 8 units, in bits per pair: low where the
    /// two sides hold together least. `$null` at the first unit, which has no
    /// cut before it.
    pub bound: Option<f32>,
    /// The share of the input's bound readings below this one, in percent.
    pub bound_percentile: Option<f64>,
    /// The gravity class of the unit's type; `$null` where no significant
    /// cell places it, so it is kin to nothing but itself.
    pub class: Option<i32>,
}

/// One gravity class: types the pair field places together, kin to one
/// another under @kin.
#[psclass(name = "Trex.GravityClass", show = "class {Class}, {Units} units")]
#[derive(Clone, Default)]
pub struct TrexGravityClass {
    /// The class's number, from 0 to 15.
    pub class: i32,
    /// Its types, most frequent first: at the byte grain each byte, as itself
    /// where it is printable ASCII, ' ' for a space and an escape otherwise;
    /// a token's kind with a punctuation mark's text, or under -Group its text
    /// up to the group's symmetry; a supertoken's role and kinds.
    pub types: Vec<String>,
    /// How many of the grain's units are of its types.
    pub units: i64,
}

/// The pair field over one input: where each unit's past pushes it away,
/// where the input holds together least, and which types it treats alike.
#[psclass(name = "Trex.GravityReport")]
#[derive(Clone, Default)]
pub struct TrexGravityReport {
    /// The file read, empty for a string.
    pub path: String,
    /// The input's length in UTF-16 code units.
    pub length: i64,
    /// The stream read: Token, Byte or Super for the supertokens.
    pub grain: TrexGrain,
    /// The layer the supertokens are at the Super grain, as -Layer names it;
    /// empty at another grain.
    pub layer: String,
    /// How many units the field read at that grain.
    pub units: i64,
    /// How many distinct types those units are of.
    pub types: i64,
    /// The units under the most strain, most first, -Top of them.
    pub strained: Vec<TrexGravityFrame>,
    /// The units before the cuts held together least, least first, -Top of
    /// them.
    pub weakest: Vec<TrexGravityFrame>,
    /// The classes in which the field places types, ascending.
    pub classes: Vec<TrexGravityClass>,
    /// Every unit's frame, with -Detail.
    pub frames: Vec<TrexGravityFrame>,
}

/// Reads the pair field: how much more or less often each type of unit
/// follows another at each gap than chance alone would, and three readings
/// taken from it.
///
/// A unit's Strain is its mean potential against the units before it, high
/// where its past pushes it away; the Bound of the cut before it is the
/// attraction across that cut, low where the input holds together least; and
/// its Class groups the types the field treats alike. -Grain Token reads the
/// significant tokens, Byte the bytes and Super the supertokens, the token and
/// super grains lexed with the atoms in force, the session's or -Library's;
/// the byte grain takes no atoms. -Group types each significant token by its
/// text up to a symmetry in place of its kind, a group as Measure-TrexEcho and
/// Measure-TrexOrbit take one, the 255 commonest kept and every other one type
/// more, at the Token grain. -Top sizes the lists of the most strained units
/// and the weakest cuts.
///
/// # Examples
/// Measure-TrexGravity 'let x = f(a) ; let y = g(b) ; print x'
/// Measure-TrexGravity -Path ./app.log | Select-Object -ExpandProperty Weakest
/// Measure-TrexGravity -Path ./app.log -Grain Byte -Detail | Sort-Object Strain -Descending | Select-Object -First 5
#[cmdlet(verb = "Measure", noun = "TrexGravity", alias = "Measure-TxGravity", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/axes/#measure-trexgravity", default_parameter_set = "Piped", output = ["Trex.GravityReport"])]
#[derive(Default)]
pub struct MeasureTrexGravity {
    /// The text to read; each string piped in is read on its own.
    #[param(mandatory, position = 0, set = "Text", attribute(type = "System.Management.Automation.AllowEmptyStringAttribute"))]
    pub input_object: PsString,
    /// A string piped in, read as the text -InputObject takes.
    #[param(mandatory, set = "Piped", value_from_pipeline, dont_show, allow_empty_string)]
    pub piped_line: String,
    /// A Trex.Input from New-TrexInput to read, as the string it was made
    /// from, its text not copied; each input piped in is read on its own.
    #[param(mandatory, position = 0, set = "Input", value_from_pipeline)]
    pub input: Option<PsProxy<crate::input::TrexInput>>,
    /// Files or directories to read; wildcards expand.
    #[param(mandatory, set = "Path", supports_wildcards)]
    pub path: Vec<String>,
    /// Files or directories to read, as written, as Get-ChildItem pipes them.
    #[param(mandatory, set = "LiteralPath", literal_path)]
    pub literal_path: Vec<String>,
    /// The stream read: Token when absent, Byte or Super.
    #[param]
    pub grain: Option<TrexGrain>,
    /// At the Super grain, the units read: when absent, Line where
    /// detection reads the input as a log, Sentence where it reads prose and
    /// Role otherwise; Role, the role cut's;
    /// Line, Sentence, Clause, Paragraph or Document, the text's; Record, the
    /// records of the cut detection reads the input through; or Partition,
    /// the units -Partition gives.
    #[param]
    pub layer: Option<TrexLayer>,
    /// The marks a sentence or a clause ends at: NoLowercase when absent.
    #[param]
    pub sentence_marks: Option<TrexSentenceMarks>,
    /// Whether a line end ends a sentence or a clause: NoLowercase when
    /// absent.
    #[param]
    pub line_ends: Option<TrexLineEnds>,
    /// The marks a clause ends at beside its sentence's end: Every when
    /// absent.
    #[param]
    pub clause_marks: Option<TrexClauseMarks>,
    /// The caller's own units at the Super grain, each unit's start and end
    /// in turn, in the input's offsets.
    #[param]
    pub partition: Option<Vec<i64>>,
    /// The symmetry under which each significant token's text is read, the
    /// tokens typed by it in place of their kinds, at the Token grain; their
    /// kinds when absent.
    #[param]
    pub group: Option<String>,
    /// How many of the most strained units and the weakest cuts the report
    /// lists: 8 when absent.
    #[param]
    pub top: Option<u32>,
    /// Adds every unit's frame to the report.
    #[param]
    pub detail: bool,
    /// The atoms that decide the lex at the Token and Super grains, in place
    /// of the session's; the byte grain reads bytes and takes none.
    #[param]
    pub library: Option<PsProxy<TrexLibrary>>,
    shapes: Option<trex::ShapeSet>,
}

impl MeasureTrexGravity {
    fn report(&self, input: Input, shapes: &trex::ShapeSet) -> PsResult<TrexGravityReport> {
        let grain = match self.grain {
            Some(g) => g,
            None => TrexGrain::Token,
        };
        if grain == TrexGrain::Byte && self.library.is_some() {
            return Err(arg_err(
                "TrexGravityLibrary",
                "atoms decide how tokens are read, and the byte grain reads bytes; -Grain Token or Super reads them",
            ));
        }
        let orbit = match &self.group {
            Some(name) => Some(crate::recurrence::group_of(name)?),
            None => None,
        };
        if orbit.is_some() && grain != TrexGrain::Token {
            return Err(arg_err(
                "TrexGravityGroup",
                "-Group types tokens by their text, which the Token grain reads; -Grain Token reads them",
            ));
        }
        let top = self.top.map_or(8, |t| t as usize);
        let shown = input.text.shown();
        let bytes = shown.bytes;
        let layered = unit_layer(grain, self.layer, self.sentence_marks, self.line_ends, self.clause_marks, self.partition.as_deref(), shown)?;
        let unit = match grain {
            TrexGrain::Byte => trex::ast::Grain::Byte,
            TrexGrain::Token => trex::ast::Grain::Token,
            TrexGrain::Super => trex::ast::Grain::Super,
        };
        let toks = if grain == TrexGrain::Byte { Vec::new() } else { lexed(bytes, shapes, false) };
        let r = match orbit {
            Some(g) => trex::gravity::Readings::read_orbits(g, bytes, &toks),
            None if grain == TrexGrain::Super => trex::gravity::Readings::read_units(&layered.units(&toks, bytes), &toks),
            None => trex::gravity::Readings::read(unit, bytes, &toks),
        };
        // Each unit's span; a byte's is the character holding it, so a byte's
        // frame is reported at its character's offset.
        let spans: Vec<(usize, usize)> = match grain {
            TrexGrain::Byte => character_spans(shown),
            TrexGrain::Token | TrexGrain::Super => (0..r.len()).map(|u| r.span_of(u)).collect(),
        };
        let frame = |u: usize, offset: i64, text: String| {
            let reading = r.reading_of(u);
            let begins = grain != TrexGrain::Byte || spans[u].0 == u;
            TrexGravityFrame {
                offset,
                text: if begins { text } else { String::new() },
                strain: reading.strain,
                strain_percentile: reading.strain_percentile,
                bound: reading.bound,
                bound_percentile: reading.bound_percentile,
                class: r.class_of(r.type_of(u)).map(i32::from),
            }
        };
        let classes = r
            .classes()
            .into_iter()
            .map(|g| TrexGravityClass {
                class: i32::from(g.class),
                types: g.types.iter().map(|&t| r.type_label(t)).collect(),
                units: g.units as i64,
            })
            .collect();
        let all: Vec<usize> = if self.detail { (0..r.len()).collect() } else { Vec::new() };
        Ok(TrexGravityReport {
            length: input.length(),
            path: input.path,
            grain,
            layer: layer_named(grain, &layered),
            units: r.len() as i64,
            types: r.types() as i64,
            strained: frames_at(shown, &spans, &r.most_strained(top), frame),
            weakest: frames_at(shown, &spans, &r.weakest_cuts(top), frame),
            classes,
            frames: frames_at(shown, &spans, &all, frame),
        })
    }
}

impl Cmdlet for MeasureTrexGravity {
    fn begin(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        self.shapes = Some(atoms_for(ps, &self.library)?);
        Ok(())
    }

    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let Some(shapes) = &self.shapes else {
            return Err(arg_err("TrexNoAtoms", "the atoms were not read"));
        };
        each_given(ps, crate::remembered::Handed::of(&self.input_object, &self.piped_line),&self.input, &self.path, &self.literal_path, |input| {
            ps.write(self.report(input, shapes)?)
        })
    }
}

/// The context against which a token is read, as `\N{>+1:F}` names it, and
/// the unit rung's two.
#[psenum(name = "Trex.ContextFold")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TrexContextFold {
    /// The window of tokens before the token.
    #[default]
    Window,
    /// The supertoken holding the token.
    Unit,
    /// The window of supertokens ending at the one holding the token.
    Units,
    /// The heads of the brackets enclosing the token.
    Enclosing,
    /// The earlier occurrences of the token's key.
    Echo,
    /// The tokens since the last spectral change point.
    Regime,
    /// The earlier tokens at the token's column of the record period.
    Phase,
    /// The values bound to the token's key before.
    Key,
}

/// A context's scale: the orders of magnitude of the tokens it folds.
#[psclass(name = "Trex.ContextMagnitude", show = "mean {Mean}, spread {Spread}, max {Max}")]
#[derive(Clone, Default)]
pub struct TrexContextMagnitude {
    /// Their mean.
    pub mean: f32,
    /// Their standard deviation, the spread in which an `s` predicate counts.
    pub spread: f32,
    /// The largest.
    pub max: f32,
}

/// A context's load: the bracket depth of the tokens it folds.
#[psclass(name = "Trex.ContextStress", show = "mean {Mean}, max {Max}")]
#[derive(Clone, Default)]
pub struct TrexContextStress {
    /// The mean depth.
    pub mean: f32,
    /// The deepest.
    pub max: i32,
}

/// A context's texture: the spectral reading of the tokens it folds.
#[psclass(name = "Trex.ContextSpectral", show = "entropy {Entropy}, period {Period}")]
#[derive(Clone, Default)]
pub struct TrexContextSpectral {
    /// The mean pooled byte-class entropy, from 0 to 1.
    pub entropy: f32,
    /// The byte period of the token whose period repeats most strongly; 0
    /// for none.
    pub period: i32,
    /// How strongly that period repeats, from 0 to 1.
    pub strength: f32,
}

/// A context's recurrence: how many of the tokens it folds are first
/// sightings and how many recur.
#[psclass(name = "Trex.ContextEcho", show = "novel {Novel}, echoed {Echoed}")]
#[derive(Clone, Default)]
pub struct TrexContextEcho {
    /// Tokens whose content occurs here for the first time.
    pub novel: i64,
    /// Tokens whose content recurs elsewhere in the input.
    pub echoed: i64,
}

/// A context's vantage: what the bytes before, after and around the tokens it
/// folds read, and how far before and after disagree.
#[psclass(name = "Trex.ContextObservation", show = "disagreement {Disagreement}, contested {Contested}")]
#[derive(Clone, Default)]
pub struct TrexContextObservation {
    /// The mean reading of the window before each token, from 0 to 1.
    pub causal: f32,
    /// The mean reading of the window after each token, from 0 to 1.
    pub anticausal: f32,
    /// The mean reading of the window centered on each token, from 0 to 1.
    pub centered: f32,
    /// The mean disagreement between before and after.
    pub disagreement: f32,
    /// The largest disagreement.
    pub disagreement_max: f32,
    /// Tokens spanning a contested point.
    pub contested: i64,
}

/// A context's segmentation: how strongly the tokens it folds align with
/// seams, read in both directions.
#[psclass(name = "Trex.ContextSeam", show = "strength {Strength}, cuts {Cuts}")]
#[derive(Clone, Default)]
pub struct TrexContextSeam {
    /// The mean forward branching entropy.
    pub forward: f32,
    /// The mean backward branching entropy.
    pub backward: f32,
    /// The mean seam strength.
    pub strength: f32,
    /// The strongest seam.
    pub strength_max: f32,
    /// Tokens starting a segment.
    pub cuts: i64,
}

/// A context's dynamics: the trend of magnitude over the tokens it folds.
#[psclass(name = "Trex.ContextFlow", show = "slope {Slope}, reversals {Reversals}")]
#[derive(Clone, Default)]
pub struct TrexContextFlow {
    /// The mean windowed slope.
    pub slope: f32,
    /// Tokens whose trend rises.
    pub rising: i64,
    /// Tokens whose trend falls.
    pub falling: i64,
    /// Tokens whose trend is steady.
    pub steady: i64,
    /// The longest run any token's trend has kept its direction.
    pub momentum: i32,
    /// Changes of direction between adjacent tokens.
    pub reversals: i64,
}

/// One token's context: how many tokens it folds and each axis's reading over
/// them.
#[psclass(name = "Trex.ContextFrame", show = "{Text} at {Offset}, over {Over}")]
#[derive(Clone, Default)]
pub struct TrexContextFrame {
    /// Where the token starts, in UTF-16 code units.
    pub offset: i64,
    /// The token's text.
    pub text: String,
    /// The token's column of the record period; `$null` in a stream with no
    /// period.
    pub phase: Option<i32>,
    /// How many tokens the context folds; 0 where it folds none, and then
    /// every axis below is `$null`.
    pub over: i64,
    /// Their scale, a Trex.ContextMagnitude.
    pub magnitude: PsObject,
    /// Their bracket depth, a Trex.ContextStress.
    pub stress: PsObject,
    /// Their texture, a Trex.ContextSpectral.
    pub spectral: PsObject,
    /// Their recurrence, a Trex.ContextEcho.
    pub echo: PsObject,
    /// Their vantage, a Trex.ContextObservation.
    pub observation: PsObject,
    /// Their segmentation, a Trex.ContextSeam.
    pub seam: PsObject,
    /// Their dynamics, a Trex.ContextFlow.
    pub flow: PsObject,
}

/// How consistently each lower grain's boundaries are at one offset from the
/// starts of supertokens of one role: the share at their role's most common
/// offset, from 0 to 1.
#[psclass(name = "Trex.ContextAlignment", show = "regime {Regime}, shape {Shape}, seam {Seam}")]
#[derive(Clone, Default)]
pub struct TrexContextAlignment {
    /// The spectral change points.
    pub regime: f32,
    /// The shape change points.
    pub shape: f32,
    /// The seam cuts.
    pub seam: f32,
}

/// One supertoken's role and how far each lower grain's nearest boundary is
/// from its start, in significant tokens: negative before it.
#[psclass(name = "Trex.ContextAgreement", show = "{Role} at {Offset}")]
#[derive(Clone, Default)]
pub struct TrexContextAgreement {
    /// Where the supertoken starts, in UTF-16 code units.
    pub offset: i64,
    /// Its text.
    pub text: String,
    /// Its role: call, assign, kv, list, numeric or plain.
    pub role: String,
    /// The nearest spectral change point; `$null` where there is none.
    pub regime: Option<i32>,
    /// The nearest shape change point; `$null` where there is none.
    pub shape: Option<i32>,
    /// The nearest seam cut; `$null` where there is none.
    pub seam: Option<i32>,
}

/// The context axis over one input: each token read against its context.
#[psclass(name = "Trex.ContextReport")]
#[derive(Clone, Default)]
pub struct TrexContextReport {
    /// The file read, empty for a string.
    pub path: String,
    /// The input's length in UTF-16 code units.
    pub length: i64,
    /// The context read.
    pub fold: TrexContextFold,
    /// How many tokens the axis read, whitespace left out.
    pub tokens: i64,
    /// How many supertokens they form.
    pub units: i64,
    /// The layer the supertokens are, as -Layer names it.
    pub layer: String,
    /// The record period in tokens: the lag at which the stream's token shapes
    /// repeat most often; `$null` where none clears chance.
    pub period: Option<i32>,
    /// Every lag that clears chance as the period does, strongest first.
    pub live_periods: Vec<i32>,
    /// How consistently the lower grains' boundaries line up with the
    /// supertokens, a Trex.ContextAlignment.
    pub alignment: PsObject,
    /// Every supertoken's role and nearest boundaries, with -Detail.
    pub agreement: Vec<TrexContextAgreement>,
    /// Every token's context, with -Detail.
    pub frames: Vec<TrexContextFrame>,
}

/// Reads the context axis: each token read against what surrounds it.
///
/// -Fold names the context as `\N{>+1:F}` names it: Window, the tokens before
/// it; Unit, the supertoken holding it; Units, the window of supertokens
/// ending there; Enclosing, the heads of the brackets around it; Echo, its
/// key's earlier occurrences; Regime, the tokens since the texture last
/// changed; Phase, the earlier tokens at its column of the record period; Key,
/// the values bound to its key before. Every frame carries each axis's
/// reading over the tokens its context folds. -TokenWindow and -UnitWindow set
/// the windows, 32 tokens and 8 supertokens when absent, and the lex reads the
/// atoms in force, the session's or -Library's.
///
/// # Examples
/// Measure-TrexContext 'latency = 100 ; latency = 120 ; latency = 12000 ;' -Fold Key -Detail
/// Measure-TrexContext -Path ./app.log | Select-Object Period, LivePeriods, Alignment
#[cmdlet(verb = "Measure", noun = "TrexContext", alias = "Measure-TxContext", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/axes/#measure-trexcontext", default_parameter_set = "Piped", output = ["Trex.ContextReport"])]
#[derive(Default)]
pub struct MeasureTrexContext {
    /// The text to read; each string piped in is read on its own.
    #[param(mandatory, position = 0, set = "Text", attribute(type = "System.Management.Automation.AllowEmptyStringAttribute"))]
    pub input_object: PsString,
    /// A string piped in, read as the text -InputObject takes.
    #[param(mandatory, set = "Piped", value_from_pipeline, dont_show, allow_empty_string)]
    pub piped_line: String,
    /// A Trex.Input from New-TrexInput to read, as the string it was made
    /// from, its text not copied; each input piped in is read on its own.
    #[param(mandatory, position = 0, set = "Input", value_from_pipeline)]
    pub input: Option<PsProxy<crate::input::TrexInput>>,
    /// Files or directories to read; wildcards expand.
    #[param(mandatory, set = "Path", supports_wildcards)]
    pub path: Vec<String>,
    /// Files or directories to read, as written, as Get-ChildItem pipes them.
    #[param(mandatory, set = "LiteralPath", literal_path)]
    pub literal_path: Vec<String>,
    /// The context read: Window when absent.
    #[param]
    pub fold: Option<TrexContextFold>,
    /// The significant tokens a window folds: 32 when absent. The window
    /// before a token is the one ending at the token before it.
    #[param]
    pub token_window: Option<u32>,
    /// The supertokens the unit window folds: 8 when absent.
    #[param]
    pub unit_window: Option<u32>,
    /// Adds every token's context and every supertoken's agreement to the
    /// report.
    #[param]
    pub detail: bool,
    /// The supertokens read: when absent, Line where
    /// detection reads the input as a log, Sentence where it reads prose and
    /// Role otherwise; Role, the role cut's; Line,
    /// Sentence, Clause, Paragraph or Document, the text's; Record, the
    /// records of the cut detection reads the input through; or Partition,
    /// the units -Partition gives.
    #[param]
    pub layer: Option<TrexLayer>,
    /// The marks a sentence or a clause ends at: NoLowercase when absent.
    #[param]
    pub sentence_marks: Option<TrexSentenceMarks>,
    /// Whether a line end ends a sentence or a clause: NoLowercase when
    /// absent.
    #[param]
    pub line_ends: Option<TrexLineEnds>,
    /// The marks a clause ends at beside its sentence's end: Every when
    /// absent.
    #[param]
    pub clause_marks: Option<TrexClauseMarks>,
    /// The caller's own supertokens, each unit's start and end in turn, in
    /// the input's offsets.
    #[param]
    pub partition: Option<Vec<i64>>,
    /// The atoms that decide the lex, in place of the session's.
    #[param]
    pub library: Option<PsProxy<TrexLibrary>>,
    shapes: Option<trex::ShapeSet>,
}

impl MeasureTrexContext {
    fn report(&self, input: Input, shapes: &trex::ShapeSet) -> PsResult<TrexContextReport> {
        use trex::context::Fold;
        let fold = match self.fold {
            Some(f) => f,
            None => TrexContextFold::Window,
        };
        let which = match fold {
            TrexContextFold::Window => Fold::Window,
            TrexContextFold::Unit => Fold::Unit,
            TrexContextFold::Units => Fold::Units,
            TrexContextFold::Enclosing => Fold::Enclosing,
            TrexContextFold::Echo => Fold::Echo,
            TrexContextFold::Regime => Fold::Regime,
            TrexContextFold::Phase => Fold::Phase,
            TrexContextFold::Key => Fold::Key,
        };
        let defaults = trex::context::ContextConfig::default();
        let cfg = trex::context::ContextConfig {
            token_window: self.token_window.map_or(defaults.token_window, |w| w as usize),
            unit_window: self.unit_window.map_or(defaults.unit_window, |w| w as usize),
        };
        if cfg.token_window == 0 || cfg.unit_window == 0 {
            return Err(arg_err(
                "TrexContextWindow",
                "a window folds at least one unit: -TokenWindow and -UnitWindow take 1 or more",
            ));
        }
        let shown = input.text.shown();
        let bytes = shown.bytes;
        // The context always reads the Super grain: its unit folds.
        let layered =
            unit_layer(TrexGrain::Super, self.layer, self.sentence_marks, self.line_ends, self.clause_marks, self.partition.as_deref(), shown)?;
        let toks = lexed(bytes, shapes, false);
        // The folds are read only for the frames, which -Detail adds.
        let c = if self.detail {
            trex::context::Contexts::read_layered(&toks, bytes, &cfg, &layered)
        } else {
            trex::context::Contexts::read_layered_without_folds(&toks, bytes, &layered)
        };
        let sig: Vec<usize> = (0..toks.len()).filter(|&i| toks[i].is_significant()).collect();
        let spans: Vec<(usize, usize)> = toks.iter().map(|t| (t.start(), t.end())).collect();
        let frame = |t: usize, offset: i64, text: String| -> PsResult<TrexContextFrame> {
            let p = c.at(which, t);
            let some = p.magnitude.count > 0;
            Ok(TrexContextFrame {
                offset,
                text,
                phase: c.phase_of(t).map(i32::from),
                over: i64::from(p.magnitude.count),
                magnitude: one(some.then(|| TrexContextMagnitude {
                    mean: p.magnitude.mean(),
                    spread: p.magnitude.std_dev(),
                    max: p.magnitude.max,
                }))?,
                stress: one(some.then(|| TrexContextStress {
                    mean: p.stress.mean_depth(),
                    max: i32::from(p.stress.max_depth),
                }))?,
                spectral: one(some.then(|| TrexContextSpectral {
                    entropy: p.spectral.mean_entropy(),
                    period: i32::from(p.spectral.period),
                    strength: p.spectral.period_strength,
                }))?,
                echo: one(some.then(|| TrexContextEcho {
                    novel: i64::from(p.echo.novel),
                    echoed: i64::from(p.echo.echoed),
                }))?,
                observation: one(some.then(|| TrexContextObservation {
                    causal: p.observation.mean_causal(),
                    anticausal: p.observation.mean_anticausal(),
                    centered: p.observation.mean_centered(),
                    disagreement: p.observation.mean_disagreement(),
                    disagreement_max: p.observation.disagreement_max,
                    contested: i64::from(p.observation.contested),
                }))?,
                seam: one(some.then(|| TrexContextSeam {
                    forward: p.seam.mean_fwd(),
                    backward: p.seam.mean_bwd(),
                    strength: p.seam.mean_strength(),
                    strength_max: p.seam.strength_max,
                    cuts: i64::from(p.seam.cuts),
                }))?,
                flow: one(some.then(|| TrexContextFlow {
                    slope: p.flow.mean_slope(),
                    rising: i64::from(p.flow.rising),
                    falling: i64::from(p.flow.falling),
                    steady: i64::from(p.flow.steady),
                    momentum: i32::from(p.flow.momentum_max),
                    reversals: i64::from(p.flow.reversals),
                }))?,
            })
        };
        let every: Vec<usize> = if self.detail { sig.clone() } else { Vec::new() };
        let frames = frames_at(shown, &spans, &every, frame).into_iter().collect::<PsResult<Vec<_>>>()?;
        let unit_spans: Vec<(usize, usize)> = c.supers.units.iter().map(|u| (u.start, u.end)).collect();
        let units: Vec<usize> = if self.detail { (0..unit_spans.len()).collect() } else { Vec::new() };
        let agreement = frames_at(shown, &unit_spans, &units, |u, offset, text| {
            let a = &c.field.agreement[u];
            TrexContextAgreement {
                offset,
                text,
                role: a.role.label().to_string(),
                regime: a.regime,
                shape: a.shape,
                seam: a.seam,
            }
        });
        let (regime, shape, seam) = c.field.alignment();
        Ok(TrexContextReport {
            length: input.length(),
            path: input.path,
            fold,
            tokens: sig.len() as i64,
            units: c.supers.units.len() as i64,
            layer: format!("{:?}", TrexLayer::of(&layered)),
            period: c.related.period.map(i32::from),
            live_periods: c.live_periods.iter().map(|&p| i32::from(p)).collect(),
            alignment: TrexContextAlignment { regime, shape, seam }.into_ps()?,
            agreement,
            frames,
        })
    }
}

impl Cmdlet for MeasureTrexContext {
    fn begin(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        self.shapes = Some(atoms_for(ps, &self.library)?);
        Ok(())
    }

    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let Some(shapes) = &self.shapes else {
            return Err(arg_err("TrexNoAtoms", "the atoms were not read"));
        };
        each_given(ps, crate::remembered::Handed::of(&self.input_object, &self.piped_line),&self.input, &self.path, &self.literal_path, |input| {
            ps.write(self.report(input, shapes)?)
        })
    }
}

/// What two units of one key share, named as -Key names it.
#[psenum(name = "Trex.UnitKey")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TrexUnitKey {
    /// Their text as written.
    #[default]
    Text,
    /// Their text case folded.
    Folded,
    /// Their significant tokens in order, each read as its orbit under
    /// -Group, the space between them left out.
    Orbit,
}

/// What a unit holds of the layer below it.
#[psclass(name = "Trex.UnitHolds", show = "{Units} units, {Crossing} crossing")]
#[derive(Clone, Default)]
pub struct TrexUnitHolds {
    /// The units of the layer below inside the unit, each starting at or after
    /// its start and ending at or before its end.
    pub units: i64,
    /// The units of the layer below that start inside the unit and end past
    /// it; a layer that nests in the unit's has none.
    pub crossing: i64,
    /// The fewest significant tokens one of the units inside holds; `$null`
    /// where none is inside.
    pub fewest: Option<i64>,
    /// The most significant tokens one of them holds; `$null` where none is
    /// inside.
    pub most: Option<i64>,
    /// How many significant tokens one of them holds on average; `$null`
    /// where none is inside.
    pub mean: Option<f64>,
}

/// One unit of a layer read against the others: the earlier units it repeats,
/// the cuts on either side of it, and what it holds of the layer below.
#[psclass(name = "Trex.UnitRelations", show = "{Text} at {Offset}")]
#[derive(Clone, Default)]
pub struct TrexUnitRelations {
    /// The unit's place among the layer's units, from 0.
    pub index: i64,
    /// Where the unit starts, in UTF-16 code units.
    pub offset: i64,
    /// How many UTF-16 code units it spans.
    pub length: i64,
    /// The unit's text.
    pub text: String,
    /// The nearest earlier unit of its key, by its index; `$null` for the
    /// first unit of its key.
    pub echo: Option<i64>,
    /// How many earlier units are of its key.
    pub echoes: i64,
    /// The nearest earlier unit whose significant tokens have the shape
    /// classes its own have, in order, by its index; `$null` for the first
    /// unit of its shape.
    pub shape: Option<i64>,
    /// How many earlier units are of its shape.
    pub shapes: i64,
    /// The seam strength of the cut before it, as Measure-TrexSeam reads it;
    /// `$null` for a unit at the input's start, or an empty one at its end.
    pub seam: Option<f32>,
    /// The binding of the cut after it, in bits, in the pair field over the
    /// layer's units, as Measure-TrexGravity reads it at the Super grain;
    /// `$null` at the last unit.
    pub bound: Option<f32>,
    /// What it holds of the layer below, a Trex.UnitHolds, with -Below;
    /// `$null` without.
    pub holds: PsObject,
}

/// The units reading over one input: each unit of a layer read against the
/// others.
#[psclass(name = "Trex.UnitsReport")]
#[derive(Clone, Default)]
pub struct TrexUnitsReport {
    /// The file read, empty for a string.
    pub path: String,
    /// The input's length in UTF-16 code units.
    pub length: i64,
    /// The layer read, as -Layer names it.
    pub layer: String,
    /// The layer whose units each unit holds, as -Below names it; empty
    /// without -Below.
    pub below: String,
    /// What two units of one key share.
    pub key: TrexUnitKey,
    /// The group each token is read under with -Key Orbit; empty with
    /// another key.
    pub group: String,
    /// How many units have an earlier unit of their key.
    pub echoed: i64,
    /// How many units have an earlier unit of their shape.
    pub shaped: i64,
    /// Every unit, in order.
    pub units: Vec<TrexUnitRelations>,
}

/// Reads the units of a layer, each against the others.
///
/// A unit's Echo is the nearest earlier unit of its key and Echoes how many
/// earlier units are of it: under -Key Text, the default, its text as
/// written; Folded, its text case folded; or Orbit, its significant tokens in
/// order, each under -Group, identity when absent, a group as
/// Measure-TrexEcho takes one. Its Shape and Shapes are the same over its
/// tokens' shape classes. Each unit also carries the Seam strength of the cut
/// before it and the Bound of the cut after it in the pair field over the
/// layer's units. -Below names a layer whose units each unit holds, as -Layer
/// names one but Partition: its Holds gives the units inside it, those
/// crossing its end, and the fewest, most and mean significant tokens of
/// those inside. -SentenceMarks, -LineEnds and -ClauseMarks are given to
/// whichever of the two layers reads by them, and the lex reads the atoms in
/// force, the session's or -Library's.
///
/// # Examples
/// Measure-TrexUnits "Stop here.`nGo on.`nStop here." -Layer Line
/// Measure-TrexUnits -Path ./book.txt -Layer Paragraph -Below Sentence | Select-Object -ExpandProperty Units
/// Measure-TrexUnits -Path ./app.log -Layer Line -Key Orbit -Group numeric
#[cmdlet(verb = "Measure", noun = "TrexUnits", alias = "Measure-TxUnits", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/axes/#measure-trexunits", default_parameter_set = "Piped", output = ["Trex.UnitsReport"])]
#[derive(Default)]
pub struct MeasureTrexUnits {
    /// The text to read; each string piped in is read on its own.
    #[param(mandatory, position = 0, set = "Text", attribute(type = "System.Management.Automation.AllowEmptyStringAttribute"))]
    pub input_object: PsString,
    /// A string piped in, read as the text -InputObject takes.
    #[param(mandatory, set = "Piped", value_from_pipeline, dont_show, allow_empty_string)]
    pub piped_line: String,
    /// A Trex.Input from New-TrexInput to read, as the string it was made
    /// from, its text not copied; each input piped in is read on its own.
    #[param(mandatory, position = 0, set = "Input", value_from_pipeline)]
    pub input: Option<PsProxy<crate::input::TrexInput>>,
    /// Files or directories to read; wildcards expand.
    #[param(mandatory, set = "Path", supports_wildcards)]
    pub path: Vec<String>,
    /// Files or directories to read, as written, as Get-ChildItem pipes them.
    #[param(mandatory, set = "LiteralPath", literal_path)]
    pub literal_path: Vec<String>,
    /// The units read: when absent, Line where
    /// detection reads the input as a log, Sentence where it reads prose and
    /// Role otherwise; Role, the role cut's; Line, Sentence,
    /// Clause, Paragraph or Document, the text's; Record, the records of the
    /// cut detection reads the input through; or Partition, the units
    /// -Partition gives.
    #[param]
    pub layer: Option<TrexLayer>,
    /// A layer whose units each unit holds, named as -Layer names one but
    /// Partition.
    #[param]
    pub below: Option<TrexLayer>,
    /// What two units of one key share: Text when absent.
    #[param]
    pub key: Option<TrexUnitKey>,
    /// With -Key Orbit, the symmetry each token is read under: identity when
    /// absent.
    #[param]
    pub group: Option<String>,
    /// The marks a sentence or a clause ends at: NoLowercase when absent.
    #[param]
    pub sentence_marks: Option<TrexSentenceMarks>,
    /// Whether a line end ends a sentence or a clause: NoLowercase when
    /// absent.
    #[param]
    pub line_ends: Option<TrexLineEnds>,
    /// The marks a clause ends at beside its sentence's end: Every when
    /// absent.
    #[param]
    pub clause_marks: Option<TrexClauseMarks>,
    /// The caller's own units, each unit's start and end in turn, in the
    /// input's offsets.
    #[param]
    pub partition: Option<Vec<i64>>,
    /// The atoms that decide the lex, in place of the session's.
    #[param]
    pub library: Option<PsProxy<TrexLibrary>>,
    shapes: Option<trex::ShapeSet>,
}

impl MeasureTrexUnits {
    fn report(&self, input: Input, shapes: &trex::ShapeSet) -> PsResult<TrexUnitsReport> {
        use trex::supertoken::UnitKey;
        let key = match self.key {
            Some(k) => k,
            None => TrexUnitKey::Text,
        };
        let (unit_key, group) = match (key, &self.group) {
            (TrexUnitKey::Text, None) => (UnitKey::Text, String::new()),
            (TrexUnitKey::Folded, None) => (UnitKey::Folded, String::new()),
            (TrexUnitKey::Orbit, given) => {
                let name = match given {
                    Some(name) => name.trim().to_string(),
                    None => "identity".to_string(),
                };
                (UnitKey::Orbit(crate::recurrence::group_of(&name)?), name)
            }
            (TrexUnitKey::Text | TrexUnitKey::Folded, Some(_)) => {
                return Err(arg_err("TrexUnitsGroup", "-Group names the group -Key Orbit reads each token under; give -Key Orbit"));
            }
        };
        let shown = input.text.shown();
        let bytes = shown.bytes;
        let spans = match self.partition.as_deref() {
            Some(offsets) => {
                if offsets.len() % 2 != 0 {
                    return Err(arg_err("TrexLayer", format!("-Partition takes each unit's start and end in turn, and {} offsets were given", offsets.len())));
                }
                let at = bytes_at(shown, offsets)?;
                Some(at.chunks(2).map(|pair| (pair[0], pair[1])).collect())
            }
            None => None,
        };
        let marks = self.sentence_marks.map(|m| match m {
            TrexSentenceMarks::Marks => "marks",
            TrexSentenceMarks::NoLowercase => "no_lowercase",
            TrexSentenceMarks::NotAbbreviated => "not_abbreviated",
        });
        let lines = self.line_ends.map(|l| match l {
            TrexLineEnds::Never => "never",
            TrexLineEnds::NoLowercase => "no_lowercase",
        });
        let clauses = self.clause_marks.map(|c| match c {
            TrexClauseMarks::Every => "every",
            TrexClauseMarks::Strong => "strong",
        });
        let (layered, under) = trex::supertoken::UnitLayer::named_with_below(
            self.layer.map(TrexLayer::name),
            self.below.map(TrexLayer::name),
            marks,
            lines,
            clauses,
            spans,
            bytes,
        )
        .map_err(|e| arg_err("TrexLayer", e))?;
        let toks = lexed(bytes, shapes, false);
        let units = layered.units(&toks, bytes);
        let lower = under.as_ref().map(|l| l.units(&toks, bytes));
        // The seam field a Trex.Input keeps, where it keeps one; the strengths
        // are otherwise read at the units' starts alone.
        let kept = input.kept().and_then(|kept| kept.whole().read().kept_seam_field().cloned());
        let relations = trex::supertoken::unit_relations(&units, &toks, bytes, kept.as_deref(), unit_key, lower.as_deref())
            .map_err(|refused| crate::common::reading_err("TrexUnitsRoom", trex::spill::ReadError::from(refused)))?;
        let ends: Vec<usize> = units.iter().map(|u| u.end).collect();
        let to = offsets_in(shown, &ends);
        let all: Vec<usize> = (0..units.len()).collect();
        let listed = frames_at(shown, units.as_slice(), &all, |k, offset, text| -> PsResult<TrexUnitRelations> {
            let r = &relations[k];
            Ok(TrexUnitRelations {
                index: k as i64,
                offset,
                length: to[k] - offset,
                text,
                echo: r.echo.nearest.map(|n| n as i64),
                echoes: r.echo.count as i64,
                shape: r.shape.nearest.map(|n| n as i64),
                shapes: r.shape.count as i64,
                seam: r.seam,
                bound: r.bound,
                holds: one(r.holds.map(|c| TrexUnitHolds {
                    units: c.units as i64,
                    crossing: c.crossing as i64,
                    fewest: c.sizes.map(|s| s.fewest as i64),
                    most: c.sizes.map(|s| s.most as i64),
                    mean: c.sizes.map(|s| s.mean),
                }))?,
            })
        })
        .into_iter()
        .collect::<PsResult<Vec<_>>>()?;
        Ok(TrexUnitsReport {
            length: input.length(),
            path: input.path,
            layer: format!("{:?}", TrexLayer::of(&layered)),
            below: match &under {
                Some(l) => format!("{:?}", TrexLayer::of(l)),
                None => String::new(),
            },
            key,
            group,
            echoed: relations.iter().filter(|r| r.echo.nearest.is_some()).count() as i64,
            shaped: relations.iter().filter(|r| r.shape.nearest.is_some()).count() as i64,
            units: listed,
        })
    }
}

impl Cmdlet for MeasureTrexUnits {
    fn begin(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        self.shapes = Some(atoms_for(ps, &self.library)?);
        Ok(())
    }

    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let Some(shapes) = &self.shapes else {
            return Err(arg_err("TrexNoAtoms", "the atoms were not read"));
        };
        each_given(ps, crate::remembered::Handed::of(&self.input_object, &self.piped_line),&self.input, &self.path, &self.literal_path, |input| {
            ps.write(self.report(input, shapes)?)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every byte takes the offset of the character holding it, over
    /// characters of one, two, three and four bytes, the last a surrogate
    /// pair in UTF-16, and the text's end at its length.
    #[test]
    fn a_byte_inside_a_character_takes_the_character_s_offset() {
        let text = "a\u{e9}\u{20ac}\u{1f600}b";
        let all: Vec<usize> = (0..=text.len()).collect();
        assert_eq!(utf16_offsets(text.as_bytes(), &all), [0, 1, 1, 2, 2, 2, 3, 3, 3, 3, 5, 6]);
    }
}
