//! Scanning text, files and directories for a pattern.
//!
//! Text piped in is scanned one string at a time, which is what composes
//! with the rest of a pipeline. A file or a directory is read and scanned
//! in one call per file, which is what makes a large input cheap: the
//! boundary is crossed once per file rather than once per line. A directory
//! is walked as the `trex` command walks one, with `.gitignore` and
//! `.ignore` rules applied and hidden and binary files skipped.
//!
//! -Bytes reads the patterns as raw searches, each file as its own bytes, and
//! -InputBytes reads an array as a file holding those bytes is read. A raw
//! search's match over a string raises where it starts or ends inside a
//! character, since a string has no offset there.

use pwrs::prelude::*;
use trex::files::ReadAs;
use trex::report::untouched_lines;

use crate::atoms::TrexLibrary;
use crate::common::{
    OffsetUnit, Offsets, arg_err, exact_bytes, inside_character, read_err, refusal_over_text, shape_err, split_character,
    walk_under, whole_characters,
};
use crate::pattern::{Compiled, Engine, TrexMatch, atoms_under, explanation_of, pattern_arg, raw_read_of};
use crate::query::record_unit;
use crate::structure::{RegionKind, region_kind};

/// The paths `paths` name, a wildcard expanded by the provider first unless
/// `literal`: each a file or a directory as given, before any walk.
pub(crate) fn resolved(ps: &Pipeline<'_>, paths: &[String], literal: bool) -> PsResult<Vec<String>> {
    let mut out = Vec::new();
    for given in paths {
        match ps.resolve_path(given, literal) {
            Ok(paths) => out.extend(paths),
            // A path with no item behind it may name a member of a
            // container, `app.exe/.text`, which the walk resolves; it is
            // passed on as written, and the walk names what is missing.
            Err(not_an_item) => match ps.resolve_path(given, true) {
                Ok(paths) => out.extend(paths),
                Err(_no_literal_path_either) => return Err(not_an_item),
            },
        }
    }
    Ok(out)
}

/// A walk that hands over the files `paths` names, one at a time. A file is
/// handed over as itself, and a directory is walked under `opts`. Unless
/// `literal` is set, the provider expands each wildcard first. A container's
/// members are dropped before the next container is opened. The errors met
/// while finding the files are written now; a container's own errors are
/// written by [`next_file`] when the walk opens it.
pub(crate) fn files_of(
    ps: &Pipeline<'_>,
    paths: &[String],
    literal: bool,
    opts: &trex::files::WalkOptions,
) -> PsResult<trex::files::Walk> {
    walk_of(ps, &resolved(ps, paths, literal)?, opts)
}

/// A walk that hands over the files of `paths`, already resolved by the
/// provider, under `opts`, writing to `out` the errors met while finding
/// them: the part of [`files_of`] a job's thread can run.
pub(crate) fn walk_of(out: &impl Streams, paths: &[String], opts: &trex::files::WalkOptions) -> PsResult<trex::files::Walk> {
    let mut walk = trex::files::Walk::new(paths, opts);
    for e in walk.errors_found() {
        out.write_error(&PsError::new(ErrorCategory::ReadError, "TrexWalk", e).with_exception("System.IO.IOException"))?;
    }
    Ok(walk)
}

/// Writes `notice` as a warning for `source`, a binary file that was not
/// read, where one of `paths`, already resolved by the provider, names it. A
/// file that the walk of a directory found and a member of an archive get no
/// warning.
pub(crate) fn warn_unread(
    out: &impl Streams,
    source: &trex::files::Source,
    paths: &[String],
    notice: fn(&str) -> String,
) -> PsResult<()> {
    match source.whole_file() {
        Some(file) if paths.iter().any(|path| std::path::Path::new(path) == file) => out.warning(&notice(&source.name())),
        _ => Ok(()),
    }
}

/// The next file `walk` hands over. Each error a container gives when the
/// walk opens it is written to `out` on the way.
pub(crate) fn next_file(out: &impl Streams, walk: &mut trex::files::Walk) -> PsResult<Option<trex::files::Source>> {
    for found in walk.by_ref() {
        match found {
            Ok(source) => return Ok(Some(source)),
            Err(e) => out.write_error(&PsError::new(ErrorCategory::ReadError, "TrexWalk", e).with_exception("System.IO.IOException"))?,
        }
    }
    Ok(None)
}

/// A file's text, decoded from whatever UTF encoding its byte-order mark
/// declares, or `None` for a binary file.
pub(crate) fn read_text(src: &trex::files::Source) -> Result<Option<String>, PsError> {
    let bytes = trex::files::read_source(src).map_err(|e| read_err(&src.name(), e))?;
    if trex::files::is_binary(&bytes) {
        return Ok(None);
    }
    Ok(Some(String::from_utf8_lossy(&trex::encoding::text_of(&bytes)).into_owned()))
}

/// A file's bytes and its text as a scan reads it.
pub(crate) type ReadWhole = (Vec<u8>, Vec<u8>);

/// A file's bytes and its text, decoded with every byte that is no part of a
/// character kept, or under a raw search as `raw` reads it, binary or not:
/// the bytes are what edits of the text are written back into. A member of an
/// archive gives the bytes it carries.
pub(crate) fn read_whole(
    src: &trex::files::Source,
    binary: bool,
    raw: Option<ReadAs>,
) -> Result<Option<ReadWhole>, PsError> {
    let bytes = trex::files::read_source(src).map_err(|e| read_err(&src.name(), e))?;
    if !binary && raw.is_none() && trex::files::is_binary(&bytes) {
        return Ok(None);
    }
    let text = raw.unwrap_or(ReadAs::Decoded).text(&bytes).into_owned();
    Ok(Some((bytes, text)))
}

/// What a scan runs: one pattern, or a set of them whose every match is
/// tagged with the member that made it.
pub(crate) enum Scanning {
    One(Box<Compiled>),
    Set(Box<trex::PatternSet>),
}

impl Scanning {
    /// The patterns a cmdlet was given, and how they read a file: one, several
    /// given one by one and named by their text, or the members of a pattern
    /// file under their names. `raw` is what -Bytes and -Decode ask for;
    /// without it, a compiled raw search reads as it was compiled, and
    /// patterns that differ read a file as token patterns do.
    pub(crate) fn of(
        ps: &Pipeline<'_>,
        patterns: &[PsObject],
        pattern_file: &Option<String>,
        library: &Option<PsProxy<TrexLibrary>>,
        raw: Option<ReadAs>,
    ) -> PsResult<(Self, Option<ReadAs>)> {
        match (pattern_file, patterns) {
            (Some(_), [_, ..]) => {
                Err(arg_err("TrexPatternFile", "-Pattern and -PatternFile each give the patterns; give one"))
            }
            (Some(file), []) => {
                let mut resolved = ps.resolve_path(file, false)?;
                let Some(path) = resolved.pop() else {
                    return Err(arg_err("TrexPatternFile", format!("{file} names no file")));
                };
                let mut shapes = atoms_under(ps, library, raw)?;
                let set = trex::PatternSet::from_file(std::path::Path::new(&path), &mut shapes)
                    .map_err(|e| shape_err(&e))?;
                if let Some(why) = set.patterns().iter().find_map(refusal_over_text) {
                    return Err(why);
                }
                Ok((Scanning::Set(Box::new(set)), raw))
            }
            (None, []) => Err(arg_err("TrexNoPattern", "a pattern is required: give -Pattern or -PatternFile")),
            (None, [one]) => {
                let c = pattern_arg(ps, one, library, raw)?;
                let reads = c.raw_read;
                Ok((Scanning::One(Box::new(c)), reads))
            }
            (None, many) => {
                let mut pats = Vec::with_capacity(many.len());
                let mut names = Vec::with_capacity(many.len());
                let mut reads = Vec::with_capacity(many.len());
                for given in many {
                    let c = pattern_arg(ps, given, library, raw)?;
                    names.push(c.source.clone());
                    reads.push(c.raw_read);
                    pats.push(c.inner);
                }
                let shared = reads.iter().copied().reduce(|a, b| if a == b { a } else { None }).flatten();
                let set = trex::PatternSet::named(pats, names).under(atoms_under(ps, library, raw)?);
                Ok((Scanning::Set(Box::new(set)), shared))
            }
        }
    }

    /// Why a followed file gives none of the matches, where a pattern needs the
    /// whole input.
    pub(crate) fn waits_for_the_end(&self) -> Option<String> {
        match self {
            Scanning::One(c) => trex::streaming::waits_for_the_end([&c.inner]),
            Scanning::Set(set) => trex::streaming::waits_for_the_end(set.patterns()),
        }
    }

    /// The longest end of each of `found`, this scan's matches over `bytes`,
    /// in their order.
    pub(crate) fn longest_ends(&self, bytes: &[u8], found: &[(Option<usize>, trex::Match)]) -> Vec<usize> {
        let matches: Vec<trex::Match> = found.iter().map(|(_, m)| m.clone()).collect();
        match self {
            Scanning::One(c) => trex::longest_ends_with_shapes(&c.inner, bytes, &c.shapes, &matches),
            Scanning::Set(set) => {
                let members: Vec<usize> = found.iter().map(|(member, _)| member.unwrap_or(0)).collect();
                set.longest_ends(bytes, &members, &matches)
            }
        }
    }

    /// Refuse a match of `found` over `read`, a string's text, that starts or
    /// ends inside a character, or binds a register that does, or whose longest
    /// end does.
    pub(crate) fn refuse_split(
        &self,
        read: &crate::window::Read,
        found: &[(Option<usize>, trex::Match)],
        ends: Option<&[usize]>,
    ) -> PsResult<()> {
        if read.holds_any_span() {
            return Ok(());
        }
        for (k, (member, m)) in found.iter().enumerate() {
            if !self.pattern(*member).can_split_a_character() {
                continue;
            }
            whole_characters(&read.bytes, m)?;
            if ends.is_some_and(|ends| inside_character(&read.bytes, ends[k])) {
                return Err(split_character());
            }
        }
        Ok(())
    }

    /// Every match, each with the member that made it where a set ran, in
    /// position order.
    pub(crate) fn found(&self, bytes: &[u8]) -> Vec<(Option<usize>, trex::Match)> {
        match self {
            Scanning::One(c) => c.found(bytes).into_iter().map(|m| (None, m)).collect(),
            Scanning::Set(set) => set.scan_matches(bytes, true).into_iter().map(|(i, m)| (Some(i), m)).collect(),
        }
    }

    /// Every match, the one pattern's scan run as `engine` says, beside a
    /// note of how it ran where there is one; a set scans over one lex, which
    /// takes no engine choice.
    pub(crate) fn found_by(&self, bytes: &[u8], engine: Engine) -> (Vec<(Option<usize>, trex::Match)>, Option<String>) {
        match self {
            Scanning::One(c) => {
                let (found, note) = c.found_by(bytes, engine);
                (found.into_iter().map(|m| (None, m)).collect(), note)
            }
            Scanning::Set(_) => (self.found(bytes), None),
        }
    }

    /// [`Self::found_by`], and the input's log entries where `wanted` reads
    /// them: the one pattern's read over the lex its scan read, a set's over
    /// a lex of their own, as the `trex` command reads each.
    fn found_by_entries(&self, bytes: &[u8], engine: Engine, wanted: EntriesWanted) -> Scanned {
        match self {
            Scanning::One(c) if wanted != EntriesWanted::No => {
                let (found, note, entries) = c.found_by_entries(bytes, engine, wanted == EntriesWanted::Always);
                Scanned { found: found.into_iter().map(|m| (None, m)).collect(), note, entries }
            }
            _ => {
                let (found, note) = self.found_by(bytes, engine);
                let entries = if wanted.reads(!found.is_empty()) { trex::measured::log_entries(bytes) } else { Ok(None) };
                Scanned { found, note, entries }
            }
        }
    }

    /// [`Self::found`] over everything in `read`: where it is the whole of a
    /// `Trex.Input`, one pattern's scan reads what the input keeps, such as
    /// its lex, and keeps what it makes. A set scans the input's bytes.
    pub(crate) fn found_of(&self, read: &crate::window::Read) -> Vec<(Option<usize>, trex::Match)> {
        match self {
            Scanning::One(c) if read.kept().is_some() && read.bytes.len() <= u32::MAX as usize => {
                c.resolved(&read.bytes, &c.spans_of(read)).into_iter().map(|m| (None, m)).collect()
            }
            Scanning::One(_) | Scanning::Set(_) => self.found(&read.bytes),
        }
    }

    /// [`Self::found_by_entries`] over everything in `read`: where one
    /// pattern is scanned by the routed engine and no log entries are read,
    /// the whole of a `Trex.Input` is scanned through what it keeps.
    fn found_of_entries(&self, read: &crate::window::Read, engine: Engine, wanted: EntriesWanted) -> Scanned {
        if engine.is_plain() && wanted == EntriesWanted::No && read.kept().is_some() {
            return Scanned { found: self.found_of(read), note: None, entries: Ok(None) };
        }
        self.found_by_entries(&read.bytes, engine, wanted)
    }

    /// Each member's first match, in position order: the one pattern's
    /// first, or the first of each member of a set.
    pub(crate) fn first_found(&self, bytes: &[u8]) -> Vec<(Option<usize>, trex::Match)> {
        match self {
            Scanning::One(c) => c.found(bytes).into_iter().take(1).map(|m| (None, m)).collect(),
            Scanning::Set(set) => set.first_matches(bytes, true).into_iter().map(|(i, m)| (Some(i), m)).collect(),
        }
    }

    /// Whether anything matches.
    pub(crate) fn is_match(&self, bytes: &[u8]) -> bool {
        match self {
            Scanning::One(c) => c.is_match(bytes),
            Scanning::Set(set) => !set.first_matches(bytes, false).is_empty(),
        }
    }

