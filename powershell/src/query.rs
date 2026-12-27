//! Record-level queries: which records of an input hold all, any, none or
//! at least some number of a set of patterns, and none of the patterns they
//! exclude. The query is TREX's own, the one the `trex` command's `scan
//! --all`, `--any`, `--none` and `--at-least` ask.

use pwrs::prelude::*;
use trex::files::ReadAs;

use crate::atoms::TrexLibrary;
use crate::common::{Pager, arg_err, exact_bytes, inside_character, split_character, walk_under};
use crate::matching::{next_file, resolved, walk_of, warn_unread};
use crate::pattern::{atoms_under, pattern_arg, raw_read_of};
use crate::window::{Read, read_array, read_source};

/// What a record is, as -Record, -RecordStart and -RecordSpan say: a line
/// where none of them does. A pattern given as text is read as a raw search
/// where `raw` says how one reads.
pub(crate) fn record_unit(
    ps: &Pipeline<'_>,
    unit: &Option<String>,
    start: &Option<PsObject>,
    span: &Option<PsObject>,
    library: &Option<PsProxy<TrexLibrary>>,
    raw: Option<ReadAs>,
) -> PsResult<trex::records::RecordUnit> {
    use trex::records::RecordUnit as U;
    match (unit, start, span) {
        (None, None, None) => Ok(U::Line),
        (Some(u), None, None) => U::parse(u).map_err(|e| arg_err("TrexRecordUnit", e)),
        (None, Some(p), None) => Ok(U::Start(pattern_arg(ps, p, library, raw)?.inner)),
        (None, None, Some(p)) => Ok(U::Span(pattern_arg(ps, p, library, raw)?.inner)),
        _ => Err(arg_err("TrexRecordUnit", "-Record, -RecordStart and -RecordSpan each say what a record is; give one")),
    }
}

/// One record a query keeps.
#[psclass(name = "Trex.RecordHit")]
#[derive(Clone, Default)]
pub struct TrexRecordHit {
    /// The file the record is in, empty for a string.
    pub path: String,
    /// The line the record starts on, counting from 1.
    pub line_number: i64,
    /// Where the record starts in the input, in UTF-16 code units, or in
    /// bytes where -Bytes read a file or an array and through a Trex.Input
    /// that maps a file.
    pub start: i64,
    /// How many of those units it spans.
    pub length: i64,
    /// The record's text. A byte that is not text reads as U+FFFD.
    pub text: String,
    /// The record's bytes, as a byte[], under -Bytes and through a Trex.Input
    /// that maps a file; `$null` otherwise.
    pub bytes: PsObject,
    /// The patterns present in it, as they were given.
    pub patterns: Vec<String>,
}