    /// The pattern `member` is: the one pattern, or the set's member.
    pub(crate) fn pattern(&self, member: Option<usize>) -> &trex::ast::Pattern {
        match (self, member) {
            (Scanning::Set(set), Some(i)) => &set.patterns()[i],
            (Scanning::One(c), _) => &c.inner,
            (Scanning::Set(set), None) => &set.patterns()[0],
        }
    }

    /// The atoms the patterns are lexed under.
    pub(crate) fn shapes(&self) -> &trex::ShapeSet {
        match self {
            Scanning::One(c) => &c.shapes,
            Scanning::Set(set) => set.shapes(),
        }
    }

    /// The name a match's member goes by, empty for the one pattern.
    pub(crate) fn name(&self, member: Option<usize>) -> String {
        match (self, member) {
            (Scanning::Set(set), Some(i)) => set.name(i),
            _ => String::new(),
        }
    }

    /// The registers a report template may write and the kind each binds, in the
    /// order the patterns write them, each once. Across a set, a register two
    /// members bind on different kinds has no one kind: its values would be
    /// read as one kind for matches of the other.
    pub(crate) fn capture_kinds(&self) -> Vec<(String, Option<trex::token::TokenKind>)> {
        match self {
            Scanning::One(c) => c.inner.capture_kinds(),
            Scanning::Set(set) => set.capture_kinds(),
        }
    }
}

/// A line's bytes without the carriage return a CRLF file ends it with.
fn line_bytes(bytes: &[u8], (s, e): (usize, usize)) -> &[u8] {
    bytes[s..e].strip_suffix(b"\r").unwrap_or(&bytes[s..e])
}

/// A line's text, as [`line_bytes`] gives it.
fn line_text(bytes: &[u8], span: (usize, usize)) -> String {
    String::from_utf8_lossy(line_bytes(bytes, span)).into_owned()
}

/// The matches of `found` that cover their line, from its first character
/// that is not whitespace to its last, what -WholeLine keeps.
fn whole_lines(
    bytes: &[u8],
    index: &trex::files::LineIndex,
    mut found: Vec<(Option<usize>, trex::Match)>,
) -> Vec<(Option<usize>, trex::Match)> {
    found.retain(|(_, m)| trex::report::covers_its_line(bytes, index, m));
    found
}

/// A whole line as a Trex.Match, for -NotMatch: its text, under a `raw`
/// search its bytes, its position, its number the one `index` gives, and no
/// registers.
fn line_match(
    bytes: &[u8],
    units: &mut Offsets<'_>,
    index: &trex::files::LineIndex,
    line: usize,
    raw: bool,
) -> PsResult<TrexMatch> {
    let (s, e) = index.line_span(line);
    let kept = line_bytes(bytes, (s, e));
    let start = units.at(s);
    let end = units.at(s + kept.len());
    Ok(TrexMatch {
        line_number: index.number(line) as i64,
        column: 1,
        start: start as i64,
        length: (end - start) as i64,
        text: String::from_utf8_lossy(kept).into_owned(),
        bytes: exact_bytes(raw, kept)?,
        captures: crate::pattern::captures_table()?.into_ps()?,
        ..TrexMatch::default()
    })
}

/// A walked file's texture, where its text reads mostly as one, or the error
/// that kept the file from being read.
fn texture_of(src: &trex::files::Source) -> std::io::Result<Option<RegionKind>> {
    let bytes = trex::files::read_source(src)?;
    Ok(trex::shape::dominant_kind(&trex::encoding::decode(bytes)).map(|kind| region_kind(kind).0))
}

/// The engine a scan runs on.
#[psenum(name = "Trex.Backend")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Backend {
    /// Chosen per input: the CPU engine, or for a pattern that reads only
    /// token kinds where a device is present, the input split between the
    /// cores and the device, by what has been measured on this host at the
    /// input's size.
    #[default]
    Auto,
    /// The CPU engine, never probing the device.
    Cpu,
    /// The device, falling back to the CPU where the pattern is outside what
    /// it runs, no device is present, or the build carries none.
    Gpu,
}

impl Backend {
    pub(crate) fn trex(self) -> trex::Backend {
        match self {
            Backend::Auto => trex::Backend::Auto,
            Backend::Cpu => trex::Backend::Cpu,
            Backend::Gpu => trex::Backend::Gpu,
        }
    }
}

/// The color depth at which -Color and -Passthru paint, as the `trex`
/// command's `--color` names it.
#[psenum(name = "Trex.ColorDepth")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ColorDepth {
    /// No color: the report's text alone, as `--color never` prints it.
    None,
    /// The sixteen base colors, as `--color 16` or `--color ansi` paints.
    Ansi16,
    /// The 256-color table, as `--color 256` or `--color ansi256` paints.
    Ansi256,
    /// Any 24-bit value, as `--color truecolor` paints.
    #[default]
    TrueColor,
}

impl ColorDepth {
    fn trex(self) -> trex::paint::Depth {
        match self {
            ColorDepth::None => trex::paint::Depth::Off,
            ColorDepth::Ansi16 => trex::paint::Depth::Ansi16,
            ColorDepth::Ansi256 => trex::paint::Depth::Ansi256,
            ColorDepth::TrueColor => trex::paint::Depth::TrueColor,
        }
    }
}

/// How -Json spells a typed register's value, as the `trex` command's
/// `--values` names it.
#[psenum(name = "Trex.ValueSpelling")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ValueSpelling {
    /// A JSON number only where a double holds the value exactly; a string
    /// or a small object everywhere else.
    #[default]
    Exact,
    /// A JSON number throughout, rounding where a double must.
    Natural,
    /// `{"kind": ..., "exact": ...}` for every value.
    Tagged,
}

impl ValueSpelling {
    fn trex(self) -> trex::typed::ValueSpelling {
        match self {
            ValueSpelling::Exact => trex::typed::ValueSpelling::Exact,
            ValueSpelling::Natural => trex::typed::ValueSpelling::Natural,
            ValueSpelling::Tagged => trex::typed::ValueSpelling::Tagged,
        }
    }
}

/// The unit in which -Json writes a duration's value, as the `trex` command's
/// `--duration-unit` names it.
#[psenum(name = "Trex.DurationUnit")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DurationUnit {
    /// Nanoseconds, the unit in which a duration is kept and compared.
    #[default]
    Nanoseconds,
    /// Milliseconds, by an exact decimal shift.
    Milliseconds,
    /// Seconds, by an exact decimal shift: `1500ms` is `1.5`.
    Seconds,
}

impl DurationUnit {
    fn trex(self) -> trex::typed::DurationUnit {
        match self {
            DurationUnit::Nanoseconds => trex::typed::DurationUnit::Nanoseconds,
            DurationUnit::Milliseconds => trex::typed::DurationUnit::Milliseconds,
            DurationUnit::Seconds => trex::typed::DurationUnit::Seconds,
        }
    }
}

/// The key by which -Sort orders the files read.
#[psenum(name = "Trex.SortKey")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SortKey {
    /// The path, as text.
    #[default]
    Path,
    /// The time the file was last written.
    Modified,
    /// The time the file was last read.
    Accessed,
    /// The time the file was created.
    Created,
}

impl SortKey {
    pub(crate) fn key(self) -> trex::files::SortKey {
        match self {
            SortKey::Path => trex::files::SortKey::Path,
            SortKey::Modified => trex::files::SortKey::Modified,
            SortKey::Accessed => trex::files::SortKey::Accessed,
            SortKey::Created => trex::files::SortKey::Created,
        }
    }
}

/// How many records of an input contain a match, or how many matches it has.
#[psclass(name = "Trex.MatchCount")]
#[derive(Clone, Default)]
pub struct TrexMatchCount {
    /// The file counted, empty for text.
    pub path: String,
    /// The records with a match, or under -NotMatch with none; under
    /// -CountMatches, the matches.
    pub count: i64,
}

/// What a scan read and found, which -Stats writes after the report.
#[psclass(name = "Trex.ScanStats")]
#[derive(Clone, Default)]
pub struct TrexScanStats {
    /// The matches the report read.
    pub matches: i64,
    /// The lines those matches touch.
    pub matched_lines: i64,
    /// The inputs with a match.
    pub files_with_matches: i64,
    /// The inputs scanned; each string piped in is one.
    pub files_searched: i64,
    /// The bytes scanned, counted as UTF-8.
    pub bytes_searched: i64,
    /// The time the scans took.
    pub searching: PsTimeSpan,
    /// The time from the cmdlet's start to its end.
    pub elapsed: PsTimeSpan,
    /// The tokens the scans' lexes produced.
    pub tokens_lexed: i64,
    /// The time those lexes took, summed over the cores that ran them, which
    /// comes out of Searching rather than adding to it.
    pub lexing: PsTimeSpan,
    /// Searching less Lexing: the time left for matching.
    pub matching: PsTimeSpan,
    /// The bytes handed to the device.
    pub device_bytes: i64,
    /// How many inputs each rung of the scan ladder answered, in the order
    /// first seen.
    pub routes: Vec<TrexScanRoute>,
}

/// How many inputs one rung of the scan ladder answered, which -Stats reads
/// from the trace TREX keeps while the cmdlet runs.
#[psclass(name = "Trex.ScanRoute", show = "{Rung}: {Inputs}")]
#[derive(Clone, Default)]
pub struct TrexScanRoute {
    /// The rung, as the `trex` command's `--stats` names it.
    pub rung: String,
    /// How many inputs it answered.
    pub inputs: i64,
}

/// A duration as a `TimeSpan`, which counts hundreds of nanoseconds.
fn span(d: std::time::Duration) -> PsTimeSpan {
    PsTimeSpan::from_ticks((d.as_nanos() / 100).min(i64::MAX as u128) as i64)
}

/// What Select-TrexMatch writes for the matches of an input.
#[derive(Default)]
enum Written {
    /// A Trex.Match each.
    #[default]
    Matches,
    /// The matched text of each.
    Raw,
    /// A report template rendered at each.
    Format(trex::Template),
    /// Whether any input matched, once, after the last.
    Quiet,
    /// How many records contain one, per file or over all the text.
    Count,
    /// How many there are, per file or over all the text.
    CountMatches,
    /// The path of each file with one.
    FilesWithMatches,
    /// The path of each file with none.
    FilesWithoutMatch,
    /// The matches as the `trex` command's `--json` writes them.
    Json,
    /// The report as the `trex` command prints it, painted as -Color asks.
    Text,
    /// Every line, as the `trex` command's `--passthru` prints it.
    Passthru,
}

impl Written {
    /// Whether an input's answer is only whether it matched, which a scan
    /// stopping at its first match can give.
    fn only_whether(&self) -> bool {
        matches!(self, Written::Quiet | Written::FilesWithMatches | Written::FilesWithoutMatch)
    }

    /// Whether this sums each input up, as a count or as whether it matched,
    /// rather than writing its matches.
    fn summarizes(&self) -> bool {
        matches!(
            self,
            Written::Quiet
                | Written::Count
                | Written::CountMatches
                | Written::FilesWithMatches
                | Written::FilesWithoutMatch
        )
    }
}

/// What one input came to, which the answers written after the last input
/// add up.
#[derive(Default)]
struct Seen {
    /// Whether it has a match, or under -NotMatch a record no match touches.
    hit: bool,
    /// What -Count or -CountMatches counts in it.
    count: usize,
    /// The matches the report read.
    matches: usize,
    /// The lines those matches touch, counted only for -Stats.
    matched_lines: usize,
    /// Its size, as UTF-8.
    bytes: usize,
    /// The time its scan took.
    searching: std::time::Duration,
    /// Its matches as the JSON objects of a -Json report that names its
    /// inputs, which is written whole after the last.
    json: Vec<String>,
}

/// What every input so far came to.
#[derive(Default)]
struct Totals {
    hit: bool,
    count: usize,
    matches: u64,
    matched_lines: u64,
    files_with_matches: u64,
    files_searched: u64,
    bytes_searched: u64,
    searching: std::time::Duration,
}

impl Totals {
    fn add(&mut self, seen: &Seen) {
        self.hit |= seen.hit;
        self.count += seen.count;
        self.matches += seen.matches as u64;
        self.matched_lines += seen.matched_lines as u64;
        self.files_with_matches += u64::from(seen.matches > 0);
        self.files_searched += 1;
        self.bytes_searched += seen.bytes as u64;
        self.searching += seen.searching;
    }
}

/// The one input strings piped into Select-TrexMatch make, each string a
/// line of it.
enum Joined {
    /// Scanned as the strings arrive, each match written once nothing that
    /// arrives later can change it.
    Streamed(Box<crate::follow::FollowedScan>),
    /// Gathered whole, for a report read over the whole input once it ends.
    Gathered(String),
}

/// What -Context adds around a match: a count of lines on each side, or on
/// a side that names a unit, the rest of the record of that unit holding
/// the match.
#[derive(Default)]
struct Around {
    before: usize,
    after: usize,
    /// The unit the context names, with whether the side before the match
    /// and the side after it name it.
    unit: Option<(trex::records::RecordUnit, bool, bool)>,
}

impl Around {
    /// Whether -Context asked for anything.
    fn any(&self) -> bool {
        self.context(None).any()
    }

    /// What -Context asks for, as TREX's reports read it, `entries` playing
    /// the part of lines where the entry default gives an input its log's
    /// records.
    fn context<'s>(&'s self, entries: Option<&'s [(usize, usize)]>) -> trex::report::Context<'s> {
        trex::report::Context {
            before: self.before,
            after: self.after,
            record: self.unit.as_ref().map(|(unit, before, after)| (unit, *before, *after)),
            entries,
        }
    }
}

/// Which inputs a scan reads the log entries of, as the `trex` command reads
/// them: none, those with a match, or every one, for a report that writes
/// the records no match touches.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum EntriesWanted {
    #[default]
    No,
    WhereMatched,
    Always,
}

impl EntriesWanted {
    /// Whether an input that `matched` or not has its entries read.
    fn reads(self, matched: bool) -> bool {
        self == EntriesWanted::Always || (self == EntriesWanted::WhereMatched && matched)
    }
}

/// What a scan of one input found: its matches in position order, each with
/// the member that made it where a set ran; a note of how the scan ran where
/// there is one; and what it read of the input's log entries, the entries,
/// `None` where it read none or the input reads as no log of several-line
/// entries, or the reading's error.
struct Scanned {
    found: Vec<(Option<usize>, trex::Match)>,
    note: Option<String>,
    entries: Result<Option<trex::measured::LogEntries>, String>,
}

/// The zero-based lines of the records of `records` that no match of `found`
/// touches, every line of each, the first `cap` records of them where `cap`
/// is given: what -NotMatch selects where the records play the part of
/// lines, as TREX's lines report selects them.
///
/// # Errors
///
/// What TREX's grep reports: see [`trex::report::grep_lines`].
fn untouched_records(
    input: &[u8],
    found: &[(Option<usize>, trex::Match)],
    index: &trex::files::LineIndex,
    records: &[(usize, usize)],
    cap: Option<usize>,
) -> PsResult<Vec<usize>> {
    let matches: Vec<trex::Match> = found.iter().map(|(_, m)| m.clone()).collect();
    let alone = trex::report::Context { before: 0, after: 0, record: None, entries: Some(records) };
    let lines =
        trex::report::grep_lines(input, &matches, index, &alone, true, cap).map_err(crate::common::records_err)?;
    Ok(lines.into_iter().map(|g| g.line).collect())
}

/// The lines -Context asks for around a match on zero-based line `line`
/// spanning `span`, as `around` places them.
fn context_lines(
    bytes: &[u8],
    index: &trex::files::LineIndex,
    around: &trex::report::LinesAround<'_>,
    line: usize,
    span: (usize, usize),
) -> (Vec<String>, Vec<String>) {
    let (from, to) = around.of_match(index, line, span);
    let pre = (from..line).map(|l| line_text(bytes, index.line_span(l))).collect();
    let post = (line + 1..to).map(|l| line_text(bytes, index.line_span(l))).collect();
    (pre, post)
}

/// How many records of `unit` a match touches, or under `invert` how many
/// no match touches, counting to `cap` at most. Where the entry default gives the
/// input its log's records, `entries`, they are the records counted.
///
/// The records and the matches both ascend, so one walk settles every
/// record. A match wider than a record is left in place rather than passed,
/// because it covers the records after it too.
///
/// # Errors
///
/// What the unit's records report: see [`trex::records::RecordUnit::records`].
fn records_touched(
    unit: &trex::records::RecordUnit,
    input: &[u8],
    found: &[(Option<usize>, trex::Match)],
    invert: bool,
    cap: usize,
    entries: Option<&[(usize, usize)]>,
) -> PsResult<usize> {
    let records = match entries {
        Some(records) => records.to_vec(),
        None => unit.records(input).map_err(crate::common::records_err)?,
    };
    let mut held = 0usize;
    let mut at = 0usize;
    for (start, end) in records {
        if held >= cap {
            break;
        }
        while at < found.len() && found[at].1.end <= start {
            at += 1;
        }
        let touched = at < found.len() && found[at].1.start < end;
        if touched != invert {
            held += 1;
        }
    }
    Ok(held)
}

/// Finds every match of a TREX pattern in text, files or directories and
/// writes each as a Trex.Match.
///
/// A pattern is TREX source text or a Trex.Pattern from New-TrexPattern; a
/// source text is compiled against the session's atoms, or -Library's.
/// Strings piped in are the lines of one input, as Get-Content writes a
/// file's, each ending a line unless it ends with a newline of its own: a
/// match may run from one string into the next, LineNumber counts across
/// them, and -Context reads the strings around a match. Where the
/// report writes the matches alone, each is written once the text holding it
/// has arrived; a report read over the whole input, such as -Context,
/// -NotMatch or -Count, is written after the last string. -PerString scans
/// each string as an input of its own. -Path reads each file whole and scans
/// it in one call, so a large input crosses into TREX once per file; a
/// directory is walked with .gitignore and .ignore rules, skipping hidden and
/// binary files, as the `trex` command walks one. A file named outright that
/// holds a NUL byte is left unread and named in a warning, unless -Binary
/// asks for it.
///
/// -Context adds the lines around each match, or the rest of the paragraph,
/// block or other record a unit names; -NotMatch writes the lines no match
/// touches instead, and -WholeLine keeps a match only where it covers its
/// line. -FileType and -Texture keep the walked files of a type or a
/// texture, and -Sort orders the files read.
///
/// Over a log whose entries run several lines, such as a stack trace under
/// a stamped line, each entry plays the part of a line in -Context,
/// -NotMatch, -Passthru and -Count, as it does for the `trex` command: a
/// match brings in its whole entry, -Context counts entries, -NotMatch
/// writes every line of each entry no match touches, and -Count counts
/// entries. Where -Record, -RecordStart or -RecordSpan names a unit other
/// than the entry, the entries play no part.
///
/// In place of the matches, -Raw writes their text and -Format a report
/// template rendered at each, which reads `${path}`, `${line}` and `${col}`
/// beside the saved names, and `${@axis}` for what -Explain reads. -Count
/// writes how many lines of each file contain a match and -CountMatches how
/// many matches the file has, each as a Trex.MatchCount for a file with any,
/// and over text as one count of every string, after the last.
/// -FilesWithMatches and -FilesWithoutMatch write the path of each file with
/// a match, or with none, and -Quiet one boolean. -Stats adds a Trex.ScanStats after the
/// report.
///
/// -Json, -Color and -Passthru write what the `trex` command prints for the
/// same scan, a string a line: -Json its `--json` report, -Color its text
/// report painted as `--color` paints it, and -Passthru every line with the
/// matches painted, as `--passthru` prints it to a console. A report names
/// its inputs as the command's does, over a directory, several paths or
/// paths piped in.
///
/// Several patterns scan as one set, each match naming the one that made it
/// in its Pattern property: patterns given one by one are named by their
/// text, and the members of a -PatternFile by the names the file gives,
/// `let name = pattern`, or by their line numbers. -SingleMatch keeps each
/// member's first match. -RequireMatch writes an error when no input had a
/// match, for a script that stops on one.
///
/// One pattern's scan runs where -Backend says, the CPU engine or the
/// device, or with -DualGrain as the byte and token grains in a pipeline,
/// or with -ChunkSize over each input fed in chunks; every choice finds the
/// same matches, and how the scan ran is written as verbose output.
///
/// A pattern given as text is read by its form, as `trex PATTERN` reads it: as
/// a TREX pattern or as a regular expression. The properties Reading and Reason
/// of what New-TrexPattern returns for the same text tell which, and why.
///
/// -Bytes reads each pattern as a regular expression, which matches anywhere
/// in the input and has no token kinds. A file is read as its own bytes, a byte
/// order mark among them, binary or not, and a walk opens file archives
/// alone; -Decode reads it decoded, as the scan of a TREX pattern does. Over a
/// file or -InputBytes, Start and Length count bytes, and each match's Bytes
/// holds the bytes it matched. Text, and anything written as a string, reads a
/// byte that is not text as U+FFFD. Over a string, offsets stay in UTF-16 code
/// units and a match starting or ending inside a character raises, naming -Path
/// and -InputBytes. -InputBytes reads a byte[] as a file holding those bytes is
/// read: a TREX pattern decodes it. Piping an array reads each byte as the
/// text of a number, since -InputObject is a string, so name the parameter.
/// -LongestEnd fills each match's LongestEnd with where its longest reading
/// ends, which -Format reads as `${longest_end}` and `${0:longest}`.
///
/// -AsJob takes every input first and then scans them all in one job that
/// Get-Job, Wait-Job, Receive-Job and Stop-Job work on, and the command
/// returns the job when its input ends. -Follow and -Index are refused with
/// it: a followed file never ends, and -Index asks before it writes, which a
/// job cannot.
///
/// # Examples
/// Select-TrexMatch '\E:e' -InputObject 'ping bob@x.com'
/// 'ping bob@x.com', 'none here' | Select-TrexMatch '\E:e'
/// Select-TrexMatch '\N{>=1000}' -Path ./logs -Context 2
/// Select-TrexMatch '"panic"' -Path ./logs -Context record -RecordStart '\T'
/// Select-TrexMatch '\I:ip' -Path ./logs -Format '${path}:${line}: ${ip:octet1-2}'
/// Select-TrexMatch '<\W:t>.*</=t>' -Path page.html | ForEach-Object { $_.Captures.t }
/// Select-TrexMatch '"#"' -Path ./app.conf -NotMatch
/// Select-TrexMatch '\E', '\I' -Path ./logs | Group-Object Pattern
/// Select-TrexMatch -PatternFile ./secrets.trex -Path ./src
/// Select-TrexMatch '"ERROR"' -Path ./logs -Count | Sort-Object Count -Descending
/// Select-TrexMatch '\E' -Path ./src -FilesWithMatches -Sort Modified -Descending
/// Get-Content ./app.log | Select-TrexMatch '\T{age<1h}' -CountMatches
/// Select-TrexMatch '\I:ip' -Path ./logs -Json | Set-Content ./matches.json
/// Select-TrexMatch '"ERROR"' -Path ./logs -Color -Context 2
/// Select-TrexMatch '\N{>=500}' -Path ./app.log -Passthru -Color
/// Select-TrexMatch -Bytes '\xFF\xD8\xFF' -Path ./photos -FilesWithMatches
/// Select-TrexMatch -Bytes 'rror' -InputBytes ([IO.File]::ReadAllBytes('./app.bin'))
/// Select-TrexMatch -Bytes 'val|value' -InputObject 'value' -LongestEnd
/// Select-TrexMatch '"error"' -Path ./logs -AsJob | Wait-Job | Receive-Job
#[cmdlet(verb = "Select", noun = "TrexMatch", alias = "Select-TxMatch", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/matching/#select-trexmatch", default_parameter_set = "Piped", supports_should_process, as_job, output =["Trex.Match", "System.String", "System.Boolean", "Trex.MatchCount", "Trex.ScanStats"])]
#[derive(Default)]
pub struct SelectTrexMatch {
    /// The patterns: TREX source text or Trex.Pattern objects; several scan
    /// as one set.
    #[param(position = 0)]
    pub pattern: Vec<PsObject>,
    /// A pattern file whose members scan as one set: each `let name =
    /// pattern` line under its name and each bare pattern line under its
    /// line number, with the file's declarations in force. Text to scan
    /// beside it is piped in or named with -InputObject, since a first
    /// argument by position is read as -Pattern.
    #[param]
    pub pattern_file: Option<String>,
    /// The text to scan. Strings piped in are the lines of one input, as
    /// Get-Content writes a file's, unless -PerString is given.
    #[param(mandatory, position = 1, set = "Text", attribute(type = "System.Management.Automation.AllowEmptyStringAttribute"))]
    pub input_object: PsString,
    /// A string piped in, read as the text -InputObject takes.
    #[param(mandatory, set = "Piped", value_from_pipeline, dont_show, allow_empty_string)]
    pub piped_line: String,
    /// A Trex.Input from New-TrexInput to scan, read in place as the string
    /// it was made from. One pattern's scan of the whole input reads the lex
    /// the input keeps and keeps the one it makes, and -Head, -Tail and
    /// -Lines find their lines from the line feeds it keeps. Each input piped
    /// in is scanned on its own.
    #[param(mandatory, position = 1, set = "Input", value_from_pipeline)]
    pub input: Option<PsProxy<crate::input::TrexInput>>,
    /// Scans each string piped in as an input of its own, rather than as
    /// the next line of one input.
    #[param(set = ["Text", "Piped"])]
    pub per_string: bool,
    /// Files or directories to scan; wildcards expand.
    #[param(mandatory, set = "Path", supports_wildcards)]
    pub path: Vec<String>,
    /// Files or directories to scan, read as written, as Get-ChildItem
    /// pipes them.
    #[param(mandatory, set = "LiteralPath", literal_path)]
    pub literal_path: Vec<String>,
    /// A byte[] to scan, read as a file holding those bytes is read. Name
    /// this parameter: piping an array reads each byte as the text of a
    /// number.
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
    /// Fills each match's LongestEnd with where its longest reading ends, or
    /// adds it to what -Json and -Color write.
    #[param]
    pub longest_end: bool,
    /// The atoms a source-text pattern is compiled against, in place of the
    /// session's.
    #[param]
    pub library: Option<PsProxy<TrexLibrary>>,
    /// Writes only the first match of each input.
    #[param]
    pub list: bool,
    /// Writes the matched text rather than match objects.
    #[param]
    pub raw: bool,
    /// Writes only whether any input matched, once, after every input.
    #[param]
    pub quiet: bool,
    /// The lines to add around each match: one count for both sides, or two,
    /// the lines before and the lines after. A record unit in place of a
    /// count, such as `paragraph` or `block`, adds the rest of the record
    /// holding the match on that side, and `record` names the one -Record,
    /// -RecordStart or -RecordSpan defines.
    #[param]
    pub context: Vec<String>,
    /// Writes the lines no match touches, each as a Trex.Match of the whole
    /// line without saved names.
    #[param]
    pub not_match: bool,
    /// Keeps a match only where it covers its line, from the first character
    /// that is not whitespace to the last.
    #[param]
    pub whole_line: bool,
    /// Writes or counts at most this many matches, or lines under -NotMatch,
    /// of each input.
    #[param]
    pub max_count: Option<u32>,
    /// A report template to write at each match in place of the match:
    /// `${name}` a saved name, `${path}`, `${line}` and `${col}` its file,
    /// line and column, `${start}` and `${end}` its offsets in the units
    /// Start counts, `${longest_end}` and `${0:longest}` its longest end,
    /// `${@axis}` an axis the pattern read.
    #[param]
    pub format: Option<String>,
    /// Writes the matches as the `trex` command's `--json` writes them: an
    /// array for the text -InputObject gives or a string under -PerString;
    /// over strings piped in, each match's object as it settles, as the
    /// command writes a stream on its standard input, or one array after the
    /// last string where a flag reads the whole input; over a directory,
    /// several paths or paths piped in, one array of every match after the
    /// last input, each object naming its path, line and column.
    #[param]
    pub json: bool,
    /// How -Json writes the value of a saved name, as the `trex` command's
    /// `--values` takes it: Exact when absent, a JSON number only where a
    /// double holds the value; Natural, a number throughout; or Tagged, its
    /// kind and its exact text.
    #[param]
    pub value_spelling: Option<ValueSpelling>,
    /// The unit in which -Json writes a duration, as the `trex` command's
    /// `--duration-unit` takes it: Nanoseconds when absent, Milliseconds or
    /// Seconds.
    #[param]
    pub duration_unit: Option<DurationUnit>,
    /// Writes the report as the `trex` command prints it, a line a string,
    /// painted: each match's span and text, or with its path, line and
    /// column over a directory, several paths or paths piped in; -Context,
    /// -Explain and -NotMatch add their lines as the command's flags do.
    #[param]
    pub color: bool,
    /// The color depth at which -Color and -Passthru paint, as the `trex` command's
    /// `--color` names it: None, which paints nothing, as `--color never`;
    /// Ansi16, Ansi256 or TrueColor. What the environment says when absent,
    /// as `--color always` reads it.
    #[param]
    pub color_depth: Option<ColorDepth>,
    /// A role's paint for -Color and -Passthru, as the `trex` command's
    /// `--colors` takes it:
    /// `match:fg:red`, `path:bg:#202020`, `line:style:bold`,
    /// `kind:NAME:...` for a token kind, `capture:NAME:...` for a saved name.
    #[param]
    pub colors: Vec<String>,
    /// Writes every line of each input as the `trex` command's `--passthru`
    /// prints it, a line a string, the matches painted: where the report
    /// names its inputs, with its path and line number ahead of it, joined by
    /// `:` for a line with a match and by `-` for the rest.
    /// -ColorDepth None writes the lines unpainted.
    #[param]
    pub passthru: bool,
    /// Writes how many records of each file contain a match, or under
    /// -NotMatch contain no match, as a Trex.MatchCount for each file with any; over
    /// text, one count of every string, after the last. A record is a line
    /// unless -Record, -RecordStart or -RecordSpan says otherwise.
    #[param]
    pub count: bool,
    /// Writes how many matches each file has, as -Count writes the records
    /// with one; under -NotMatch it counts the records no match touches.
    #[param]
    pub count_matches: bool,
    /// Writes the path of each file with a match, or under -NotMatch each
    /// file with a record no match touches.
    #[param(set = ["Path", "LiteralPath"])]
    pub files_with_matches: bool,
    /// Writes the path of each file with no match, or under -NotMatch each
    /// file in which every record has one.
    #[param(set = ["Path", "LiteralPath"])]
    pub files_without_match: bool,
    /// What a record is for -Count and -Context record, and what -Head, -Tail
    /// and -Lines count: a line when absent, or a unit Find-TrexRecord reads,
    /// such as `paragraph`, `file` or `block`.
    #[param]
    pub record: Option<String>,
    /// A pattern whose every match starts a record that runs to the next,
    /// for -Count and -Context record.
    #[param]
    pub record_start: Option<PsObject>,
    /// A pattern whose every match is a record, for -Count and -Context
    /// record.
    #[param]
    pub record_span: Option<PsObject>,
    /// Writes a Trex.ScanStats after the report: the matches, the lines they
    /// touch, the inputs scanned and those with a match, the bytes scanned
    /// and the time taken.
    #[param]
    pub stats: bool,
    /// Keeps the first match of each pattern of a set in each input, where
    /// several patterns or -PatternFile give one.
    #[param]
    pub single_match: bool,
    /// Writes an error after the last input when no input had a match, or
    /// under -NotMatch when every line of every input had one.
    #[param]
    pub require_match: bool,
    /// The engine one pattern's scan runs on: Auto when absent, Cpu, or
    /// Gpu, which falls back to the CPU with a note where the device cannot
    /// take the scan.
    #[param]
    pub backend: Option<Backend>,
    /// Runs one pattern's scan as the byte grain and the token grain in a
    /// pipeline, writing their timing as verbose output.
    #[param]
    pub dual_grain: bool,
    /// Feeds each input to one pattern's scan in chunks of this many bytes,
    /// as a stream arrives.
    #[param]
    pub chunk_size: Option<u32>,
    /// Adds what each match is made of: its tokens' kinds, the checks its
    /// guarded kinds passed, and every axis the pattern read at it.
    #[param]
    pub explain: bool,
    /// Reads hidden files and directories a walk would skip.
    #[param(set = ["Path", "LiteralPath"])]
    pub hidden: bool,
    /// Reads files an ignore rule excludes.
    #[param(set = ["Path", "LiteralPath"])]
    pub no_ignore: bool,
    /// Reads an archive, a compressed file or an executable as the bytes that
    /// it is. Otherwise a compressed file is the text inside it, and each
    /// member of the others is an input of its own, named a.zip/dir/file or
    /// app.exe/.text.
    #[param(set = ["Path", "LiteralPath"])]
    pub no_open: bool,
    /// Reads files that hold a NUL byte, which a walk treats as binary.
    #[param(set = ["Path", "LiteralPath", "InputBytes"])]
    pub binary: bool,
    /// Keeps a walked file only when a glob matches it (`*.log`), or drops
    /// it for a glob that starts with `!`.
    #[param(set = ["Path", "LiteralPath"])]
    pub include: Vec<String>,
    /// Keeps a walked file only when it is of one of these types, under
    /// ripgrep's names: `rust`, `py`, `js`, `log` and the rest.
    #[param(set = ["Path", "LiteralPath"])]
    pub file_type: Vec<String>,
    /// Drops a walked file of one of these types.
    #[param(set = ["Path", "LiteralPath"])]
    pub exclude_file_type: Vec<String>,
    /// Orders the files read: by path, or by the time each was last written,
    /// read or created, oldest first.
    #[param(set = ["Path", "LiteralPath"])]
    pub sort: Option<SortKey>,
    /// Reverses the order -Sort names.
    #[param(set = ["Path", "LiteralPath"])]
    pub descending: bool,
    /// Keeps a walked file only when its text reads mostly as one of these. A
    /// walked file that cannot be read is kept, and reading it writes the
    /// error.
    #[param(set = ["Path", "LiteralPath"])]
    pub texture: Vec<RegionKind>,
    /// Drops a walked file whose text reads mostly as one of these.
    #[param(set = ["Path", "LiteralPath"])]
    pub exclude_texture: Vec<RegionKind>,
    /// Writes each directory's index from the files this scan reads, so
    /// every later scan of the tree opens only the files that can match.
    #[param(set = ["Path", "LiteralPath"])]
    pub index: bool,
    /// Reads no index, whatever the trees contain.
    #[param(set = ["Path", "LiteralPath"])]
    pub no_index: bool,
    /// Scans the first this many lines of each input, or records of -Record,
    /// reading a file no further.
    #[param(alias = ["First"])]
    pub head: Option<u32>,
    /// Scans the last this many lines of each input, or records of -Record,
    /// reading a file backward from its end.
    #[param(alias = ["Last"])]
    pub tail: Option<u32>,
    /// Scans a range of lines of each input, or records of -Record, counted
    /// from one: `"100..200"`, `"100.."`, `"..200"`, `"7"`, or PowerShell's
    /// `100..200`. A match counts only if it is wholly inside the part
    /// read, and every match reports the input's own line and offset.
    #[param]
    pub lines: Option<PsObject>,
    /// After each file's -Tail, its open -Lines range or the whole of it,
    /// scans what it gains as it grows, writing each match once nothing that
    /// arrives later can change it, until the pipeline is stopped. A file
    /// truncated, replaced or removed is a new input, its -MaxCount count
    /// started again.
    #[param(alias = ["Wait"], set = ["Path", "LiteralPath"])]
    pub follow: bool,
    /// With -Follow and -MaxCount, keeps a file's count when it is
    /// truncated, replaced or removed, in place of starting it again.
    #[param(set = ["Path", "LiteralPath"])]
    pub keep_count: bool,
    window: Option<trex::window::Select>,
    followed: Vec<crate::follow::FollowedScan>,
    scanning: Option<Scanning>,
    written: Written,
    engine: Engine,
    records: Option<trex::records::RecordUnit>,
    around: Around,
    entries: EntriesWanted,
    totals: Totals,
    started: Option<std::time::Instant>,
    recording: Option<trex::trace::Recording>,
    painter: Option<trex::paint::Painter>,
    piped: bool,
    prefixed: bool,
    json_objects: Vec<String>,
    joined: Option<Joined>,
    /// How a raw search reads a file, `None` for token patterns.
    raw_read: Option<ReadAs>,
    /// Whether -AsJob was given, read once before input arrives.
    in_job: bool,
    /// The inputs taken for the job -AsJob starts once input ends.
    gathered: Vec<Taken>,
}