/// Finds the records of an input that hold all, any, none or at least some
/// number of the patterns given, and none of the patterns -Not gives.
///
/// A record is a line unless -Record names another unit: `paragraph`, `file`,
/// `period`, `seam`, `bind`, `auto`, `texture`, `shape`, `block` or `unit`,
/// as Get-TrexRecord reads them. -RecordStart makes a record the run from
/// one match of a pattern to the next, and -RecordSpan each match of one.
/// -Any is the rule when none is named. Every pattern is scanned once over
/// the whole input under the atoms in force. -MaxCount caps each input's
/// records, while -First and -Skip write a page across every input and
/// -IncludeTotalCount counts them all.
///
/// -Bytes reads each pattern as a regular expression, as Select-TrexMatch's
/// does, and -InputBytes reads a byte[] as a file holding those bytes is read;
/// each record's Bytes holds the bytes it spans.
///
/// # Examples
/// Find-TrexRecord '"error"', '"disk"' -Path ./app.log -All
/// Find-TrexRecord '"timeout"', '"refused"', '"reset"' -Path ./app.log -AtLeast 2 -Record paragraph
/// Find-TrexRecord '\I' -Path ./access.log -Not '"200"'
/// Find-TrexRecord '"ERROR"' -Path ./app.log -RecordStart '\T' | Select-Object LineNumber, Text
/// Find-TrexRecord -Bytes 'rror' -Path ./app.bin
#[cmdlet(verb = "Find", noun = "TrexRecord", supports_paging, alias = "Find-TxRecord", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/records/#find-trexrecord", default_parameter_set = "Piped", output = ["Trex.RecordHit"])]
#[derive(Default)]
pub struct FindTrexRecord {
    /// The patterns to find in each record: TREX source text or Trex.Pattern
    /// objects.
    #[param(mandatory, position = 0)]
    pub pattern: Vec<PsObject>,
    /// The text to read; each string piped in is read on its own.
    #[param(mandatory, position = 1, set = "Text", attribute(type = "System.Management.Automation.AllowEmptyStringAttribute"))]
    pub input_object: PsString,
    /// A string piped in, read as the text -InputObject takes.
    #[param(mandatory, set = "Piped", value_from_pipeline, dont_show, allow_empty_string)]
    pub piped_line: String,
    /// A Trex.Input from New-TrexInput to read, in place, as the string it
    /// was made from; each input piped in is read on its own.
    #[param(mandatory, position = 1, set = "Input", value_from_pipeline)]
    pub input: Option<PsProxy<crate::input::TrexInput>>,
    /// Files or directories to read; wildcards expand.
    #[param(mandatory, set = "Path", supports_wildcards)]
    pub path: Vec<String>,
    /// Files or directories to read, as written, as Get-ChildItem pipes them.
    #[param(mandatory, set = "LiteralPath", literal_path)]
    pub literal_path: Vec<String>,
    /// A byte[] to read, as a file holding those bytes is read. Name this
    /// parameter: piping an array reads each byte as the text of a number.
    #[param(mandatory, set = "InputBytes", allow_empty_collection)]
    pub input_bytes: Option<Vec<u8>>,
    /// Reads every pattern given as text as a regular expression, which
    /// matches anywhere in the input and reads a file as its own bytes, a
    /// byte order mark among them, binary or not, at byte offsets.
    #[param]
    pub bytes: bool,
    /// With -Bytes, reads a file decoded, as the scan of a TREX pattern reads
    /// one, in place of its own bytes.
    #[param]
    pub decode: bool,
    /// Keeps the records holding every pattern.
    #[param]
    pub all: bool,
    /// Keeps the records holding at least one pattern.
    #[param]
    pub any: bool,
    /// Keeps the records holding none of the patterns.
    #[param]
    pub none: bool,
    /// Keeps the records holding at least this many of the patterns.
    #[param]
    pub at_least: Option<u32>,
    /// Patterns a record must not contain.
    #[param]
    pub not: Vec<PsObject>,
    /// What a record is: `line` when absent.
    #[param]
    pub record: Option<String>,
    /// A pattern whose every match starts a record that runs to the next.
    #[param]
    pub record_start: Option<PsObject>,
    /// A pattern whose every match is a record.
    #[param]
    pub record_span: Option<PsObject>,
    /// Writes at most this many records of each input.
    #[param]
    pub max_count: Option<u32>,
    /// The atoms the patterns are compiled against and scanned under, in
    /// place of the session's.
    #[param]
    pub library: Option<PsProxy<TrexLibrary>>,
    query: Option<trex::records::Query>,
    shapes: Option<trex::ShapeSet>,
    names: Vec<String>,
    pager: Pager,
    /// How a raw search reads a file, `None` for token patterns.
    raw: Option<ReadAs>,
}

impl FindTrexRecord {
    fn quantifier(&self) -> PsResult<trex::records::Quantifier> {
        use trex::records::Quantifier as Q;
        let mut chosen = Vec::new();
        if self.all {
            chosen.push(("-All", Q::All));
        }
        if self.any {
            chosen.push(("-Any", Q::Any));
        }
        if self.none {
            chosen.push(("-None", Q::None));
        }
        if let Some(n) = self.at_least {
            chosen.push(("-AtLeast", Q::AtLeast(n as usize)));
        }
        match chosen.as_slice() {
            [] => Ok(Q::Any),
            [(_, q)] => Ok(*q),
            [(a, _), (b, _), ..] => {
                Err(arg_err("TrexQuantifier", format!("{a} and {b} are two rules; a query takes one")))
            }
        }
    }