/// One input Select-TrexMatch -AsJob takes for its job, which reads it as the
/// command reads it.
enum Taken {
    /// The bytes -InputBytes gave.
    Bytes(Vec<u8>),
    /// What a Trex.Input keeps.
    Kept(std::sync::Arc<crate::input::Kept>),
    /// A string, as the module remembers it.
    Text(crate::remembered::Remembered),
    /// The files and directories -Path or -LiteralPath named, wildcards
    /// expanded, and the walk that reads them.
    Paths(Vec<String>, trex::files::WalkOptions),
}

impl SelectTrexMatch {
    /// Whether what is written reads each match's explanation: -Explain, or
    /// a -Format template naming an axis the explanation reads.
    fn reads_why(&self) -> bool {
        self.explain || matches!(&self.written, Written::Format(t) if t.reads_explanation())
    }

    /// Whether what is written reads each match's longest end: -LongestEnd,
    /// or a -Format template writing one.
    fn reads_longest(&self) -> bool {
        self.longest_end || matches!(&self.written, Written::Format(t) if t.reads_longest())
    }

    /// Whether `read`, the part read of the input at `path`, is an empty
    /// string whose one line the window reaches: a string is a line even when
    /// it is empty, as each line Get-Content yields is, and an empty file has
    /// none, as an empty array, read as a file, has none.
    fn blank_string(&self, read: &crate::window::Read, path: &str) -> PsResult<bool> {
        if !path.is_empty() || read.input_len != 0 || self.input_bytes.is_some() {
            return Ok(false);
        }
        let unit = match &self.records {
            Some(unit) => unit.clone(),
            None => trex::records::RecordUnit::Line,
        };
        Ok(match self.window {
            None => true,
            Some(w) => !trex::window::range_of(b"\n", w, &unit).map_err(crate::common::records_err)?.is_empty(),
        })
    }

    /// Whether the matches of strings piped in are written as they settle,
    /// where the `trex` command streams its standard input: one scan on the
    /// CPU engine, writing the matches alone, with no window, context, grep
    /// flag, statistics, explanation or longest end, each of which reads the
    /// whole input, and not for -AsJob, whose job starts once every string
    /// is in.
    fn streams(&self) -> bool {
        !self.in_job
            && self.engine.is_plain()
            && matches!(self.written, Written::Matches | Written::Raw | Written::Format(_) | Written::Json | Written::Text)
            && self.window.is_none()
            && !self.around.any()
            && !self.not_match
            && !self.whole_line
            && self.max_count.is_none()
            && !self.list
            && !self.single_match
            && !self.stats
            && !self.reads_why()
            && !self.reads_longest()
    }

    /// Reads the string piped in as the next line of the one input the
    /// strings make: scanned now, writing the matches it settles, where the
    /// report streams, and gathered for the end where it does not.
    fn join(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        // The string piped in, bound into the cmdlet's one reused buffer:
        // refused where it is an input's name, and else the next line, which
        // ends where it does not end with a newline of its own.
        crate::input::refuse_named("InputObject", &self.piped_line)?;
        let Some(sc) = &self.scanning else {
            return Ok(());
        };
        let mut joined = match self.joined.take() {
            Some(joined) => joined,
            None if self.streams() => {
                let empty = crate::window::Read::of_text("", None, &trex::records::RecordUnit::Line)?;
                Joined::Streamed(Box::new(crate::follow::FollowedScan::new(
                    std::path::PathBuf::new(),
                    String::new(),
                    &empty,
                    sc,
                    None,
                )?))
            }
            None => Joined::Gathered(String::new()),
        };
        let ended = self.piped_line.ends_with('\n');
        match &mut joined {
            Joined::Streamed(stream) => {
                let mut line = String::with_capacity(self.piped_line.len() + 1);
                line.push_str(&self.piped_line);
                if !ended {
                    line.push('\n');
                }
                if let Some(batch) = stream.push_text(line.as_bytes(), sc) {
                    self.write_batch(ps, stream, batch)?;
                }
            }
            Joined::Gathered(text) => {
                text.push_str(&self.piped_line);
                if !ended {
                    text.push('\n');
                }
            }
        }
        self.joined = Some(joined);
        Ok(())
    }

    /// Ends the one input strings piped in made: the matches its stream held
    /// until the end, or the whole of it reported at once.
    fn end_joined(&mut self, ps: &impl Streams, joined: Joined) -> PsResult<()> {
        match joined {
            Joined::Streamed(mut stream) => {
                let Some(sc) = &self.scanning else {
                    return Ok(());
                };
                if let Some(batch) = stream.finish(sc) {
                    self.write_batch(ps, &mut stream, batch)?;
                }
                self.totals.hit |= stream.written > 0;
            }
            Joined::Gathered(text) => {
                let unit = match &self.records {
                    Some(unit) => unit.clone(),
                    None => trex::records::RecordUnit::Line,
                };
                let read = crate::window::Read::of_text(&text, self.window, &unit)?;
                let seen = self.report(ps, &read, "")?;
                self.totals.add(&seen);
            }
        }
        Ok(())
    }

    /// The painter the report is written with, as the `trex` command builds
    /// one: at the depth -ColorDepth names, the console readied for its codes,
    /// or what the environment says as `--color always` reads it; the kinds
    /// painted as `TREX_KIND_COLOR` asks, then each -Colors spec in order.
    fn painter_of(&self) -> PsResult<trex::paint::Painter> {
        use trex::paint::{Depth, KindPaint, Painter, Palette};
        let mut palette = Palette::base();
        let depth = match self.color_depth {
            Some(ColorDepth::None) => Depth::Off,
            Some(asked) => {
                trex::paint::console_ready();
                asked.trex()
            }
            None => Depth::forced(),
        };
        match std::env::var("TREX_KIND_COLOR") {
            Ok(level) => {
                let Some(level) = KindPaint::parse(&level) else {
                    return Err(arg_err(
                        "TrexColor",
                        format!("TREX_KIND_COLOR takes none, values or all, not {level:?}"),
                    ));
                };
                palette.set_kind_paint(level);
            }
            Err(std::env::VarError::NotPresent) => {}
            Err(std::env::VarError::NotUnicode(raw)) => {
                return Err(arg_err("TrexColor", format!("TREX_KIND_COLOR is set to something that is not text: {raw:?}")));
            }
        }
        for spec in &self.colors {
            palette.set(spec).map_err(|e| arg_err("TrexColor", format!("-Colors: {e}")))?;
        }
        Ok(Painter::new(depth, palette))
    }

    /// Writes one input's report as the `trex` command prints it: under -Json
    /// its array, or where the report names its inputs its objects, kept for
    /// the array written after the last input; under -Color its text report;
    /// under -Passthru every line. `entries` are the input's records where
    /// the entry default gives it its log's records, and `longest` each
    /// match's longest end where the report writes them.
    // The ten are one input's report: the streams it is written to, the
    // input and its name, what the scan found, the input's line index, the
    // route its scan took, the records the entry default gives it, the
    // longest ends, and what it came to.
    #[allow(clippy::too_many_arguments)]
    fn cli_report(
        &self,
        ps: &impl Streams,
        bytes: &[u8],
        path: &str,
        found: &[(Option<usize>, trex::Match)],
        index: &trex::files::LineIndex,
        route: &str,
        entries: Option<&[(usize, usize)]>,
        longest: Option<&[usize]>,
        seen: &mut Seen,
    ) -> PsResult<()> {
        let Some(sc) = &self.scanning else {
            return Ok(());
        };
        let matches: Vec<trex::Match> = found.iter().map(|(_, m)| m.clone()).collect();
        let of: Vec<usize> = found.iter().map(|(member, _)| member.unwrap_or(0)).collect();
        let (members, count) = match sc {
            Scanning::Set(set) => (Some(trex::report::Members { set: set.as_ref(), of: &of }), set.len()),
            Scanning::One(_) => (None, 1),
        };
        let explaining = self
            .explain
            .then(|| trex::report::Explaining::over(count, |i| sc.pattern(Some(i)), bytes, sc.shapes(), members, route));
        let prefix = (self.prefixed && !path.is_empty()).then_some(path);
        let max_count = self.max_count.map(|n| n as usize);
        let mut lines: Vec<String> = Vec::new();
        let mut sink = |line: &str| lines.push(line.to_string());
        let plain = trex::paint::Painter::new(trex::paint::Depth::Off, trex::paint::Palette::base());
        let painter = self.painter.as_ref().unwrap_or(&plain);
        match &self.written {
            Written::Json => {
                let kinds = sc.capture_kinds();
                let values = trex::report::ValueView {
                    kinds: &kinds,
                    style: trex::typed::ValueStyle {
                        spelling: self.value_spelling.unwrap_or(ValueSpelling::Exact).trex(),
                        duration: self.duration_unit.unwrap_or(DurationUnit::Nanoseconds).trex(),
                    },
                    clock: trex::Clock::current(),
                };
                match prefix {
                    Some(p) => {
                        for (k, m) in matches.iter().enumerate() {
                            let (line, col) = index.line_col(bytes, m.start);
                            let reach = longest.map(|ends| index.offset(ends[k]));
                            let extra = trex::report::json_extras_with(m, members, k, explaining.as_ref(), reach);
                            seen.json.push(trex::report::match_json(
                                bytes,
                                m,
                                Some((p, line, col)),
                                index.offset(0),
                                extra.as_deref(),
                                Some(&values),
                            ));
                        }
                    }
                    None => sink(&trex::report::json_report_with(
                        bytes,
                        &matches,
                        index,
                        members,
                        explaining.as_ref(),
                        Some(&values),
                        longest,
                    )),
                }
            }
            Written::Passthru => {
                let context = trex::report::Context { before: 0, after: 0, record: None, entries };
                trex::report::lines_report(prefix, bytes, &matches, index, false, max_count, &context, painter, &mut sink)
                    .map_err(crate::common::records_err)?;
            }
            Written::Text if self.not_match => {
                let context = self.around.context(entries);
                trex::report::lines_report(prefix, bytes, &matches, index, true, max_count, &context, painter, &mut sink)
                    .map_err(crate::common::records_err)?;
            }
            Written::Text if prefix.is_some() || self.around.any() => {
                let context = self.around.context(entries);
                let mut sink_bytes = |line: &[u8]| sink(&String::from_utf8_lossy(line));
                trex::report::context_report_bytes(
                    prefix,
                    bytes,
                    &matches,
                    index,
                    &context,
                    painter,
                    members,
                    explaining.as_ref(),
                    longest,
                    &mut sink_bytes,
                )
                .map_err(crate::common::records_err)?;
            }
            Written::Text => {
                trex::report::human_report_with(
                    bytes,
                    &matches,
                    index,
                    painter,
                    members,
                    explaining.as_ref(),
                    longest,
                    &mut sink,
                );
            }
            Written::Matches
            | Written::Raw
            | Written::Format(_)
            | Written::Quiet
            | Written::Count
            | Written::CountMatches
            | Written::FilesWithMatches
            | Written::FilesWithoutMatch => {}
        }
        for line in lines {
            ps.write(line)?;
        }
        Ok(())
    }

    /// How many matches or lines of one input are written or counted.
    fn cap(&self) -> usize {
        let first = if self.list || self.quiet { Some(1) } else { None };
        match (first, self.max_count) {
            (Some(a), Some(b)) => a.min(b as usize),
            (Some(a), None) => a,
            (None, Some(b)) => b as usize,
            (None, None) => usize::MAX,
        }
    }

    /// What -Context asks for: each side a count, or a record unit, one unit
    /// at most; `record` is the unit -Record, -RecordStart or -RecordSpan
    /// defines, given here as `defined`.
    fn around_asked(&self, defined: Option<&trex::records::RecordUnit>) -> PsResult<Around> {
        let (before, after) = match self.context.as_slice() {
            [] => return Ok(Around::default()),
            [both] => (both, both),
            [before, after] => (before, after),
            _ => {
                return Err(arg_err(
                    "TrexContext",
                    "-Context takes one count or unit for both sides, or two: before and after",
                ));
            }
        };
        let mut around = Around::default();
        let mut named: Option<&str> = None;
        for (side, given) in [(true, before), (false, after)] {
            let given = given.trim();
            if !given.is_empty() && given.bytes().all(|b| b.is_ascii_digit()) {
                let n: usize = given
                    .parse()
                    .map_err(|e| arg_err("TrexContext", format!("-Context {given}: {e}")))?;
                if side {
                    around.before = n;
                } else {
                    around.after = n;
                }
                continue;
            }
            match named {
                Some(earlier) if earlier != given => {
                    return Err(arg_err(
                        "TrexContext",
                        format!("-Context names one unit; {earlier:?} and {given:?} were both given"),
                    ));
                }
                Some(_) => {}
                None => {
                    let unit = match (given, defined) {
                        ("record", Some(unit)) => unit.clone(),
                        ("record", None) => {
                            return Err(arg_err(
                                "TrexContext",
                                "-Context record names the record -Record, -RecordStart or -RecordSpan defines; give one",
                            ));
                        }
                        (other, _) => trex::records::RecordUnit::parse(other)
                            .map_err(|e| arg_err("TrexContext", format!("-Context: {e}")))?,
                    };
                    around.unit = Some((unit, false, false));
                    named = Some(given);
                }
            }
            if let Some((_, b, a)) = &mut around.unit {
                if side {
                    *b = true;
                } else {
                    *a = true;
                }
            }
        }
        Ok(around)
    }

    /// What the switches ask to be written in place of the matches, refusing
    /// two that each say it.
    fn written(&self, sc: &Scanning) -> PsResult<Written> {
        let mut asked: Vec<(&str, Written)> = Vec::new();
        if self.raw {
            asked.push(("-Raw", Written::Raw));
        }
        if let Some(src) = &self.format {
            let t = trex::Template::parse_report_of_kinds(src, &sc.capture_kinds())
                .map_err(|e| arg_err("TrexTemplateError", format!("-Format error at byte {}: {}", e.pos, e.msg)))?;
            asked.push(("-Format", Written::Format(t)));
        }
        if self.quiet {
            asked.push(("-Quiet", Written::Quiet));
        }
        if self.count {
            asked.push(("-Count", Written::Count));
        }
        if self.count_matches {
            asked.push(("-CountMatches", Written::CountMatches));
        }
        if self.files_with_matches {
            asked.push(("-FilesWithMatches", Written::FilesWithMatches));
        }
        if self.files_without_match {
            asked.push(("-FilesWithoutMatch", Written::FilesWithoutMatch));
        }
        if self.json {
            asked.push(("-Json", Written::Json));
        }
        if self.passthru {
            asked.push(("-Passthru", Written::Passthru));
        } else if self.color {
            asked.push(("-Color", Written::Text));
        }
        let mut asked = asked.into_iter();
        match (asked.next(), asked.next()) {
            (None, _) => Ok(Written::Matches),
            (Some((_, one)), None) => Ok(one),
            (Some((a, _)), Some((b, _))) => {
                Err(arg_err("TrexReport", format!("{a} and {b} each say what is written; give one")))
            }
        }
    }

    /// Writes what a report that sums each input up says of one: its count
    /// for a file, or its path where it is listed. A count of text is
    /// written after the last string, as one.
    fn sum_up(&self, ps: &impl Streams, path: &str, seen: &Seen) -> PsResult<()> {
        match self.written {
            Written::Count | Written::CountMatches if !path.is_empty() && seen.count > 0 => {
                ps.write(TrexMatchCount { path: path.to_string(), count: seen.count as i64 })
            }
            Written::FilesWithMatches if seen.hit => ps.write(path.to_string()),
            Written::FilesWithoutMatch if !seen.hit => ps.write(path.to_string()),
            _ => Ok(()),
        }
    }

    /// Scans one input, the part of it in `read`, and writes what it comes to,
    /// which the answers written after the last input add up; `path` is empty
    /// for a string.
    fn report(&self, ps: &impl Streams, read: &crate::window::Read, path: &str) -> PsResult<Seen> {
        let Some(sc) = &self.scanning else {
            return Ok(Seen::default());
        };
        let bytes = read.bytes.as_slice();
        let mut seen = Seen { bytes: bytes.len(), ..Seen::default() };
        // Whether the input matches is known at its first match, where the
        // report needs nothing more from the scan.
        if self.written.only_whether() && !self.not_match && !self.whole_line && !self.stats && self.engine.is_plain() {
            let began = std::time::Instant::now();
            seen.hit = sc.is_match(bytes);
            seen.searching = began.elapsed();
            self.sum_up(ps, path, &seen)?;
            return Ok(seen);
        }
        let index = read.index();
        let began = std::time::Instant::now();
        let from = if path.is_empty() { "text" } else { path };
        let (mut found, entries_read) = if self.single_match {
            let found = sc.first_found(bytes);
            let entries = if self.entries.reads(!found.is_empty()) { trex::measured::log_entries(bytes) } else { Ok(None) };
            (found, entries)
        } else {
            let Scanned { found, note, entries } = sc.found_of_entries(read, self.engine, self.entries);
            if let Some(note) = note {
                ps.verbose(&format!("{from}: {note}"))?;
            }
            (found, entries)
        };
        seen.searching = began.elapsed();
        // The records the entry default gives the input: each line before
        // its log's first entry, then each entry. A reading that failed is
        // written as an error, and the input keeps its lines.
        let entries = match entries_read {
            Ok(entries) => entries.map(|e| e.records(bytes)),
            Err(why) => {
                ps.write_error(&crate::common::records_err(format!("{from}: the lines were not read as a log: {why}")))?;
                None
            }
        };
        // The rungs this input's scan kept, taken as soon as it is done so
        // the next input's scan starts from none.
        let reads_why = self.reads_why();
        let route = if reads_why { trex::explain::route_of(&trex::trace::take_recorded()) } else { String::new() };
        if self.whole_line {
            found = whole_lines(bytes, &index, found);
        }
        let cap = self.cap();
        // Under -NotMatch the cap is on the lines no match touches, so every
        // match is kept to find them.
        if !self.not_match {
            found.truncate(cap);
        }
        seen.matches = found.len();
        if self.stats {
            seen.matched_lines = index.lines() - untouched_lines(found.iter().map(|(_, m)| m), &index).len();
        }
        let ends = self.reads_longest().then(|| sc.longest_ends(bytes, &found));
        self.write_found(ps, read, path, found, &route, entries.as_deref(), ends.as_deref(), &mut seen)?;
        Ok(seen)
    }