    /// The records of `read`, the input named `path`, that the query keeps.
    /// A raw search's record over a string that starts or ends inside a
    /// character is refused, as a scan refuses a match there.
    fn hits(&self, path: &str, read: &Read) -> PsResult<Vec<TrexRecordHit>> {
        let (Some(query), Some(shapes)) = (&self.query, &self.shapes) else {
            return Err(arg_err("TrexNoQuery", "the query was not read"));
        };
        let bytes = read.bytes.as_slice();
        let mut hits = query.hits(bytes, shapes, false).map_err(crate::common::records_err)?;
        if let Some(n) = self.max_count {
            hits.truncate(n as usize);
        }
        let index = trex::files::LineIndex::new(bytes);
        let mut units = read.units();
        let raw = self.raw.is_some();
        // A record carries its bytes under a raw search and where the input
        // answers as bytes, as a mapped file does.
        let with_bytes = raw || read.holds_any_span();
        let mut out = Vec::with_capacity(hits.len());
        for hit in hits {
            if raw
                && !read.holds_any_span()
                && (inside_character(bytes, hit.start) || inside_character(bytes, hit.end))
            {
                return Err(split_character());
            }
            let start = units.at(hit.start);
            let end = units.at(hit.end);
            out.push(TrexRecordHit {
                path: path.to_string(),
                line_number: index.line_of(hit.start) as i64 + 1,
                start: start as i64,
                length: (end - start) as i64,
                text: String::from_utf8_lossy(&bytes[hit.start..hit.end]).into_owned(),
                bytes: exact_bytes(with_bytes, &bytes[hit.start..hit.end])?,
                patterns: hit.present.iter().map(|&i| self.names[i].clone()).collect(),
            });
        }
        Ok(out)
    }

    /// The inputs this call was given, handed to `each` one at a time until
    /// it answers that no later input is wanted: the array -InputBytes names,
    /// the string piped in, or every file -Path or -LiteralPath names, walked
    /// and read as a scan reads one. A file that cannot be read is an error
    /// record, and the rest are still read.
    fn reads_while(&self, ps: &Pipeline<'_>, mut each: impl FnMut(&str, &Read) -> PsResult<bool>) -> PsResult<()> {
        let line = trex::records::RecordUnit::Line;
        if let Some(array) = &self.input_bytes {
            return match read_array(array, None, &line, false, self.raw)? {
                Some(read) => each("", &read).map(|_| ()),
                None => ps.warning(crate::common::BINARY_ARRAY_NOTICE),
            };
        }
        if self.path.is_empty() && self.literal_path.is_empty() {
            let read = match crate::remembered::given_or_read(&self.input, "InputObject", crate::remembered::Handed::of(&self.input_object, &self.piped_line))? {
                crate::remembered::Remembered::Kept(kept) => Read::of_input(kept),
                crate::remembered::Remembered::Plain(own) => Read::whole(own),
            };
            return each("", &read).map(|_| ());
        }
        let (given, literal) = if self.literal_path.is_empty() { (&self.path, false) } else { (&self.literal_path, true) };
        let named = resolved(ps, given, literal)?;
        let mut inputs = walk_of(ps, &named, &walk_under(trex::files::WalkOptions::default(), self.raw, false))?;
        while let Some(source) = next_file(ps, &mut inputs)? {
            if ps.stopping() {
                break;
            }
            if source == trex::files::Source::Stdin {
                continue;
            }
            match read_source(&source, None, &line, source.is_named_part(), true, self.raw) {
                Ok(Some(read)) => {
                    if !each(&source.name(), &read)? {
                        break;
                    }
                }
                Ok(None) => warn_unread(ps, &source, &named, crate::common::binary_file_notice)?,
                Err(e) => ps.write_error(&crate::common::going_on(e))?,
            }
        }
        Ok(())
    }
}

impl Cmdlet for FindTrexRecord {
    fn begin(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let quantifier = self.quantifier()?;
        let asked = raw_read_of(self.bytes, self.decode, &self.library)?;
        let unit = record_unit(ps, &self.record, &self.record_start, &self.record_span, &self.library, asked)?;
        let mut positives = Vec::with_capacity(self.pattern.len());
        let mut reads = Vec::with_capacity(self.pattern.len());
        for given in &self.pattern {
            let c = pattern_arg(ps, given, &self.library, asked)?;
            self.names.push(c.source.clone());
            reads.push(c.raw_read);
            positives.push(c.inner);
        }
        let mut negatives = Vec::with_capacity(self.not.len());
        for given in &self.not {
            negatives.push(pattern_arg(ps, given, &self.library, asked)?.inner);
        }
        self.raw = asked.or_else(|| reads.iter().copied().reduce(|a, b| if a == b { a } else { None }).flatten());
        self.query = Some(trex::records::Query { quantifier, positives, set: None, negatives, unit });
        self.shapes = Some(atoms_under(ps, &self.library, asked)?);
        self.pager = Pager::of(ps)?;
        Ok(())
    }

    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let mut pager = std::mem::take(&mut self.pager);
        let read = if pager.is_full() {
            Ok(())
        } else {
            self.reads_while(ps, |path, read| {
                ps.write(pager.page(self.hits(path, read)?))?;
                Ok(!pager.is_full())
            })
        };
        self.pager = pager;
        read
    }

    fn end(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        self.pager.finish(ps)
    }
}