    /// Follows every file read, writing each match its growth settles, until
    /// the pipeline is stopped or -MaxCount has written all it will from
    /// each; a file truncated, replaced or removed is reported as a warning
    /// and scanned again from its start.
    fn follow_files(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let mut followed = std::mem::take(&mut self.followed);
        let Some(sc) = &self.scanning else {
            return Ok(());
        };
        if followed.is_empty() {
            return Ok(());
        }
        let done = |followed: &[crate::follow::FollowedScan]| {
            self.max_count.is_some() && followed.iter().all(|f| f.written >= self.cap())
        };
        if done(&followed) {
            return Ok(());
        }
        let watched: Vec<(std::path::PathBuf, usize)> = followed.iter().map(|f| (f.path.clone(), f.offset())).collect();
        let failed = |e: std::io::Error| {
            PsError::new(ErrorCategory::ReadError, "TrexFollow", format!("cannot follow {e}")).with_exception(crate::common::io_exception(&e))
        };
        let mut follower = trex::follow::Follower::new(&watched).map_err(failed)?;
        if let Some(why) = follower.unnotified() {
            ps.warning(&format!("no change notifications ({why}); looking at the files once a second"))?;
        }
        while !ps.stopping() {
            let Some((i, change)) = follower.poll().map_err(failed)? else {
                continue;
            };
            let f = &mut followed[i];
            let restarted = !matches!(&change, trex::follow::Followed::Appended { .. });
            let batches: Vec<crate::follow::Batch> = match change {
                trex::follow::Followed::Appended { bytes, .. } => f.push_bytes(&bytes, sc).into_iter().collect(),
                trex::follow::Followed::Truncated => {
                    ps.warning(&format!("{}: truncated; scanning it from its start", f.shown))?;
                    f.restart(sc)
                }
                trex::follow::Followed::Replaced => {
                    ps.warning(&format!("{}: replaced by another file; scanning that from its start", f.shown))?;
                    f.restart(sc)
                }
                trex::follow::Followed::Gone => {
                    ps.warning(&format!("{}: removed; waiting for a file under its name", f.shown))?;
                    f.restart(sc)
                }
            };
            for batch in batches {
                self.write_batch(ps, f, batch)?;
            }
            // The file now under the name is a new input: its -SingleMatch
            // members start again, and so does its -MaxCount count unless
            // -KeepCount carries it on.
            if restarted {
                f.members_seen.fill(false);
                if !self.keep_count {
                    f.written = 0;
                }
            }
            if done(&followed) {
                break;
            }
        }
        Ok(())
    }

    /// Writes a batch of the matches a followed file settled, under
    /// -WholeLine, -SingleMatch and -MaxCount as they read over the whole of
    /// what has been followed: -Json as one object a string, the rest as the
    /// report writes an input's matches.
    fn write_batch(
        &self,
        ps: &impl Streams,
        followed: &mut crate::follow::FollowedScan,
        batch: crate::follow::Batch,
    ) -> PsResult<()> {
        let Some(sc) = &self.scanning else {
            return Ok(());
        };
        let crate::follow::Batch { read, mut found } = batch;
        let index = read.index();
        sc.refuse_split(&read, &found, None)?;
        if self.whole_line {
            found = whole_lines(&read.bytes, &index, found);
        }
        // -SingleMatch runs over a set alone, whose every match names its
        // member.
        if self.single_match {
            found.retain(|(member, _)| match member {
                Some(k) => {
                    let first = !followed.members_seen[*k];
                    followed.members_seen[*k] = true;
                    first
                }
                None => true,
            });
        }
        found.truncate(self.cap().saturating_sub(followed.written));
        if found.is_empty() {
            return Ok(());
        }
        followed.written += found.len();
        if matches!(self.written, Written::Json) {
            let kinds = sc.capture_kinds();
            let values = trex::report::ValueView {
                kinds: &kinds,
                style: trex::typed::ValueStyle {
                    spelling: self.value_spelling.unwrap_or(ValueSpelling::Exact).trex(),
                    duration: self.duration_unit.unwrap_or(DurationUnit::Nanoseconds).trex(),
                },
                clock: trex::Clock::current(),
            };
            let bytes = read.bytes.as_slice();
            let base = read.base()?;
            for (member, m) in &found {
                let at = self.prefixed.then(|| {
                    let (line, col) = index.line_col(bytes, m.start);
                    (followed.shown.as_str(), line, col)
                });
                let extra = member.map(|k| format!("\"pattern\":\"{}\"", trex::report::json_escape(&sc.name(Some(k)))));
                ps.write(trex::report::match_json(bytes, m, at, base, extra.as_deref(), Some(&values)))?;
            }
            return Ok(());
        }
        let mut seen = Seen::default();
        self.write_found(ps, &read, &followed.shown, found, "", None, None, &mut seen)
    }

    /// Writes what the matches `found` of `read`, the part of an input
    /// scanned, come to, as the report asks; `path` is empty for a string.
    /// `entries` are the input's records where the entry default gives it
    /// its log's records: each plays the part of a line, selected or carried
    /// whole and counted as one. `ends` are the matches' longest ends where
    /// the report reads them.
    // The nine are one input's answer: the streams it is written to, the
    // part read and its name, what the scan found, the route its scan took,
    // the records the entry default gives it, the longest ends, and what it
    // came to.
    #[allow(clippy::too_many_arguments)]
    fn write_found(
        &self,
        ps: &impl Streams,
        read: &crate::window::Read,
        path: &str,
        found: Vec<(Option<usize>, trex::Match)>,
        route: &str,
        entries: Option<&[(usize, usize)]>,
        ends: Option<&[usize]>,
        seen: &mut Seen,
    ) -> PsResult<()> {
        let Some(sc) = &self.scanning else {
            return Ok(());
        };
        let bytes = read.bytes.as_slice();
        let index = read.index();
        let reads_why = self.reads_why();
        let cap = self.cap();
        if !self.not_match && !self.written.summarizes() {
            sc.refuse_split(read, &found, ends)?;
        }
        if matches!(self.written, Written::Json | Written::Text | Written::Passthru) {
            seen.hit = match (self.not_match, entries) {
                (true, Some(records)) => !untouched_records(bytes, &found, &index, records, Some(1))?.is_empty(),
                (true, None) => !untouched_lines(found.iter().map(|(_, m)| m), &index).is_empty(),
                (false, _) => !found.is_empty(),
            };
            return self.cli_report(ps, bytes, path, &found, &index, route, entries, ends, seen);
        }

        if self.written.summarizes() {
            let line = trex::records::RecordUnit::Line;
            let unit = self.records.as_ref().unwrap_or(&line);
            let records = if !self.not_match && !matches!(self.written, Written::Count) {
                0
            } else if *unit == line && self.blank_string(read, path)? {
                usize::from(found.is_empty() == self.not_match).min(cap)
            } else {
                records_touched(unit, bytes, &found, self.not_match, cap, entries)?
            };
            seen.hit = if self.not_match { records > 0 } else { !found.is_empty() };
            seen.count = match self.written {
                Written::CountMatches if !self.not_match => found.len(),
                Written::Count | Written::CountMatches => records,
                _ => 0,
            };
            return self.sum_up(ps, path, seen);
        }

        let mut units = read.units();
        // What -Context reads around a match, the groups and the records,
        // once for the input rather than once for each match, since every
        // match reads the same lists.
        let context = self.around.context(entries);
        let around = if self.around.any() {
            Some(trex::report::LinesAround::of(bytes, &index, &context).map_err(crate::common::records_err)?)
        } else {
            None
        };
        if self.not_match {
            let lines = match entries {
                // The entries no match touches, every line of each, the cap
                // counting entries.
                Some(records) => untouched_records(bytes, &found, &index, records, Some(cap))?,
                None => {
                    let mut lines = if self.blank_string(read, path)? {
                        if found.is_empty() { vec![0] } else { Vec::new() }
                    } else {
                        untouched_lines(found.iter().map(|(_, m)| m), &index)
                    };
                    lines.truncate(cap);
                    lines
                }
            };
            seen.hit = !lines.is_empty();
            for line in lines {
                if let Written::Format(t) = &self.written {
                    let (s, e) = index.line_span(line);
                    let end = s + line_bytes(bytes, (s, e)).len();
                    let bare: trex::Match = trex::Span { start: s as u32, end: end as u32 }.into();
                    let offsets = if t.reads_offsets() {
                        read.unit_base.map(|ahead| (ahead + units.at(s), ahead + units.at(end)))
                    } else {
                        None
                    };
                    let place = trex::ReportAt {
                        path,
                        line: index.number(line),
                        col: 1,
                        offsets,
                        longest_end: None,
                        pattern: None,
                        rule: None,
                    };
                    ps.write(t.render_report(&bare, bytes, &place))?;
                    continue;
                }
                let raw = self.raw_read.is_some() || read.offsets == OffsetUnit::Bytes;
                let mut m = line_match(bytes, &mut units, &index, line, raw)?.moved(read.units_ahead()?);
                m.path = path.to_string();
                if let Some(around) = &around {
                    (m.pre_context, m.post_context) = context_lines(bytes, &index, around, line, index.line_span(line));
                }
                if matches!(self.written, Written::Raw) {
                    ps.write(m.text)?;
                } else {
                    ps.write(m)?;
                }
            }
            return Ok(());
        }

        if found.is_empty() {
            return Ok(());
        }
        seen.hit = true;
        let template = match &self.written {
            Written::Format(t) => Some(t),
            _ => None,
        };
        // One explainer for each pattern that matched, built from the lex
        // and the axes that pattern reads.
        let mut explainers: Vec<(Option<usize>, trex::explain::Explainer<'_>)> = Vec::new();
        for (k, (member, m)) in found.iter().enumerate() {
            let end = ends.map(|ends| ends[k]);
            let why = if reads_why {
                if !explainers.iter().any(|(k, _)| k == member) {
                    explainers.push((*member, trex::explain::Explainer::new(sc.pattern(*member), bytes, sc.shapes())));
                }
                explainers.iter().find(|(k, _)| k == member).map(|(_, x)| x.explain(m, route))
            } else {
                None
            };
            let name = sc.name(*member);
            let (line, col) = index.line_col(bytes, m.start);
            if let Some(t) = template {
                let pattern = if member.is_some() { Some(name.as_str()) } else { None };
                let (offsets, longest_end) = if t.reads_offsets() {
                    (
                        read.unit_base.map(|ahead| (ahead + units.at(m.start), ahead + units.at(m.end))),
                        end.zip(read.unit_base).map(|(end, ahead)| ahead + units.at(end)),
                    )
                } else {
                    (None, None)
                };
                let place = trex::ReportAt { path, line, col, offsets, longest_end, pattern, rule: None };
                let rendered = match (&why, end) {
                    (Some(why), Some(end)) => {
                        t.render_explained(&trex::Longest { m, end }, bytes, Some(&place), why)
                    }
                    (Some(why), None) => t.render_explained(m, bytes, Some(&place), why),
                    (None, Some(end)) => t.render_report(&trex::Longest { m, end }, bytes, &place),
                    (None, None) => t.render_report(m, bytes, &place),
                };
                ps.write(rendered)?;
                continue;
            }
            if matches!(self.written, Written::Raw) {
                ps.write(String::from_utf8_lossy(&bytes[m.start..m.end]).into_owned())?;
                continue;
            }
            // A match carries its bytes where a raw search made it and where
            // the input answers as bytes, as a mapped file does.
            let raw = matches!(sc.pattern(*member), trex::ast::Pattern::Raw(_)) || read.offsets == OffsetUnit::Bytes;
            let mut out = TrexMatch::of(bytes, &mut units, m, &sc.pattern(*member).capture_kinds(), sc.shapes(), raw)?
                .moved(read.units_ahead()?);
            out.path = path.to_string();
            out.line_number = line as i64;
            out.column = col as i64;
            out.pattern = name;
            if let Some(end) = end {
                out.longest_end = ((read.units_ahead()? + units.at(end)) as i64).into_ps()?;
            }
            if let Some(around) = &around {
                (out.pre_context, out.post_context) =
                    context_lines(bytes, &index, around, index.line_of(m.start), (m.start, m.end));
            }
            if self.explain
                && let Some(why) = &why
            {
                out.explanation = explanation_of(why)?;
            }
            ps.write(out)?;
        }
        Ok(())
    }

    /// Whether a walked file is kept by -Texture and -ExcludeTexture. A file
    /// that cannot be read has no texture to judge: it is kept, and the scan's
    /// own read writes the error, as it does for any file it cannot read.
    fn keeps_texture(&self, src: &trex::files::Source) -> bool {
        if self.texture.is_empty() && self.exclude_texture.is_empty() {
            return true;
        }
        let kind = match texture_of(src) {
            Ok(kind) => kind,
            Err(why) => {
                trex::trace::event(format_args!("{}: {why}; kept for the scan to report", src.name()));
                return true;
            }
        };
        if kind.is_some_and(|k| self.exclude_texture.contains(&k)) {
            return false;
        }
        self.texture.is_empty() || kind.is_some_and(|k| self.texture.contains(&k))
    }

    /// The records the scan reads: -Record's, or lines.
    fn unit(&self) -> trex::records::RecordUnit {
        match &self.records {
            Some(unit) => unit.clone(),
            None => trex::records::RecordUnit::Line,
        }
    }

    /// The walk -Path and -LiteralPath read, refused where its globs or file
    /// types do not parse.
    fn walk_options(&self) -> PsResult<trex::files::WalkOptions> {
        let opts = walk_under(
            trex::files::WalkOptions {
                hidden: self.hidden,
                no_ignore: self.no_ignore,
                no_open: self.no_open,
                globs: self.include.clone(),
                types: self.file_type.clone(),
                types_not: self.exclude_file_type.clone(),
                sort: self.sort.map(|k| trex::files::Sort { key: k.key(), reverse: self.descending }),
                ..trex::files::WalkOptions::default()
            },
            self.raw_read,
            self.binary,
        );
        opts.check().map_err(|e| arg_err("TrexWalk", e))?;
        Ok(opts)
    }

    /// Scans `array`, bytes -InputBytes gave, as a file holding them is read,
    /// and writes what it comes to; `None`, with a warning, where it holds a
    /// NUL byte and is not read as binary.
    fn bytes_seen(&self, out: &impl Streams, array: &[u8]) -> PsResult<Option<Seen>> {
        match crate::window::read_array(array, self.window, &self.unit(), self.binary, self.raw_read)? {
            Some(read) => Ok(Some(self.report(out, &read, "")?)),
            None => {
                out.warning(&crate::common::binary_notice("-InputBytes"))?;
                Ok(None)
            }
        }
    }

    /// Scans what a Trex.Input keeps and writes what it comes to.
    fn scan_kept(&mut self, out: &impl Streams, kept: std::sync::Arc<crate::input::Kept>) -> PsResult<()> {
        let read = crate::window::Read::of_kept(kept, self.window, &self.unit())?;
        let seen = self.report(out, &read, "")?;
        self.totals.add(&seen);
        Ok(())
    }

    /// Scans a string, through what the module keeps of it where it keeps
    /// anything, and writes what it comes to.
    fn scan_text(&mut self, out: &impl Streams, given: crate::remembered::Remembered) -> PsResult<()> {
        let unit = self.unit();
        let read = match given {
            crate::remembered::Remembered::Kept(kept) => crate::window::Read::of_kept(kept, self.window, &unit)?,
            crate::remembered::Remembered::Plain(own) => crate::window::Read::of_text(&own, self.window, &unit)?,
        };
        let seen = self.report(out, &read, "")?;
        self.totals.add(&seen);
        Ok(())
    }

    /// Scans the files and directories `given` names, wildcards expanded
    /// already, and the files the walk `opts` finds under them, writing what
    /// each comes to: the work of one -Path or -LiteralPath, which runs on
    /// the pipeline's thread or on a job's. The indexes -Index built are
    /// returned for the pipeline's thread to confirm and write.
    fn scan_paths(
        &mut self,
        out: &impl Streams,
        given: &[String],
        opts: &trex::files::WalkOptions,
    ) -> PsResult<Vec<trex::index::Index>> {
        let unit = self.unit();
        let named: Vec<std::path::PathBuf> = given.iter().map(std::path::PathBuf::from).collect();
        let trees: Vec<std::path::PathBuf> = named.iter().filter(|p| p.is_dir()).cloned().collect();
        // As the trex command decides whether a report names its inputs: a
        // directory, several paths, or paths piped in one at a time do, and a
        // file named alone reports as the command's one input.
        self.prefixed = self.piped || named.len() > 1 || !trees.is_empty();
        // The index of each directory named, read where it can only save
        // work: -NotMatch and -FilesWithoutMatch report on the files an index
        // would skip, and -Index is building it.
        let reads_index = !self.no_index
            && !self.index
            && !self.not_match
            && self.raw_read.is_none()
            && !matches!(self.written, Written::FilesWithoutMatch);
        let mut indexes: Vec<trex::index::Index> = Vec::new();
        for tree in trees.iter().filter(|_| reads_index) {
            match trex::index::Index::load(tree) {
                Some(index) => indexes.push(index),
                None if tree.join(trex::index::INDEX_FILE).is_file() => out.warning(&format!(
                    "this version cannot read the index of {path}, so it scans every file; New-TrexIndex {path} writes a new one",
                    path = tree.display()
                ))?,
                None => {}
            }
        }
        let mut building: Vec<trex::index::Index> =
            if self.index { trees.iter().map(|t| trex::index::Index::under(t)).collect() } else { Vec::new() };
        let Some(sc) = &self.scanning else {
            return Ok(Vec::new());
        };
        let patterns: Vec<&trex::ast::Pattern> = match sc {
            Scanning::One(c) => vec![&c.inner],
            Scanning::Set(set) => set.patterns().iter().collect(),
        };
        let mut walk = walk_of(out, given, opts)?;
        while let Some(source) = next_file(out, &mut walk)? {
            if out.stopping() {
                break;
            }
            if source == trex::files::Source::Stdin {
                continue;
            }
            // A file named outright is read whatever its texture and whatever
            // an index says, as the trex command reads one; the filters are
            // on what a walk found, every member of an archive among them.
            let file = match &source {
                trex::files::Source::File(path) => Some(path),
                trex::files::Source::Member { .. } | trex::files::Source::Stdin => None,
            };
            let walked = !source.whole_file().is_some_and(|path| named.iter().any(|name| name == path));
            if walked && !self.keeps_texture(&source) {
                continue;
            }
            if walked && file.is_some_and(|path| indexes.iter().any(|t| t.refuses_every(&patterns, path))) {
                continue;
            }
            // A report that writes matches places each on its line, so a tail
            // counts the lines and the code units ahead of it; a count, a
            // quiet answer and the file lists place nothing.
            let placed = self.follow || !self.written.summarizes();
            let shown = source.name();
            let binary = self.binary || source.is_named_part();
            let read = match file {
                Some(path) if self.follow => crate::window::read_growing(path, self.window, &unit, binary, placed, self.raw_read),
                _ => crate::window::read_source(&source, self.window, &unit, binary, placed, self.raw_read),
            };
            let read = match read {
                Ok(Some(read)) => read,
                // A file named outright that holds a NUL byte is named in a
                // warning, as Get-TrexLine names one; a walk passes over one.
                Ok(None) => {
                    if !walked {
                        out.warning(&crate::common::binary_notice(&shown))?;
                    }
                    continue;
                }
                Err(e) => {
                    out.write_error(&crate::common::going_on(e))?;
                    continue;
                }
            };
            if let Some(path) = file {
                for index in &mut building {
                    if path.starts_with(index.root()) {
                        index.observe(path, &read.bytes);
                    }
                }
            }
            // A member of an archive is scanned once and not followed: the
            // file that can change is the archive.
            if self.follow && let Some(path) = file {
                // The part read is scanned as the head of the stream the file
                // goes on as, so a match reaching past where it ended is found
                // once the rest arrives.
                if let Some(why) = sc.waits_for_the_end() {
                    return Err(crate::follow::no_follow(&why));
                }
                let mut followed = crate::follow::FollowedScan::new(path.clone(), shown, &read, sc, self.raw_read)?;
                if let Some(batch) = followed.push_text(&read.bytes, sc) {
                    self.write_batch(out, &mut followed, batch)?;
                }
                self.followed.push(followed);
                continue;
            }
            let mut seen = self.report(out, &read, &shown)?;
            self.json_objects.append(&mut seen.json);
            self.totals.add(&seen);
        }
        Ok(building)
    }

    /// Writes what the answers after the last input add up to: the one input
    /// strings piped in made, a count or answer over strings, the -Json array
    /// of the inputs a report names, the statistics, and the -RequireMatch
    /// error.
    fn finish(&mut self, out: &impl Streams) -> PsResult<()> {
        if let Some(joined) = self.joined.take() {
            self.end_joined(out, joined)?;
        }
        let text = self.path.is_empty() && self.literal_path.is_empty();
        match self.written {
            Written::Quiet => out.write(self.totals.hit)?,
            Written::Count | Written::CountMatches if text => {
                out.write(TrexMatchCount { path: String::new(), count: self.totals.count as i64 })?;
            }
            Written::Json if !text && self.prefixed => out.write(format!("[{}]", self.json_objects.join(",")))?,
            _ => {}
        }
        if self.stats {
            let t = &self.totals;
            let mut stats = trex::stats::ScanStats {
                matches: t.matches,
                matched_lines: t.matched_lines,
                files_with_matches: t.files_with_matches,
                files_searched: t.files_searched,
                bytes_searched: t.bytes_searched,
                searching: t.searching,
                elapsed: self.started.map_or(std::time::Duration::ZERO, |s| s.elapsed()),
                ..trex::stats::ScanStats::default()
            };
            stats.read_trace();
            out.write(TrexScanStats {
                matches: stats.matches as i64,
                matched_lines: stats.matched_lines as i64,
                files_with_matches: stats.files_with_matches as i64,
                files_searched: stats.files_searched as i64,
                bytes_searched: stats.bytes_searched as i64,
                searching: span(stats.searching),
                elapsed: span(stats.elapsed),
                tokens_lexed: stats.tokens_lexed as i64,
                lexing: span(stats.lexing),
                matching: span(stats.matching()),
                device_bytes: stats.device_bytes as i64,
                routes: stats.routes.into_iter().map(|r| TrexScanRoute { rung: r.rung, inputs: r.inputs as i64 }).collect(),
            })?;
        }
        self.recording = None;
        if self.require_match && !self.totals.hit {
            let what = if self.not_match {
                "-RequireMatch: every line of every input holds a match"
            } else {
                "-RequireMatch: no input holds a match"
            };
            out.write_error(&PsError::new(ErrorCategory::ObjectNotFound, "TrexNoMatch", what))?;
        }
        Ok(())
    }

    /// Starts the one job -AsJob asks for and writes it: the job scans every
    /// input taken, in the order it arrived, then writes what they add up to.
    fn scan_in_job(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let mut scan = std::mem::take(self);
        let taken = std::mem::take(&mut scan.gathered);
        let job = ps.start_job(Some("TrexMatch"), move |job| {
            for input in taken {
                if job.stopping() {
                    return Ok(());
                }
                match input {
                    Taken::Bytes(array) => {
                        if let Some(seen) = scan.bytes_seen(job, &array)? {
                            scan.totals.add(&seen);
                        }
                    }
                    Taken::Kept(kept) => scan.scan_kept(job, kept)?,
                    Taken::Text(given) => scan.scan_text(job, given)?,
                    // -Index is refused with -AsJob, so the walk builds no
                    // index for the job to write.
                    Taken::Paths(given, opts) => {
                        scan.scan_paths(job, &given, &opts)?;
                    }
                }
            }
            crate::notes::write(job)?;
            scan.finish(job)
        })?;
        ps.write_object(&job)
    }
}

impl Cmdlet for SelectTrexMatch {
    fn begin(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        self.in_job = ps.as_job()?;
        if self.in_job && (self.follow || self.index) {
            return Err(arg_err(
                "TrexAsJob",
                "-AsJob takes no -Follow or -Index: a followed file never ends, so its job would not, and -Index asks before it writes each index, which a job cannot; New-TrexIndex -AsJob writes an index in a job",
            ));
        }
        self.started = Some(std::time::Instant::now());
        let asked = raw_read_of(self.bytes, self.decode, &self.library)?;
        let (sc, raw) = Scanning::of(ps, &self.pattern, &self.pattern_file, &self.library, asked)?;
        self.raw_read = raw;
        let written = self.written(&sc)?;
        self.window = crate::window::select_of(self.head, self.tail, &self.lines)?;
        if self.index && (self.window.is_some() || self.follow) {
            return Err(arg_err(
                "TrexIndex",
                "-Index summarizes whole files, and -Head, -Tail, -Lines and -Follow read part of each",
            ));
        }
        if self.index && raw.is_some() {
            return Err(arg_err(
                "TrexIndex",
                "-Bytes takes no -Index; an index is made from the text of each file, and -Bytes reads the file's own bytes",
            ));
        }
        let format_longest = matches!(&written, Written::Format(t) if t.reads_longest());
        if self.longest_end
            && (written.summarizes() || self.not_match || matches!(written, Written::Raw | Written::Passthru))
        {
            return Err(arg_err(
                "TrexLongestEnd",
                "-LongestEnd writes each match's longest end on its report, and takes no -Raw, -Quiet, -Count, -CountMatches, -FilesWithMatches, -FilesWithoutMatch, -NotMatch or -Passthru",
            ));
        }
        if format_longest && self.not_match {
            return Err(arg_err(
                "TrexLongestEnd",
                "-NotMatch writes the lines no match touches, so no longest end is there for -Format writing ${longest_end} or ${0:longest} to read",
            ));
        }
        if self.follow && (self.longest_end || format_longest) {
            return Err(arg_err(
                "TrexFollow",
                "a followed file never ends, so no match's longest end is ever known; -Follow takes no -LongestEnd, and no ${longest_end} or ${0:longest} in -Format",
            ));
        }
        if self.follow {
            if self.window.is_some_and(|w| !w.runs_to_end()) {
                return Err(arg_err(
                    "TrexFollow",
                    "-Follow scans what a file gains past the part read, and -Head or a -Lines range with a last line ends before the file does; follow a -Tail, a -Lines range with no last line, or the whole file",
                ));
            }
            if self.not_match
                || !self.context.is_empty()
                || self.stats
                || self.explain
                || written.summarizes()
                || matches!(written, Written::Passthru)
            {
                return Err(arg_err(
                    "TrexFollow",
                    "a followed file never ends, so -Follow writes each match as it is found and takes no report written once the input ends or read around a match: -NotMatch, -Context, -Stats, -Explain, -Quiet, -Count, -CountMatches, -FilesWithMatches, -FilesWithoutMatch or -Passthru",
                ));
            }
            if self.dual_grain || self.chunk_size.is_some() || self.backend == Some(Backend::Gpu) {
                return Err(arg_err(
                    "TrexFollow",
                    "a followed file is scanned as it grows by the stream scanner on the CPU, and takes no -Backend Gpu, -DualGrain or -ChunkSize",
                ));
            }
        }
        if self.keep_count && !self.follow {
            return Err(arg_err(
                "TrexKeepCount",
                "-KeepCount keeps a followed file's -MaxCount count when it is truncated, replaced or removed, and takes -Follow",
            ));
        }
        if self.keep_count && self.max_count.is_none() {
            return Err(arg_err("TrexKeepCount", "-KeepCount keeps the count -MaxCount caps, and no -MaxCount was given"));
        }
        let defined = if self.record.is_some() || self.record_start.is_some() || self.record_span.is_some() {
            Some(record_unit(ps, &self.record, &self.record_start, &self.record_span, &self.library, raw)?)
        } else {
            None
        };
        let around = self.around_asked(defined.as_ref())?;
        if around.any() && !matches!(written, Written::Matches | Written::Text) {
            return Err(arg_err(
                "TrexContext",
                "-Context adds lines to each Trex.Match or to the -Color report, and takes no -Raw, -Format, -Json, -Passthru, -Quiet, -Count, -CountMatches, -FilesWithMatches or -FilesWithoutMatch",
            ));
        }
        if self.explain
            && (self.not_match || !matches!(written, Written::Matches | Written::Format(_) | Written::Json | Written::Text))
        {
            return Err(arg_err(
                "TrexExplain",
                "-Explain says what each match is made of, in a Trex.Match, a -Format line, a -Json object or the -Color report, and takes no -NotMatch, -Raw, -Passthru, -Quiet, -Count, -CountMatches, -FilesWithMatches or -FilesWithoutMatch",
            ));
        }
        if self.not_match && matches!(written, Written::Json | Written::Passthru) {
            return Err(arg_err(
                "TrexReport",
                "-NotMatch writes the lines no match touches, as Trex.Match objects or with -Color as text, and takes no -Json or -Passthru",
            ));
        }
        if !self.color && !self.passthru && (self.color_depth.is_some() || !self.colors.is_empty()) {
            return Err(arg_err(
                "TrexColor",
                "-ColorDepth and -Colors paint what -Color and -Passthru write; give one of them",
            ));
        }
        if !self.json && (self.value_spelling.is_some() || self.duration_unit.is_some()) {
            return Err(arg_err("TrexValues", "-ValueSpelling and -DurationUnit say how -Json writes a value; give -Json"));
        }
        if matches!(written, Written::Text | Written::Passthru) {
            self.painter = Some(self.painter_of()?);
        }
        self.piped = bool::from_ps(&ps.invocation()?.get("ExpectingInput")?)?;
        let context_reads_it = self.context.iter().any(|side| side.trim() == "record");
        if defined.is_some()
            && !context_reads_it
            && self.window.is_none()
            && !(matches!(written, Written::Count) || (self.not_match && written.summarizes()))
        {
            return Err(arg_err(
                "TrexRecordUnit",
                "-Record, -RecordStart and -RecordSpan say what -Count counts as a record, what -Context record adds and what -Head, -Tail and -Lines count, and under -NotMatch what -CountMatches, -Quiet and the file lists read",
            ));
        }
        self.records = defined;
        self.around = around;
        // The entry default, as the `trex` command applies it: where -Record,
        // -RecordStart and -RecordSpan name no unit, or name the entry, an
        // input that reads as a log whose entries run several lines takes
        // its entries for its records in every report that reads records:
        // -Count, -NotMatch, -Passthru and -Context. -NotMatch writes the
        // records no match touches, so it reads every input's entries; the
        // others read those of an input holding a match.
        let reads_records =
            matches!(written, Written::Count | Written::Passthru) || self.not_match || self.around.any();
        let entry_unit = matches!(self.records, None | Some(trex::records::RecordUnit::Entry));
        self.entries = match (entry_unit && reads_records, self.not_match) {
            (false, _) => EntriesWanted::No,
            (true, true) => EntriesWanted::Always,
            (true, false) => EntriesWanted::WhereMatched,
        };
        if self.descending && self.sort.is_none() {
            return Err(arg_err("TrexSort", "-Descending reverses the order -Sort names; give -Sort"));
        }
        if self.single_match && matches!(sc, Scanning::One(_)) {
            return Err(arg_err(
                "TrexSingleMatch",
                "-SingleMatch keeps the first match of each pattern of a set; give several patterns or -PatternFile",
            ));
        }
        let backend = self.backend.unwrap_or(Backend::Auto);
        let mut modes = Vec::new();
        if backend == Backend::Gpu {
            modes.push("-Backend Gpu");
        }
        if self.dual_grain {
            modes.push("-DualGrain");
        }
        if self.chunk_size.is_some() {
            modes.push("-ChunkSize");
        }
        if let [a, b, ..] = modes.as_slice() {
            return Err(arg_err("TrexEngine", format!("{a} and {b} each say how the scan runs; give one")));
        }
        if matches!(sc, Scanning::Set(_)) && !modes.is_empty() {
            return Err(arg_err(
                "TrexEngine",
                "a set's patterns scan over one lex on the CPU engines and take no -Backend Gpu, -DualGrain or -ChunkSize",
            ));
        }
        if self.chunk_size == Some(0) {
            return Err(arg_err("TrexEngine", "-ChunkSize is a count of bytes, 1 or more"));
        }
        self.engine = Engine {
            backend: backend.trex(),
            dual_grain: self.dual_grain,
            chunk_size: self.chunk_size.map(|n| n as usize),
        };
        self.written = written;
        self.scanning = Some(sc);
        // The trace is the process's, so what an earlier call left in it is
        // cleared before this one keeps its own rungs and lexing time.
        if self.stats || self.reads_why() {
            trex::trace::clear();
            self.recording = Some(trex::trace::Recording::start());
        }
        Ok(())
    }

    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        if let Some(array) = &self.input_bytes {
            if self.in_job {
                self.gathered.push(Taken::Bytes(array.clone()));
                return Ok(());
            }
            if let Some(seen) = self.bytes_seen(ps, array)? {
                self.totals.add(&seen);
            }
            return Ok(());
        }
        if let Some(kept) = crate::input::given(&self.input)? {
            if self.in_job {
                self.gathered.push(Taken::Kept(kept));
                return Ok(());
            }
            return self.scan_kept(ps, kept);
        }
        if self.path.is_empty() && self.literal_path.is_empty() {
            if self.piped && !self.per_string {
                return self.join(ps);
            }
            let handed = crate::remembered::Handed::of(&self.input_object, &self.piped_line);
            let given = crate::remembered::given_or_read(&None, "InputObject", handed)?;
            if self.in_job {
                self.gathered.push(Taken::Text(given));
                return Ok(());
            }
            return self.scan_text(ps, given);
        }
        let (given, literal) = if self.literal_path.is_empty() { (&self.path, false) } else { (&self.literal_path, true) };
        let opts = self.walk_options()?;
        // Wildcards expand here: only the pipeline's thread reads the
        // provider, and a job's cannot.
        let named = resolved(ps, given, literal)?;
        if self.in_job {
            self.gathered.push(Taken::Paths(named, opts));
            return Ok(());
        }
        let building = self.scan_paths(ps, &named, &opts)?;
        for index in &building {
            let root = index.root().to_path_buf();
            if !ps.should_process(&root.join(trex::index::INDEX_FILE).display().to_string(), "Write the index")? {
                continue;
            }
            index
                .save(&root)
                .map_err(|e| crate::common::write_err("TrexIndexWrite", &root.join(trex::index::INDEX_FILE).display().to_string(), &e))?;
            ps.verbose(&format!("{}: indexed {} files; later scans of this tree prune with it", root.display(), index.len()))?;
        }
        Ok(())
    }

    fn end(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        if self.in_job {
            return self.scan_in_job(ps);
        }
        crate::notes::write(ps)?;
        if self.follow {
            return self.follow_files(ps);
        }
        self.finish(ps)
    }
}

/// Tells whether a TREX pattern matches text or the files named.
///
/// With several inputs the answer is whether any of them matched, and with
/// several patterns whether any of them did. -Head, -Tail and -Lines test
/// only the first lines of each input, its last, or a range of them,
/// counted in records of -Record where it names one; a match counts only if
/// it is wholly inside. -First and -Last are -Head and -Tail.
///
/// -Bytes reads each pattern as a regular expression, as Select-TrexMatch's
/// does, and -InputBytes reads a byte[] as a file holding those bytes is read.
///
/// # Examples
/// Test-TrexMatch '\E' 'ping bob@x.com'
/// 'a', 'bob@x.com' | Test-TrexMatch '\E'
/// Test-TrexMatch -PatternFile ./secrets.trex -Path ./src
/// Test-TrexMatch '"ERROR"' -Path ./app.log -Tail 100
/// Test-TrexMatch -Bytes '\xFF\xD8\xFF' -Path ./photo.jpg
#[cmdlet(verb = "Test", noun = "TrexMatch", alias = "Test-TxMatch", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/matching/#test-trexmatch", default_parameter_set = "Piped", output = ["System.Boolean"])]
#[derive(Default)]
pub struct TestTrexMatch {
    /// The patterns: TREX source text or Trex.Pattern objects.
    #[param(position = 0)]
    pub pattern: Vec<PsObject>,
    /// A pattern file whose members are tested as one set. Text to test
    /// beside it is piped in or named with -InputObject, since a first
    /// argument by position is read as -Pattern.
    #[param]
    pub pattern_file: Option<String>,
    /// The text to test; each string piped in is tested on its own.
    #[param(mandatory, position = 1, set = "Text", attribute(type = "System.Management.Automation.AllowEmptyStringAttribute"))]
    pub input_object: PsString,
    /// A string piped in, read as the text -InputObject takes.
    #[param(mandatory, set = "Piped", value_from_pipeline, dont_show, allow_empty_string)]
    pub piped_line: String,
    /// A Trex.Input from New-TrexInput to test, read in place as the string
    /// it was made from; each input piped in is tested on its own.
    #[param(mandatory, position = 1, set = "Input", value_from_pipeline)]
    pub input: Option<PsProxy<crate::input::TrexInput>>,
    /// Files to test; wildcards expand.
    #[param(mandatory, set = "Path", supports_wildcards)]
    pub path: Vec<String>,
    /// A byte[] to test, read as a file holding those bytes is read. Name
    /// this parameter: piping an array reads each byte as the text of a
    /// number.
    #[param(mandatory, set = "InputBytes", allow_empty_collection)]
    pub input_bytes: Option<Vec<u8>>,
    /// Reads every pattern given as text as a regular expression, which
    /// matches anywhere in the input and reads a file as its own bytes, a
    /// byte order mark among them, binary or not.
    #[param]
    pub bytes: bool,
    /// With -Bytes, reads a file decoded, as the scan of a TREX pattern reads
    /// one, in place of its own bytes.
    #[param]
    pub decode: bool,
    /// The atoms a source-text pattern is compiled against, in place of the
    /// session's.
    #[param]
    pub library: Option<PsProxy<TrexLibrary>>,
    /// Tests the first this many lines of each input, or records of -Record,
    /// reading a file no further.
    #[param(alias = ["First"])]
    pub head: Option<u32>,
    /// Tests the last this many lines of each input, or records of -Record,
    /// reading a file backward from its end.
    #[param(alias = ["Last"])]
    pub tail: Option<u32>,
    /// Tests a range of lines, or records of -Record, counted from one:
    /// `"100..200"`, `"100.."`, `"..200"`, `"7"`, or PowerShell's `100..200`.
    #[param]
    pub lines: Option<PsObject>,
    /// What -Head, -Tail and -Lines count: a line when absent, or a unit
    /// Find-TrexRecord reads, such as `paragraph` or `block`.
    #[param]
    pub record: Option<String>,
    scanning: Option<Scanning>,
    matched_any: bool,
    part: crate::window::Part,
}

impl Cmdlet for TestTrexMatch {
    fn begin(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let asked = raw_read_of(self.bytes, self.decode, &self.library)?;
        let (sc, raw) = Scanning::of(ps, &self.pattern, &self.pattern_file, &self.library, asked)?;
        self.scanning = Some(sc);
        self.part = crate::window::Part::of(self.head, self.tail, &self.lines, &self.record)?.under(raw);
        Ok(())
    }

    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let Some(sc) = &self.scanning else {
            return Ok(());
        };
        if let Some(array) = &self.input_bytes {
            let Some(read) = self.part.of_array(array, false)? else {
                return ps.warning(crate::common::BINARY_ARRAY_NOTICE);
            };
            self.matched_any |= sc.is_match(&read.bytes);
            return Ok(());
        }
        if self.path.is_empty() {
            let read = self.part.of_given(crate::remembered::Handed::of(&self.input_object, &self.piped_line), &self.input)?;
            self.matched_any |= sc.is_match(&read.bytes);
            return Ok(());
        }
        let opts = walk_under(trex::files::WalkOptions::default(), self.part.raw, false);
        let named = resolved(ps, &self.path, false)?;
        let mut walk = walk_of(ps, &named, &opts)?;
        while let Some(source) = next_file(ps, &mut walk)? {
            if source == trex::files::Source::Stdin {
                continue;
            }
            match self.part.read(&source, source.is_named_part(), false) {
                Ok(Some(read)) => self.matched_any |= sc.is_match(&read.bytes),
                Ok(None) => warn_unread(ps, &source, &named, crate::common::binary_file_notice)?,
                Err(e) => ps.write_error(&crate::common::going_on(e))?,
            }
        }
        Ok(())
    }

    fn end(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        crate::notes::write(ps)?;
        ps.write(self.matched_any)
    }
}
