//! The scan, rewrite, redact and aggregation commands over one input or
//! many: a file, `-` for the standard input, a directory walked under ignore
//! rules, or the standard input when no path is given at all.
//!
//! One input reports the span and its text per match. Many inputs, or a
//! directory, or `-H`, prefix each match with `path:line:col:`, and `-A`, `-B`
//! and `-C` print the lines around a match's first line as `path-line-`
//! context. The files are read and scanned across the cores and reported in
//! path order; an error reading one is reported and the rest are still
//! scanned.

use std::process::ExitCode;

use trex::files::{LineIndex, Source, Walk, WalkOptions, is_binary, read_source};
use trex::records::{Quantifier, Query, RecordHit};
use trex::report::{Explaining, Members};
use trex::stats::ScanStats;

use crate::cli_window::{Part, Piece, Restrict, Windowing, edits_within, read_part, read_part_to_search};

/// The lines of context a dry run's diff shows around each change where
/// `-C` names no other number.
pub(crate) const DIFF_CONTEXT: usize = 3;

/// A number a flag takes.
fn count_arg(flag: &str, value: Option<&String>) -> Result<usize, String> {
    let Some(v) = value else {
        return Err(format!("{flag} needs a number"));
    };
    if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("{flag} needs a number, not {v:?}"));
    }
    let mut n = 0usize;
    for b in v.bytes() {
        n = n
            .checked_mul(10)
            .and_then(|n| n.checked_add(usize::from(b - b'0')))
            .ok_or_else(|| format!("{flag} {v} is too large"))?;
    }
    Ok(n)
}

/// What one input came to.
enum Outcome {
    /// The tree's index says no pattern can match here, so it was never
    /// opened.
    Skipped,
    /// Not read yet.
    Pending,
    /// Held a NUL byte and `--binary` was not given.
    Binary,
    /// Could not be read.
    Failed(String),
    /// Read and scanned; the input is the part a window took, starting at
    /// `byte_base` after `line_base` lines of the whole where each was
    /// counted; the members are which set member made each match, parallel
    /// to the matches and empty for a scan of one pattern; the route is the
    /// rung that answered, kept only when the report explains its matches;
    /// the entries are what the scan read of the input's log entries, for
    /// the entry default; the longest ends are each match's, parallel to the
    /// matches, where the report writes them.
    Scanned {
        input: Vec<u8>,
        byte_base: Option<usize>,
        line_base: Option<usize>,
        matches: Vec<trex::Match>,
        members: Vec<usize>,
        route: String,
        entries: EntriesRead,
        longest: Option<Vec<usize>>,
    },
    /// Read and asked only whether anything matched, for a report that wants
    /// no more than that. The matches were never collected, so nothing here
    /// can report how many there were.
    Answered { any: bool },
    /// Read and asked a record-level query: the records that qualify.
    Queried { input: Vec<u8>, byte_base: Option<usize>, line_base: Option<usize>, hits: Vec<RecordHit> },
}

impl Outcome {
    /// Whether the input has a match, or a record that qualifies.
    fn has_match(&self) -> bool {
        match self {
            Outcome::Scanned { matches, .. } => !matches.is_empty(),
            Outcome::Answered { any } => *any,
            Outcome::Queried { hits, .. } => !hits.is_empty(),
            Outcome::Skipped | Outcome::Pending | Outcome::Binary | Outcome::Failed(_) => false,
        }
    }
}

/// The backend a command's scan of one input runs on: the device where `--gpu`
/// forces it, and otherwise the CPU engine, the library's rule for a scan of
/// bytes, so a command starts no device and times no placement in its own
/// process. A scan a resident answers reaches the device by the route the
/// resident's rounds chose for a file it keeps.
fn command_backend(backend: trex::Backend) -> trex::Backend {
    match backend {
        trex::Backend::Gpu => trex::Backend::Gpu,
        trex::Backend::Auto | trex::Backend::Cpu => trex::Backend::Cpu,
    }
}

/// Write `bytes` to `out` a piece at a time, since one write of more than the
/// system takes at once fails where a piece of it would not, as a rewrite of
/// an input past 4 GiB writes.
fn write_in_pieces(out: &mut impl std::io::Write, bytes: &[u8]) -> std::io::Result<()> {
    for piece in bytes.chunks(1 << 24) {
        out.write_all(piece)?;
    }
    Ok(())
}

/// `input` with `edits` applied, in order, written to `out` as it is made and
/// flushed: the bytes between the edits are written from `input` itself, so
/// the edited input is never built whole beside it.
fn write_edited(out: &mut impl std::io::Write, input: &[u8], edits: &[trex::files::Edit]) -> std::io::Result<()> {
    let mut cursor = 0;
    for e in edits {
        write_in_pieces(out, &input[cursor..e.start])?;
        out.write_all(&e.replacement)?;
        cursor = e.end;
    }
    write_in_pieces(out, &input[cursor..])?;
    out.flush()
}

/// Scan `input` the way the flags ask, returning matches with their
/// registers resolved; under `lists`, with every binding a register made
/// under a repetition, which the report reads. Beside them, the input's log
/// entries where `entries` reads them: over the default lex the scan read
/// the input through where it read a whole one, else over a lex of their
/// own.
#[allow(clippy::too_many_arguments)]
fn scan_one(
    pattern: &trex::ast::Pattern,
    input: &[u8],
    shapes: &trex::ShapeSet,
    backend: trex::Backend,
    dual_grain: bool,
    chunk_size: Option<usize>,
    say: bool,
    lists: bool,
    take: Option<usize>,
    entries: EntriesWanted,
) -> (Vec<trex::Match>, EntriesRead) {
    let own = |matched: bool| if entries.reads(matched) { trex::measured::log_entries(input) } else { Ok(None) };
    // Past the 4 GiB a span can address, every match comes from a stream that
    // reports usize offsets, lexed under the declared shapes whichever engine
    // the flags name, and the input's log entries are not read.
    if input.len() > u32::MAX as usize {
        let matches = trex::streaming::captures_streamed(pattern, input, shapes, lists, take);
        if entries.reads(!matches.is_empty()) {
            crate::out::say!(
                "trex: an input of {} bytes is past the 4 GiB its log entries are read within, so its records are its lines",
                input.len()
            );
        }
        return (matches, Ok(None));
    }
    // Declared shapes and kinds decide token boundaries, as a library kind
    // does, so they take the lexing path that knows about them. The pipeline
    // modes below lex for themselves and do not carry a shape set.
    if !shapes.is_empty() || !pattern.library_kinds().is_empty() {
        let spans = trex::scan_with_shapes(pattern, input, shapes);
        let read = own(!spans.is_empty());
        let matches = if lists {
            trex::captures_with_shapes_and_lists(pattern, input, shapes, &spans)
        } else {
            trex::captures_with_shapes(pattern, input, shapes, &spans)
        };
        return (matches, read);
    }
    // A forced `--gpu` takes precedence; otherwise the explicit pipeline
    // modes (`--dual-grain`, `--chunk-size`) win, and the plain whole-input
    // scan runs on the CPU engine by its gates, under `--cpu` / `--nogpu` and
    // under the automatic backend alike. All return the same matches.
    let engine = trex::Engine { backend: command_backend(backend), dual_grain, chunk_size };
    let (spans, read) = match take {
        // A report that prints at most `n` matches walks only that far. The
        // cursor stops where the take does, so the rest of the input is never
        // scanned; a whole-input scan would find every match and then throw
        // all but the first `n` away.
        //
        // Only the plain path takes this. The device and chunked paths scan
        // a whole input by construction, and a shaped scan lexes first, so
        // neither has a walk to stop early.
        Some(n) if backend != trex::Backend::Gpu && !dual_grain && chunk_size.is_none() => {
            let spans: Vec<trex::Span> = trex::find_iter(pattern, input).take(n).collect();
            let read = own(!spans.is_empty());
            (spans, read)
        }
        _ if entries == EntriesWanted::No => {
            let (m, ran) = trex::scan_engine(pattern, input, &engine);
            if say {
                say_what_ran(ran, m.len());
            }
            (m, Ok(None))
        }
        _ => {
            let (m, ran, read) = trex::scan_engine_entries(pattern, input, &engine, entries == EntriesWanted::Always);
            if say {
                say_what_ran(ran, m.len());
            }
            (m, read)
        }
    };
    // A scan reports spans; the registers a binding pattern bound are
    // resolved over them here, once, for the report.
    let matches = if lists { trex::captures_with_lists(pattern, input, &spans) } else { trex::captures(pattern, input, &spans) };
    (matches, read)
}

/// The spans of `pattern` in `input` read through `reading`, the scan's token
/// reading a resident keeps of the file, where the scan runs on the cores' routes
/// with no records read and the reading answers; `None` leaves the scan to its own
/// routes. A caller asking `first_only` has its answer at the first match.
fn reading_spans(
    pattern: &trex::ast::Pattern,
    input: &[u8],
    reading: &trex::lattice::Pyramid<trex::lattice::tokens::TokenPresence>,
    how: ScanHow,
    first_only: bool,
) -> Option<Vec<trex::Span>> {
    if how.backend == trex::Backend::Gpu || how.dual_grain || how.chunk_size.is_some() || how.take.is_some() || how.entries != EntriesWanted::No {
        return None;
    }
    let spans = trex::prefilter::reading_window_spans(pattern, input, reading, first_only)?;
    trex::trace::rung("scan", "the scan's token reading's windows", input.len());
    Some(spans)
}

/// Whether a scan run as `how` can take the routes of a held file: the automatic
/// backend with no pipeline mode, every match collected, no records read.
fn held_routes_open(how: ScanHow) -> bool {
    how.backend == trex::Backend::Auto && !how.dual_grain && how.chunk_size.is_none() && how.take.is_none() && how.entries == EntriesWanted::No
}

/// The spans of `pattern` in `input`, a file a resident keeps with `lattice`,
/// by the fixed order: the lattice by its gates.
fn scan_held(pattern: &trex::ast::Pattern, input: &[u8], lattice: &std::sync::Arc<trex::lattice::Lattice>) -> Vec<trex::Span> {
    let spans = trex::scan_in(pattern, &trex::lattice::Input::with(input, std::sync::Arc::clone(lattice)));
    trex::trace::rung("scan", "the file's lattice", input.len());
    spans
}

/// What a forced device scan says on the standard error when the device could
/// not take it and the CPU ran it.
const DEVICE_DECLINED: &str =
    "gpu: not applicable (pattern outside device subset, no device, or built without --features gpu); using CPU";

/// What a scan through an engine ran, on the standard error so a report on
/// the standard output stays clean; a chunked scan and a plain routed one
/// say nothing.
fn say_what_ran(ran: trex::Ran, matches: usize) {
    match ran {
        trex::Ran::Device => crate::out::say!("gpu: device scan ({matches} matches)"),
        trex::Ran::DeviceDeclined => crate::out::say!("{DEVICE_DECLINED}"),
        trex::Ran::DualGrain(timing) => crate::out::say!(
            "dual-grain: {} chunks; byte grain busy {:.2} ms, token grain busy {:.2} ms, wall {:.2} ms; overlap >= {:.2} ms ({})",
            timing.chunks,
            timing.producer_busy.as_secs_f64() * 1000.0,
            timing.consumer_busy.as_secs_f64() * 1000.0,
            timing.wall.as_secs_f64() * 1000.0,
            timing.overlap().as_secs_f64() * 1000.0,
            if timing.overlapped() { "grains overlapped in time" } else { "no overlap measured" },
        ),
        trex::Ran::Routed(trex::BackendUsed::Split) => {
            crate::out::say!("auto: split across the cores and the GPU device ({matches} matches)");
        }
        trex::Ran::Chunked | trex::Ran::Routed(_) => {}
    }
}

/// Say what the scan `--gpu` forced on a rewrite ran, as a rewrite to the
/// standard output says it, once a run however many files it reads: `told`
/// records that it was said.
fn tell_ran(told: &std::sync::atomic::AtomicBool, ran: Option<trex::Ran>) {
    let say = |line: &str| {
        if !told.swap(true, std::sync::atomic::Ordering::Relaxed) {
            crate::out::say!("{line}");
        }
    };
    match ran {
        Some(trex::Ran::DeviceDeclined) => say(DEVICE_DECLINED),
        Some(trex::Ran::Device) => say("gpu: device-matched rewrite"),
        _ => {}
    }
}

/// Refuse a flag that only a review reads, given without `--interactive`.
fn review_flags(command: &str, interactive: bool, explain: bool, show_skipped: bool) -> Result<(), String> {
    if interactive {
        return Ok(());
    }
    if show_skipped {
        return Err(format!(
            "trex {command}: --show-skipped lists the changes a template answer skipped, which only --interactive gives"
        ));
    }
    if explain {
        return Err(format!(
            "trex {command}: --explain puts a scan's explanation under each change --interactive asks about; give --interactive"
        ));
    }
    Ok(())
}

/// Refuse `--keep-count` where it keeps nothing: without `--follow`, which
/// is the only edit that meets a truncated file, or without `-m`.
fn count_flags(command: &str, windowing: &Windowing, count: crate::cli_follow::EditCount) -> Result<(), String> {
    if count.keep_count && !windowing.follow {
        return Err(format!(
            "trex {command}: --keep-count keeps a followed file's -m count when it is truncated, replaced or removed, and takes --follow"
        ));
    }
    if count.keep_count && count.max_count.is_none() {
        return Err(format!("trex {command}: --keep-count keeps the count -m caps, and no -m was given"));
    }
    Ok(())
}

/// The indexes a scan of these paths may consult: one per directory named
/// on the command line that holds one, in the order given.
///
/// A file is answered by the first index whose root contains it. A path
/// named outright rather than walked is scanned whatever any index says,
/// as a glob does not filter one either: naming a file is asking for it.
pub(crate) struct Indexes {
    trees: Vec<trex::index::Index>,
}

impl Indexes {
    /// The indexes found under the directories among `paths`, or none where
    /// the scan was told to read none. An index this program cannot read is
    /// named on the error output, and its tree is scanned without one.
    fn found(paths: &[String], read_them: bool) -> Indexes {
        let mut trees = Vec::new();
        if read_them {
            for path in paths {
                let dir = std::path::Path::new(path);
                if !dir.is_dir() {
                    continue;
                }
                match trex::index::Index::load(dir) {
                    Some(index) => trees.push(index),
                    None if dir.join(trex::index::INDEX_FILE).is_file() => {
                        crate::out::say!(
                            "trex: this version cannot read the index of {path}, so it scans every file; run trex index {path} to write a new one"
                        );
                    }
                    None => {}
                }
            }
        }
        Indexes { trees }
    }

    /// Whether every one of `patterns` certainly cannot match `path`, so the
    /// file need not be opened.
    fn refuses(&self, patterns: &[&trex::ast::Pattern], path: &Source) -> bool {
        let Source::File(path) = path else {
            return false;
        };
        self.trees.iter().any(|t| t.refuses_every(patterns, path))
    }
}

/// What a scan runs: one pattern, or the set `--patterns` names, whose
/// every match carries the member that made it.
pub(crate) enum Scanning {
    One(trex::ast::Pattern),
    Set(Box<trex::PatternSet>),
}

impl Scanning {
    /// The set, where the scan runs one.
    pub(crate) fn set(&self) -> Option<&trex::PatternSet> {
        match self {
            Scanning::One(_) => None,
            Scanning::Set(set) => Some(set.as_ref()),
        }
    }

    /// The pattern member `i` is: the one pattern, or the set's member.
    pub(crate) fn pattern(&self, i: usize) -> &trex::ast::Pattern {
        match self {
            Scanning::One(p) => p,
            Scanning::Set(set) => &set.patterns()[i],
        }
    }

    /// The registers a report's template may write and the kind each binds: the
    /// pattern's, or every member's in member order, each once, so `${1}`
    /// counts through the set's registers as it counts through one pattern's.
    ///
    /// Across a set, a name two members bind on different kinds has no one
    /// kind and reports `None`: the same register would otherwise carry a
    /// value read as one kind for matches of the other.
    pub(crate) fn capture_kinds(&self) -> Vec<(String, Option<trex::token::TokenKind>)> {
        match self {
            Scanning::One(p) => p.capture_kinds(),
            Scanning::Set(set) => set.capture_kinds(),
        }
    }

    /// Whether any pattern binds a register under a repetition.
    fn has_list_registers(&self) -> bool {
        match self {
            Scanning::One(p) => p.has_list_registers(),
            Scanning::Set(set) => set.patterns().iter().any(trex::ast::Pattern::has_list_registers),
        }
    }

    /// Whether any pattern names a library kind, which only a lex under the
    /// library's shapes produces.
    fn names_library_kinds(&self) -> bool {
        match self {
            Scanning::One(p) => !p.library_kinds().is_empty(),
            Scanning::Set(set) => set.patterns().iter().any(|p| !p.library_kinds().is_empty()),
        }
    }

    /// The patterns an index is asked about: the one pattern, or every
    /// member of the set, since a file is skipped only where none can match.
    pub(crate) fn patterns(&self) -> Vec<&trex::ast::Pattern> {
        match self {
            Scanning::One(p) => vec![p],
            Scanning::Set(set) => set.patterns().iter().collect(),
        }
    }
}

/// How a scan runs beyond the pattern: the backend and pipeline modes it is
/// routed through, whether it says which route it took, whether it keeps
/// every binding under a repetition, and whether a set stops each member at
/// its first match.
#[derive(Clone, Copy)]
pub(crate) struct ScanHow {
    pub(crate) backend: trex::Backend,
    pub(crate) dual_grain: bool,
    pub(crate) chunk_size: Option<usize>,
    pub(crate) say: bool,
    pub(crate) lists: bool,
    pub(crate) single: bool,
    /// At most this many matches, where the report prints no more and the
    /// path it takes can stop early. Absent for every other report.
    pub(crate) take: Option<usize>,
    /// Which inputs the scan reads the log entries of, the records the entry
    /// default gives a report that reads records.
    pub(crate) entries: EntriesWanted,
}

/// Which inputs a scan reads the log entries of: none, those holding a
/// match, or every one, for a report that prints the records no match
/// touches.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntriesWanted {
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

/// What a scan read of its input's log entries: the entries, `None` where it
/// read none or the input reads as no log of several-line entries, or the
/// reading's error.
pub(crate) type EntriesRead = Result<Option<trex::measured::LogEntries>, String>;

/// The records the entry default gives `input` from `read`, what its scan
/// read of its entries: each line before the first entry, then each entry,
/// or `None` where its records stay its lines. A reading that failed is
/// reported, under `name` where the input has one, the input keeps its
/// lines, and the flag beside the records says it failed.
fn entry_records(input: &[u8], read: EntriesRead, name: Option<&str>) -> (Option<Vec<(usize, usize)>>, bool) {
    match read {
        Ok(entries) => (entries.map(|e| e.records(input)), false),
        Err(why) => {
            match name {
                Some(name) => crate::out::say!("trex: {name}: the lines were not read as a log: {why}"),
                None => crate::out::say!("trex: the lines were not read as a log: {why}"),
            }
            (None, true)
        }
    }
}

/// Scan `input` under what the scan runs: the one pattern the way the flags
/// ask, or the set's members over one lex, resolved to matches in position
/// order with the member that made each beside it, and the input's log
/// entries where `how` reads them.
pub(crate) fn scan_found(
    scanning: &Scanning,
    input: &[u8],
    shapes: &trex::ShapeSet,
    how: ScanHow,
) -> (Vec<trex::Match>, Vec<usize>, EntriesRead) {
    match scanning {
        Scanning::One(p) => {
            let (matches, read) =
                scan_one(p, input, shapes, how.backend, how.dual_grain, how.chunk_size, how.say, how.lists, how.take, how.entries);
            (matches, Vec::new(), read)
        }
        Scanning::Set(set) => {
            let found = if how.single { set.first_matches(input, how.lists) } else { set.scan_matches(input, how.lists) };
            let (members, matches): (Vec<usize>, Vec<trex::Match>) = found.into_iter().unzip();
            let read = if how.entries.reads(!matches.is_empty()) { trex::measured::log_entries(input) } else { Ok(None) };
            (matches, members, read)
        }
    }
}

/// The longest end of each of `matches`, the matches [`scan_found`] gave in
/// the order it gave them, with the members beside them, whichever of them a
/// flag kept.
fn longest_found(
    scanning: &Scanning,
    input: &[u8],
    shapes: &trex::ShapeSet,
    matches: &[trex::Match],
    members: &[usize],
) -> Vec<usize> {
    match scanning {
        Scanning::One(p) => trex::longest_ends_with_shapes(p, input, shapes, matches),
        Scanning::Set(set) => set.longest_ends(input, members, matches),
    }
}

/// Explainers for the patterns whose matches a report prints: the one
/// pattern, or every member of the set with a match.
fn explaining_over<'a>(
    scanning: &'a Scanning,
    input: &'a [u8],
    shapes: &trex::ShapeSet,
    members: Option<Members<'_>>,
    route: &'a str,
) -> Explaining<'a> {
    let count = scanning.set().map_or(1, trex::PatternSet::len);
    Explaining::over(count, |i| scanning.pattern(i), input, shapes, members, route)
}

/// The lines an explanation adds under a match, as
/// [`trex::report::explanation_lines`] writes them.
fn print_explanation(e: &trex::explain::Explanation) {
    for line in trex::report::explanation_lines(e) {
        crate::out::line(&line);
    }
}

/// The one-input report, as [`trex::report::human_report_with`] writes it, the
/// offsets the ones `index` gives.
pub(crate) fn print_human_about(
    input: &[u8],
    matches: &[trex::Match],
    index: &LineIndex,
    painter: &trex::paint::Painter,
    members: Option<Members<'_>>,
    explaining: Option<&Explaining<'_>>,
    longest: Option<&[usize]>,
) {
    trex::report::human_report_with(input, matches, index, painter, members, explaining, longest, &mut |l| {
        crate::out::line(l);
    });
}

/// The one-input JSON report, as [`trex::report::json_report_with`] writes it,
/// the offsets the ones `index` gives.
pub(crate) fn print_json_about(
    input: &[u8],
    matches: &[trex::Match],
    index: &LineIndex,
    members: Option<Members<'_>>,
    explaining: Option<&Explaining<'_>>,
    values: Option<&crate::ValueView<'_>>,
    longest: Option<&[usize]>,
) {
    crate::out::line(&trex::report::json_report_with(input, matches, index, members, explaining, values, longest));
}

/// Declare everything the pattern file at `path` says into `decls`, a
/// directory as every `.trex` file under it in path order, a file imported
/// already read again in place of its earlier import.
pub(crate) fn declare_file(decls: &mut trex::Declarations, path: &str) -> Result<(), String> {
    decls.include(&[path]).map_err(|e| e.to_string())
}

/// Declare what one declaration flag says into `decls`: `--shape`,
/// `--shape-after`, `--kind` and `--let` the pattern file's line their
/// keyword opens, `value` after it, and `--declare` the line `value` is.
/// `value` is the argument after the flag.
pub(crate) fn declare_flag(decls: &mut trex::Declarations, flag: &str, value: Option<&String>) -> Result<(), String> {
    let Some(value) = value else {
        let example = match flag {
            "--declare" => "let pair = \\W \\N",
            "--shape" | "--shape-after" => "ticket = `OPS-\\d{1,6}`",
            _ => "pair = \\W \\N",
        };
        return Err(format!("{flag} needs a declaration, as in '{example}'"));
    };
    let line = match flag {
        "--declare" => value.clone(),
        _ => format!("{} {value}", flag.trim_start_matches('-')),
    };
    decls.declare(&line, None).map_err(|e| e.to_string())
}

/// The flags that make a command's patterns raw searches, and the first flag
/// it was given that declares something for a token pattern.
#[derive(Default)]
struct RawFlags {
    /// `--bytes`: every pattern on the command line or in a file is a raw
    /// search, over the input's own bytes.
    bytes: bool,
    /// `--decode`: a raw search reads its input decoded, as a scan does.
    decode: bool,
    /// The first of `--lib`, `--shape`, `--shape-after`, `--kind`, `--let`
    /// and `--declare` given.
    declared: Option<String>,
}

impl RawFlags {
    /// Note that `flag`, a declaration flag, was given.
    fn declaring(&mut self, flag: &str) {
        self.declared.get_or_insert_with(|| flag.to_string());
    }

    /// What `command` refuses of these flags: `--decode` with no `--bytes`,
    /// and `--bytes` beside a declaration.
    fn refusal(&self, command: &str) -> Option<String> {
        if self.decode && !self.bytes {
            return Some(format!("trex {command}: --decode goes with --bytes; it reads each input as text, as a scan does"));
        }
        let flag = self.declared.as_ref().filter(|_| self.bytes)?;
        Some(format!(
            "trex {command}: --bytes takes no {flag}; a regular expression reads bytes, not tokens, so it cannot use a declaration"
        ))
    }

    /// What a pattern is parsed against: a set of raw searches under
    /// `--bytes`, and what `decls` declares otherwise.
    fn shapes(&self, decls: &trex::Declarations) -> trex::ShapeSet {
        if self.bytes { trex::ShapeSet::raw() } else { decls.set().clone() }
    }

    /// How an input is read: as the bytes it is under `--bytes` with no
    /// `--decode`, and decoded otherwise.
    fn read(&self) -> trex::files::ReadAs {
        if self.bytes && !self.decode { trex::files::ReadAs::Bytes } else { trex::files::ReadAs::Decoded }
    }

    /// Whether an input is read as the bytes it is.
    fn undecoded(&self) -> bool {
        self.read() == trex::files::ReadAs::Bytes
    }
}

/// Which table an aggregation prints.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Aggregate {
    /// Every key with its count, ordered by key.
    CountBy,
    /// Every key with its count, most frequent first.
    Top,
    /// The distinct keys alone, ordered by key.
    Uniq,
}

impl Aggregate {
    fn name(self) -> &'static str {
        match self {
            Aggregate::CountBy => "count-by",
            Aggregate::Top => "top",
            Aggregate::Uniq => "uniq",
        }
    }
}

/// `trex index`: write each named tree's index, so a later scan of it opens
/// only the files that can match.
///
/// The index holds one summary a file - which token kinds its lex made, a
/// filter over its words, the range its numbers span and the range its
/// timestamps span - and a scan of the tree skips any file every one of its
/// patterns is refused by. It is an optimization only: a file the index has
/// not seen or that has changed since is scanned, so an index that is stale
/// or absent costs time and never a match.
pub fn run_index(args: &[String]) -> ExitCode {
    let mut paths: Vec<String> = Vec::new();
    // An index covers the files of a tree, so an archive stays one file.
    let mut walk = WalkOptions { no_open: true, ..WalkOptions::default() };
    let mut list = false;
    let mut i = 0;
    let mut paths_only = false;
    let usage = || {
        format!(
            "usage: trex index DIR... [--list] [-g GLOB]... [--hidden] [--no-ignore]\n  writes {} at each tree's root; --list reports how many files one indexes\n  a DIR that begins with a dash goes after --",
            trex::index::INDEX_FILE
        )
    };
    while i < args.len() {
        match args[i].as_str() {
            path if paths_only || !crate::is_flag(path) => paths.push(path.to_string()),
            "--" => paths_only = true,
            "-h" | "--help" => {
                println!("{}", usage());
                return ExitCode::SUCCESS;
            }
            "--hidden" => walk.hidden = true,
            "--no-ignore" => walk.no_ignore = true,
            "--list" => list = true,
            "-g" | "--glob" => {
                i += 1;
                match args.get(i) {
                    Some(g) => walk.globs.push(g.clone()),
                    None => {
                        crate::out::say!("trex index: -g needs a glob");
                        return ExitCode::FAILURE;
                    }
                }
            }
            flag => return crate::unknown_flag("index", flag),
        }
        i += 1;
    }
    if paths.is_empty() {
        crate::out::say!("{}", usage());
        return ExitCode::FAILURE;
    }
    if let Err(e) = walk.check() {
        crate::out::say!("trex: {e}");
        return ExitCode::FAILURE;
    }
    let mut failed = false;
    for path in &paths {
        let dir = std::path::Path::new(path);
        if !dir.is_dir() {
            crate::out::say!("trex index: {path} is not a directory; an index covers a tree");
            failed = true;
            continue;
        }
        if list {
            match trex::index::Index::load(dir) {
                Some(index) => crate::out::line(&format!(
                    "{}: {} files indexed",
                    dir.join(trex::index::INDEX_FILE).display(),
                    index.len()
                )),
                None => {
                    crate::out::say!("trex index: {path} holds no index this trex wrote");
                    failed = true;
                }
            }
            continue;
        }
        let mut inputs = Walk::new(std::slice::from_ref(path), &walk);
        for e in inputs.errors_found() {
            crate::out::say!("trex: {e}");
            failed = true;
        }
        let mut files: Vec<std::path::PathBuf> = Vec::new();
        while let Some(source) = next_input(&mut inputs, &mut failed) {
            match source {
                Source::File(p) => files.push(p),
                // An index covers the files of a tree; a member of an archive
                // is read through its archive each time.
                Source::Stdin | Source::Member { .. } => {}
            }
        }
        let index = trex::index::Index::build(dir, &files);
        match index.save(dir) {
            Ok(()) => crate::out::line(&format!("{path}: {} files indexed", index.len())),
            Err(e) => {
                crate::out::say!("trex: cannot write {}: {e}", dir.join(trex::index::INDEX_FILE).display());
                failed = true;
            }
        }
    }
    if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

/// The aggregate `flag` asks for: `--sum`, `--avg`, `--min`, `--max`, or
/// `--pN`, the Nth percentile for N from 0 to 100. `None` where the flag is
/// not an aggregate's, and the refusal where it is `--p` and digits past 100.
fn aggregate_flag(flag: &str) -> Option<Result<trex::typed::Agg, String>> {
    use trex::typed::Agg;
    let agg = match flag {
        "--sum" => Agg::Sum,
        "--avg" => Agg::Avg,
        "--min" => Agg::Min,
        "--max" => Agg::Max,
        _ => {
            let digits = flag.strip_prefix("--p")?;
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            // Past three significant digits a percent is past 100, and
            // reading no further keeps a long run of digits from overflowing.
            let significant = digits.trim_start_matches('0');
            let p = (significant.len() <= 3)
                .then(|| significant.bytes().fold(0u32, |n, b| n * 10 + u32::from(b - b'0')))
                .filter(|&p| p <= 100);
            let Some(p) = p else {
                return Some(Err(format!("{flag} asks for a percentile past 100; --p0 through --p100 name one")));
            };
            Agg::Pct(p)
        }
    };
    Some(Ok(agg))
}

/// `trex count-by` / `top` / `uniq`: scan a pattern, or the set `--patterns`
/// names, and group the matches by a key rendered from the report template
/// language, so a capture's typed slice (`${ip:octet1-2}`, `${u:host}`,
/// `${e:domain}`), the input a match is in (`${path}`) or the set member
/// that made it (`${pattern}`) is what the rows count.
///
/// Every key is printed. `-n` cuts the table to the caller's own number, and
/// nothing cuts it otherwise: a row missing from a table reads exactly like a
/// key that never occurred.
pub fn run_aggregate(which: Aggregate, args: &[String]) -> ExitCode {
    run_table(which, args, Compared::Inputs)
}

/// What a table's pattern is compared with.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Compared {
    /// The whole of each input, the files inside archives among them, as trex
    /// scan compares it.
    Inputs,
    /// Each line alone, as the one search compares it, over the inputs that the
    /// one search reads. `here` says that the run named no path and walks the
    /// working folder, whose files are named without a leading `./`.
    Lines { here: bool },
}

/// [`run_aggregate`] with the pattern compared as `compared` says.
pub(crate) fn run_table(which: Aggregate, args: &[String], compared: Compared) -> ExitCode {
    let name = which.name();
    let usage = format!(
        "usage: trex {name} PATTERN KEY [FILE|DIR|-]... [--text STRING] [--lib FILE|DIR] [--shape|--shape-after|--kind|--let DECL] [--declare LINE] [--json] [-n N] [--hidden] [--no-ignore] [--no-open] [--binary] [--bytes [--decode]] [--head N|--tail N|--lines A..B] [--record UNIT]\n       trex {name} --patterns FILE KEY [FILE|DIR|-]...\n  KEY is a template with the pattern's saved names, the file, the line or the pattern of a match, e.g. '${{ip:octet1-2}}', '${{path}}' or '${{pattern}}'\n  --sum C --avg C --min C --max C a column of the saved name C, each repeatable; --pN C the Nth percentile\n  --percentile METHOD    nearest (the default), linear, lower or hybrid\n  --avg-form FORM        repetend writes 10/3 as 3.(3) (the default), rational as 10/3\n  --values SPELLING      exact, natural or tagged; --duration-unit UNIT is ns, ms or s\n  --bytes reads each pattern as a regular expression over the input's own bytes; with --decode, over its text, as a scan does\n  each input is compared whole, so a match can cover several lines; trex PATTERN --{name} KEY compares each line alone\n  a PATTERN, KEY or FILE that begins with a dash goes after --"
    );
    if args.is_empty() {
        crate::out::say!("{usage}");
        return ExitCode::FAILURE;
    }
    if crate::opens_with_help(args) {
        println!("{usage}");
        return ExitCode::SUCCESS;
    }
    let mut positionals: Vec<String> = Vec::new();
    let mut text: Option<Vec<u8>> = None;
    let mut json = false;
    let mut rows: Option<usize> = None;
    let mut decls = trex::Declarations::new();
    let mut walk = WalkOptions::default();
    let mut binary = false;
    let mut raw = RawFlags::default();
    let mut patterns_file: Option<String> = None;
    // Each aggregate and the capture it reads, in the order asked for, which
    // is the order the columns print in.
    let mut aggs: Vec<(trex::typed::Agg, String)> = Vec::new();
    let mut pct = trex::typed::Percentile::Nearest;
    let mut form = trex::typed::QuotientForm::Repetend;
    let mut style = trex::typed::ValueStyle::new();
    let mut windowing = Windowing::default();
    let mut record: Option<RecordSpec> = None;
    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        if paths_only || !crate::is_flag(&args[i]) {
            positionals.push(args[i].clone());
            i += 1;
            continue;
        }
        if args[i] == "--" {
            paths_only = true;
            i += 1;
            continue;
        }
        match windowing.take(args, &mut i) {
            Some(Ok(())) => {
                i += 1;
                continue;
            }
            Some(Err(e)) => {
                crate::out::say!("trex: {e}");
                return ExitCode::FAILURE;
            }
            None => {}
        }
        if let Some(asked) = aggregate_flag(&args[i]) {
            let agg = match asked {
                Ok(agg) => agg,
                Err(e) => {
                    crate::out::say!("trex: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let flag = args[i].clone();
            i += 1;
            let Some(v) = args.get(i) else {
                crate::out::say!("trex: {flag} needs a saved name, as in '${{size}}'");
                return ExitCode::FAILURE;
            };
            aggs.push((agg, v.clone()));
            i += 1;
            continue;
        }
        match args[i].as_str() {
            flag @ ("--record" | "--record-start" | "--record-span") => {
                if let Err(e) = take_record(flag, args, &mut i, &mut record) {
                    crate::out::say!("trex: {e}");
                    return ExitCode::FAILURE;
                }
            }
            "--patterns" => {
                i += 1;
                let Some(file) = args.get(i) else {
                    crate::out::say!("trex: --patterns needs a pattern file");
                    return ExitCode::FAILURE;
                };
                if patterns_file.is_some() {
                    crate::out::say!("trex: --patterns names a second file; a table runs one set");
                    return ExitCode::FAILURE;
                }
                patterns_file = Some(file.clone());
            }
            flag @ ("--shape" | "--shape-after" | "--kind" | "--let" | "--declare") => {
                raw.declaring(flag);
                i += 1;
                if let Err(e) = declare_flag(&mut decls, &args[i - 1], args.get(i)) {
                    crate::out::say!("trex: {e}");
                    return ExitCode::FAILURE;
                }
            }
            "--lib" => {
                raw.declaring("--lib");
                i += 1;
                let Some(path) = args.get(i) else {
                    crate::out::say!("trex: --lib needs a pattern file, or a directory of .trex files");
                    return ExitCode::FAILURE;
                };
                if let Err(e) = declare_file(&mut decls, path) {
                    crate::out::say!("trex: {e}");
                    return ExitCode::FAILURE;
                }
            }
            "--text" => {
                i += 1;
                text = match crate::text_arg(name, args.get(i), text.is_some()) {
                    Ok(given) => Some(given),
                    Err(failed) => return failed,
                };
            }
            "-n" => {
                i += 1;
                match count_arg("-n", args.get(i)) {
                    Ok(v) => rows = Some(v),
                    Err(e) => {
                        crate::out::say!("trex: {e}");
                        return ExitCode::FAILURE;
                    }
                }
            }
            "--json" => json = true,
            "--hidden" => walk.hidden = true,
            "--no-ignore" => walk.no_ignore = true,
            "--no-open" => walk.no_open = true,
            "--binary" => binary = true,
            "--bytes" => raw.bytes = true,
            "--decode" => raw.decode = true,
            "--percentile" => {
                i += 1;
                match args.get(i).map(String::as_str) {
                    Some("nearest") => pct = trex::typed::Percentile::Nearest,
                    Some("linear") => pct = trex::typed::Percentile::Linear,
                    Some("lower") => pct = trex::typed::Percentile::Lower,
                    Some("hybrid") => pct = trex::typed::Percentile::Hybrid,
                    other => {
                        let given = other.unwrap_or("nothing");
                        crate::out::say!(
                            "trex: --percentile takes nearest, linear, lower or hybrid, not \
                             {given}. nearest names a value that occurred; linear interpolates \
                             and takes numeric kinds only; lower names the value at or below; \
                             hybrid interpolates where the kind allows it and names an observed \
                             value where it does not."
                        );
                        return ExitCode::FAILURE;
                    }
                }
            }
            "--avg-form" => {
                i += 1;
                match args.get(i).map(String::as_str) {
                    Some("repetend") => form = trex::typed::QuotientForm::Repetend,
                    Some("rational") => form = trex::typed::QuotientForm::Rational,
                    other => {
                        let given = other.unwrap_or("nothing");
                        crate::out::say!(
                            "trex: --avg-form takes repetend or rational, not {given}. \
                             repetend writes 10/3 as 3.(3), rational as 10/3; both are exact."
                        );
                        return ExitCode::FAILURE;
                    }
                }
            }
            "--values" => {
                i += 1;
                match args.get(i).map(String::as_str) {
                    Some("exact") => style.spelling = trex::typed::ValueSpelling::Exact,
                    Some("natural") => style.spelling = trex::typed::ValueSpelling::Natural,
                    Some("tagged") => style.spelling = trex::typed::ValueSpelling::Tagged,
                    other => {
                        let given = other.unwrap_or("nothing");
                        crate::out::say!("trex: --values takes exact, natural or tagged, not {given}");
                        return ExitCode::FAILURE;
                    }
                }
            }
            "--duration-unit" => {
                i += 1;
                match args.get(i).map(String::as_str) {
                    Some("ns") => style.duration = trex::typed::DurationUnit::Nanoseconds,
                    Some("ms") => style.duration = trex::typed::DurationUnit::Milliseconds,
                    Some("s") => style.duration = trex::typed::DurationUnit::Seconds,
                    other => {
                        let given = other.unwrap_or("nothing");
                        crate::out::say!("trex: --duration-unit takes ns, ms or s, not {given}");
                        return ExitCode::FAILURE;
                    }
                }
            }
            "-h" | "--help" => {
                println!("{usage}");
                return ExitCode::SUCCESS;
            }
            flag => return crate::unknown_flag(name, flag),
        }
        i += 1;
    }
    if let Some(why) = raw.refusal(name) {
        crate::out::say!("{why}");
        return ExitCode::FAILURE;
    }
    let each_line = matches!(compared, Compared::Lines { .. });
    // A byte search of the one search reads its input decoded, as text, and only
    // `--bytes` alone reads the bytes of a binary file.
    let own_bytes = if each_line { raw.undecoded() } else { raw.bytes };
    binary |= own_bytes;
    walk.archives_only = own_bytes;
    walk.contents = trex::files::Contents::for_search(binary);
    let mut shapes = raw.shapes(&decls);
    // What the table scans: the set `--patterns` names, or the first
    // positional as the pattern; then the key, and the inputs.
    let scanning = match &patterns_file {
        Some(file) => match trex::PatternSet::from_file(std::path::Path::new(file), &mut shapes) {
            Ok(set) if set.is_empty() => {
                crate::out::say!("trex {name}: {file} holds no pattern");
                return ExitCode::FAILURE;
            }
            Ok(set) => Scanning::Set(Box::new(set)),
            Err(e) => {
                crate::out::say!("trex: {}", e.msg);
                return ExitCode::FAILURE;
            }
        },
        None => {
            if positionals.is_empty() {
                crate::out::say!("trex {name}: a pattern is needed: PATTERN or --patterns FILE");
                return ExitCode::FAILURE;
            }
            let pattern_src = positionals.remove(0);
            match trex::parser::parse_with_shapes(&pattern_src, &shapes) {
                Ok(p) => Scanning::One(p),
                Err(e) => {
                    crate::out::say!("trex: {}", crate::out::pattern_error(&pattern_src, &e));
                    return ExitCode::FAILURE;
                }
            }
        }
    };
    // Each input is read as text, so a pattern for another kind of file is
    // refused.
    if let Some(why) = scanning.patterns().into_iter().find_map(crate::out::refusal_over_text) {
        crate::out::say!("trex: {why}");
        return ExitCode::FAILURE;
    }
    let of_other_lines = scanning.patterns().into_iter().find_map(trex::ast::Pattern::reads_other_lines);
    if each_line && let Some(what) = of_other_lines {
        crate::out::say!("trex: {}", crate::cli_grep::on_other_lines(what, &format!("use trex {name}")));
    }
    if positionals.is_empty() {
        crate::out::say!("trex {name}: a KEY template is needed, e.g. '${{0}}' or '${{pattern}}'");
        return ExitCode::FAILURE;
    }
    let key_src = positionals.remove(0);
    let paths = positionals;
    if text.is_some() && !paths.is_empty() {
        return crate::text_and_path(name);
    }
    // A key without a reference puts every match under one key. Where it is the
    // name of a file, the run gives no key, and that file would not be read.
    if !key_src.contains("${") && std::path::Path::new(&key_src).exists() {
        crate::out::say!("trex {name}: '{key_src}' is read as the key, and it is the name of a file; give a key such as '${{0}}' before the files");
        return ExitCode::FAILURE;
    }
    let template = match trex::Template::parse_report_of_kinds(&key_src, &scanning.capture_kinds()) {
        Ok(t) => t,
        Err(e) => {
            crate::out::say!("trex: key error at byte {}: {}", e.pos, e.msg);
            return ExitCode::FAILURE;
        }
    };
    // A key groups matches, and an axis reading is not a key: nothing here
    // builds an explainer, so every `${@axis}` would render empty and every
    // match would land under the same key. Refused rather than answered
    // wrongly.
    if template.reads_explanation() {
        crate::out::say!(
            "trex {name}: a KEY groups matches and reads no axis; \
             ${{@axis}} is a scan's --format field, where --explain computes it"
        );
        return ExitCode::FAILURE;
    }
    // An aggregate is refused here, before a byte is read: the pattern
    // already says which kind each register binds, so a mistake visible in
    // the arguments never costs a scan to discover.
    let columns = match trex::aggregate::columns(&aggs, &scanning.capture_kinds(), pct) {
        Ok(columns) => columns,
        Err(e) => {
            crate::out::say!("trex: {}", column_error(&e));
            return ExitCode::FAILURE;
        }
    };
    if windowing.follow {
        crate::out::say!("trex {name}: a table is printed once its inputs end, and a followed file does not end; drop --follow");
        return ExitCode::FAILURE;
    }
    let unit = match window_unit(name, &windowing, record.as_ref(), &shapes) {
        Ok(unit) => unit,
        Err(e) => {
            crate::out::say!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let how = ScanHow {
        backend: trex::Backend::Auto,
        dual_grain: false,
        chunk_size: None,
        say: false,
        lists: template.reads_lists(),
        single: false,
        // A table counts every match, so there is nothing to stop short of.
        take: None,
        // A table reads no records.
        entries: EntriesWanted::No,
    };
    let by_line = match (&scanning, each_line) {
        (Scanning::One(pattern), true) => Some(crate::cli_by_line::ByLine {
            pattern,
            shapes: &shapes,
            tokens: !raw.bytes,
            lists: how.lists,
            longest: template.reads_longest(),
        }),
        (Scanning::Set(_), true) => unreachable!("the one search refuses --patterns under a table flag"),
        (Scanning::One(_) | Scanning::Set(_), false) => None,
    };
    let mut grouped = trex::aggregate::Table::new(columns);
    let mut failed = false;
    // `nul_ends` says that a NUL byte ends a line too, as in a part of a program.
    let mut tally = |path: &str, part: &Part, nul_ends: bool| {
        let input = part.text.as_slice();
        // The line feeds are read only for a key that writes a line or a column,
        // and the longest ends are found only for one that writes them.
        let feeds = template.reads_place().then(|| trex::lattice::Pyramid::<trex::lattice::Feeds>::of(input));
        let lines = feeds.as_ref().map(|feeds| trex::lattice::Lines::new(input, feeds));
        let (matches, of_member, longest) = match by_line {
            Some(by_line) => {
                let (matches, longest) = by_line.matches_of(input, nul_ends);
                (matches, Vec::new(), by_line.longest.then_some(longest))
            }
            None => {
                let (matches, of_member, _no_entries) = scan_found(&scanning, input, &shapes, how);
                let longest = template.reads_longest().then(|| longest_found(&scanning, input, &shapes, &matches, &of_member));
                (matches, of_member, longest)
            }
        };
        grouped.tally_in(input, &matches, |k, m| {
            let (line, col) = lines.as_ref().map_or((0, 0), |lines| {
                let (line, col) = lines.line_col(m.start);
                (line + part.line_base.expect("the lines ahead of a window are counted wherever a report numbers its lines"), col)
            });
            let member = scanning.set().map(|set| set.name(of_member[k]));
            let offsets = part.byte_base.map(|base| (base + m.start, base + m.end));
            let end = longest.as_ref().map(|ends| ends[k]);
            let place = trex::ReportAt {
                path,
                line,
                col,
                offsets,
                longest_end: end.zip(part.byte_base).map(|(end, base)| base + end),
                pattern: member.as_deref(),
                rule: None,
            };
            match end {
                Some(end) => template.render_report_bytes(&trex::Longest { m, end }, input, &place),
                None => template.render_report_bytes(m, input, &place),
            }
        });
    };
    // Every input is read as a scan reads it: decoded, cut to the window where
    // one is named, and a binary one passed over unless `--binary` asks for
    // it, with a lone input named outright refused aloud. The one search names
    // a binary file that has a match, so it reads the text of one.
    let asked = trex::window::Asked {
        numbers: template.reads_place(),
        offsets: template.reads_offsets(),
        binary: binary || each_line,
        undecoded: raw.undecoded(),
        ..trex::window::Asked::default()
    };
    let named = |src: &Source| match compared {
        Compared::Lines { here } => crate::cli_grep::shown_source(src, if here { &[] } else { &paths }),
        Compared::Inputs => src.name(),
    };
    match (&text, paths.is_empty()) {
        (Some(bytes), _) => match Part::of_text(bytes.clone(), windowing.select, &unit) {
            Ok(part) => tally("", &part, false),
            Err(e) => {
                crate::out::say!("trex: {e}");
                failed = true;
            }
        },
        (None, true) => match read_part(&Source::Stdin, windowing.select, &unit, asked) {
            Ok(part) if part.binary && !binary => {
                crate::out::say!("trex: - holds a NUL byte and is binary; --binary scans it");
                failed = true;
            }
            Ok(part) => tally("-", &part, false),
            Err(e) => {
                crate::out::say!("trex: -: {e}");
                failed = true;
            }
        },
        (None, false) => {
            let mut walks = if each_line { crate::cli_grep::walks_of(&paths, &walk) } else { vec![trex::files::Walk::new(&paths, &walk)] };
            let one_walk = walks.len() == 1 && !paths.iter().any(|p| std::path::Path::new(p).is_dir());
            for inputs in &mut walks {
                for e in inputs.errors_found() {
                    crate::out::say!("trex: {e}");
                    failed = true;
                }
                let lone = one_walk && !inputs.several();
                while let Some(src) = next_input(inputs, &mut failed) {
                    let name = named(&src);
                    match read_part_to_search(&src, windowing.select, &unit, asked) {
                        Ok(part) if part.binary && !binary => {
                            if lone {
                                crate::out::say!("trex: {name} holds a NUL byte and is binary; --binary scans it");
                                failed = true;
                            } else if by_line.is_some_and(|by_line| by_line.matches_in_binary(&part.text)) {
                                crate::out::say!("trex: {name}: binary file matches, so the table leaves it out; --binary counts it");
                            }
                        }
                        Ok(part) => tally(&name, &part, src.is_named_part()),
                        Err(e) => {
                            crate::out::say!("trex: {name}: {e}");
                            failed = true;
                        }
                    }
                }
            }
        }
    }
    let order = match which {
        Aggregate::Top => trex::aggregate::Order::Count,
        Aggregate::CountBy | Aggregate::Uniq => trex::aggregate::Order::Key,
    };
    let all = grouped.rows(order);
    let shown = rows.unwrap_or(all.len()).min(all.len());
    // Each shown key's aggregate cells, in the columns' order. A key whose
    // matches bound no value prints `-` rather than a zero, which would read
    // as a sum of nothing rather than as nothing to sum.
    let clock = trex::Clock::current();
    let columns = grouped.columns();
    let mut cells: Vec<Vec<String>> = vec![Vec::with_capacity(columns.len()); shown];
    for (c, col) in columns.iter().enumerate() {
        let write = if json { trex::typed::Collected::report } else { trex::typed::Collected::report_text };
        let mut without: Vec<(&[u8], &trex::typed::Collected)> = Vec::new();
        for (row, cells) in all[..shown].iter().zip(&mut cells) {
            let value = row.values[c].and_then(|held| write(held, col.agg, col.kind, style, form, pct, clock));
            if value.is_none() {
                without.extend(row.values[c].map(|held| (row.key, held)));
            }
            cells.push(value.unwrap_or_else(|| "-".to_string()));
        }
        if let Some(why) = trex::aggregate::no_value(col.agg, &without, shown) {
            crate::out::say!("trex: {} {} {why}", col.agg.flag(), col.register);
        }
    }
    let headings: Vec<String> =
        columns.iter().map(|col| format!("{} {}", col.agg.flag(), col.register)).collect();
    let table: Vec<(Vec<u8>, u64)> = all[..shown].iter().map(|row| (row.key.to_vec(), row.count)).collect();
    if grouped.matched() > 0 {
        crate::out::found();
    }
    print_aggregate(which, &table, all.len(), grouped.matched(), json, &headings, &cells);
    let found_none = each_line && !raw.bytes && !failed && grouped.matched() == 0;
    if found_none && of_other_lines.is_none() && scanning.patterns().iter().any(|pattern| pattern.can_cover_lines()) {
        crate::out::say!("trex: {}", crate::cli_grep::on_no_line(&format!("use trex {name}")));
    }
    if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

/// Why an aggregate column was refused, in the command line's words: the
/// flag that asked for it and the register it names.
fn column_error(e: &trex::aggregate::ColumnError) -> String {
    use trex::aggregate::ColumnError;
    match e {
        ColumnError::NotOneRegister { agg, spec } => {
            format!("{} takes one saved name, as in '${{size}}', not '{spec}'", agg.flag())
        }
        ColumnError::NotBound { agg, register } => {
            format!("{} {register} is not possible: the pattern saves nothing as {register}", agg.flag())
        }
        ColumnError::NoSingleKind { agg, register } => format!(
            "{} {register} is not possible: {}",
            agg.flag(),
            trex::aggregate::SEVERAL_KINDS
        ),
        ColumnError::NotAdmitted { agg, register, kind } => format!(
            "{} {register} is not possible: its kind is {}, and {}",
            agg.flag(),
            kind.name(),
            trex::aggregate::kinds_admitted(*agg)
        ),
        ColumnError::LinearOnOrdered { register, kind } => format!(
            "--percentile linear over {register} is not possible: its kind is {}, and nothing between two of them can \
             be computed; use nearest, lower or hybrid",
            kind.name()
        ),
    }
}

/// Print an aggregation's rows. A key the accessor left empty prints as `-`,
/// so the counts still sum to the matches and a field absent from most of the
/// input reads as absent rather than as rare.
///
/// `headings` names each aggregate column and `cells` holds one row of them
/// per printed key, both empty where no aggregate was asked for, which is the
/// table as it has always printed. A key that is not UTF-8 is printed as the
/// bytes it is, and in JSON with `bytes` beside its text.
fn print_aggregate(
    which: Aggregate,
    rows: &[(Vec<u8>, u64)],
    keys: usize,
    matched: u64,
    json: bool,
    headings: &[String],
    cells: &[Vec<String>],
) {
    let shown = |k: &[u8]| if k.is_empty() { b"-".to_vec() } else { k.to_vec() };
    if json {
        let mut out = String::from("[");
        for (i, (key, count)) in rows.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let key = trex::report::text_members("key", &shown(key));
            if which == Aggregate::Uniq {
                out.push_str(&format!("{{{key}}}"));
                continue;
            }
            out.push_str(&format!("{{{key},\"count\":{count}"));
            for (h, cell) in headings.iter().zip(cells.get(i).map_or(&[][..], Vec::as_slice)) {
                // A cell is a rendered value, so a number arrives as one and
                // an absent aggregate as null rather than as the dash the
                // table prints.
                let member = crate::json_escape(h);
                if cell == "-" {
                    out.push_str(&format!(",\"{member}\":null"));
                } else if cell.starts_with(['{', '"']) || cell.parse::<f64>().is_ok() {
                    out.push_str(&format!(",\"{member}\":{cell}"));
                } else {
                    out.push_str(&format!(",\"{member}\":\"{}\"", crate::json_escape(cell)));
                }
            }
            out.push('}');
        }
        out.push(']');
        crate::out::line(&out);
        return;
    }
    if which == Aggregate::Uniq {
        for (key, _) in rows {
            crate::out::bytes_line(&shown(key));
        }
        return;
    }
    let chars = |k: &[u8]| String::from_utf8_lossy(&shown(k)).chars().count();
    let width = rows.iter().map(|(k, _)| chars(k)).max().unwrap_or(3).max(3);
    // Each aggregate column is as wide as its heading or its widest cell, so
    // the columns line up under names a reader can tell apart.
    let widths: Vec<usize> = headings
        .iter()
        .enumerate()
        .map(|(c, h)| {
            cells
                .iter()
                .filter_map(|row| row.get(c))
                .map(|v| v.chars().count())
                .chain(std::iter::once(h.chars().count()))
                .max()
                .unwrap_or(1)
        })
        .collect();
    if !headings.is_empty() {
        let mut head = format!("{}  {:>5}", crate::out::padded("", width, false), "count");
        for (h, w) in headings.iter().zip(&widths) {
            head.push_str("  ");
            head.push_str(&crate::out::padded(h, *w, true));
        }
        crate::out::line(&head);
    }
    for (i, (key, count)) in rows.iter().enumerate() {
        let mut line = shown(key);
        line.resize(line.len() + width - chars(key), b' ');
        if headings.is_empty() {
            line.extend_from_slice(format!("  {count}").as_bytes());
            crate::out::bytes_line(&line);
            continue;
        }
        line.extend_from_slice(format!("  {count:>5}").as_bytes());
        for (cell, w) in cells.get(i).map_or(&[][..], Vec::as_slice).iter().zip(&widths) {
            line.extend_from_slice(b"  ");
            line.extend_from_slice(crate::out::padded(cell, *w, true).as_bytes());
        }
        crate::out::bytes_line(&line);
    }
    if rows.len() < keys {
        crate::out::line(&format!("{keys} keys over {matched} matches; {} shown", rows.len()));
    }
}

/// About what opening, reading and searching a file takes, in ns, at the least,
/// which only says how the files are shared.
pub(crate) const FILE_NS: u32 = 100_000;

/// Run `work` on every slot across the cores, in place, a slot taking about `ns`
/// nanoseconds: given no time, the scheduler would run the first slot alone to find
/// one. One slot has nothing to share out and is run here, and no pool starts for it.
pub(crate) fn across_cores<T: Send>(slots: &mut [T], ns: u32, work: impl Fn(usize, &mut T) + Sync) {
    if let [only] = slots {
        work(0, only);
        return;
    }
    let plan = flynnel::JobPlan::new(0, slots.len() as u32)
        .with_leaf_shape(flynnel::LeafShape::PortCompute)
        .with_estimated_per_item_ns(ns);
    flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, slots, 1, |start, part| {
        for (k, slot) in part.iter_mut().enumerate() {
            work(start + k, slot);
        }
    });
}

/// The grep flags a scan takes beside its own, as ripgrep and ugrep spell
/// them.
#[derive(Default)]
struct GrepFlags {
    /// `-v`: the lines no match touches are the report.
    invert: bool,
    /// `-x`: a match counts only where it covers its line's significant
    /// extent, from the first non-whitespace byte to just past the last.
    whole_line: bool,
    /// `-m N`: at most this many matches, or unmatched lines, per input.
    max_count: Option<usize>,
    /// `--longest-end`: each match reports where its longest reading ends.
    longest_end: bool,
    /// `--keep-count`: a followed file truncated, replaced or removed keeps
    /// the count `-m` caps, in place of starting it again for the file now
    /// under its name.
    keep_count: bool,
    /// `--passthru`: every line of each input, the matched ones painted.
    passthru: bool,
    /// `-L`: the inputs with no match.
    files_without_match: bool,
    /// `--files`: the files the walk finds, and no scan.
    files_only: bool,
    /// `--texture KIND`, repeatable, each with whether it keeps or drops: the
    /// region kinds a file the walk found must read as. A file named on the
    /// command line is read whatever it says, so this filters what the walk
    /// turned up and never what was asked for by name.
    textures: Vec<(String, bool)>,
    /// `--texture` with no kind after it: name what each file reads as rather
    /// than filter by it.
    texture_listing: bool,
    /// `--type-list`: the file types the walk knows.
    type_list: bool,
    /// `--stats`, in the form asked for.
    stats: Option<StatsForm>,
    /// `--color WHEN`.
    color: Option<String>,
    /// `--colors SPEC`, in order.
    colors: Vec<String>,
    /// `-e PATTERN`, in order.
    patterns: Vec<String>,
    /// `-f FILE`, in order.
    pattern_files: Vec<String>,
    /// `--all`, `--any`, `--none` or `--at-least N`: the quantifier of a
    /// record-level query.
    rule: Option<Quantifier>,
    /// `--not PATTERN`, in order: what a record must not contain.
    nots: Vec<String>,
    /// `--record UNIT`, `--record-start PATTERN` or `--record-span PATTERN`.
    record: Option<RecordSpec>,
    /// Whether a context flag wrote `record`, which is the one case where
    /// the flags above say what a record is without asking for a record
    /// query: the report is still one line per match, with the record the
    /// match is in printed around it.
    record_is_the_context: bool,
    /// `--patterns FILE`: the members of a set, from a pattern file.
    patterns_file: Option<String>,
    /// `--single-match`: each member's first match per input and no more.
    single_match: bool,
    /// `--rules FILE|DIR`, in order: the pattern files whose rules are
    /// scanned, a directory for every `.trex` file under it.
    rules: Vec<String>,
    /// `--index`: build the tree's index as the scan reads it, and write it
    /// when the scan is done, so every later scan of that tree prunes with
    /// it.
    index: bool,
    /// `--no-index`: read no index, even where the tree has one.
    no_index: bool,
    /// `--sarif`: the findings as a SARIF document.
    sarif: bool,
    /// `--github`: the findings as GitHub workflow annotations.
    github: bool,
    /// `--fix`: the rules' fixes applied in place.
    fix: bool,
    /// `--dry-run`: the fixes as unified diffs, nothing written.
    dry_run: bool,
    /// `--interactive`: each fix reviewed before it is written.
    interactive: bool,
    /// `--head N`, `--tail N`, `--lines A..B` and `--follow`: the part of
    /// each input scanned, and whether each file is followed as it grows.
    windowing: Windowing,
}

impl GrepFlags {
    /// Whether the scan is a record-level query: a rule, a `--not` or a
    /// record definition was given.
    fn queries(&self) -> bool {
        self.rule.is_some()
            || !self.nots.is_empty()
            || (self.record.is_some() && !self.record_is_the_context)
    }
}

/// The flag that names a record query's quantifier.
fn quantifier_flag(q: Quantifier) -> String {
    match q {
        Quantifier::All => "--all".to_string(),
        Quantifier::Any => "--any".to_string(),
        Quantifier::None => "--none".to_string(),
        Quantifier::AtLeast(n) => format!("--at-least {n}"),
    }
}

/// How a record-level query's records are defined, as written.
pub(crate) enum RecordSpec {
    /// `--record UNIT`.
    Named(String),
    /// `--record-start PATTERN`.
    Start(String),
    /// `--record-span PATTERN`.
    Span(String),
}

/// `pattern`, where it can match in text, which is how these commands read
/// every input; else why it cannot.
fn read_over_text(pattern: trex::ast::Pattern) -> Result<trex::ast::Pattern, String> {
    match crate::out::refusal_over_text(&pattern) {
        Some(why) => Err(why),
        None => Ok(pattern),
    }
}

/// What a record is under the record flags given, their patterns read under
/// `shapes`: a line where none names one.
pub(crate) fn record_unit_of(
    record: Option<&RecordSpec>,
    shapes: &trex::ShapeSet,
) -> Result<trex::records::RecordUnit, String> {
    use trex::records::RecordUnit;
    let parse = |flag: &str, src: &str| {
        trex::parser::parse_with_shapes(src, shapes)
            .map_err(|e| format!("{flag}: {}", crate::out::pattern_error(src, &e)))
            .and_then(|p| read_over_text(p).map_err(|why| format!("{flag}: {why}")))
    };
    match record {
        None => Ok(RecordUnit::Line),
        Some(RecordSpec::Named(name)) => RecordUnit::parse(name).map_err(|e| format!("--record: {e}")),
        Some(RecordSpec::Start(src)) => parse("--record-start", src).map(RecordUnit::Start),
        Some(RecordSpec::Span(src)) => parse("--record-span", src).map(RecordUnit::Span),
    }
}

/// The lines a record covers, as zero-based indices, clamped to the input.
fn record_lines(index: &LineIndex, hit: &RecordHit) -> (usize, usize) {
    let lines = index.lines();
    if lines == 0 {
        return (0, 0);
    }
    let first = index.line_of(hit.start).min(lines - 1);
    let last = index.line_of(hit.end.saturating_sub(1).max(hit.start)).min(lines - 1);
    (first, last)
}

/// One qualifying record as a JSON object: its position, its text and
/// the patterns present in it, by name where they are the members of a set
/// and by index otherwise.
fn record_json(path: Option<&str>, input: &[u8], index: &LineIndex, hit: &RecordHit, names: &[String]) -> String {
    let (first, _) = record_lines(index, hit);
    let mut out = String::from("{");
    if let Some(path) = path {
        out.push_str(&format!("\"path\":\"{}\",", crate::json_escape(path)));
    }
    let patterns: Vec<String> = hit
        .present
        .iter()
        .map(|&i| match names.get(i) {
            Some(name) => format!("\"{}\"", crate::json_escape(name)),
            None => i.to_string(),
        })
        .collect();
    out.push_str(&format!(
        "\"line\":{},\"start\":{},\"end\":{},{},\"patterns\":[{}]}}",
        index.number(first),
        index.offset(hit.start),
        index.offset(hit.end),
        trex::report::text_members("text", &input[hit.start..hit.end]),
        patterns.join(",")
    ));
    out
}

/// Print the text of each qualifying record of one input, every line of it as
/// `path:line:text` where the report names its inputs and bare where it does
/// not. The matches of the present patterns are painted, no text is printed
/// twice, and `--` goes between records whose lines do not touch.
fn print_records(
    prefix: Option<&str>,
    input: &[u8],
    index: &LineIndex,
    hits: &[RecordHit],
    painter: &trex::paint::Painter,
) {
    let mut painted: Vec<trex::Match> =
        hits.iter().flat_map(|h| h.spans.iter().map(|&(s, e)| trex::Match::plain(s, e))).collect();
    painted.sort_by_key(|m| (m.start, m.end));
    // As in the lines report: lexed here because a record query answers from
    // the records rather than from a lex, and only a report that paints the
    // kinds needs one.
    let tokens = if painter.paints_kinds() { trex::lexer::lex(input) } else { Vec::new() };
    // The line printed last, and the offset its printed text ends at.
    let mut printed: Option<(usize, usize)> = None;
    for hit in hits {
        let (first, last) = record_lines(index, hit);
        if printed.is_some_and(|(done, _end)| first > done + 1) {
            crate::out::line("--");
        }
        for line in first..=last {
            let (line_start, line_end) = index.line_span(line);
            let (mut s, e) = (line_start.max(hit.start), line_end.min(hit.end));
            if let Some((done, end)) = printed {
                if line < done || (line == done && e <= end) {
                    continue;
                }
                if line == done {
                    s = s.max(end);
                }
            }
            // A record that starts at the end of a line has no text in it.
            if s >= e && line_start < line_end {
                continue;
            }
            let here: Vec<trex::Match> = painted
                .iter()
                .filter(|m| m.start < e && (m.end > s || m.start >= s))
                .cloned()
                .collect();
            crate::out::bytes_line(&trex::report::painted_part_bytes(prefix, input, index, line, (s, e), true, &here, painter, &tokens));
            printed = Some((line, e));
        }
    }
}

/// How `--stats` prints.
#[derive(Clone, Copy, PartialEq, Eq)]
enum StatsForm {
    /// ripgrep's eight lines.
    Lines,
    /// One line.
    Line,
}

/// The spans of the records a query kept, as [`ScanStats::count_records`]
/// counts them.
fn record_spans(hits: &[RecordHit]) -> Vec<(usize, usize)> {
    hits.iter().map(|h| (h.start, h.end)).collect()
}

/// Take what the trace kept and print the statistics after the report:
/// ripgrep's eight lines and what explains them, or one line. The bytes
/// printed are the report's, counted before these lines, and `elapsed` is the
/// command's own.
///
/// Called once per report rather than per input, because the trace is a
/// process-wide record and taking it per input would race the inputs scanned
/// across cores. The lexing time is summed over the lexes, which a large input
/// runs one per chunk at once, so the time left for matching is the
/// wall-clock searching time less it rather than a reading of its own.
fn print_stats(mut stats: ScanStats, form: StatsForm, elapsed: std::time::Duration) {
    stats.read_trace();
    let printed = crate::out::printed();
    match form {
        StatsForm::Lines => {
            crate::out::line("");
            crate::out::line(&format!("{} matches", stats.matches));
            crate::out::line(&format!("{} matched lines", stats.matched_lines));
            crate::out::line(&format!("{} files contained matches", stats.files_with_matches));
            crate::out::line(&format!("{} files searched", stats.files_searched));
            crate::out::line(&format!("{printed} bytes printed"));
            crate::out::line(&format!("{} bytes searched", stats.bytes_searched));
            crate::out::line(&format!("{:.6} seconds spent searching", stats.searching.as_secs_f64()));
            crate::out::line(&format!("{:.6} seconds", elapsed.as_secs_f64()));
            crate::out::line(&format!("{} tokens lexed", stats.tokens_lexed));
            crate::out::line(&format!("{:.6} seconds spent lexing", stats.lexing.as_secs_f64()));
            crate::out::line(&format!("{:.6} seconds spent matching", stats.matching().as_secs_f64()));
            if stats.device_bytes > 0 {
                crate::out::line(&format!("{} bytes the device scanned", stats.device_bytes));
            }
            for route in &stats.routes {
                crate::out::line(&format!("{} files answered by {}", route.inputs, route.rung));
            }
        }
        StatsForm::Line => crate::out::line(&format!(
            "{} matches in {} of {} files, {} bytes searched, {:.3} ms",
            stats.matches,
            stats.files_with_matches,
            stats.files_searched,
            stats.bytes_searched,
            elapsed.as_secs_f64() * 1000.0
        )),
    }
}

/// The value a flag takes: the rest of `--flag=value`, or the next argument.
fn flag_value(
    args: &[String],
    i: &mut usize,
    attached: Option<&str>,
    flag: &str,
    what: &str,
) -> Result<String, String> {
    if let Some(v) = attached {
        return Ok(v.to_string());
    }
    *i += 1;
    args.get(*i).cloned().ok_or_else(|| format!("{flag} needs {what}"))
}

/// How many records of `unit` hold a match, or under `invert` how many hold
/// no match.
///
/// What `--count` answers. A line is the default record, so with no record
/// flag this is `grep -c`, and with one it is the same question over
/// paragraphs, periods, seams, texture regions or a declared span - a line
/// being one record among others rather than a case of its own.
///
/// Both sequences ascend, so one walk settles every record. A match wider
/// than a record is left in place rather than consumed, because it holds the
/// records that follow it too. The count stops at `cap`, which `-m` sets, as
/// grep's does: `-vm 1 -c` answers at most one, the line `-vm 1` prints.
/// Where the entry default gives the input its log's records, `entries`,
/// they are the records counted.
///
/// # Errors
///
/// What the unit's records report: see [`trex::records::RecordUnit::records`].
fn records_touched(
    unit: &trex::records::RecordUnit,
    input: &[u8],
    matches: &[trex::Match],
    invert: bool,
    cap: Option<usize>,
    entries: Option<&[(usize, usize)]>,
) -> Result<usize, String> {
    Ok(match entries {
        Some(records) => touched_among(records.iter().copied(), matches, invert, cap),
        // Lines are found as the walk reaches them, so a count over a long
        // input never lists them all.
        None if matches!(unit, trex::records::RecordUnit::Line) => touched_among(lines_of(input), matches, invert, cap),
        None => touched_among(unit.records(input)?.into_iter(), matches, invert, cap),
    })
}

/// How many of `records`, which ascend, hold a match of `matches`, or under
/// `invert` how many hold no match, the count stopping at `cap`: the walk
/// [`records_touched`] makes.
fn touched_among(records: impl Iterator<Item = (usize, usize)>, matches: &[trex::Match], invert: bool, cap: Option<usize>) -> usize {
    let mut held = 0usize;
    let mut at = 0usize;
    for (start, end) in records {
        if cap.is_some_and(|n| held >= n) {
            break;
        }
        while at < matches.len() && matches[at].end <= start {
            at += 1;
        }
        let touched = at < matches.len() && matches[at].start < end;
        if touched != invert {
            held += 1;
        }
    }
    held
}

/// Each line of `input` without its newline, as
/// [`trex::records::RecordUnit::Line`] cuts them, found one at a time; an input
/// ending in a newline has no empty line after it.
fn lines_of(input: &[u8]) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut start = 0;
    std::iter::from_fn(move || {
        if start >= input.len() {
            return None;
        }
        let end = match trex::byte_simd::find(&input[start..], b"\n") {
            Some(at) => start + at,
            None => input.len(),
        };
        let line = (start, end);
        start = end + 1;
        Some(line)
    })
}

/// The matches that cover their line's significant extent, what `-x` keeps,
/// with the members beside them where the scan ran a set.
pub(crate) fn whole_line_matches(
    input: &[u8],
    matches: Vec<trex::Match>,
    members: Vec<usize>,
    index: &LineIndex,
) -> (Vec<trex::Match>, Vec<usize>) {
    let keep: Vec<bool> = matches.iter().map(|m| trex::report::covers_its_line(input, index, m)).collect();
    let matches = matches.into_iter().zip(&keep).filter(|(_, k)| **k).map(|(m, _)| m).collect();
    let members = members.into_iter().zip(&keep).filter(|(_, k)| **k).map(|(i, _)| i).collect();
    (matches, members)
}

/// Whether the argument after `--texture` at `i` names a region kind, with or
/// without the `!` that drops instead of keeping.
fn next_is_a_texture(args: &[String], i: usize) -> bool {
    args.get(i + 1).is_some_and(|next| {
        let name = next.strip_prefix('!').unwrap_or(next);
        trex::shape::RegionKind::NAMES.contains(&name)
    })
}

/// The next input that `inputs` hands over. Each error a container gives
/// when the walk opens it is printed on the way, and `failed` is set.
pub(crate) fn next_input(inputs: &mut trex::files::Walk, failed: &mut bool) -> Option<Source> {
    for found in inputs.by_ref() {
        match found {
            Ok(source) => return Some(source),
            Err(e) => {
                crate::out::say!("trex: {e}");
                *failed = true;
            }
        }
    }
    None
}

/// The kind a file reads as, `None` for one that holds no region, or the
/// error that kept the file from being read.
///
/// The pass runs once for the file and the field is not rebuilt: a file is
/// classified here or not at all, and a scan that follows reads its own.
fn texture_of(src: &Source) -> std::io::Result<Option<trex::shape::RegionKind>> {
    let raw = read_source(src)?;
    Ok(trex::shape::dominant_kind(&trex::encoding::decode(raw)))
}

/// The kind as `--files --texture` prints it: its name, and for a table the
/// period that names the table it found.
fn spelled(kind: trex::shape::RegionKind) -> String {
    match kind {
        trex::shape::RegionKind::Table(period) => format!("table, period {period}"),
        other => other.label().to_string(),
    }
}

/// The painter `--color` and `--colors` ask for: the depth the console
/// renders under `auto` or nothing, none under `never`, what the environment
/// says under `always`, or the depth named; the base palette with the specs
/// applied in order.
pub(crate) fn painter_for(color: Option<&str>, specs: &[String]) -> Result<trex::paint::Painter, String> {
    use trex::paint::{Depth, Painter, Palette};
    let depth = match color {
        None | Some("auto") => Depth::detect(),
        Some("never") => Depth::Off,
        Some("always") => Depth::forced(),
        Some(named) => {
            let depth = Depth::parse(named).ok_or_else(|| {
                format!("--color takes always, never, auto, 16, 256 or truecolor, not {named:?}")
            })?;
            trex::paint::console_ready();
            depth
        }
    };
    let mut palette = Palette::base();
    // The environment is read before the specs, so a `--colors kind:*` on the
    // command line still wins over a level set once in a shell profile.
    match std::env::var(KIND_COLOR_ENV) {
        Ok(level) => {
            let level = trex::paint::KindPaint::parse(&level).ok_or_else(|| {
                format!("{KIND_COLOR_ENV} takes none, values or all, not {level:?}")
            })?;
            palette.set_kind_paint(level);
        }
        Err(std::env::VarError::NotPresent) => {}
        Err(std::env::VarError::NotUnicode(raw)) => {
            return Err(format!("{KIND_COLOR_ENV} is set to something that is not text: {raw:?}"));
        }
    }
    for spec in specs {
        palette.set(spec).map_err(|e| format!("--colors: {e}"))?;
    }
    Ok(Painter::new(depth, palette))
}

/// The variable that sets how much of a line the token kinds paint, for a
/// reader who wants one level every time and does not want to write it on
/// every command. `--colors kind:*:LEVEL` says the same thing for one run.
const KIND_COLOR_ENV: &str = "TREX_KIND_COLOR";

/// The construct the context flags print around a match, in place of a count
/// of lines: the whole record of `unit` the match is in, clipped to the
/// sides the flags asked for.
///
/// `-C` speaks for both sides, `-B` for the lines ahead of the match and
/// `-A` for those after, so `-B unit` shows the construct up to the match and
/// `-C unit` shows all of it. The match's own line is printed either way,
/// which is what makes `-A` and `-B` narrower than `-C` rather than empty.
struct Around {
    unit: trex::records::RecordUnit,
    before: bool,
    after: bool,
}

/// What a report prints for every input, beyond what the scan itself takes.
struct Report<'a> {
    json: bool,
    /// `--count`: how many records hold a match, which are lines until
    /// `--record` names another unit. The spelling `grep -c` and `rg
    /// --count` both use.
    count: bool,
    /// `--count-matches`: how many matches there are, which is a different
    /// number wherever two matches share a record.
    count_matches: bool,
    /// What `--count` counts one of, which `--record` names and which is a
    /// line where it named nothing.
    record_unit: &'a trex::records::RecordUnit,
    files_with_matches: bool,
    before: usize,
    after: usize,
    /// The construct printed instead of a count of lines, where the context
    /// flags named one.
    around: Option<&'a Around>,
    template: Option<&'a trex::Template>,
    /// Whether `--explain` was asked for, which is what prints the
    /// explanation under each match. An explainer may exist without it, for
    /// a template that names an axis.
    explain: bool,
    grep: &'a GrepFlags,
    painter: &'a trex::paint::Painter,
    /// What a typed register's value is read and spelled as, absent for a
    /// report that prints no values.
    values: Option<&'a crate::ValueView<'a>>,
}

impl Report<'_> {
    /// The lines printed around each match or selected line, as the context
    /// flags asked for them, and `entries`, the records that play the part of
    /// lines where the entry default gives an input its log's records.
    fn context<'s>(&'s self, entries: Option<&'s [(usize, usize)]>) -> trex::report::Context<'s> {
        trex::report::Context {
            before: self.before,
            after: self.after,
            record: self.around.map(|a| (&a.unit, a.before, a.after)),
            entries,
        }
    }
}

/// One input's report with no path ahead of it: the span and its text per
/// match, or what the flags ask for instead. The hits: the matches, or under
/// `-v` the lines none touches. `entries` are the input's records where the
/// entry default gives it its log's records, and `longest` each match's
/// longest end where the report writes them.
///
/// # Errors
///
/// What the record unit's records report: see
/// [`trex::records::RecordUnit::records`].
// The nine are one report: the input's name, its text, matches and line
// index, the report, the members, the explainer and the longest ends that
// annotate it, and the records the entry default gives it.
#[allow(clippy::too_many_arguments)]
fn report_unprefixed(
    name: &str,
    input: &[u8],
    matches: &[trex::Match],
    index: &LineIndex,
    report: &Report<'_>,
    members: Option<Members<'_>>,
    explaining: Option<&Explaining<'_>>,
    entries: Option<&[(usize, usize)]>,
    longest: Option<&[usize]>,
) -> Result<usize, String> {
    use trex::paint::Role;
    let grep = report.grep;
    let painter = report.painter;
    // Records holding a match, under whatever `--record` said a record is
    // and lines where it said nothing. Under `-v` it is the records none
    // touches, which is what `grep -vc` answers. Walked only where a report
    // reads it, because it walks every record of the input.
    let records_hit = if report.count || grep.invert {
        records_touched(report.record_unit, input, matches, grep.invert, grep.max_count, entries)?
    } else {
        0
    };
    let hits = if grep.invert { records_hit } else { matches.len() };
    if report.count {
        // `--count` answers records, as `grep -c`, `rg --count` and `ugrep
        // -c` do. `--count-matches` answers matches, as `rg
        // --count-matches` does.
        crate::out::line(&records_hit.to_string());
    } else if report.count_matches {
        crate::out::line(&hits.to_string());
    } else if report.files_with_matches {
        if hits > 0 {
            crate::out::line(&painter.paint(Role::Path, name));
        }
    } else if grep.files_without_match {
        if hits == 0 {
            crate::out::line(&painter.paint(Role::Path, name));
        }
    } else if grep.invert || grep.passthru {
        print_lines_report(None, input, matches, index, report, entries)?;
    } else if let Some(t) = report.template {
        print_formatted(name, input, matches, index, t, members, explaining, report.explain, longest);
    } else if report.json {
        print_json_about(input, matches, index, members, explaining, report.values, longest);
    } else if report.before > 0 || report.after > 0 || report.around.is_some() {
        print_with_context(None, input, matches, index, report, members, explaining, entries, longest)?;
    } else {
        print_human_about(input, matches, index, painter, members, explaining, longest);
    }
    Ok(hits)
}

/// One input's record report with no path ahead of it: the count, the
/// JSON objects, or the records' lines.
fn report_records_unprefixed(
    input: &[u8],
    index: &LineIndex,
    hits: &[RecordHit],
    report: &Report<'_>,
    names: &[String],
) {
    if report.count {
        crate::out::line(&hits.len().to_string());
    } else if report.json {
        let objects: Vec<String> = hits.iter().map(|h| record_json(None, input, index, h, names)).collect();
        crate::out::line(&format!("[{}]", objects.join(",")));
    } else if hits.is_empty() {
        crate::out::line("no match");
    } else {
        print_records(None, input, index, hits, report.painter);
    }
}

/// The lines report: under `-v` the lines no match touches, each selected,
/// with the context lines the report asks for around them; under
/// `--passthru` every line, the touched ones selected with their matches
/// painted and the rest carried along. `-m` caps the selected lines. As
/// [`trex::report::lines_report`] writes it, `entries` playing the part of
/// lines where the entry default gives them.
///
/// # Errors
///
/// What [`trex::report::lines_report`] reports.
fn print_lines_report(
    prefix: Option<&str>,
    input: &[u8],
    matches: &[trex::Match],
    index: &LineIndex,
    report: &Report<'_>,
    entries: Option<&[(usize, usize)]>,
) -> Result<(), String> {
    let grep = report.grep;
    let context = report.context(entries);
    trex::report::lines_report_bytes(prefix, input, matches, index, grep.invert, grep.max_count, &context, report.painter, &mut |l| {
        crate::out::bytes_line(l);
    })
}

/// How `scan --fields` reads its inputs.
struct FieldsScan<'a> {
    pattern: &'a trex::ast::Pattern,
    /// The pattern as written: `\{name}` takes the fields a `fields` line
    /// gives `name`.
    source: &'a str,
    shapes: &'a trex::ShapeSet,
    paths: &'a [String],
    text: Option<Vec<u8>>,
    walk: &'a WalkOptions,
    windowing: &'a Windowing,
    unit: &'a trex::records::RecordUnit,
    binary: bool,
    json: bool,
    require_match: bool,
}

/// `scan --fields`: the records the pattern's fields read from each input,
/// as `infer` reports the records of the lines it built from, the fields as
/// [`trex::infer::build::fields_for`] chooses them. The table numbers the
/// records from one and gives each record's lines in its input, and
/// the path of each where there is more than one input; `--json` writes
/// them as one array, each with its path where it was read from one.
fn scan_fields(how: FieldsScan<'_>) -> ExitCode {
    let fields = trex::infer::build::fields_for(how.source, how.pattern, how.shapes);
    let asked = trex::window::Asked { numbers: true, offsets: false, binary: how.binary, ..trex::window::Asked::default() };
    let mut records: Vec<(Option<String>, trex::infer::build::Record)> = Vec::new();
    let mut parts = 0usize;
    let mut failed = false;
    // Each input's records are read when the input is read, so no input is
    // kept in memory after its records are taken.
    let mut take = |path: Option<String>, part: Part, failed: &mut bool| {
        parts += 1;
        if part.binary && !how.binary {
            return;
        }
        let text = String::from_utf8_lossy(&part.text);
        match trex::infer::build::read_records(&fields, how.pattern, how.shapes, &text) {
            Ok(read) => {
                let base = part.line_base.expect("--fields asks for line numbers, so the window counts them");
                for mut record in read {
                    for line in &mut record.lines {
                        *line += base;
                    }
                    records.push((path.clone(), record));
                }
            }
            Err(e) => {
                match &path {
                    Some(p) => crate::out::say!("trex: {p}: {e}"),
                    None => crate::out::say!("trex: --text: {e}"),
                }
                *failed = true;
            }
        }
    };
    match (&how.text, how.paths.is_empty()) {
        (Some(bytes), _) => match Part::of_text(bytes.clone(), how.windowing.select, how.unit) {
            Ok(part) => take(None, part, &mut failed),
            Err(e) => {
                crate::out::say!("trex: --text: {e}");
                failed = true;
            }
        },
        (None, true) => match read_part(&Source::Stdin, how.windowing.select, how.unit, asked) {
            Ok(part) => take(Some("-".to_string()), part, &mut failed),
            Err(e) => {
                crate::out::say!("trex: -: {e}");
                failed = true;
            }
        },
        (None, false) => {
            let mut inputs = trex::files::Walk::new(how.paths, how.walk);
            for e in inputs.errors_found() {
                crate::out::say!("trex: {e}");
                failed = true;
            }
            while let Some(src) = next_input(&mut inputs, &mut failed) {
                match read_part_to_search(&src, how.windowing.select, how.unit, asked) {
                    Ok(part) => take(Some(src.name()), part, &mut failed),
                    Err(e) => {
                        crate::out::say!("trex: {}: {e}", src.name());
                        failed = true;
                    }
                }
            }
        }
    }
    if how.json {
        let objects: Vec<String> = records
            .iter()
            .map(|(path, record)| {
                let lines: Vec<String> = record.lines.iter().map(|l| (l + 1).to_string()).collect();
                let values = json_members(&fields, &record.values, None);
                let path = match path {
                    Some(p) => format!("\"path\":\"{}\",", crate::json_escape(p)),
                    None => String::new(),
                };
                format!("{{{path}\"lines\":[{}],\"values\":{{{}}}}}", lines.join(","), values.join(","))
            })
            .collect();
        println!("[{}]", objects.join(","));
    } else {
        let several = parts > 1;
        let mut table: Vec<Vec<String>> = vec![
            several
                .then(|| "path".to_string())
                .into_iter()
                .chain(["record", "lines"].into_iter().map(str::to_string))
                .chain(fields.iter().map(|f| f.name.clone()))
                .collect(),
        ];
        for (i, (path, record)) in records.iter().enumerate() {
            let values = record.values.iter().map(|v| match v {
                Some(v) => v.joined().replace('\n', "\\n"),
                None => "-".to_string(),
            });
            let named = several.then(|| path.clone().expect("several inputs are each read from a path"));
            table.push(named.into_iter().chain([(i + 1).to_string(), line_runs(&record.lines)]).chain(values).collect());
        }
        print!("{}", aligned_table(&table));
    }
    if failed || (how.require_match && records.is_empty()) { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

/// The positional a command reads before anything else, as `redact` reads
/// its PATTERN: the first argument, or the one after a leading `--`, with the
/// index the rest of the arguments start at and whether `--` already ended the
/// options. A flag in its place is refused, naming the flag.
pub(crate) fn leading_positional<'a>(command: &str, what: &str, args: &'a [String]) -> Option<(&'a String, usize, bool)> {
    match args.first().map(String::as_str) {
        Some("--") => match args.get(1) {
            Some(first) => Some((first, 2, true)),
            None => {
                crate::out::say!("trex {command}: a {what} comes after --");
                None
            }
        },
        Some(first) if crate::is_flag(first) => {
            crate::out::say!("trex {command}: a {what} comes first, not {first}; one that begins with a dash goes after --");
            None
        }
        Some(_) => Some((&args[0], 1, false)),
        None => None,
    }
}

/// The usage `trex scan` prints: every flag it takes.
const SCAN_USAGE: &str = "usage: trex scan PATTERN [FILE|DIR|-]... [--text STRING] [--lib FILE|DIR] [--shape|--shape-after|--kind|--let DECL] [--declare LINE] [-e PATTERN]... [-f FILE]... [--patterns FILE] [--single-match] [--json] [--format TEMPLATE] [--fields] [--values SPELLING] [--duration-unit UNIT] [--explain] [--longest-end] [--count|--count-matches|-l|-L|--files] [-v] [-x] [-o] [-m N] [-A N] [-B N] [-C N|UNIT] [-H|--no-filename] [--passthru] [--color WHEN] [--colors SPEC]... [--stats[=line]] [--require-match] [--record UNIT|--record-start PATTERN|--record-span PATTERN] [--all|--any|--none|--at-least N] [--not PATTERN]... [--rules FILE|DIR]... [--sarif] [--github] [--fix [--dry-run] [-i] [-U]] [--index|--no-index] [--hidden] [--no-ignore] [--no-open] [--binary] [--bytes [--decode]] [-g GLOB]... [-t TYPE]... [-T TYPE]... [--type-list] [--texture KIND] [--sort KEY] [--sortr KEY] [--chunk-size N] [--dual-grain] [--gpu|--cpu] [--head N|--tail N|--lines A..B] [--follow [--keep-count]]";

/// Print what `trex scan --help` shows: the usage, then the flags whose
/// reading is not plain from their names.
fn print_scan_help() {
    println!("{SCAN_USAGE}");
    println!();
    println!("  --count          how many records hold a match, a line unless --record says otherwise, as grep -c");
    println!("  --count-matches  how many matches there are, as rg --count-matches");
    println!("  --head N         scan the first N records of each input, lines unless --record says otherwise;");
    println!("                   --tail N the last N, --lines A..B records A through B");
    println!("  --follow         scan what each file gains as it grows, after its --tail");
    println!("  --keep-count     keep a followed file's -m count when it is truncated or replaced");
    println!("  --bytes          read every pattern as a regular expression over the input's own bytes, binary files included;");
    println!("                   with --decode, over its text, as a scan does");
    println!("  --longest-end    report where each match's longest reading ends: longest_end=N on a report's lines,");
    println!("                   longest_end in --json; ${{longest_end}} and ${{0:longest}} ask for it in a --format");
    println!("  a PATTERN or FILE that begins with a dash goes after --");
}

pub fn run_scan(args: &[String]) -> ExitCode {
    let started = std::time::Instant::now();
    if args.is_empty() {
        crate::out::say!("{SCAN_USAGE}");
        return ExitCode::FAILURE;
    }
    if crate::opens_with_help(args) {
        print_scan_help();
        return ExitCode::SUCCESS;
    }
    let mut positionals: Vec<String> = Vec::new();
    let mut text: Option<Vec<u8>> = None;
    let mut json = false;
    let mut require_match = false;
    let mut chunk_size: Option<usize> = None;
    let mut dual_grain = false;
    let mut backend = trex::Backend::Auto;
    let mut decls = trex::Declarations::new();
    let mut before = 0usize;
    let mut after = 0usize;
    // The construct `-A`, `-B` and `-C` print instead of a count of lines,
    // held as the word written until the record flags have been read, since
    // `record` names whatever those defined.
    let mut around: Option<(String, bool, bool)> = None;
    let mut count = false;
    let mut count_matches = false;
    let mut files_with_matches = false;
    let mut with_filename: Option<bool> = None;
    let mut walk = WalkOptions::default();
    let mut binary = false;
    let mut raw = RawFlags::default();
    let mut explain = false;
    let mut fields_table = false;
    let mut format: Option<String> = None;
    // Exact by default: the typed parsers hold a value exactly and a JSON
    // number is a double, so a rounded value could disagree with the very
    // predicate that selected the match with nothing in the output saying so.
    // A duration defaults to the nanoseconds it is held and compared in.
    let mut style = trex::typed::ValueStyle::new();
    let mut grep = GrepFlags::default();

    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        if paths_only || !crate::is_flag(&args[i]) {
            positionals.push(args[i].clone());
            i += 1;
            continue;
        }
        if args[i] == "--" {
            paths_only = true;
            i += 1;
            continue;
        }
        match grep.windowing.take(args, &mut i) {
            Some(Ok(())) => {
                i += 1;
                continue;
            }
            Some(Err(e)) => {
                crate::out::say!("trex: {e}");
                return ExitCode::FAILURE;
            }
            None => {}
        }
        let arg = args[i].as_str();
        // The grep flags take their value after `=` as well as as the next
        // argument, as ripgrep spells them.
        let (flag, attached) = match arg.split_once('=') {
            Some((f, v))
                if matches!(
                    f,
                    "--color"
                        | "--colors"
                        | "--glob"
                        | "--type"
                        | "--type-not"
                        | "--regexp"
                        | "--pattern"
                        | "--file"
                        | "--max-count"
                        | "--sort"
                        | "--sortr"
                        | "--stats"
                        | "--at-least"
                        | "--not"
                        | "--record"
                        | "--record-start"
                        | "--record-span"
                        | "--patterns"
                        | "--rules"
                ) =>
            {
                (f, Some(v))
            }
            _ => (arg, None),
        };
        macro_rules! value {
            ($what:expr) => {
                match flag_value(args, &mut i, attached, flag, $what) {
                    Ok(v) => v,
                    Err(e) => {
                        crate::out::say!("trex: {e}");
                        return ExitCode::FAILURE;
                    }
                }
            };
        }
        match flag {
            "--shape" | "--shape-after" | "--kind" | "--let" | "--declare" => {
                raw.declaring(flag);
                i += 1;
                if let Err(e) = declare_flag(&mut decls, &args[i - 1], args.get(i)) {
                    crate::out::say!("trex: {e}");
                    return ExitCode::FAILURE;
                }
            }
            "--lib" => {
                raw.declaring(flag);
                i += 1;
                let Some(path) = args.get(i) else {
                    crate::out::say!("trex: --lib needs a pattern file, or a directory of .trex files");
                    return ExitCode::FAILURE;
                };
                if let Err(e) = declare_file(&mut decls, path) {
                    crate::out::say!("trex: {e}");
                    return ExitCode::FAILURE;
                }
            }
            "--json" => json = true,
            "--require-match" => require_match = true,
            "--dual-grain" => dual_grain = true,
            "--gpu" => backend = trex::Backend::Gpu,
            "--cpu" | "--nogpu" => backend = trex::Backend::Cpu,
            "--count" => count = true,
            "--count-matches" => count_matches = true,
            "-l" | "--files-with-matches" => files_with_matches = true,
            "-H" | "--with-filename" => with_filename = Some(true),
            "--no-filename" => with_filename = Some(false),
            "--hidden" => walk.hidden = true,
            "--no-ignore" => walk.no_ignore = true,
            "--no-open" => walk.no_open = true,
            "--binary" => binary = true,
            "--bytes" => raw.bytes = true,
            "--decode" => raw.decode = true,
            "--explain" => explain = true,
            "--longest-end" => grep.longest_end = true,
            "--fields" => fields_table = true,
            "--format" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    crate::out::say!("trex: --format needs a template, as in '${{path}}:${{line}}: ${{0}}'");
                    return ExitCode::FAILURE;
                };
                format = Some(v.clone());
            }
            "--duration-unit" => {
                i += 1;
                match args.get(i).map(String::as_str) {
                    Some("ns") => style.duration = trex::typed::DurationUnit::Nanoseconds,
                    Some("ms") => style.duration = trex::typed::DurationUnit::Milliseconds,
                    Some("s") => style.duration = trex::typed::DurationUnit::Seconds,
                    other => {
                        let given = other.unwrap_or("nothing");
                        crate::out::say!(
                            "trex: --duration-unit takes ns, ms or s, not {given}. \
                             A duration is held and compared as nanoseconds; ms and s \
                             shift it exactly for a reader."
                        );
                        return ExitCode::FAILURE;
                    }
                }
            }
            "--values" => {
                i += 1;
                match args.get(i).map(String::as_str) {
                    Some("exact") => style.spelling = trex::typed::ValueSpelling::Exact,
                    Some("natural") => style.spelling = trex::typed::ValueSpelling::Natural,
                    Some("tagged") => style.spelling = trex::typed::ValueSpelling::Tagged,
                    other => {
                        // The word is named back, because a typo here changes
                        // what the numbers mean rather than failing to run.
                        let given = other.unwrap_or("nothing");
                        crate::out::say!(
                            "trex: --values takes exact, natural or tagged, not {given}. \
                             exact keeps a value a double cannot represent as a string; \
                             natural rounds it into a JSON number; \
                             tagged writes every value as its kind and its exact text."
                        );
                        return ExitCode::FAILURE;
                    }
                }
            }
            "--chunk-size" => {
                i += 1;
                match count_arg("--chunk-size", args.get(i)) {
                    Ok(v) if v > 0 => chunk_size = Some(v),
                    Ok(_) => {
                        crate::out::say!("trex: --chunk-size needs a positive integer");
                        return ExitCode::FAILURE;
                    }
                    Err(e) => {
                        crate::out::say!("trex: {e}");
                        return ExitCode::FAILURE;
                    }
                }
            }
            "-A" | "--after-context" | "-B" | "--before-context" | "-C" | "--context" => {
                let flag = args[i].clone();
                i += 1;
                let Some(value) = args.get(i).cloned() else {
                    crate::out::say!("trex: {flag} needs a number or a record unit");
                    return ExitCode::FAILURE;
                };
                // Which side of the match the flag speaks for: `-B` the lines
                // ahead of it, `-A` those after, `-C` both.
                let (says_before, says_after) = match flag.as_str() {
                    "-A" | "--after-context" => (false, true),
                    "-B" | "--before-context" => (true, false),
                    _ => (true, true),
                };
                if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) {
                    let n = match count_arg(&flag, Some(&value)) {
                        Ok(n) => n,
                        Err(e) => {
                            crate::out::say!("trex: {e}");
                            return ExitCode::FAILURE;
                        }
                    };
                    if says_before {
                        before = n;
                    }
                    if says_after {
                        after = n;
                    }
                } else {
                    match &mut around {
                        Some((named, b, a)) if *named == value => {
                            *b |= says_before;
                            *a |= says_after;
                        }
                        Some((named, _, _)) => {
                            crate::out::say!(
                                "trex: the context flags name one unit; {named:?} and {value:?} were both given"
                            );
                            return ExitCode::FAILURE;
                        }
                        none => *none = Some((value, says_before, says_after)),
                    }
                }
            }
            "--text" => {
                i += 1;
                text = match crate::text_arg("scan", args.get(i), text.is_some()) {
                    Ok(given) => Some(given),
                    Err(failed) => return failed,
                };
            }
            "-v" | "--invert-match" => grep.invert = true,
            "-x" | "--line-regexp" => grep.whole_line = true,
            // The matched text alone is what every report prints already.
            "-o" | "--only-matching" => {}
            "--passthru" => grep.passthru = true,
            "-L" | "--files-without-match" => grep.files_without_match = true,
            "--files" => grep.files_only = true,
            // `--texture` with no kind after it asks what each file reads as
            // rather than filtering by it, which is the reading a user wants
            // before choosing a filter.
            //
            // What follows is a kind, or it is the rest of the command line.
            // The kinds are a closed set of six, so a word that names one is
            // the value; a word that is absent, opens with a dash, or is a
            // path that exists is the rest of the line. Anything else is a
            // misspelled kind and says so, rather than being taken for a path
            // and reported later as a file that could not be read.
            "--texture" if attached.is_none() && !next_is_a_texture(args, i) => {
                match args.get(i + 1) {
                    None => grep.texture_listing = true,
                    Some(next)
                        if next.starts_with('-') || std::path::Path::new(next).exists() =>
                    {
                        grep.texture_listing = true;
                    }
                    Some(next) => {
                        crate::out::say!(
                            "trex: --texture takes {}, not {next:?}",
                            trex::shape::RegionKind::NAMES.join(", ")
                        );
                        return ExitCode::FAILURE;
                    }
                }
            }
            "--texture" => {
                let value = match flag_value(args, &mut i, attached, "--texture", "a region kind") {
                    Ok(v) => v,
                    Err(e) => {
                        crate::out::say!("trex: {e}");
                        return ExitCode::FAILURE;
                    }
                };
                // `!kind` drops instead of keeping, as the walk's other
                // filters spell a negation.
                let (name, keeps) = match value.strip_prefix('!') {
                    Some(rest) => (rest.to_string(), false),
                    None => (value, true),
                };
                if !trex::shape::RegionKind::NAMES.contains(&name.as_str()) {
                    crate::out::say!(
                        "trex: --texture takes {}, not {name:?}",
                        trex::shape::RegionKind::NAMES.join(", ")
                    );
                    return ExitCode::FAILURE;
                }
                grep.textures.push((name, keeps));
            }
            "--type-list" => grep.type_list = true,
            "--stats" => {
                grep.stats = Some(match attached {
                    None => StatsForm::Lines,
                    Some("line") => StatsForm::Line,
                    Some(other) => {
                        crate::out::say!("trex: --stats takes no value but line, not {other:?}");
                        return ExitCode::FAILURE;
                    }
                });
            }
            "--color" => grep.color = Some(value!("always, never, auto, 16, 256 or truecolor")),
            "--colors" => grep.colors.push(value!("a spec, as in match:fg:red")),
            "-g" | "--glob" => walk.globs.push(value!("a glob, as in '*.rs' or '!*.min.js'")),
            "-t" | "--type" => walk.types.push(value!("a file type; --type-list names them")),
            "-T" | "--type-not" => walk.types_not.push(value!("a file type; --type-list names them")),
            "-e" | "--regexp" | "--pattern" => grep.patterns.push(value!("a pattern")),
            "-f" | "--file" => grep.pattern_files.push(value!("a file of patterns, one a line")),
            "-m" | "--max-count" => {
                let v = value!("a number");
                grep.max_count = Some(match count_arg(flag, Some(&v)) {
                    Ok(n) => n,
                    Err(e) => {
                        crate::out::say!("trex: {e}");
                        return ExitCode::FAILURE;
                    }
                });
            }
            "--keep-count" => grep.keep_count = true,
            "--sort" | "--sortr" => {
                let key = value!("path, modified, accessed or created");
                match trex::files::SortKey::parse(&key) {
                    Some(k) => walk.sort = Some(trex::files::Sort { key: k, reverse: flag == "--sortr" }),
                    None => {
                        crate::out::say!("trex: {flag} takes path, modified, accessed or created, not {key:?}");
                        return ExitCode::FAILURE;
                    }
                }
            }
            "--all" | "--any" | "--none" | "--at-least" => {
                let rule = match flag {
                    "--all" => Quantifier::All,
                    "--any" => Quantifier::Any,
                    "--none" => Quantifier::None,
                    _ => {
                        let n = value!("a number");
                        match count_arg(flag, Some(&n)) {
                            Ok(n) => Quantifier::AtLeast(n),
                            Err(e) => {
                                crate::out::say!("trex: {e}");
                                return ExitCode::FAILURE;
                            }
                        }
                    }
                };
                if let Some(earlier) = grep.rule {
                    crate::out::say!(
                        "trex: {} and {} are two rules; a query takes one",
                        quantifier_flag(earlier),
                        quantifier_flag(rule)
                    );
                    return ExitCode::FAILURE;
                }
                grep.rule = Some(rule);
            }
            "--not" => grep.nots.push(value!("a pattern the record must not contain")),
            "--record" | "--record-start" | "--record-span" => {
                let what = value!(if flag == "--record" {
                    "line, paragraph, file, period, seam, bind, bind:Q, auto, texture, shape, block, unit, unit:ROLE or entry"
                } else {
                    "a pattern"
                });
                if grep.record.is_some() {
                    crate::out::say!("trex: {flag} names a second record definition; a query takes one");
                    return ExitCode::FAILURE;
                }
                grep.record = Some(match flag {
                    "--record" => RecordSpec::Named(what),
                    "--record-start" => RecordSpec::Start(what),
                    _ => RecordSpec::Span(what),
                });
            }
            "--patterns" => {
                let file = value!("a pattern file: let lines and bare patterns as the members");
                if grep.patterns_file.is_some() {
                    crate::out::say!("trex: --patterns names a second file; a scan runs one set");
                    return ExitCode::FAILURE;
                }
                grep.patterns_file = Some(file);
            }
            "--single-match" => grep.single_match = true,
            "--rules" => grep.rules.push(value!("a pattern file of rules, or a directory of .trex files")),
            "--index" => grep.index = true,
            "--no-index" => grep.no_index = true,
            "--sarif" => grep.sarif = true,
            "--github" => grep.github = true,
            "--fix" => grep.fix = true,
            "--dry-run" => grep.dry_run = true,
            "-i" | "--interactive" => grep.interactive = true,
            // Every fix applied without a question: what a review that
            // accepted all would have done.
            "-U" | "--update-all" => {
                grep.fix = true;
                grep.interactive = false;
            }
            "-h" | "--help" => {
                print_scan_help();
                return ExitCode::SUCCESS;
            }
            _ => return crate::unknown_flag("scan", arg),
        }
        i += 1;
    }
    if let Some(why) = raw.refusal("scan") {
        crate::out::say!("{why}");
        return ExitCode::FAILURE;
    }
    if raw.bytes && fields_table {
        crate::out::say!("trex scan: --bytes takes no --fields, which prints the parts of a \\{{name}} in a TREX pattern");
        return ExitCode::FAILURE;
    }
    if raw.bytes && grep.index {
        crate::out::say!("trex scan: --bytes takes no --index; an index is made from the text of each file, and --bytes reads the file's own bytes");
        return ExitCode::FAILURE;
    }
    binary |= raw.bytes;
    walk.archives_only = raw.bytes;
    walk.contents = trex::files::Contents::for_search(binary);
    let mut shapes = raw.shapes(&decls);

    if grep.type_list {
        for (name, globs) in trex::files::type_list() {
            crate::out::line(&format!("{name}: {}", globs.join(", ")));
        }
        return ExitCode::SUCCESS;
    }
    if let Err(e) = walk.check() {
        crate::out::say!("trex: {e}");
        return ExitCode::FAILURE;
    }
    let painter = match painter_for(grep.color.as_deref(), &grep.colors) {
        Ok(p) => p,
        Err(e) => {
            crate::out::say!("trex: {e}");
            return ExitCode::FAILURE;
        }
    };
    if grep.files_only {
        // The files a scan would read, and no scan: under the paths named,
        // or the current directory where none is.
        let roots = if positionals.is_empty() { vec![".".to_string()] } else { positionals };
        let a_directory = roots.iter().any(|p| std::path::Path::new(p).is_dir());
        let mut inputs = trex::files::Walk::new(&roots, &walk);
        let errors = inputs.errors_found();
        let mut failed = !errors.is_empty();
        for e in &errors {
            crate::out::say!("trex: {e}");
        }
        // A scan skips a binary file unless `--binary` asks for it, refusing
        // a lone named one aloud and passing over the rest, so a listing
        // drops the same files the same way.
        let lone = !a_directory && !inputs.several();
        // `--files --texture` names what each file reads as. The kinds given
        // still filter, so the two together list the files of one kind and
        // say which it is; `--texture` with no kind after it is the listing
        // alone, which is the reading a user wants before choosing a filter.
        let naming = grep.texture_listing;
        while let Some(src) = next_input(&mut inputs, &mut failed) {
            let src = &src;
            if !binary {
                let holds_nul = match src {
                    Source::File(path) => trex::files::is_binary_file(path),
                    Source::Member { bytes, .. } => Ok(src.is_binary(bytes)),
                    Source::Stdin => Ok(false),
                };
                match holds_nul {
                    Ok(false) => {}
                    Ok(true) => {
                        if lone {
                            crate::out::say!("trex: {} holds a NUL byte and is binary; --binary lists it", src.name());
                            failed = true;
                        }
                        continue;
                    }
                    Err(e) => {
                        crate::out::say!("trex: cannot read {}: {e}", src.name());
                        failed = true;
                        continue;
                    }
                }
            }
            let kind = if naming || !grep.textures.is_empty() {
                match texture_of(src) {
                    Ok(kind) => kind,
                    Err(e) => {
                        crate::out::say!("trex: cannot read {}: {e}", src.name());
                        failed = true;
                        continue;
                    }
                }
            } else {
                None
            };
            if !grep.textures.is_empty() && !trex::shape::keeps_texture(&grep.textures, kind) {
                continue;
            }
            let name = painter.paint(trex::paint::Role::Path, &src.name());
            match (naming, kind) {
                (true, Some(kind)) => crate::out::line(&format!("{name}: {}", spelled(kind))),
                (true, None) => crate::out::line(&format!("{name}: no region")),
                _ => crate::out::line(&name),
            }
        }
        return if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS };
    }
    if let Some(why) = grep.windowing.follow_refusal() {
        crate::out::say!("trex scan: {why}");
        return ExitCode::FAILURE;
    }
    if grep.keep_count && !grep.windowing.follow {
        crate::out::say!(
            "trex scan: --keep-count keeps a followed file's -m count when it is truncated, replaced or removed, and takes --follow"
        );
        return ExitCode::FAILURE;
    }
    if grep.keep_count && grep.max_count.is_none() {
        crate::out::say!("trex scan: --keep-count keeps the count -m caps, and no -m was given");
        return ExitCode::FAILURE;
    }
    // A window is read input by input, and an index summarizes each file
    // whole: one built from part of a file would refuse the file for what
    // only the rest of it contains.
    if grep.index && (grep.windowing.select.is_some() || grep.windowing.follow) {
        crate::out::say!("trex scan: --index summarizes whole files and takes no --head, --tail, --lines or --follow");
        return ExitCode::FAILURE;
    }
    // Rules are their own scan: each finding under its rule, with the
    // reports and the fixes a rule carries, and none of the flags that read
    // one pattern's matches.
    if !grep.rules.is_empty() {
        if !grep.patterns.is_empty() || !grep.pattern_files.is_empty() || grep.patterns_file.is_some() {
            crate::out::say!("trex scan: --rules names the rules and takes no -e, -f or --patterns");
            return ExitCode::FAILURE;
        }
        // Under rules, `--record` names only the unit a window counts, the
        // rules carrying their own record units.
        let record_query = grep.rule.is_some()
            || !grep.nots.is_empty()
            || (grep.record.is_some() && grep.windowing.select.is_none());
        if record_query
            || grep.invert
            || grep.whole_line
            || grep.passthru
            || grep.single_match
            || explain
            || grep.stats.is_some()
        {
            crate::out::say!(
                "trex scan: --rules reports findings and takes no record query, -v, -x, --passthru, --single-match, --explain or --stats; --record names the unit --head, --tail and --lines count"
            );
            return ExitCode::FAILURE;
        }
        if grep.windowing.follow
            && (grep.fix || count || count_matches || files_with_matches || grep.files_without_match || grep.sarif)
        {
            crate::out::say!(
                "trex scan: a followed file never ends, so --follow takes no report that is written once the input ends: --fix, --count, --count-matches, -l, -L or --sarif"
            );
            return ExitCode::FAILURE;
        }
        let record_unit = match record_unit_of(grep.record.as_ref(), &shapes) {
            Ok(unit) => unit,
            Err(e) => {
                crate::out::say!("trex: {e}");
                return ExitCode::FAILURE;
            }
        };
        if backend == trex::Backend::Gpu || dual_grain || chunk_size.is_some() {
            crate::out::say!(
                "trex scan: rules scan over one lex on the CPU engines and take no --gpu, --dual-grain or --chunk-size"
            );
            return ExitCode::FAILURE;
        }
        if (before > 0 || after > 0) && !grep.fix {
            crate::out::say!(
                "trex scan: --rules prints one line per finding and takes no context lines; -C sets the diff context under --fix --dry-run"
            );
            return ExitCode::FAILURE;
        }
        let reports = [
            json,
            grep.sarif,
            grep.github,
            format.is_some(),
            count,
            count_matches,
            files_with_matches,
            grep.files_without_match,
        ]
        .iter()
        .filter(|&&asked| asked)
        .count();
        if reports > 1 {
            crate::out::say!(
                "trex scan: --json, --sarif, --github, --format, --count, --count-matches, -l and -L are each a report of their own; give one"
            );
            return ExitCode::FAILURE;
        }
        if grep.fix && reports > 0 {
            crate::out::say!(
                "trex scan: --fix applies the fixes and prints no report; drop --json, --sarif, --github, --format, --count, -l or -L"
            );
            return ExitCode::FAILURE;
        }
        if (grep.dry_run || grep.interactive) && !grep.fix {
            crate::out::say!("trex scan: --dry-run and --interactive review fixes and take --fix");
            return ExitCode::FAILURE;
        }
        if grep.interactive && grep.dry_run {
            crate::out::say!("trex scan: --interactive reviews each fix and takes no --dry-run; -U applies every fix");
            return ExitCode::FAILURE;
        }
        if grep.longest_end
            && (grep.fix
                || grep.sarif
                || grep.github
                || count
                || count_matches
                || files_with_matches
                || grep.files_without_match)
        {
            crate::out::say!(
                "trex scan: --longest-end writes each finding's longest end on its report and takes no --fix, --sarif, --github, --count, --count-matches, -l or -L"
            );
            return ExitCode::FAILURE;
        }
        return crate::cli_rules::run(crate::cli_rules::RulesRun {
            shapes,
            rules: &grep.rules,
            paths: positionals,
            text,
            walk,
            json,
            sarif: grep.sarif,
            github: grep.github,
            longest_end: grep.longest_end,
            format,
            count,
            files_with_matches,
            files_without_match: grep.files_without_match,
            max_count: grep.max_count,
            keep_count: grep.keep_count,
            require_match,
            binary,
            read: raw.read(),
            fix: grep.fix,
            dry_run: grep.dry_run,
            interactive: grep.interactive,
            context: if before > 0 || after > 0 { before.max(after) } else { DIFF_CONTEXT },
            painter,
            windowing: grep.windowing,
            unit: record_unit,
        });
    }

    // What the scan runs: the set `--patterns` names, whose members are what
    // is scanned, each match reported under its member's name; or one
    // pattern, the -e patterns and the -f files' lines joined as an
    // alternation where there are several, or else the first positional.
    let mut patterns = grep.patterns.clone();
    for file in &grep.pattern_files {
        match trex::encoding::read_text(file) {
            Ok(lines) => {
                patterns.extend(lines.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string));
            }
            Err(e) => {
                crate::out::say!("trex: cannot read the pattern file {file}: {e}");
                return ExitCode::FAILURE;
            }
        }
    }
    // The pattern as written, which `--fields` reads a `\{name}` from.
    let mut pattern_text = String::new();
    let scanning = if let Some(file) = &grep.patterns_file {
        if !grep.patterns.is_empty() || !grep.pattern_files.is_empty() {
            crate::out::say!("trex scan: --patterns names the members and takes no -e or -f");
            return ExitCode::FAILURE;
        }
        match trex::PatternSet::from_file(std::path::Path::new(file), &mut shapes) {
            Ok(set) if set.is_empty() => {
                crate::out::say!("trex scan: {file} holds no pattern");
                return ExitCode::FAILURE;
            }
            Ok(set) => Scanning::Set(Box::new(set)),
            Err(e) => {
                crate::out::say!("trex: {}", e.msg);
                return ExitCode::FAILURE;
            }
        }
    } else {
        let pattern_src = if grep.patterns.is_empty() && grep.pattern_files.is_empty() {
            if positionals.is_empty() {
                crate::out::say!("trex scan: a pattern is needed: PATTERN, -e PATTERN, -f FILE or --patterns FILE");
                return ExitCode::FAILURE;
            }
            positionals.remove(0)
        } else if patterns.is_empty() {
            crate::out::say!("trex scan: the pattern files hold no pattern");
            return ExitCode::FAILURE;
        } else if patterns.len() == 1 {
            patterns.remove(0)
        } else {
            // Each is read alone first, so one whose brackets only close in
            // the join is refused, and the place of a mistake is a place in it.
            for src in &patterns {
                if let Err(e) = trex::parser::parse_with_shapes(src, &shapes) {
                    crate::out::say!("trex: {}", crate::out::pattern_error(src, &e));
                    return ExitCode::FAILURE;
                }
            }
            // A plain group captures in a raw search, so the join's do not.
            let (open, between) = if raw.bytes { ("(?:", "|") } else { ("(", " | ") };
            patterns.iter().map(|p| format!("{open}{p})")).collect::<Vec<_>>().join(between)
        };
        pattern_text.clone_from(&pattern_src);
        match trex::parser::parse_with_shapes(&pattern_src, &shapes) {
            Ok(p) => Scanning::One(p),
            Err(e) => {
                crate::out::say!("trex: {}", crate::out::pattern_error(&pattern_src, &e));
                return ExitCode::FAILURE;
            }
        }
    };
    // Each input is read as text, so a pattern for another kind of file is
    // refused.
    if let Some(why) = scanning.patterns().into_iter().find_map(crate::out::refusal_over_text) {
        crate::out::say!("trex: {why}");
        return ExitCode::FAILURE;
    }
    if let Some(note) = scanning.patterns().into_iter().find_map(crate::out::note_on_empty) {
        crate::out::say!("trex: {note}");
    }
    let paths = positionals;

    if fields_table {
        let Scanning::One(pattern) = &scanning else {
            crate::out::say!("trex scan: --fields reads one pattern's fields and takes no --patterns set");
            return ExitCode::FAILURE;
        };
        let others = format.is_some()
            || count
            || count_matches
            || files_with_matches
            || explain
            || grep.longest_end
            || before > 0
            || after > 0
            || around.is_some()
            || grep.queries()
            || grep.invert
            || grep.passthru
            || grep.files_without_match
            || grep.files_only
            || grep.windowing.follow;
        if others {
            crate::out::say!(
                "trex scan: --fields prints its own table of records and takes no --format, count, file listing, \
                 context, --explain, --longest-end, record query, -v, --passthru or --follow"
            );
            return ExitCode::FAILURE;
        }
        let unit = match window_unit("scan", &grep.windowing, None, &shapes) {
            Ok(unit) => unit,
            Err(e) => {
                crate::out::say!("{e}");
                return ExitCode::FAILURE;
            }
        };
        return scan_fields(FieldsScan {
            pattern,
            source: &pattern_text,
            shapes: &shapes,
            paths: &paths,
            text,
            walk: &walk,
            windowing: &grep.windowing,
            unit: &unit,
            binary,
            json,
            require_match,
        });
    }

    // `-C record` asks what a record is, not for a record query. Naming it in
    // a context flag is the whole signal: the record flags still say what a
    // record is, and the report stays one line per match with that record
    // printed around it. A query asked for outright, by `--rule` or `--not`,
    // still refuses context, because those two reports cannot both be printed.
    grep.record_is_the_context = around.as_ref().is_some_and(|(named, _, _)| named == "record");

    // What a record is, read here because three separate things need it and
    // none implies another: a record query groups by it, `--count` counts
    // the records holding a match, and `--head`, `--tail` and `--lines`
    // count it. Read after the set, whose file may declare a kind a
    // `--record-start` pattern names.
    let record_unit = match record_unit_of(grep.record.as_ref(), &shapes) {
        Ok(unit) => unit,
        Err(e) => {
            crate::out::say!("trex: {e}");
            return ExitCode::FAILURE;
        }
    };

    // A record-level query holds its patterns apart rather than joined, so
    // each is parsed on its own, with what a record must not contain and what
    // a record is; the members of a set are its patterns, under their names.
    let query = if grep.queries() {
        let parse = |src: &str| match trex::parser::parse_with_shapes(src, &shapes) {
            Ok(p) => read_over_text(p),
            Err(e) => Err(crate::out::pattern_error(src, &e)),
        };
        let (positives, set) = match &scanning {
            Scanning::Set(set) => (Vec::new(), Some((**set).clone())),
            Scanning::One(p) if patterns.is_empty() => (vec![p.clone()], None),
            Scanning::One(_) => {
                let mut positives = Vec::with_capacity(patterns.len());
                for src in &patterns {
                    match parse(src) {
                        Ok(p) => positives.push(p),
                        Err(e) => {
                            crate::out::say!("trex: {e}");
                            return ExitCode::FAILURE;
                        }
                    }
                }
                (positives, None)
            }
        };
        let mut negatives = Vec::with_capacity(grep.nots.len());
        for src in &grep.nots {
            match parse(src) {
                Ok(p) => negatives.push(p),
                Err(e) => {
                    crate::out::say!("trex: --not: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some(Query {
            quantifier: grep.rule.unwrap_or(Quantifier::Any),
            positives,
            set,
            negatives,
            unit: record_unit.clone(),
        })
    } else {
        None
    };
    // The construct the context flags print, resolved now that the record
    // flags have been read: `record` is whatever they defined, and every
    // other word is a unit in its own right.
    let around = match around {
        None => None,
        Some((named, says_before, says_after)) => {
            let unit = if named == "record" {
                if grep.record.is_none() {
                    crate::out::say!(
                        "trex: the context flags read `record` from --record, --record-start or --record-span, and none was given"
                    );
                    return ExitCode::FAILURE;
                }
                record_unit.clone()
            } else {
                match trex::records::RecordUnit::parse(&named) {
                    Ok(unit) => unit,
                    Err(e) => {
                        crate::out::say!("trex: the context flags take a number or a record unit: {e}");
                        return ExitCode::FAILURE;
                    }
                }
            };
            Some(Around { unit, before: says_before, after: says_after })
        }
    };
    let report_template = match &format {
        Some(src) => match trex::Template::parse_report_of_kinds(src, &scanning.capture_kinds()) {
            Ok(t) => Some(t),
            Err(e) => {
                crate::out::say!("trex: --format error at byte {}: {}", e.pos, e.msg);
                return ExitCode::FAILURE;
            }
        },
        None => None,
    };
    // The explainer is built once per input, for `--explain` and for a
    // template that names an axis; a template that names none costs what it
    // always did, because the analyses behind the axes are built only here.
    let explaining_wanted =
        explain || report_template.as_ref().is_some_and(trex::Template::reads_explanation);
    // The longest ends are found for `--longest-end` and for a template that
    // writes one, which asks by itself; a scan asked for neither never reads
    // them.
    let wants_longest = grep.longest_end || report_template.as_ref().is_some_and(trex::Template::reads_longest);
    // The statistics read which rung answered and what the lexes cost, both
    // of which the trace keeps only when asked. Turning it on here is what
    // makes those lines cost nothing to a run that does not print them.
    if grep.stats.is_some() {
        trex::trace::record();
    }
    if count && count_matches {
        crate::out::say!(
            "trex scan: --count counts the records holding a match and --count-matches counts the matches; give one"
        );
        return ExitCode::FAILURE;
    }
    if grep.single_match && scanning.set().is_none() {
        crate::out::say!("trex scan: --single-match keeps each member's first match and takes --patterns");
        return ExitCode::FAILURE;
    }
    if scanning.set().is_some() && (backend == trex::Backend::Gpu || dual_grain || chunk_size.is_some()) {
        crate::out::say!(
            "trex scan: a set's members scan over one lex on the CPU engines and take no --gpu, --dual-grain or --chunk-size"
        );
        return ExitCode::FAILURE;
    }
    if query.is_some() && (backend == trex::Backend::Gpu || dual_grain || chunk_size.is_some()) {
        crate::out::say!(
            "trex scan: a record query reads its records on the CPU engines and takes no --gpu, --dual-grain or --chunk-size"
        );
        return ExitCode::FAILURE;
    }
    let context = before > 0 || after > 0 || around.is_some();
    if report_template.is_some() && (json || count || count_matches || files_with_matches || context) {
        crate::out::say!(
            "trex: --format prints one line per match and takes no --json, --count, --count-matches, -l or context lines"
        );
        return ExitCode::FAILURE;
    }
    if grep.invert && (json || format.is_some() || explain || grep.passthru) {
        crate::out::say!("trex: -v prints the lines no match touches and takes no --json, --format, --explain or --passthru");
        return ExitCode::FAILURE;
    }
    if grep.passthru
        && (json
            || format.is_some()
            || count
            || count_matches
            || files_with_matches
            || grep.files_without_match
            || explain
            || context)
    {
        crate::out::say!(
            "trex: --passthru prints every line and takes no --json, --format, --count, --count-matches, -l, -L, --explain or context lines"
        );
        return ExitCode::FAILURE;
    }
    if grep.files_without_match && (files_with_matches || count || count_matches || json || format.is_some()) {
        crate::out::say!(
            "trex: -L names the inputs with no match and takes no -l, --count, --count-matches, --json or --format"
        );
        return ExitCode::FAILURE;
    }
    if grep.stats.is_some() && json {
        crate::out::say!("trex: --stats prints after the report and takes no --json");
        return ExitCode::FAILURE;
    }
    if query.is_some()
        && (format.is_some()
            || explain
            || context
            || grep.invert
            || grep.passthru
            || grep.whole_line
            || grep.single_match)
    {
        crate::out::say!(
            "trex: a record query prints the records that qualify and takes no --format, --explain, context lines, -v, --passthru, -x or --single-match"
        );
        return ExitCode::FAILURE;
    }
    if grep.longest_end
        && (count
            || count_matches
            || files_with_matches
            || grep.files_without_match
            || grep.invert
            || grep.passthru
            || query.is_some())
    {
        crate::out::say!(
            "trex: --longest-end writes each match's longest end on its report and takes no --count, --count-matches, -l, -L, -v, --passthru or record query"
        );
        return ExitCode::FAILURE;
    }
    // A followed file never ends, so it is scanned as a stream is, each
    // match printed once nothing that arrives later can change it. What a
    // report says once its input has ended, or reads around a match or over
    // the whole input, it cannot say of one.
    if grep.windowing.follow {
        if text.is_some() {
            crate::out::say!("trex scan: --follow follows files by name and takes no --text");
            return ExitCode::FAILURE;
        }
        if count
            || count_matches
            || files_with_matches
            || grep.files_without_match
            || grep.stats.is_some()
            || grep.invert
            || grep.passthru
            || context
            || query.is_some()
            || explaining_wanted
        {
            crate::out::say!(
                "trex scan: a followed file never ends, so --follow takes no report that is written once the input ends or reads around a match: --count, --count-matches, -l, -L, --stats, -v, --passthru, context lines, a record query, --explain or a template naming an axis"
            );
            return ExitCode::FAILURE;
        }
        if wants_longest {
            crate::out::say!(
                "trex scan: a followed file never ends, so no match's longest end is ever known; --follow takes no --longest-end, and no ${{longest_end}} or ${{0:longest}} in a --format"
            );
            return ExitCode::FAILURE;
        }
        if backend == trex::Backend::Gpu || dual_grain || chunk_size.is_some() {
            crate::out::say!(
                "trex scan: a followed file is scanned as it grows by the stream scanner on the CPU and takes no --gpu, --dual-grain or --chunk-size"
            );
            return ExitCode::FAILURE;
        }
    }
    // Read once a scan rather than once a match: the kinds are a property of
    // the patterns, and a tree walk reports thousands of matches over them.
    let capture_kinds = scanning.capture_kinds();
    let value_view = crate::ValueView {
        kinds: &capture_kinds,
        style,
        clock: trex::Clock::current(),
    };
    let report = Report {
        json,
        count,
        count_matches,
        record_unit: &record_unit,
        files_with_matches,
        before,
        after,
        around: around.as_ref(),
        template: report_template.as_ref(),
        explain,
        grep: &grep,
        painter: &painter,
        // Only the JSON report prints values, so nothing else needs to look
        // one up.
        values: json.then_some(&value_view),
    };
    // Every binding under a repetition is resolved only where a report reads
    // it: the JSON tree, or a template reading one by index.
    let keep_lists = scanning.has_list_registers()
        && (json || report_template.as_ref().is_some_and(trex::Template::reads_lists));
    // `-m N` walks only as far as it prints, where nothing downstream can
    // drop a match it already counted. Inversion reports the lines no match
    // touched, so it needs every match to know which lines those are, and
    // `--whole-line` discards matches that do not cover their line, so the
    // first N found are not the first N kept. Both keep the full scan.
    let take = grep.max_count.filter(|_| !grep.invert && !grep.whole_line);
    // The entry default: where no flag says what a record is, an input that
    // reads as a log whose entries run several lines takes its entries for
    // its records in every report that reads records, `--count`, `-v`,
    // `--passthru` and the context flags. `-v` reports the records no match
    // touches, so it reads every input's entries; the others read those of
    // an input holding a match.
    let reads_records = count || grep.invert || grep.passthru || before > 0 || after > 0 || around.is_some();
    let entries = match (grep.record.is_none() && reads_records, grep.invert) {
        (false, _) => EntriesWanted::No,
        (true, true) => EntriesWanted::Always,
        (true, false) => EntriesWanted::WhereMatched,
    };
    let how = ScanHow {
        backend,
        dual_grain,
        chunk_size,
        say: true,
        lists: keep_lists,
        single: grep.single_match,
        take,
        entries,
    };

    // An inline string is one input with no name; a window cuts it as it
    // cuts a file.
    if let Some(text) = text {
        if !paths.is_empty() {
            return crate::text_and_path("scan");
        }
        if files_with_matches || grep.files_without_match {
            crate::out::say!("trex scan: -l and -L name files and take no --text");
            return ExitCode::FAILURE;
        }
        let part = match Part::of_text(text, grep.windowing.select, &record_unit) {
            Ok(part) => part,
            Err(e) => {
                crate::out::say!("trex: {e}");
                return ExitCode::FAILURE;
            }
        };
        let index = part.index();
        let input = part.text;
        if let Some(q) = &query {
            let began = std::time::Instant::now();
            let mut hits = match q.hits(&input, &shapes, painter.is_on()) {
                Ok(hits) => hits,
                Err(e) => {
                    crate::out::say!("trex: {e}");
                    return ExitCode::FAILURE;
                }
            };
            if let Some(n) = grep.max_count {
                hits.truncate(n);
            }
            let mut stats = ScanStats { searching: began.elapsed(), ..ScanStats::default() };
            stats.count_records(&index, input.len(), &record_spans(&hits));
            if !hits.is_empty() {
                crate::out::found();
            }
            report_records_unprefixed(&input, &index, &hits, &report, q.names());
            if let Some(form) = grep.stats {
                print_stats(stats, form, started.elapsed());
            }
            return if require_match && hits.is_empty() { ExitCode::FAILURE } else { ExitCode::SUCCESS };
        }
        if explaining_wanted {
            trex::trace::record();
        }
        let began = std::time::Instant::now();
        let (mut matches, mut of_member, read) = scan_found(&scanning, &input, &shapes, how);
        if grep.whole_line {
            (matches, of_member) = whole_line_matches(&input, matches, of_member, &index);
        }
        if let Some(n) = grep.max_count
            && !grep.invert
        {
            matches.truncate(n);
            of_member.truncate(n);
        }
        // Taken before the longest ends are found: the route is the scan's.
        let route = if explaining_wanted {
            trex::explain::route_of(&trex::trace::take_recorded())
        } else {
            String::new()
        };
        let longest = wants_longest.then(|| longest_found(&scanning, &input, &shapes, &matches, &of_member));
        let mut stats = ScanStats { searching: began.elapsed(), ..ScanStats::default() };
        stats.count(&index, input.len(), &matches);
        let members = scanning.set().map(|set| Members { set, of: &of_member });
        let explaining =
            explaining_wanted.then(|| explaining_over(&scanning, &input, &shapes, members, &route));
        let (entries, mut failed) = entry_records(&input, read, None);
        if !matches.is_empty() {
            crate::out::found();
        }
        let reported = report_unprefixed(
            "",
            &input,
            &matches,
            &index,
            &report,
            members,
            explaining.as_ref(),
            entries.as_deref(),
            longest.as_deref(),
        );
        let hits = match reported {
            Ok(hits) => hits,
            Err(e) => {
                crate::out::say!("trex: {e}");
                failed = true;
                0
            }
        };
        if let Some(form) = grep.stats {
            print_stats(stats, form, started.elapsed());
        }
        return if failed || (require_match && hits == 0) { ExitCode::FAILURE } else { ExitCode::SUCCESS };
    }

    let a_directory = paths.iter().any(|p| std::path::Path::new(p).is_dir());
    // With no path named, the input is the standard input. Each input is
    // scanned when the walk hands it over, and a container's members are
    // dropped before the next container is opened.
    let mut inputs = Walk::new(&named_or_stdin(&paths), &walk);
    let walk_errors = inputs.errors_found();
    for e in &walk_errors {
        crate::out::say!("trex: {e}");
    }
    // A file named on the command line is read whatever it says: the reader
    // asked for that file, and a filter over the walk is not an argument
    // about what they asked for. Only what the walk turned up is filtered,
    // which is every source under a directory that was named.
    if !grep.textures.is_empty() {
        let named: std::collections::HashSet<String> = paths.iter().cloned().collect();
        let textures = grep.textures.clone();
        inputs = inputs.keeping(move |src| {
            if named.contains(&src.name()) {
                return true;
            }
            match texture_of(src) {
                Ok(kind) => trex::shape::keeps_texture(&textures, kind),
                // A file that cannot be read has no texture to judge it by: it
                // is kept, and the scan reports the read error as it does for
                // every file it cannot read.
                Err(why) => {
                    trex::trace::event(format_args!("{}: {why}; kept for the scan to report", src.name()));
                    true
                }
            }
        });
    }
    let prefixed = with_filename.unwrap_or_else(|| a_directory || inputs.several());

    // Each file scanned from its window on, then followed as it grows, each
    // match printed once nothing that arrives later can change it.
    if grep.windowing.follow {
        if inputs.has_stdin() {
            crate::out::say!(
                "trex scan: --follow follows files by name, and the standard input is read as it arrives already; name the file"
            );
            return ExitCode::FAILURE;
        }
        let print = crate::cli_follow::StreamPrint {
            json,
            format: report_template.as_ref(),
            painter: &painter,
            lists: keep_lists,
            values: json.then_some(&value_view),
            prefixed,
            whole_line: grep.whole_line,
            max_count: grep.max_count,
            keep_count: grep.keep_count,
            single: grep.single_match,
        };
        let followed = crate::cli_follow::Followed {
            inputs,
            select: grep.windowing.select,
            unit: &record_unit,
            binary,
            undecoded: raw.undecoded(),
            failed: !walk_errors.is_empty(),
        };
        return crate::cli_follow::follow_scan(followed, &scanning, &shapes, &print);
    }

    // The standard input alone, with the plain report and the plain scan:
    // read as it arrives, each match printed as the scanner commits it.
    let plain_scan = !dual_grain
        && chunk_size.is_none()
        && backend == trex::Backend::Auto
        && shapes.is_empty()
        && !scanning.names_library_kinds();
    let grep_active = grep.invert
        || grep.whole_line
        || grep.max_count.is_some()
        || grep.passthru
        || grep.files_without_match
        || grep.stats.is_some()
        || grep.queries()
        || grep.single_match;
    let plain_report = !prefixed
        && !count
        && !count_matches
        && !files_with_matches
        && before == 0
        && after == 0
        // A construct is read from records over the whole input, which a
        // stream that drops the bytes behind its window does not have.
        && around.is_none()
        // An axis is read over the whole input, which a stream that drops the
        // bytes behind its window does not have, so a template naming one
        // leaves the streaming path exactly as `--explain` does.
        && !explaining_wanted
        // A longest end is read from a match's start over the whole input,
        // and a stream prints each match as it commits it.
        && !wants_longest
        && !grep_active;
    if plain_scan && plain_report && grep.windowing.select.is_none() && inputs.has_stdin() && !inputs.several() {
        let streamed = crate::cli_follow::StreamReport {
            json,
            require_match,
            binary,
            format: report_template.as_ref(),
            painter: &painter,
            lists: keep_lists,
            style,
            undecoded: raw.undecoded(),
        };
        return crate::cli_follow::stream_stdin(&scanning, &streamed);
    }

    // The tree's index, where one is there to read: a file it refuses for
    // every pattern is never opened, which is the whole of what it saves.
    //
    // Not consulted where the report says something about the files that do
    // not match - `-v`, `-L` and `--passthru` all print for those - since a
    // file skipped unopened would go unreported rather than reported as
    // having no match.
    let reports_misses = grep.invert || grep.files_without_match || grep.passthru;
    let indexes = Indexes::found(&paths, !grep.no_index && !grep.index && !reports_misses);
    // Whether the whole report is "name the inputs that matched", or its
    // negative, and nothing else. Such a report reads only `hits > 0`, so the
    // scan can stop at the first match; measured on an 8.1 MB corpus, -l and
    // -L cost the same 138.5 ms as counting all 240,000 matches.
    //
    // Every condition below is a report that reads the matches themselves or
    // changes what counts as one, and each would be wrong under a short
    // circuit rather than merely slower. `-v` makes `hits` the lines left
    // untouched, so a file holding a match can still print under `-l -v`;
    // `--whole-line` drops matches that do not cover their line, so a match
    // found is not yet a match kept; a query counts records, not matches;
    // and `--stats` reads every match to count them.
    let only_asks_whether = (files_with_matches || grep.files_without_match)
        && !grep.invert
        && !grep.whole_line
        && !grep.passthru
        && !count
        && !count_matches
        && !json
        && !explain
        && report_template.is_none()
        && before == 0
        && after == 0
        && around.is_none()
        && grep.stats.is_none()
        && !grep.queries()
        && !grep.sarif
        && !grep.github;
    // Whether the report prints line numbers, which a tail's lines ahead of
    // it are counted for. A count, a list of files and the one-input report
    // of spans print none, and read a file's tail alone.
    let places = !(only_asks_whether || count || count_matches || files_with_matches || grep.files_without_match);
    let numbers = places
        && (prefixed
            || context
            || query.is_some()
            || report_template.as_ref().is_some_and(trex::Template::reads_place));
    // Every report that writes a match writes its span or its offsets, so it
    // places a tail whose place is not known without counting.
    let asked_read =
        trex::window::Asked { numbers, offsets: places, binary, undecoded: raw.undecoded(), ..trex::window::Asked::default() };
    let asked = scanning.patterns();
    // A resident answering this scan holds the files scans read before, each with
    // its lattice. A plain scan of one pattern reads a held file through its
    // lattice by the gates.
    let held = crate::cli_grep::held_for_this_ask();
    let held_serves = match &scanning {
        Scanning::One(p) => shapes.is_empty() && p.library_kinds().is_empty(),
        Scanning::Set(_set) => false,
    };
    let scan_slot = |src: &Source, slot: &mut Outcome| {
        if indexes.refuses(&asked, src) {
            *slot = Outcome::Skipped;
            return;
        }
        let part = match read_part_to_search(src, grep.windowing.select, &record_unit, asked_read) {
            Ok(p) => p,
            Err(e) => {
                *slot = Outcome::Failed(format!("cannot read {}: {e}", src.name()));
                return;
            }
        };
        if !binary && part.binary {
            *slot = Outcome::Binary;
            return;
        }
        let (byte_base, line_base) = (part.byte_base, part.line_base);
        let input = part.text;
        // A file read whole, as the bytes it is or as UTF-8, is what a held
        // reading was read from. One past the 4 GiB a span can address takes
        // none, since a held reading's routes report spans.
        let whole_file = match src {
            Source::File(path)
                if held_serves
                    && input.len() <= u32::MAX as usize
                    && grep.windowing.select.is_none()
                    && (part.undecoded || part.encoding == trex::encoding::Encoding::Utf8) =>
            {
                Some(path)
            }
            _ => None,
        };
        if let Some(path) = whole_file {
            crate::cli_grep::note_for_a_scan_reading(path, input.len() as u64);
        }
        let lattice = match (&held, whole_file) {
            (Some(held), Some(path)) => held.lattice(path, input.len() as u64),
            _ => None,
        };
        if let Some(lattice) = &lattice {
            lattice.note_a_scan();
        }
        let kept = lattice.as_ref().map(|lattice| lattice.kept());
        let reading = kept.as_ref().and_then(trex::lattice::KeptReadings::scan_tokens);
        // A report that prints a name and nothing else asks only whether the
        // input matched, so it stops at the first match rather than
        // collecting every one of them to look at the length.
        if only_asks_whether {
            let any = match &scanning {
                Scanning::One(p) => match reading.and_then(|reading| reading_spans(p, &input, reading, how, true)) {
                    Some(spans) => !spans.is_empty(),
                    None => trex::is_match(p, &input),
                },
                Scanning::Set(set) => set.is_match(&input),
            };
            *slot = Outcome::Answered { any };
            return;
        }
        if let Some(q) = &query {
            let mut hits = match q.hits(&input, &shapes, painter.is_on()) {
                Ok(hits) => hits,
                Err(e) => {
                    *slot = Outcome::Failed(format!("{}: {e}", src.name()));
                    return;
                }
            };
            if let Some(n) = grep.max_count {
                hits.truncate(n);
            }
            *slot = Outcome::Queried { input, byte_base, line_base, hits };
            return;
        }
        let held_spans = match (&scanning, &lattice) {
            (Scanning::One(p), Some(lattice)) if held_routes_open(how) => Some(scan_held(p, &input, lattice)),
            (Scanning::One(p), _) => reading.and_then(|reading| reading_spans(p, &input, reading, how, false)),
            (Scanning::Set(_set), _) => None,
        };
        // A report that reads the records of an input holding a match asks the
        // scan's token reading only whether the input holds one: an input with
        // none has its answer with no record read, and one with a match is
        // scanned as a scan of its own scans it, its records read in the same
        // pass, as is an input whose every record is read.
        let held_spans = match (&scanning, held_spans) {
            (Scanning::One(p), None) if how.entries == EntriesWanted::WhereMatched => {
                reading.and_then(|reading| reading_spans(p, &input, reading, ScanHow { entries: EntriesWanted::No, ..how }, true)).filter(Vec::is_empty)
            }
            (_scanning, found) => found,
        };
        let by_reading = match (&scanning, held_spans) {
            (Scanning::One(p), Some(spans)) => Some({
                let matches = if how.lists { trex::captures_with_lists(p, &input, &spans) } else { trex::captures(p, &input, &spans) };
                (matches, Vec::new(), Ok(None))
            }),
            _ => None,
        };
        let (mut matches, mut members, entries) = match by_reading {
            Some(found) => found,
            None => scan_found(&scanning, &input, &shapes, ScanHow { say: !prefixed, ..how }),
        };
        if grep.whole_line {
            let index = LineIndex::new(&input);
            (matches, members) = whole_line_matches(&input, matches, members, &index);
        }
        if let Some(n) = grep.max_count
            && !grep.invert
        {
            matches.truncate(n);
            members.truncate(n);
        }
        // The rungs kept since the last scan are this scan's, since an
        // explained report scans one input at a time, and they are taken
        // before the longest ends are found.
        let route = if explaining_wanted {
            trex::explain::route_of(&trex::trace::take_recorded())
        } else {
            String::new()
        };
        let longest = wants_longest.then(|| longest_found(&scanning, &input, &shapes, &matches, &members));
        *slot = Outcome::Scanned { input, byte_base, line_base, matches, members, route, entries, longest };
    };
    // `--index` writes the tree's index from the bytes this scan has already
    // read, so building it costs no second pass, and every later scan of
    // that tree prunes with it without being asked to.
    let mut building: Vec<(std::path::PathBuf, trex::index::Index)> = if grep.index {
        paths
            .iter()
            .map(std::path::PathBuf::from)
            .filter(|dir| dir.is_dir())
            .map(|dir| {
                let index = trex::index::Index::under(&dir);
                (dir, index)
            })
            .collect()
    } else {
        Vec::new()
    };
    if explaining_wanted {
        trex::trace::record();
    }
    let mut stats = ScanStats::default();
    let mut failed = !walk_errors.is_empty();
    let mut total = 0usize;
    let mut json_out = String::from("[");
    let mut first_json = true;
    // The inputs are scanned across the cores one batch at a time. A batch is
    // what the walk hands over before it opens another container. Each batch
    // is reported and dropped before the next one is scanned.
    while let Some(batch) = inputs.next_batch() {
        let mut sources: Vec<Source> = Vec::with_capacity(batch.len());
        for found in batch {
            match found {
                Ok(source) => sources.push(source),
                Err(e) => {
                    crate::out::say!("trex: {e}");
                    failed = true;
                }
            }
        }
        let mut outcomes: Vec<Outcome> = sources.iter().map(|_| Outcome::Pending).collect();
        let began = std::time::Instant::now();
        if explaining_wanted {
            for (src, slot) in sources.iter().zip(outcomes.iter_mut()) {
                scan_slot(src, slot);
            }
        } else {
            across_cores(&mut outcomes, FILE_NS, |k, slot| scan_slot(&sources[k], slot));
        }
        stats.searching += began.elapsed();
        for (dir, index) in &mut building {
            for (src, outcome) in sources.iter().zip(&outcomes) {
                if let (Source::File(file), Outcome::Scanned { input, .. }) = (src, outcome)
                    && file.starts_with(&*dir)
                {
                    index.observe(file, input);
                }
            }
        }
        if outcomes.iter().any(Outcome::has_match) {
            crate::out::found();
        }
        if !prefixed {
            // One input that is not a directory: each match is reported as
            // its span and its text, unless a count, a file list or lines of
            // context were requested.
            for (src, outcome) in sources.iter().zip(&outcomes) {
                match outcome {
                    Outcome::Pending | Outcome::Skipped => {}
                    Outcome::Answered { any } => {
                        // The scan stopped at the first match, so it shows
                        // whether the input matched but not how often. Only
                        // the two reports that need just that come here.
                        if (files_with_matches && *any) || (grep.files_without_match && !*any) {
                            crate::out::line(&painter.paint(trex::paint::Role::Path, &src.name()));
                        }
                        if *any {
                            total += 1;
                        }
                    }
                    Outcome::Binary => {
                        crate::out::say!("trex: {} holds a NUL byte and is binary; --binary scans it", src.name());
                        failed = true;
                    }
                    Outcome::Failed(e) => {
                        crate::out::say!("trex: {e}");
                        failed = true;
                    }
                    Outcome::Scanned { input, byte_base, line_base, matches, members, route, entries, longest } => {
                        let index = LineIndex::new(input).within(*byte_base, *line_base);
                        stats.count(&index, input.len(), matches);
                        let members = scanning.set().map(|set| Members { set, of: members });
                        let explaining = explaining_wanted
                            .then(|| explaining_over(&scanning, input, &shapes, members, route));
                        let (records, unread) = entry_records(input, entries.clone(), Some(&src.name()));
                        failed |= unread;
                        match report_unprefixed(
                            &src.name(),
                            input,
                            matches,
                            &index,
                            &report,
                            members,
                            explaining.as_ref(),
                            records.as_deref(),
                            longest.as_deref(),
                        ) {
                            Ok(hits) => total += hits,
                            Err(e) => {
                                crate::out::say!("trex: {}: {e}", src.name());
                                failed = true;
                            }
                        }
                    }
                    Outcome::Queried { input, byte_base, line_base, hits } => {
                        let index = LineIndex::new(input).within(*byte_base, *line_base);
                        stats.count_records(&index, input.len(), &record_spans(hits));
                        total += hits.len();
                        if count {
                            crate::out::line(&hits.len().to_string());
                        } else if files_with_matches {
                            if !hits.is_empty() {
                                crate::out::line(&painter.paint(trex::paint::Role::Path, &src.name()));
                            }
                        } else if grep.files_without_match {
                            if hits.is_empty() {
                                crate::out::line(&painter.paint(trex::paint::Role::Path, &src.name()));
                            }
                        } else {
                            let names = query.as_ref().map_or(&[][..], Query::names);
                            report_records_unprefixed(input, &index, hits, &report, names);
                        }
                    }
                }
            }
        } else {
            use trex::paint::Role;
            for (src, outcome) in sources.iter().zip(&outcomes) {
                let name = src.name();
                match outcome {
                    Outcome::Pending | Outcome::Skipped | Outcome::Binary => {}
                    Outcome::Answered { any } => {
                        // The scan stopped at the first match, so it shows
                        // whether the input matched but not how often.
                        if (files_with_matches && *any) || (grep.files_without_match && !*any) {
                            crate::out::line(&painter.paint(Role::Path, &name));
                        }
                        if *any {
                            total += 1;
                        }
                    }
                    Outcome::Failed(e) => {
                        crate::out::say!("trex: {e}");
                        failed = true;
                    }
                    Outcome::Queried { input, byte_base, line_base, hits } => {
                        let index = LineIndex::new(input).within(*byte_base, *line_base);
                        stats.count_records(&index, input.len(), &record_spans(hits));
                        total += hits.len();
                        if grep.files_without_match {
                            if hits.is_empty() {
                                crate::out::line(&painter.paint(Role::Path, &name));
                            }
                            continue;
                        }
                        if hits.is_empty() {
                            continue;
                        }
                        if count {
                            crate::out::line(&format!(
                                "{}{}{}",
                                painter.paint(Role::Path, &name),
                                painter.paint(Role::Separator, ":"),
                                hits.len()
                            ));
                        } else if files_with_matches {
                            crate::out::line(&painter.paint(Role::Path, &name));
                        } else if json {
                            let names = query.as_ref().map_or(&[][..], Query::names);
                            for hit in hits {
                                if !first_json {
                                    json_out.push(',');
                                }
                                first_json = false;
                                json_out.push_str(&record_json(Some(&name), input, &index, hit, names));
                            }
                        } else {
                            print_records(Some(&name), input, &index, hits, &painter);
                        }
                    }
                    Outcome::Scanned { input, byte_base, line_base, matches, members, route, entries, longest } => {
                        let index = LineIndex::new(input).within(*byte_base, *line_base);
                        stats.count(&index, input.len(), matches);
                        let (records, unread) = entry_records(input, entries.clone(), Some(&name));
                        failed |= unread;
                        // The records that hold a match. A record is what
                        // `--record` defines, a log's entry under the entry
                        // default, or a line. They are counted only when a
                        // report needs them, since counting walks the records
                        // of every file in the tree.
                        let records_hit = if count || grep.invert {
                            match records_touched(&record_unit, input, matches, grep.invert, grep.max_count, records.as_deref()) {
                                Ok(n) => n,
                                Err(e) => {
                                    crate::out::say!("trex: {name}: {e}");
                                    failed = true;
                                    continue;
                                }
                            }
                        } else {
                            0
                        };
                        let hits = if grep.invert { records_hit } else { matches.len() };
                        total += hits;
                        if grep.files_without_match {
                            if hits == 0 {
                                crate::out::line(&painter.paint(Role::Path, &name));
                            }
                            continue;
                        }
                        if grep.passthru {
                            if let Err(e) = print_lines_report(Some(&name), input, matches, &index, &report, records.as_deref()) {
                                crate::out::say!("trex: {name}: {e}");
                                failed = true;
                            }
                            continue;
                        }
                        if hits == 0 {
                            continue;
                        }
                        // `--count` counts records, as grep, ripgrep and ugrep
                        // do, and `--count-matches` counts matches. Both, and
                        // `-l`, are handled before `-v` prints lines, so `-vc`
                        // counts the lines no match touches, here and for one
                        // input alike.
                        if count || count_matches {
                            let n = if count { records_hit } else { hits };
                            crate::out::line(&format!(
                                "{}{}{n}",
                                painter.paint(Role::Path, &name),
                                painter.paint(Role::Separator, ":")
                            ));
                            continue;
                        }
                        if files_with_matches {
                            crate::out::line(&painter.paint(Role::Path, &name));
                            continue;
                        }
                        if grep.invert {
                            if let Err(e) = print_lines_report(Some(&name), input, matches, &index, &report, records.as_deref()) {
                                crate::out::say!("trex: {name}: {e}");
                                failed = true;
                            }
                            continue;
                        }
                        let members = scanning.set().map(|set| Members { set, of: members });
                        let explaining = explaining_wanted
                            .then(|| explaining_over(&scanning, input, &shapes, members, route));
                        if let Some(t) = &report_template {
                            print_formatted(&name, input, matches, &index, t, members, explaining.as_ref(), explain, longest.as_deref());
                            continue;
                        }
                        if json {
                            for (k, m) in matches.iter().enumerate() {
                                if !first_json {
                                    json_out.push(',');
                                }
                                first_json = false;
                                let (line, col) = index.line_col(input, m.start);
                                let at = Some((name.as_str(), line, col));
                                let reach = longest.as_ref().map(|ends| index.offset(ends[k]));
                                let extra = trex::report::json_extras_with(m, members, k, explaining.as_ref(), reach);
                                json_out.push_str(&crate::json_match_full(
                                    input,
                                    m,
                                    at,
                                    index.offset(0),
                                    extra.as_deref(),
                                    Some(&value_view),
                                ));
                            }
                        } else if let Err(e) = print_with_context(
                            Some(&name),
                            input,
                            matches,
                            &index,
                            &report,
                            members,
                            explaining.as_ref(),
                            records.as_deref(),
                            longest.as_deref(),
                        ) {
                            crate::out::say!("trex: {name}: {e}");
                            failed = true;
                        }
                    }
                }
            }
        }
    }
    for (dir, index) in &building {
        match index.save(dir) {
            Ok(()) => crate::out::say!(
                "{}: indexed {} files; later scans of this tree prune with it",
                dir.display(),
                index.len()
            ),
            Err(e) => {
                crate::out::say!("trex: cannot write {}: {e}", dir.join(trex::index::INDEX_FILE).display());
                failed = true;
            }
        }
    }
    if prefixed && json {
        json_out.push(']');
        crate::out::line(&json_out);
    }
    if let Some(form) = grep.stats {
        print_stats(stats, form, started.elapsed());
    }
    if failed || (require_match && total == 0) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// Print each match as `line:col: text`, with the report's `before` lines
/// above its first line and `after` lines below as `line-text`, a `--`
/// between groups of lines that do not touch, and no context line printed
/// twice or printed where a match line will be. A prefix names the input
/// ahead of each line, an explainer puts the match's explanation under its
/// line, and the report's painter colors the path, the numbers, the
/// separators and the match. `entries` play the part of lines where the
/// entry default gives them, and `longest` holds each match's longest end
/// where the report writes them.
///
/// # Errors
///
/// What [`trex::report::context_report`] reports.
// The nine are one report: where it came from, the input and its line index,
// the matches, the report, the members, the explainer and the longest ends
// that annotate them, and the records the entry default gives the input.
#[allow(clippy::too_many_arguments)]
fn print_with_context(
    prefix: Option<&str>,
    input: &[u8],
    matches: &[trex::Match],
    index: &LineIndex,
    report: &Report<'_>,
    members: Option<Members<'_>>,
    explaining: Option<&Explaining<'_>>,
    entries: Option<&[(usize, usize)]>,
    longest: Option<&[usize]>,
) -> Result<(), String> {
    let context = report.context(entries);
    trex::report::context_report_bytes(prefix, input, matches, index, &context, report.painter, members, explaining, longest, &mut |l| {
        crate::out::bytes_line(l);
    })
}

/// What one input came to under a rewrite.
enum Change {
    Pending,
    Binary,
    Failed(String),
    /// The input has a match, and the new text could not be written, with the reason.
    NotWritten(String),
    Unchanged,
    /// The unified diff a dry run prints.
    Diff(String),
    /// Written in place, with this many replacements.
    Written(usize),
}

/// The report `--format` asks for: one line per match from the template,
/// with the match's position, as `index` places it, the set member that made
/// it and its longest end, and its explanation under it when one is asked for.
// The nine are one report: where the input came from, its text, matches and
// line index, the template, the members, the explainer and the longest ends
// that annotate the matches, and whether the explanation is printed as well
// as read.
#[allow(clippy::too_many_arguments)]
pub(crate) fn print_formatted(
    path: &str,
    input: &[u8],
    matches: &[trex::Match],
    index: &LineIndex,
    template: &trex::Template,
    members: Option<Members<'_>>,
    explaining: Option<&Explaining<'_>>,
    show: bool,
    longest: Option<&[usize]>,
) {
    // An explanation is computed per match, so a template naming an axis
    // computes it once and `--explain` under the same run reads the one it
    // already has rather than explaining the match a second time.
    let reads_axes = template.reads_explanation();
    // A tail's lines ahead of it are counted only for a report that numbers
    // its lines, so a template writing no line reads no number.
    let reads_place = template.reads_place();
    for (k, m) in matches.iter().enumerate() {
        let (line, col) = if reads_place { index.line_col(input, m.start) } else { (0, 0) };
        let name = members.map(|ms| ms.name(k));
        let offsets = index.offsets(input, m.start, m.end);
        let end = longest.map(|ends| ends[k]);
        let longest_end = end.and_then(|end| index.offsets(input, end, end)).map(|(_, end)| end);
        let place = trex::ReportAt { path, line, col, offsets, longest_end, pattern: name.as_deref(), rule: None };
        let why = (reads_axes || show)
            .then(|| explaining.map(|ex| ex.explain(m, members, k)))
            .flatten();
        let rendered = match end {
            Some(end) => formatted(template, &trex::Longest { m, end }, input, &place, why.as_ref()),
            None => formatted(template, m, input, &place, why.as_ref()),
        };
        crate::out::bytes_line(&rendered);
        if show && let Some(e) = &why {
            print_explanation(e);
        }
    }
}

/// One line of the report `--format` asks for, with `why` where the match's
/// explanation was read.
fn formatted<M: trex::Spanned>(
    template: &trex::Template,
    m: &M,
    input: &[u8],
    place: &trex::ReportAt<'_>,
    why: Option<&trex::explain::Explanation>,
) -> Vec<u8> {
    match why {
        Some(e) => template.render_explained_bytes(m, input, Some(place), e),
        None => template.render_report_bytes(m, input, place),
    }
}

/// `trex redact`: mask every match of a pattern, leaving the fields `--keep`
/// names unmasked. The pattern's guarded kinds do the false-positive
/// work: a run of digits is a card only under the Luhn check, a token a JWT
/// only under its header, so what is masked is what the kinds recognize.
pub fn run_redact(args: &[String]) -> ExitCode {
    const USAGE: &str = "usage: trex redact PATTERN [FILE|DIR|-]... [--text STRING] [--keep 'name:acc, ...'] [--mask C] [--lib FILE|DIR] [--shape|--shape-after|--kind|--let DECL] [--declare LINE] [--in-place] [--dry-run] [--interactive [--explain] [--show-skipped]] [-U|--update-all] [-C N] [--require-match] [--hidden] [--no-ignore] [--no-open] [--binary] [--bytes [--decode]] [--head N|--tail N|--lines A..B] [--record UNIT] [--follow]\n  a redaction also searches the text inside quotes, as in {\"email\":\"ann@example.com\"}, so one pattern can mask more than trex scan finds\n  --keep names the fields left readable, written as a template writes them: card:last4, ip:octet1-2, email:domain\n  --bytes reads PATTERN as a regular expression over the input's own bytes; with --decode, over its text, as a scan does\n  a PATTERN or FILE that begins with a dash goes after --";
    if args.is_empty() {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    }
    if crate::opens_with_help(args) {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let Some((pattern_src, mut i, mut paths_only)) = leading_positional("redact", "PATTERN", args) else {
        return ExitCode::FAILURE;
    };
    let mut text: Option<Vec<u8>> = None;
    let mut paths: Vec<String> = Vec::new();
    let mut keep_srcs: Vec<String> = Vec::new();
    let mut mask_src = "*".to_string();
    let mut in_place = false;
    let mut dry_run = false;
    let mut require_match = false;
    let mut interactive = false;
    let mut explain = false;
    let mut show_skipped = false;
    let mut walk = WalkOptions::default();
    let mut binary = false;
    let mut raw = RawFlags::default();
    let mut decls = trex::Declarations::new();
    let mut windowing = Windowing::default();
    let mut record: Option<RecordSpec> = None;
    // The lines of context a dry run's diff shows around each change.
    let mut context = DIFF_CONTEXT;

    while i < args.len() {
        if paths_only || !crate::is_flag(&args[i]) {
            paths.push(args[i].clone());
            i += 1;
            continue;
        }
        if args[i] == "--" {
            paths_only = true;
            i += 1;
            continue;
        }
        match windowing.take(args, &mut i) {
            Some(Ok(())) => {
                i += 1;
                continue;
            }
            Some(Err(e)) => {
                eprintln!("trex: {e}");
                return ExitCode::FAILURE;
            }
            None => {}
        }
        match args[i].as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            flag @ ("--record" | "--record-start" | "--record-span") => {
                if let Err(e) = take_record(flag, args, &mut i, &mut record) {
                    eprintln!("trex: {e}");
                    return ExitCode::FAILURE;
                }
            }
            flag @ ("--shape" | "--shape-after" | "--kind" | "--let" | "--declare") => {
                raw.declaring(flag);
                i += 1;
                if let Err(e) = declare_flag(&mut decls, &args[i - 1], args.get(i)) {
                    eprintln!("trex: {e}");
                    return ExitCode::FAILURE;
                }
            }
            "--lib" => {
                raw.declaring("--lib");
                i += 1;
                let Some(path) = args.get(i) else {
                    eprintln!("trex: --lib needs a pattern file, or a directory of .trex files");
                    return ExitCode::FAILURE;
                };
                if let Err(e) = declare_file(&mut decls, path) {
                    eprintln!("trex: {e}");
                    return ExitCode::FAILURE;
                }
            }
            "--keep" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("trex: --keep needs a list of fields, as in 'card:last4, ip:octet1-2'");
                    return ExitCode::FAILURE;
                };
                keep_srcs.push(v.clone());
            }
            "--mask" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("trex: --mask needs a character or a token");
                    return ExitCode::FAILURE;
                };
                mask_src = v.clone();
            }
            "--require-match" => require_match = true,
            "--in-place" => in_place = true,
            "--dry-run" => dry_run = true,
            "--explain" => explain = true,
            "--show-skipped" => show_skipped = true,
            "-i" | "--interactive" => interactive = true,
            // Every change applied without a question: what a review that
            // accepted all would have done.
            "-U" | "--update-all" => {
                in_place = true;
                interactive = false;
            }
            "--hidden" => walk.hidden = true,
            "--no-ignore" => walk.no_ignore = true,
            "--no-open" => walk.no_open = true,
            "--binary" => binary = true,
            "--bytes" => raw.bytes = true,
            "--decode" => raw.decode = true,
            "-C" | "--context" => {
                i += 1;
                context = match count_arg("-C", args.get(i)) {
                    Ok(n) => n,
                    Err(e) => {
                        eprintln!("trex: {e}");
                        return ExitCode::FAILURE;
                    }
                };
            }
            "--text" => {
                i += 1;
                text = match crate::text_arg("redact", args.get(i), text.is_some()) {
                    Ok(given) => Some(given),
                    Err(failed) => return failed,
                };
            }
            flag => return crate::unknown_flag("redact", flag),
        }
        i += 1;
    }
    if let Some(why) = raw.refusal("redact") {
        eprintln!("{why}");
        return ExitCode::FAILURE;
    }
    binary |= raw.bytes;
    walk.archives_only = raw.bytes;
    walk.contents = trex::files::Contents::for_search(binary);
    let shapes = raw.shapes(&decls);

    if interactive && (in_place || dry_run) {
        eprintln!(
            "trex redact: --interactive reviews each change and takes no --in-place or --dry-run; -U applies every change"
        );
        return ExitCode::FAILURE;
    }
    if let Err(e) = review_flags("redact", interactive, explain, show_skipped) {
        eprintln!("{e}");
        return ExitCode::FAILURE;
    }
    let pattern = match trex::parser::parse_with_shapes(pattern_src, &shapes).map(read_over_text) {
        Ok(Ok(p)) => p,
        Ok(Err(why)) => {
            eprintln!("trex: {why}");
            return ExitCode::FAILURE;
        }
        Err(e) => {
            eprintln!("trex: {}", crate::out::pattern_error(pattern_src, &e));
            return ExitCode::FAILURE;
        }
    };
    let kinds = pattern.capture_kinds();
    let mut keeps: Vec<trex::Keep> = Vec::new();
    for src in &keep_srcs {
        match trex::Keep::parse_list_of_kinds(src, &kinds) {
            Ok(list) => keeps.extend(list),
            Err(e) => {
                eprintln!("trex: --keep error at byte {}: {}", e.pos, e.msg);
                return ExitCode::FAILURE;
            }
        }
    }
    let mut mask = match trex::Mask::parse(&mask_src) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("trex: --mask: {e}");
            return ExitCode::FAILURE;
        }
    };
    let unit = match window_unit("redact", &windowing, record.as_ref(), &shapes) {
        Ok(unit) => unit,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    if windowing.follow && (in_place || dry_run || interactive) {
        eprintln!(
            "trex redact: --follow writes what a growing file gains to the standard output, redacted; a file another process appends to is not redacted in place, so it takes no --in-place, --dry-run or --interactive"
        );
        return ExitCode::FAILURE;
    }
    if windowing.follow && require_match {
        eprintln!("trex redact: a followed file never ends, so --follow takes no --require-match");
        return ExitCode::FAILURE;
    }

    let a_directory = paths.iter().any(|p| std::path::Path::new(p).is_dir());
    let mut inputs = match text {
        Some(_) if !paths.is_empty() => return crate::text_and_path("redact"),
        // The text given inline is the only input, so the walk is given no
        // path.
        Some(_) => Walk::new(&[], &walk),
        None => Walk::new(&named_or_stdin(&paths), &walk),
    };
    let walk_errors = inputs.errors_found();
    for e in &walk_errors {
        eprintln!("trex: {e}");
    }

    // A redaction rewrites every match, so it stops short of none, and reads
    // no records. It searches the text inside quotes as well, since a value in
    // JSON is there.
    let unsearched_said = std::sync::atomic::AtomicBool::new(false);
    let found = |input: &[u8]| {
        let (matches, _no_entries) = scan_one(
            &pattern,
            input,
            &shapes,
            trex::Backend::Auto,
            false,
            None,
            false,
            pattern.has_list_registers(),
            None,
            EntriesWanted::No,
        );
        if let Some(condition) = trex::quoted::not_searched(&pattern, input)
            && !unsearched_said.swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            crate::out::say!(
                "trex redact: {condition} compares with the rest of the input, so the text inside quotes is not searched; without this condition it is"
            );
        }
        trex::quoted::with_matches_in_strings(&pattern, input, &shapes, matches)
    };
    // A `--keep` field whose value is not written as one that has the part is
    // named once, since all of such a value is masked.
    let told: Vec<std::sync::atomic::AtomicBool> =
        keeps.iter().map(|_| std::sync::atomic::AtomicBool::new(false)).collect();
    let redacted = |text: &[u8], matches: &[trex::Match], mask: &mut trex::Mask| {
        use std::sync::atomic::Ordering::Relaxed;
        for (keep, told) in keeps.iter().zip(&told) {
            if !told.load(Relaxed) && keep.misfits(matches, text) > 0 && !told.swap(true, Relaxed) {
                crate::out::say!(
                    "trex redact: --keep {}: a value does not have this part, so all of the value is masked",
                    keep.written()
                );
            }
        }
        trex::redactions_with_shapes(text, matches, &keeps, mask, &pattern, &shapes)
    };
    // One input and no request to edit it in place: the redacted bytes go
    // to the standard output. Where a window is named, the window alone is
    // read, redacted and printed, so nothing outside it prints unredacted.
    if !in_place && !dry_run && !interactive {
        let (one, container_failed) = sole_input(&mut inputs);
        let followed = match followed_file("redact", &windowing, &text, &one) {
            Ok(followed) => followed,
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        };
        // The standard output carries text, never line numbers, so a tail is
        // read without counting the lines ahead of it, and placed only for a
        // follow, which continues its offsets.
        let asked = trex::window::Asked {
            offsets: followed.is_some(),
            binary,
            growing: followed.is_some(),
            undecoded: raw.undecoded(),
            ..trex::window::Asked::default()
        };
        let part = match one_input("redact", "redacts", &text, &one, asked, windowing.select, &unit) {
            Ok(part) => part,
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        };
        if let Some(path) = followed {
            let mut edits = |held: &[u8], matches: &[trex::Match]| redacted(held, matches, &mut mask);
            let edits = crate::cli_follow::Edits::Redaction(&mut edits);
            let count = crate::cli_follow::EditCount::default();
            return crate::cli_follow::follow_edit("redact", path, &part, &pattern, &shapes, count, edits);
        }
        let input = part.text;
        let edits = redacted(&input, &found(&input), &mut mask);
        let mut stdout = std::io::BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
        if let Err(e) = write_edited(&mut stdout, &input, &edits) {
            eprintln!("trex: cannot write the standard output: {e}");
            return ExitCode::FAILURE;
        }
        let failed = !walk_errors.is_empty() || container_failed;
        return end_of_one("redact", &one, edits.is_empty().then_some(&input[..]), failed, require_match);
    }
    if text.is_some() {
        eprintln!("trex: --in-place, --dry-run and --interactive need a FILE (not --text)");
        return ExitCode::FAILURE;
    }
    if (in_place || interactive) && inputs.has_stdin() {
        eprintln!("trex: --in-place and --interactive cannot write the standard input");
        return ExitCode::FAILURE;
    }
    let how = Editing {
        failed: !walk_errors.is_empty(),
        a_directory,
        binary,
        read: raw.read(),
        command: "redact",
        verb: "redacts",
        dry_run,
        require_match,
        context,
        restrict: Restrict::of(&windowing, &unit),
    };
    if interactive {
        // Each change is a match's span, so its explanation is the match's,
        // built for the text it was found in once per change asked about.
        let explain_one = |input: &[u8], start: usize, end: usize| {
            let text = trex::quoted::text_around(input, start, end);
            let m = trex::Match::plain(start - text.start, end - text.start);
            let explainer = trex::explain::Explainer::new(&pattern, &input[text], &shapes);
            print_explanation(&explainer.explain(&m, "the redaction's own scan"));
        };
        let explaining: Option<&ExplainSpan<'_>> = explain.then_some(&explain_one as &ExplainSpan<'_>);
        // The changes are made input by input in walk order before the first
        // question, so a pseudonym names each value as an unreviewed run would.
        return review_sources(inputs, how, explaining, show_skipped, |_, piece| {
            Ok(redacted(piece.text, &found(piece.text), &mut mask))
        });
    }
    // A pseudonym carries a book from one input to the next, so its inputs
    // are redacted one after another in the order they were walked, the book
    // held by this thread alone: two runs of one command over one tree must
    // name every value alike, or a reader cannot diff a redacted copy against
    // itself. Every other mask carries nothing between inputs, so each input
    // takes its own copy and the cores share nothing.
    if matches!(mask, trex::Mask::Pseudonym(_)) {
        return edit_sources_in_order(inputs, how, |_, piece| {
            Ok(redacted(piece.text, &found(piece.text), &mut mask))
        });
    }
    edit_sources(inputs, how, |_, piece| {
        let mut copy = mask.clone();
        Ok(redacted(piece.text, &found(piece.text), &mut copy))
    })
}

/// `trex templates`: the distinct record shapes of the inputs, each printed
/// once with the records it covers, most frequent first; the readable form by
/// default, the pattern form on request, and the rare ones alone under a
/// cut. Several inputs are one stream, so a directory of logs of one kind
/// yields one set of templates.
///
/// A record is a line until `--record` names another unit. The inputs and the
/// patterns of a record read under the declarations that `--lib` and the
/// inline flags give, so a declared token is one position with its name. With
/// `--against` each template is marked shared or novel by whether the other
/// input has a template that would accept its records.
pub fn run_templates(args: &[String]) -> ExitCode {
    let mut text: Option<Vec<u8>> = None;
    let mut paths: Vec<String> = Vec::new();
    let mut json = false;
    let mut as_pattern = false;
    let mut rare_only = false;
    let mut novel_only = false;
    let mut against: Vec<String> = Vec::new();
    let mut record: Option<RecordSpec> = None;
    let mut cut = trex::templates::Rarity::Mean;
    let mut walk = WalkOptions::default();
    let mut binary = false;
    let mut decls = trex::Declarations::new();
    let mut windowing = Windowing::default();
    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        if paths_only || !crate::is_flag(&args[i]) {
            paths.push(args[i].clone());
            i += 1;
            continue;
        }
        if args[i] == "--" {
            paths_only = true;
            i += 1;
            continue;
        }
        match windowing.take(args, &mut i) {
            Some(Ok(())) => {
                i += 1;
                continue;
            }
            Some(Err(e)) => {
                eprintln!("trex: {e}");
                return ExitCode::FAILURE;
            }
            None => {}
        }
        match args[i].as_str() {
            "--shape" | "--shape-after" | "--kind" | "--let" | "--declare" => {
                i += 1;
                if let Err(e) = declare_flag(&mut decls, &args[i - 1], args.get(i)) {
                    eprintln!("trex: {e}");
                    return ExitCode::FAILURE;
                }
            }
            "--lib" => {
                i += 1;
                let Some(path) = args.get(i) else {
                    eprintln!("trex: --lib needs a pattern file, or a directory of .trex files");
                    return ExitCode::FAILURE;
                };
                if let Err(e) = declare_file(&mut decls, path) {
                    eprintln!("trex: {e}");
                    return ExitCode::FAILURE;
                }
            }
            "--json" => json = true,
            "--pattern" => as_pattern = true,
            "--rare" => rare_only = true,
            "--novel" => novel_only = true,
            "--against" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("trex: --against needs a file or a directory to mine beside this one");
                    return ExitCode::FAILURE;
                };
                against.push(v.clone());
            }
            flag @ ("--record" | "--record-start" | "--record-span") => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!(
                        "trex: {flag} needs {}",
                        if flag == "--record" {
                            "line, paragraph, file, period, seam, bind, bind:Q, auto, texture, shape, block, unit, unit:ROLE or entry"
                        } else {
                            "a pattern"
                        }
                    );
                    return ExitCode::FAILURE;
                };
                if record.is_some() {
                    eprintln!("trex: {flag} names a second record definition; a mining holds one");
                    return ExitCode::FAILURE;
                }
                record = Some(match flag {
                    "--record" => RecordSpec::Named(v.clone()),
                    "--record-start" => RecordSpec::Start(v.clone()),
                    _ => RecordSpec::Span(v.clone()),
                });
            }
            "--cut" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("trex: --cut needs a count of lines or a share, as in 5 or 1%");
                    return ExitCode::FAILURE;
                };
                cut = match trex::templates::Rarity::parse(v) {
                    Ok(c) => c,
                    Err(e) => {
                        eprintln!("trex: --cut: {e}");
                        return ExitCode::FAILURE;
                    }
                };
            }
            "--text" => {
                i += 1;
                text = match crate::text_arg("templates", args.get(i), text.is_some()) {
                    Ok(given) => Some(given),
                    Err(failed) => return failed,
                };
            }
            "--hidden" => walk.hidden = true,
            "--no-ignore" => walk.no_ignore = true,
            "--no-open" => walk.no_open = true,
            "--binary" => binary = true,
            "-h" | "--help" => {
                println!(
                    "usage: trex templates [FILE|DIR|-]... [--text STRING] [--record UNIT|--record-start PATTERN|--record-span PATTERN] [--lib FILE|DIR] [--shape|--shape-after|--kind|--let 'NAME = PATTERN'] [--declare LINE] [--against FILE|DIR] [--novel] [--pattern] [--rare] [--cut N|P%] [--json] [--hidden] [--no-ignore] [--no-open] [--binary] [--head N|--tail N|--lines A..B]"
                );
                println!(
                    "  --lib and the declarations divide the inputs into tokens as in a scan, so a template has the names of declared tokens; the pattern of a record reads under them too"
                );
                println!(
                    "  --head N, --tail N and --lines A..B mine that part of each input, in records of the --record unit; --against reads its inputs whole"
                );
                println!("  a FILE that begins with a dash goes after --");
                return ExitCode::SUCCESS;
            }
            flag => return crate::unknown_flag("templates", flag),
        }
        i += 1;
    }
    if text.is_some() && !paths.is_empty() {
        return crate::text_and_path("templates");
    }
    if novel_only && against.is_empty() {
        eprintln!("trex: --novel needs --against; novel is against another input");
        return ExitCode::FAILURE;
    }
    if windowing.follow {
        eprintln!("trex templates: the templates are printed once the inputs end, and a followed file does not end; drop --follow");
        return ExitCode::FAILURE;
    }

    let unit = match record_unit_of(record.as_ref(), decls.set()) {
        Ok(unit) => unit,
        Err(e) => {
            eprintln!("trex: {e}");
            return ExitCode::FAILURE;
        }
    };

    let mut failed = false;
    walk.contents = trex::files::Contents::for_search(binary);
    let restrict = Restrict::of(&windowing, &unit);
    let input = match (text, paths.is_empty()) {
        (Some(t), _) => match Part::of_text(t, windowing.select, &unit) {
            Ok(part) => part.text,
            Err(e) => {
                eprintln!("trex: --text: {e}");
                return ExitCode::FAILURE;
            }
        },
        (None, true) => {
            let asked = trex::window::Asked { binary: true, ..trex::window::Asked::default() };
            match read_part(&Source::Stdin, windowing.select, &unit, asked) {
                Ok(part) => part.text,
                Err(e) => {
                    eprintln!("trex: -: {e}");
                    failed = true;
                    Vec::new()
                }
            }
        }
        (None, false) => read_one_stream(&paths, &walk, binary, restrict, &mut failed),
    };
    let other = match (!against.is_empty()).then(|| read_one_stream(&against, &walk, binary, None, &mut failed)) {
        None => None,
        Some(bytes) => match unit.records(&bytes) {
            Ok(records) => {
                let mining = trex::templates::Mining::mine_parts(&bytes, &records, decls.set());
                Some((bytes, mining))
            }
            Err(e) => {
                eprintln!("trex: --against: {e}");
                return ExitCode::FAILURE;
            }
        },
    };
    let records = match unit.records(&input) {
        Ok(records) => records,
        Err(e) => {
            eprintln!("trex: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mining = trex::templates::Mining::mine_parts(&input, &records, decls.set());
    // Shared where the other input holds a template that would accept these
    // records; every template is shared when there is no other input, and the
    // mark is printed only where one was given.
    let shared: Vec<bool> = match &other {
        Some((_, theirs)) => mining.shared_with(theirs),
        None => vec![true; mining.templates.len()],
    };
    let rows: Vec<(usize, &trex::templates::Template)> = mining
        .templates
        .iter()
        .enumerate()
        .filter(|(index, _)| !rare_only || mining.is_rare(*index, cut))
        .filter(|(index, _)| !novel_only || !shared[*index])
        .collect();
    let mark = |index: usize| if shared[index] { "shared" } else { "novel" };
    if json {
        let covered = mining.covered();
        let mut out = String::from("[");
        for (k, (index, t)) in rows.iter().enumerate() {
            if k > 0 {
                out.push(',');
            }
            let records: Vec<String> = t.records.iter().map(usize::to_string).collect();
            // Null where no other input was given to compare against.
            let novel = if other.is_some() { (!shared[*index]).to_string() } else { "null".to_string() };
            out.push_str(&format!(
                "{{\"count\":{},\"records\":[{}],\"readable\":\"{}\",\"pattern\":\"{}\",\"rare\":{},\"novel\":{novel},\"covered\":{covered}}}",
                t.count(),
                records.join(","),
                crate::json_escape(&t.readable()),
                crate::json_escape(&t.pattern()),
                mining.is_rare(*index, cut)
            ));
        }
        out.push(']');
        println!("{out}");
    } else {
        let width = rows.iter().map(|(_, t)| t.count().to_string().len()).max().unwrap_or(1);
        for (index, t) in &rows {
            let spelled = if as_pattern { t.pattern() } else { t.readable() };
            if other.is_some() {
                println!("{:<7} {:>width$}  {spelled}", mark(*index), t.count(), width = width);
            } else {
                println!("{:>width$}  {spelled}", t.count(), width = width);
            }
        }
    }
    if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

/// The paths read as one stream, each input cut to the window `restrict`
/// names where it names one, a newline between two inputs where the first
/// does not end in one, with each failure reported and `failed` set.
///
/// What `templates` reads both its inputs and its `--against` inputs through,
/// so the two are walked, decoded and refused by the same rules.
fn read_one_stream(
    paths: &[String],
    walk: &WalkOptions,
    binary: bool,
    restrict: Option<Restrict<'_>>,
    failed: &mut bool,
) -> Vec<u8> {
    let mut input: Vec<u8> = Vec::new();
    let mut append = |bytes: Vec<u8>| {
        if !input.is_empty() && !input.ends_with(b"\n") {
            input.push(b'\n');
        }
        input.extend_from_slice(&bytes);
    };
    let a_directory = paths.iter().any(|p| std::path::Path::new(p).is_dir());
    let mut inputs = trex::files::Walk::new(paths, walk);
    for e in inputs.errors_found() {
        eprintln!("trex: {e}");
        *failed = true;
    }
    let lone = !a_directory && !inputs.several();
    let line = trex::records::RecordUnit::Line;
    let (select, unit) = match restrict {
        Some(r) => (Some(r.select), r.unit),
        None => (None, &line),
    };
    let asked = trex::window::Asked { binary, ..trex::window::Asked::default() };
    while let Some(src) = next_input(&mut inputs, failed) {
        let src = &src;
        match read_part(src, select, unit, asked) {
            // A file holding a NUL byte is binary and has no records to read,
            // unless --binary says to read them: refused aloud where it was
            // named alone, as a scan refuses one, and passed over otherwise.
            Ok(part) if !binary && part.binary => {
                if lone {
                    eprintln!("trex: {} holds a NUL byte and is binary; --binary mines it", src.name());
                    *failed = true;
                }
            }
            Ok(part) => append(part.text),
            Err(e) => {
                eprintln!("trex: {}: {e}", src.name());
                *failed = true;
            }
        }
    }
    input
}

/// The bytes of the one input at `path`, the text inside a compressed file among them,
/// or of the standard input for `-`.
///
/// # Errors
///
/// What is wrong, with the path in it.
fn lines_of_one(path: &str) -> Result<Vec<u8>, String> {
    let source = if path == "-" { Source::Stdin } else { trex::files::input_at(std::path::Path::new(path), trex::files::Contents::Text)? };
    read_source(&source).map_err(|e| format!("cannot read {path}: {e}"))
}

/// `trex infer`: the most specific pattern every example matches, the
/// examples given as arguments, as the lines of a file, or as the lines of
/// the standard input, verified against each before it is printed. With a
/// field marked, the pattern extracting every field from every shape of
/// the lines, and the report on it.
pub fn run_infer(args: &[String]) -> ExitCode {
    let mut examples: Vec<Vec<u8>> = Vec::new();
    let mut counters: Vec<Vec<u8>> = Vec::new();
    let mut anchored = false;
    let mut marked: Vec<trex::infer::marks::Marked> = Vec::new();
    let mut hints: Vec<(String, Vec<String>)> = Vec::new();
    let mut marks_in_lines = false;
    let mut unanchored = false;
    let mut no_mint = false;
    let mut mint_shapes = false;
    let mut decls = trex::Declarations::new();
    let mut declared = false;
    let mut output = BuildOutput::Report;
    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        match args[i].as_str() {
            example if paths_only || !crate::is_flag(example) => examples.push(example.as_bytes().to_vec()),
            "--" => paths_only = true,
            "--shape" | "--shape-after" | "--kind" | "--let" | "--declare" => {
                i += 1;
                if let Err(e) = declare_flag(&mut decls, &args[i - 1], args.get(i)) {
                    eprintln!("trex: {e}");
                    return ExitCode::FAILURE;
                }
                declared = true;
            }
            "--lib" => {
                i += 1;
                let Some(path) = args.get(i) else {
                    eprintln!("trex: --lib needs a pattern file, or a directory of .trex files");
                    return ExitCode::FAILURE;
                };
                if let Err(e) = declare_file(&mut decls, path) {
                    eprintln!("trex: {e}");
                    return ExitCode::FAILURE;
                }
                declared = true;
            }
            "--anchored" => anchored = true,
            "--unanchored" => unanchored = true,
            "--no-mint" => no_mint = true,
            "--mint-shapes" => mint_shapes = true,
            "--field" => {
                i += 1;
                let Some((name, value)) = args.get(i).and_then(|a| a.split_once('=')) else {
                    eprintln!("trex: --field needs NAME=VALUE, a field and one value it takes in the lines");
                    return ExitCode::FAILURE;
                };
                match hints.iter_mut().find(|(n, _)| n == name) {
                    Some((_, values)) => values.push(value.to_string()),
                    None => hints.push((name.to_string(), vec![value.to_string()])),
                }
            }
            "--marked" => marks_in_lines = true,
            "--json" => output = BuildOutput::Json,
            "--pattern" => output = BuildOutput::Pattern,
            "--lib-file" => output = BuildOutput::Lib,
            "--mark" => {
                i += 1;
                let Some(src) = args.get(i) else {
                    eprintln!("trex: --mark needs a line with each field marked as {{name:text}}");
                    return ExitCode::FAILURE;
                };
                match trex::infer::marks::parse_lines(src) {
                    Ok(lines) => marked.extend(lines),
                    Err((n, e)) => {
                        eprintln!("trex infer: --mark {src:?}: line {}: column {}: {}", n + 1, e.col, e.msg);
                        return ExitCode::FAILURE;
                    }
                }
            }
            "--marks" => {
                i += 1;
                let Some(path) = args.get(i) else {
                    eprintln!("trex: --marks needs a file of marked lines, one per line");
                    return ExitCode::FAILURE;
                };
                let raw = match lines_of_one(path) {
                    Ok(raw) => raw,
                    Err(why) => {
                        eprintln!("trex: {why}");
                        return ExitCode::FAILURE;
                    }
                };
                match trex::infer::marks::parse_lines(&String::from_utf8_lossy(&trex::encoding::decode(raw))) {
                    Ok(lines) => marked.extend(lines),
                    Err((n, e)) => {
                        eprintln!("trex infer: {path}: line {}: column {}: {}", n + 1, e.col, e.msg);
                        return ExitCode::FAILURE;
                    }
                }
            }
            "--not" => {
                i += 1;
                let Some(counter) = args.get(i) else {
                    eprintln!("trex: --not needs an example the pattern must miss");
                    return ExitCode::FAILURE;
                };
                counters.push(counter.as_bytes().to_vec());
            }
            "-f" | "--file" => {
                i += 1;
                let Some(path) = args.get(i) else {
                    eprintln!("trex: -f needs a file of examples, one per line");
                    return ExitCode::FAILURE;
                };
                match lines_of_one(path) {
                    Ok(raw) => examples.extend(example_lines(&trex::encoding::decode(raw))),
                    Err(why) => {
                        eprintln!("trex: {why}");
                        return ExitCode::FAILURE;
                    }
                }
            }
            "-h" | "--help" => {
                println!("usage: trex infer EXAMPLE EXAMPLE... [--not EXAMPLE]... [-f FILE] [--anchored]");
                println!("       trex infer --mark LINE... [--marks FILE] [--field NAME=VALUE]...");
                println!("                  [LINE... | -f FILE] [--marked] [--not LINE]... [--unanchored]");
                println!("                  [--no-mint | --mint-shapes] [--lib FILE|DIR]...");
                println!("                  [--shape|--shape-after|--kind|--let DECL]... [--declare LINE]...");
                println!("                  [--pattern | --json | --lib-file]");
                println!("  with no example and no -f, the lines of the standard input are the examples");
                println!("  --not gives an example the pattern must miss, which is what decides");
                println!("  whether a position reports a value range or its bare kind");
                println!("  --mark gives a line with each field to extract marked as {{name:text}}; the");
                println!("  pattern then extracts every field from every shape of the lines, whole lines");
                println!("  unless --unanchored, and a report shows what it reads from each line");
                println!("  --field names a field by one value it takes, found anywhere in the lines;");
                println!("  repeat it for more values or fields");
                println!("  a field marked several times in one line is a list of all its values");
                println!("  a template can have several lines; a field written {{name*:text}} starts a record,");
                println!("  and the lines after it belong to the record, as in a ConvertFrom-String template");
                println!("  two fields {{name*:text}} in one line show that a line can have several records");
                println!("  words that share a constant part are written as a shape, `KB[0-9]{{7}}` for");
                println!("  KB5031354, unless --no-mint; --mint-shapes declares this shape under a name");
                println!("  --lib, --shape, --shape-after, --kind, --let and --declare give names to tokens,");
                println!("  as for scan, and the pattern then uses these names");
                println!("  --marked reads marks in the lines themselves; --pattern prints the pattern");
                println!("  alone, --json the report as JSON, --lib-file the pattern as a --lib file");
                println!("  an EXAMPLE that begins with a dash goes after --");
                return ExitCode::SUCCESS;
            }
            flag => return crate::unknown_flag("infer", flag),
        }
        i += 1;
    }
    let shapes = decls.set().clone();
    let building = !marked.is_empty() || !hints.is_empty() || marks_in_lines;
    // A builder given its marks on the command line reads the terminal for
    // lines only when something is piped to it.
    let from_stdin = examples.is_empty()
        && !(!marked.is_empty() && std::io::IsTerminal::is_terminal(&std::io::stdin()));
    if from_stdin {
        match read_source(&Source::Stdin) {
            Ok(raw) => examples.extend(example_lines(&trex::encoding::decode(raw))),
            Err(e) => {
                eprintln!("trex: -: {e}");
                return ExitCode::FAILURE;
            }
        }
    }
    if building {
        let mint = match (no_mint, mint_shapes) {
            (true, true) => {
                eprintln!("trex infer: --no-mint and --mint-shapes ask for opposite spellings; give one");
                return ExitCode::FAILURE;
            }
            (true, false) => trex::infer::build::Mint::Off,
            (false, true) => trex::infer::build::Mint::Shapes,
            (false, false) => trex::infer::build::Mint::Inline,
        };
        let fields = Fields { marked, hints, marks_in_lines };
        return run_build(&examples, &counters, fields, unanchored, mint, &shapes, output);
    }
    if declared {
        eprintln!(
            "trex infer: declarations (--lib, --shape, --shape-after, --kind, --let, --declare) are read only by a pattern built for fields; mark a field or give --field"
        );
        return ExitCode::FAILURE;
    }
    let refs: Vec<&[u8]> = examples.iter().map(Vec::as_slice).collect();
    let against: Vec<&[u8]> = counters.iter().map(Vec::as_slice).collect();
    match trex::infer::infer_against(&refs, &against) {
        Ok(inferred) => {
            println!("{}", if anchored { inferred.anchored() } else { inferred.pattern().to_string() });
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("trex infer: {e}");
            ExitCode::FAILURE
        }
    }
}

/// What `trex infer` prints of a built pattern.
#[derive(Clone, Copy)]
enum BuildOutput {
    /// The pattern, the format template, the shapes and each line's values.
    Report,
    /// The pattern alone.
    Pattern,
    /// The report as JSON.
    Json,
    /// The pattern as a file `--lib` reads.
    Lib,
}

/// The fields `trex infer` is asked to build a pattern for.
struct Fields {
    /// The marked examples `--mark` and `--marks` give.
    marked: Vec<trex::infer::marks::Marked>,
    /// Each `--field` name with the values given for it.
    hints: Vec<(String, Vec<String>)>,
    /// Whether the lines themselves read in the markup, as `--marked` says.
    marks_in_lines: bool,
}

/// `trex infer` with a field marked or hinted: the pattern extracting every
/// field from every shape of `lines` lexed under `shapes`, a shared byte
/// shape spelled as `mint` says, printed as `output` asks. Where the lines
/// read in the markup, a line with a mark is a marked example.
fn run_build(
    lines: &[Vec<u8>],
    counters: &[Vec<u8>],
    fields: Fields,
    unanchored: bool,
    mint: trex::infer::build::Mint,
    shapes: &trex::ShapeSet,
    output: BuildOutput,
) -> ExitCode {
    let Fields { mut marked, hints, marks_in_lines } = fields;
    let mut data: Vec<String> = Vec::with_capacity(lines.len());
    for (n, line) in lines.iter().enumerate() {
        let text = String::from_utf8_lossy(line).into_owned();
        if !marks_in_lines {
            data.push(text);
            continue;
        }
        match trex::infer::marks::parse(&text) {
            Ok(m) if m.marks.is_empty() => data.push(m.text),
            Ok(m) => marked.push(m),
            Err(e) => {
                eprintln!("trex infer: line {}: column {}: {}", n + 1, e.col, e.msg);
                return ExitCode::FAILURE;
            }
        }
    }
    let counters: Vec<String> = counters.iter().map(|c| String::from_utf8_lossy(c).into_owned()).collect();
    let spec = trex::infer::build::Spec {
        lines: &data,
        marked: &marked,
        hints: &hints,
        counters: &counters,
        shapes,
        unanchored,
        mint,
    };
    let built = match trex::infer::build::build(&spec) {
        Ok(built) => built,
        Err(e) => {
            eprintln!("trex infer: {e}");
            if let Some(row) = e.line() {
                let mut texts = marked
                    .iter()
                    .map(|m| m.text.as_str())
                    .chain(data.iter().map(String::as_str).filter(|l| !marked.iter().any(|m| m.text == *l)));
                if let Some(text) = texts.nth(row) {
                    eprintln!("  line {}: {text}", row + 1);
                }
            }
            return ExitCode::FAILURE;
        }
    };
    match output {
        BuildOutput::Pattern => {
            println!("{}", built.pattern);
            if !built.declarations.is_empty() {
                let shapes: Vec<String> = built
                    .declarations
                    .iter()
                    .map(|d| format!("--shape '{}'", d.strip_prefix("shape ").expect("a minted declaration is a shape")))
                    .collect();
                eprintln!(
                    "trex infer: the pattern reads the shapes it declares; scan it with {}, or print them with it by --lib-file",
                    shapes.join(" ")
                );
            }
        }
        BuildOutput::Lib => print!("{}", built.file()),
        BuildOutput::Json => println!("{}", built_json(&built)),
        BuildOutput::Report => print!("{}", built_report(&built)),
    }
    ExitCode::SUCCESS
}

/// Line numbers from one, runs of consecutive numbers written `a-b`.
fn line_runs(rows: &[usize]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < rows.len() {
        let mut j = i;
        while j + 1 < rows.len() && rows[j + 1] == rows[j] + 1 {
            j += 1;
        }
        out.push(if j > i { format!("{}-{}", rows[i] + 1, rows[j] + 1) } else { (rows[i] + 1).to_string() });
        i = j + 1;
    }
    out.join(" ")
}

/// How a shape reaches its fields, as the report says it: the fields its
/// lines mark, those the literals of another shape place, and those it
/// does not have.
fn reach_phrase(built: &trex::infer::build::Built, reach: &[trex::infer::build::Reach]) -> String {
    use trex::infer::build::Reach;

    let name = |f: usize| built.fields[f].name.as_str();
    let mut parts: Vec<String> = Vec::new();
    let marked: Vec<&str> = (0..reach.len()).filter(|&f| reach[f] == Reach::Marked).map(name).collect();
    if !marked.is_empty() {
        parts.push(format!("{} marked", marked.join(" ")));
    }
    let mut sources: Vec<usize> = reach
        .iter()
        .filter_map(|r| match r {
            Reach::Anchored(s) => Some(*s),
            _ => None,
        })
        .collect();
    sources.sort_unstable();
    sources.dedup();
    for s in sources {
        let placed: Vec<&str> = (0..reach.len()).filter(|&f| reach[f] == Reach::Anchored(s)).map(name).collect();
        parts.push(format!("{} by the literals of shape {}", placed.join(" "), s + 1));
    }
    let missing: Vec<&str> = (0..reach.len()).filter(|&f| reach[f] == Reach::Missing).map(name).collect();
    if !missing.is_empty() {
        parts.push(format!("no {}", missing.join(" ")));
    }
    parts.join("; ")
}

/// The report `trex infer` prints on a built pattern: the pattern, the
/// `--format` template writing every field, the shapes it declares, each
/// shape's lines and how it reaches the fields, and what the pattern reads
/// from each line.
fn built_report(built: &trex::infer::build::Built) -> String {
    let mut out = format!("pattern  {}\nformat   {}\n", built.pattern, built.format());
    for decl in &built.declarations {
        out.push_str(&format!("declare  {decl}\n"));
    }
    for (field, classes) in &built.suggestions {
        let atoms: Vec<String> = classes.iter().map(|c| format!("\\{{{c}}}")).collect();
        out.push_str(&format!("suggest  {field} as {}\n", atoms.join(" or ")));
    }
    out.push('\n');
    let lines: Vec<String> = built.shapes.iter().map(|s| line_runs(&s.lines)).collect();
    let width = lines.iter().map(String::len).chain(std::iter::once("lines".len())).max().unwrap_or(5);
    out.push_str(&format!("shape  {:<width$}  reads\n", "lines"));
    for (i, shape) in built.shapes.iter().enumerate() {
        out.push_str(&format!("{:<5}  {:<width$}  {}\n", i + 1, lines[i], reach_phrase(built, &shape.reach)));
    }
    let mut table: Vec<Vec<String>> = vec![
        ["line", "shape"]
            .into_iter()
            .map(str::to_string)
            .chain(built.fields.iter().map(|f| f.name.clone()))
            .chain(std::iter::once("text".to_string()))
            .collect(),
    ];
    for (r, row) in built.rows.iter().enumerate() {
        let shape = match row.shape {
            Some(s) => (s + 1).to_string(),
            None => "-".to_string(),
        };
        let values = row.values.iter().map(|v| match v {
            Some(v) => v.joined(),
            None => "-".to_string(),
        });
        table.push(
            [(r + 1).to_string(), shape].into_iter().chain(values).chain(std::iter::once(row.text.clone())).collect(),
        );
    }
    out.push('\n');
    out.push_str(&aligned_table(&table));
    if built.fields.iter().any(|f| f.starts_record) {
        let mut records: Vec<Vec<String>> = vec![
            ["record", "lines"].into_iter().map(str::to_string).chain(built.fields.iter().map(|f| f.name.clone())).collect(),
        ];
        for (i, record) in built.records.iter().enumerate() {
            let values = record.values.iter().map(|v| match v {
                Some(v) => v.joined().replace('\n', "\\n"),
                None => "-".to_string(),
            });
            records.push([(i + 1).to_string(), line_runs(&record.lines)].into_iter().chain(values).collect());
        }
        out.push('\n');
        out.push_str(&aligned_table(&records));
    }
    out
}

/// `table`'s rows with each column padded to its widest cell, two spaces
/// between columns and nothing after the last.
fn aligned_table(table: &[Vec<String>]) -> String {
    let columns = table[0].len();
    let widths: Vec<usize> =
        (0..columns).map(|c| table.iter().map(|row| row[c].chars().count()).max().unwrap_or(0)).collect();
    let mut out = String::new();
    for row in table {
        let cells: Vec<String> = row
            .iter()
            .enumerate()
            .map(|(c, cell)| if c + 1 == columns { cell.clone() } else { crate::out::padded(cell, widths[c], false) })
            .collect();
        out.push_str(cells.join("  ").trim_end());
        out.push('\n');
    }
    out
}

/// A JSON string, or `null`.
fn json_or_null(value: Option<&str>) -> String {
    match value {
        Some(v) => format!("\"{}\"", crate::json_escape(v)),
        None => "null".to_string(),
    }
}

/// A field's value as JSON: a string, an array of the strings of a list,
/// or `null`.
fn json_value(value: Option<&trex::infer::build::Value>) -> String {
    use trex::infer::build::Value;

    match value {
        Some(Value::One(v)) => json_or_null(Some(v)),
        Some(Value::Many(vs)) => {
            let items: Vec<String> = vs.iter().map(|v| json_or_null(Some(v))).collect();
            format!("[{}]", items.join(","))
        }
        None => "null".to_string(),
    }
}

/// `values`, one per field in order, as the JSON members of the fields
/// inside `parent` (at the top where it is `None`) by their keys: a field
/// holding others as an object of its `text` and theirs, `null` where it
/// is absent.
fn json_members(
    fields: &[trex::infer::build::Field],
    values: &[Option<trex::infer::build::Value>],
    parent: Option<usize>,
) -> Vec<String> {
    (0..fields.len())
        .filter(|&f| fields[f].parent == parent)
        .map(|f| {
            let holds = fields.iter().any(|g| g.parent == Some(f));
            let value = match &values[f] {
                Some(v) if holds => {
                    let mut members = vec![format!("\"text\":{}", json_value(Some(v)))];
                    members.extend(json_members(fields, values, Some(f)));
                    format!("{{{}}}", members.join(","))
                }
                v => json_value(v.as_ref()),
            };
            format!("\"{}\":{value}", crate::json_escape(fields[f].key()))
        })
        .collect()
}

/// The report on a built pattern as one JSON object. Lines and shapes are
/// numbered from one, as the report numbers them.
fn built_json(built: &trex::infer::build::Built) -> String {
    use trex::infer::build::Reach;

    let fields: Vec<String> = built
        .fields
        .iter()
        .map(|f| {
            let parent = f.parent.map(|p| built.fields[p].name.as_str());
            format!(
                "{{\"name\":\"{}\",\"accessor\":{},\"type\":{},\"starts_record\":{},\"list\":{},\"repeats\":{},\"parent\":{},\"template\":\"{}\"}}",
                crate::json_escape(&f.name),
                json_or_null(f.accessor.as_deref()),
                json_or_null(f.type_name.as_deref()),
                f.starts_record,
                f.list,
                f.repeats,
                json_or_null(parent),
                crate::json_escape(&f.template)
            )
        })
        .collect();
    let shapes: Vec<String> = built
        .shapes
        .iter()
        .map(|s| {
            let lines: Vec<String> = s.lines.iter().map(|r| (r + 1).to_string()).collect();
            let reach: Vec<String> = s
                .reach
                .iter()
                .enumerate()
                .map(|(f, r)| {
                    let name = crate::json_escape(&built.fields[f].name);
                    match r {
                        Reach::Marked => format!("{{\"field\":\"{name}\",\"reach\":\"marked\"}}"),
                        Reach::Anchored(from) => {
                            format!("{{\"field\":\"{name}\",\"reach\":\"anchored\",\"shape\":{}}}", from + 1)
                        }
                        Reach::Missing => format!("{{\"field\":\"{name}\",\"reach\":\"missing\"}}"),
                    }
                })
                .collect();
            format!(
                "{{\"pattern\":\"{}\",\"lines\":[{}],\"reach\":[{}]}}",
                crate::json_escape(&s.pattern),
                lines.join(","),
                reach.join(",")
            )
        })
        .collect();
    let rows: Vec<String> = built
        .rows
        .iter()
        .enumerate()
        .map(|(r, row)| {
            let shape = match row.shape {
                Some(s) => (s + 1).to_string(),
                None => "null".to_string(),
            };
            let values = json_members(&built.fields, &row.values, None);
            format!(
                "{{\"line\":{},\"text\":\"{}\",\"shape\":{shape},\"values\":{{{}}}}}",
                r + 1,
                crate::json_escape(&row.text),
                values.join(",")
            )
        })
        .collect();
    let records: Vec<String> = built
        .records
        .iter()
        .map(|record| {
            let lines: Vec<String> = record.lines.iter().map(|r| (r + 1).to_string()).collect();
            let values = json_members(&built.fields, &record.values, None);
            format!("{{\"lines\":[{}],\"values\":{{{}}}}}", lines.join(","), values.join(","))
        })
        .collect();
    let declarations: Vec<String> =
        built.declarations.iter().map(|d| format!("\"{}\"", crate::json_escape(d))).collect();
    let suggestions: Vec<String> = built
        .suggestions
        .iter()
        .map(|(field, classes)| {
            let classes: Vec<String> = classes.iter().map(|c| format!("\"{}\"", crate::json_escape(c))).collect();
            format!("{{\"field\":\"{}\",\"classes\":[{}]}}", crate::json_escape(field), classes.join(","))
        })
        .collect();
    format!(
        "{{\"pattern\":\"{}\",\"format\":\"{}\",\"declarations\":[{}],\"suggestions\":[{}],\"fields\":[{}],\"shapes\":[{}],\"rows\":[{}],\"records\":[{}]}}",
        crate::json_escape(&built.pattern),
        crate::json_escape(&built.format()),
        declarations.join(","),
        suggestions.join(","),
        fields.join(","),
        shapes.join(","),
        rows.join(","),
        records.join(",")
    )
}

/// The lines of an example file, a carriage return before a newline left
/// off and a blank line left out.
fn example_lines(text: &[u8]) -> Vec<Vec<u8>> {
    text.split(|&b| b == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
        .filter(|line| !line.iter().all(u8::is_ascii_whitespace))
        .map(<[u8]>::to_vec)
        .collect()
}

pub fn run_rewrite(args: &[String]) -> ExitCode {
    const USAGE: &str = "usage: trex rewrite PATTERN TEMPLATE [FILE|DIR|-]... [--text STRING] [--lib FILE|DIR] [--shape|--shape-after|--kind|--let DECL] [--declare LINE] [--in-place] [--dry-run] [--interactive [--explain] [--show-skipped]] [-U|--update-all] [-C N] [-m N] [--require-match] [--gpu|--cpu] [--hidden] [--no-ignore] [--no-open] [--binary] [--bytes [--decode]] [--head N|--tail N|--lines A..B] [--record UNIT] [--follow [--keep-count]]\n  --bytes reads PATTERN as a regular expression over the input's own bytes; with --decode, over its text, as a scan does\n  a PATTERN, TEMPLATE or FILE that begins with a dash goes after --";
    if crate::opens_with_help(args) {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if args.len() < 2 {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    }
    let Some((pattern_src, mut i, mut paths_only)) = leading_positional("rewrite", "PATTERN", args) else {
        return ExitCode::FAILURE;
    };
    if !paths_only && args.get(i).is_some_and(|a| a == "--") {
        paths_only = true;
        i += 1;
    }
    let template_src = match args.get(i) {
        Some(t) if paths_only || !crate::is_flag(t) => t,
        Some(t) => {
            eprintln!("trex rewrite: a TEMPLATE comes after the PATTERN, not {t}; one that begins with a dash goes after --");
            return ExitCode::FAILURE;
        }
        None => {
            eprintln!("{USAGE}");
            return ExitCode::FAILURE;
        }
    };
    i += 1;
    let mut text: Option<Vec<u8>> = None;
    let mut paths: Vec<String> = Vec::new();
    let mut windowing = Windowing::default();
    let mut record: Option<RecordSpec> = None;
    let mut in_place = false;
    let mut dry_run = false;
    let mut require_match = false;
    let mut interactive = false;
    // `-m N`: the first N matches of each input rewritten, the rest left as
    // they are.
    let mut max_count: Option<usize> = None;
    let mut keep_count = false;
    // `--explain` puts under each change what `scan --explain` puts under
    // each match, so a reviewer answering for a template can see what the
    // pattern actually read there.
    let mut explain = false;
    // `--show-skipped` names the places a `T` answer passed over. The count
    // is always reported; this asks for the list.
    let mut show_skipped = false;
    let mut backend = trex::Backend::Auto;
    let mut walk = WalkOptions::default();
    let mut binary = false;
    let mut raw = RawFlags::default();
    let mut decls = trex::Declarations::new();
    // The lines of context a dry run's diff shows around each change.
    let mut context = DIFF_CONTEXT;

    while i < args.len() {
        if paths_only || !crate::is_flag(&args[i]) {
            paths.push(args[i].clone());
            i += 1;
            continue;
        }
        if args[i] == "--" {
            paths_only = true;
            i += 1;
            continue;
        }
        match windowing.take(args, &mut i) {
            Some(Ok(())) => {
                i += 1;
                continue;
            }
            Some(Err(e)) => {
                eprintln!("trex: {e}");
                return ExitCode::FAILURE;
            }
            None => {}
        }
        match args[i].as_str() {
            flag @ ("--shape" | "--shape-after" | "--kind" | "--let" | "--declare") => {
                raw.declaring(flag);
                i += 1;
                if let Err(e) = declare_flag(&mut decls, &args[i - 1], args.get(i)) {
                    eprintln!("trex: {e}");
                    return ExitCode::FAILURE;
                }
            }
            "--lib" => {
                raw.declaring("--lib");
                i += 1;
                let Some(path) = args.get(i) else {
                    eprintln!("trex: --lib needs a pattern file, or a directory of .trex files");
                    return ExitCode::FAILURE;
                };
                if let Err(e) = declare_file(&mut decls, path) {
                    eprintln!("trex: {e}");
                    return ExitCode::FAILURE;
                }
            }
            flag @ ("--record" | "--record-start" | "--record-span") => {
                if let Err(e) = take_record(flag, args, &mut i, &mut record) {
                    eprintln!("trex: {e}");
                    return ExitCode::FAILURE;
                }
            }
            "--require-match" => require_match = true,
            "--in-place" => in_place = true,
            "--dry-run" => dry_run = true,
            "--explain" => explain = true,
            "--show-skipped" => show_skipped = true,
            "-i" | "--interactive" => interactive = true,
            // Every change applied without a question: what a review that
            // accepted all would have done.
            "-U" | "--update-all" => {
                in_place = true;
                interactive = false;
            }
            "--gpu" => backend = trex::Backend::Gpu,
            "--cpu" | "--nogpu" => backend = trex::Backend::Cpu,
            "--hidden" => walk.hidden = true,
            "--no-ignore" => walk.no_ignore = true,
            "--no-open" => walk.no_open = true,
            "--binary" => binary = true,
            "--bytes" => raw.bytes = true,
            "--decode" => raw.decode = true,
            "-C" | "--context" => {
                i += 1;
                context = match count_arg("-C", args.get(i)) {
                    Ok(n) => n,
                    Err(e) => {
                        eprintln!("trex: {e}");
                        return ExitCode::FAILURE;
                    }
                };
            }
            flag @ ("-m" | "--max-count") => {
                i += 1;
                max_count = match count_arg(flag, args.get(i)) {
                    Ok(n) => Some(n),
                    Err(e) => {
                        eprintln!("trex: {e}");
                        return ExitCode::FAILURE;
                    }
                };
            }
            "--keep-count" => keep_count = true,
            "--text" => {
                i += 1;
                text = match crate::text_arg("rewrite", args.get(i), text.is_some()) {
                    Ok(given) => Some(given),
                    Err(failed) => return failed,
                };
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            flag => return crate::unknown_flag("rewrite", flag),
        }
        i += 1;
    }
    if let Some(why) = raw.refusal("rewrite") {
        eprintln!("{why}");
        return ExitCode::FAILURE;
    }
    binary |= raw.bytes;
    walk.archives_only = raw.bytes;
    walk.contents = trex::files::Contents::for_search(binary);
    let shapes = raw.shapes(&decls);

    if interactive && (in_place || dry_run) {
        eprintln!(
            "trex rewrite: --interactive reviews each change and takes no --in-place or --dry-run; -U applies every change"
        );
        return ExitCode::FAILURE;
    }
    let count = crate::cli_follow::EditCount { max_count, keep_count };
    if let Err(e) = review_flags("rewrite", interactive, explain, show_skipped)
        .and_then(|()| count_flags("rewrite", &windowing, count))
    {
        eprintln!("{e}");
        return ExitCode::FAILURE;
    }
    let pattern = match trex::parser::parse_with_shapes(pattern_src, &shapes).map(read_over_text) {
        Ok(Ok(p)) => p,
        Ok(Err(why)) => {
            eprintln!("trex: {why}");
            return ExitCode::FAILURE;
        }
        Err(e) => {
            eprintln!("trex: {}", crate::out::pattern_error(pattern_src, &e));
            return ExitCode::FAILURE;
        }
    };
    let template = match trex::Template::parse_of_kinds(template_src, &pattern.capture_kinds()) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("trex: template error at byte {}: {}", e.pos, e.msg);
            return ExitCode::FAILURE;
        }
    };
    let unit = match window_unit("rewrite", &windowing, record.as_ref(), &shapes) {
        Ok(unit) => unit,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    if windowing.follow && (in_place || dry_run || interactive || backend == trex::Backend::Gpu) {
        eprintln!(
            "trex rewrite: --follow writes what a growing file gains to the standard output, rewritten by the stream scanner on the CPU; a file another process appends to is not rewritten in place, so it takes no --in-place, --dry-run, --interactive or --gpu"
        );
        return ExitCode::FAILURE;
    }
    if windowing.follow && require_match {
        eprintln!("trex rewrite: a followed file never ends, so --follow takes no --require-match");
        return ExitCode::FAILURE;
    }
    if windowing.follow && template.reads_longest() {
        eprintln!(
            "trex rewrite: a followed file never ends, so no match's longest end is ever known; --follow takes no ${{0:longest}} in a template"
        );
        return ExitCode::FAILURE;
    }

    let a_directory = paths.iter().any(|p| std::path::Path::new(p).is_dir());
    let mut inputs = match text {
        Some(_) if !paths.is_empty() => return crate::text_and_path("rewrite"),
        // The text given inline is the only input, so the walk is given no
        // path.
        Some(_) => Walk::new(&[], &walk),
        None => Walk::new(&named_or_stdin(&paths), &walk),
    };
    let walk_errors = inputs.errors_found();
    for e in &walk_errors {
        eprintln!("trex: {e}");
    }

    // One input and no request to edit it in place: the rewritten bytes go
    // to the standard output. Where a window is named, the window alone is
    // read, rewritten and printed.
    if !in_place && !dry_run && !interactive {
        let (one, container_failed) = sole_input(&mut inputs);
        let followed = match followed_file("rewrite", &windowing, &text, &one) {
            Ok(followed) => followed,
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        };
        // The standard output carries text, never line numbers, so a tail is
        // read without counting the lines ahead of it, and placed only for a
        // follow, which continues its offsets.
        let asked = trex::window::Asked {
            offsets: followed.is_some(),
            binary,
            growing: followed.is_some(),
            undecoded: raw.undecoded(),
            ..trex::window::Asked::default()
        };
        let part = match one_input("rewrite", "rewrites", &text, &one, asked, windowing.select, &unit) {
            Ok(part) => part,
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        };
        if let Some(path) = followed {
            let mut edits =
                |held: &[u8], spans: &[trex::Span]| trex::rewrite::edits_at(&pattern, &template, held, &shapes, spans);
            let edits = crate::cli_follow::Edits::Rewrite(&mut edits);
            return crate::cli_follow::follow_edit("rewrite", path, &part, &pattern, &shapes, count, edits);
        }
        let input = part.text;
        let mut stdout = std::io::BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
        // A count, or an input past the 4 GiB a span can address, which a
        // stream reads, takes the edits themselves, written between the
        // input's own bytes as they are made.
        let unmatched;
        let written = if max_count.is_some() || input.len() > u32::MAX as usize {
            let engine = trex::Engine { backend: command_backend(backend), ..trex::Engine::PLAIN };
            let (edits, ran) = trex::rewrite::edits_by(&pattern, &template, &input, &shapes, &engine, max_count);
            tell_ran(&std::sync::atomic::AtomicBool::new(false), ran);
            unmatched = edits.is_empty();
            write_edited(&mut stdout, &input, &edits)
        } else {
            // Declared shapes and kinds decide token boundaries, so a rewrite
            // under them lexes the way the scan that finds the matches does,
            // and takes no device: the kernel lexes for itself and knows
            // nothing of a shape a pattern file declared.
            let (out, used) = if shapes.is_empty() {
                trex::rewrite_with_backend(&pattern, &template, &input, command_backend(backend))
            } else {
                (trex::rewrite::rewrite_with_shapes(&pattern, &template, &input, &shapes), trex::BackendUsed::Cpu)
            };
            match (backend, used) {
                (trex::Backend::Gpu, trex::BackendUsed::Cpu) => eprintln!("{DEVICE_DECLINED}"),
                (_, trex::BackendUsed::Gpu) => eprintln!("gpu: device-matched rewrite"),
                _ => {}
            }
            let written = write_in_pieces(&mut stdout, &out).and_then(|()| std::io::Write::flush(&mut stdout));
            // A match whose new text is the same as its old one also leaves the
            // input as it is, so an unchanged input is searched for a match.
            unmatched = out[..] == input[..] && trex::engine::scan_with_shapes(&pattern, &input, &shapes).is_empty();
            written
        };
        if let Err(e) = written {
            eprintln!("trex: cannot write the standard output: {e}");
            return ExitCode::FAILURE;
        }
        let failed = !walk_errors.is_empty() || container_failed;
        return end_of_one("rewrite", &one, unmatched.then_some(&input[..]), failed, require_match);
    }
    if text.is_some() {
        eprintln!("trex: --in-place, --dry-run and --interactive need a FILE (not --text)");
        return ExitCode::FAILURE;
    }
    if (in_place || interactive) && inputs.has_stdin() {
        eprintln!("trex: --in-place and --interactive cannot write the standard input");
        return ExitCode::FAILURE;
    }

    // The matches of each file are found on the device where `--gpu` forces
    // it, and otherwise on the CPU engine, and what ran is said once for the
    // whole run.
    let engine = trex::Engine { backend: command_backend(backend), ..trex::Engine::PLAIN };
    let told = std::sync::atomic::AtomicBool::new(false);
    let edits_of = |_: &Source, piece: Piece<'_>| {
        let (edits, ran) = trex::rewrite::edits_by(&pattern, &template, piece.text, &shapes, &engine, max_count);
        tell_ran(&told, ran);
        Ok(edits)
    };
    let how = Editing {
        failed: !walk_errors.is_empty(),
        a_directory,
        binary,
        read: raw.read(),
        command: "rewrite",
        verb: "rewrites",
        dry_run,
        require_match,
        context,
        restrict: Restrict::of(&windowing, &unit),
    };
    if interactive {
        // An explainer is built for the input the span belongs to, once per
        // change rather than once per file: a review asks about few changes
        // out of a file's many, so building one per file would analyze inputs
        // the reviewer never reaches.
        let explain_one = |input: &[u8], start: usize, end: usize| {
            let explainer = trex::explain::Explainer::new(&pattern, input, &shapes);
            let m = trex::Match::plain(start, end);
            print_explanation(&explainer.explain(&m, "the rewrite's own scan"));
        };
        let explaining: Option<&ExplainSpan<'_>> =
            explain.then_some(&explain_one as &ExplainSpan<'_>);
        return review_sources(inputs, how, explaining, show_skipped, edits_of);
    }
    // A rewrite carries nothing from one input to the next, so the order the
    // cores finish in is not visible in what it writes.
    edit_sources(inputs, how, edits_of)
}

/// Take the record flag `flag` at `args[*i]` into `record`, its value the
/// next argument, moving `i` past it.
pub(crate) fn take_record(
    flag: &str,
    args: &[String],
    i: &mut usize,
    record: &mut Option<RecordSpec>,
) -> Result<(), String> {
    *i += 1;
    let Some(v) = args.get(*i) else {
        let wants = if flag == "--record" {
            "line, paragraph, file, period, seam, bind, bind:Q, auto, texture, shape, block, unit, unit:ROLE or entry"
        } else {
            "a pattern"
        };
        return Err(format!("{flag} needs {wants}"));
    };
    if record.is_some() {
        return Err(format!("{flag} names a second record definition; a window counts one unit"));
    }
    *record = Some(match flag {
        "--record" => RecordSpec::Named(v.clone()),
        "--record-start" => RecordSpec::Start(v.clone()),
        _ => RecordSpec::Span(v.clone()),
    });
    Ok(())
}

/// The unit a rewrite's or a redaction's window counts: the record the
/// record flags name, a line where they name none. Refused where the record
/// flags are given with no window to count, or `--follow` names a window
/// that ends before the file does.
fn window_unit(
    command: &str,
    windowing: &Windowing,
    record: Option<&RecordSpec>,
    shapes: &trex::ShapeSet,
) -> Result<trex::records::RecordUnit, String> {
    if record.is_some() && windowing.select.is_none() {
        return Err(format!(
            "trex {command}: --record, --record-start and --record-span name the unit --head, --tail and --lines count, and none was given"
        ));
    }
    if let Some(why) = windowing.follow_refusal() {
        return Err(format!("trex {command}: {why}"));
    }
    record_unit_of(record, shapes).map_err(|e| format!("trex: {e}"))
}

/// The file `--follow` follows for a command writing one input to the
/// standard output, where it was given: `None` without the flag, and a
/// refusal for inline text or the standard input, which have no name to
/// follow.
fn followed_file<'s>(
    command: &str,
    windowing: &Windowing,
    text: &Option<Vec<u8>>,
    one: &'s Sole,
) -> Result<Option<&'s std::path::Path>, String> {
    if !windowing.follow {
        return Ok(None);
    }
    match (text, one) {
        (None, Sole::One(Source::File(path))) => Ok(Some(path.as_path())),
        (Some(_), _) => Err(format!("trex {command}: --follow follows a file by name and takes no --text")),
        (None, Sole::One(Source::Member { path, .. })) if path.is_empty() => {
            Err(format!("trex {command}: --follow reads a file as it grows, and a compressed file is read whole; run it without --follow"))
        }
        (None, Sole::One(Source::Member { .. })) => Err(format!(
            "trex {command}: --follow follows a file by name, and a member of an archive is not one; name the file"
        )),
        (None, Sole::One(Source::Stdin)) => Err(format!(
            "trex {command}: --follow follows a file by name, and the standard input is read as it arrives already; name the file"
        )),
        (None, Sole::Not(many)) => {
            Err(format!("trex {command}: --follow writes one file to the standard output, and {many} inputs were given"))
        }
    }
}

/// What a walk hands over when a command writes one input to the standard
/// output.
enum Sole {
    /// The one input.
    One(Source),
    /// Not exactly one input: how many there were, which may be none.
    Not(usize),
}

/// The one input that `inputs` hands over, or how many it hands over when
/// that is not one, and whether a container gave an error on the way. The
/// walk is counted to its end, and each such error is printed.
fn sole_input(inputs: &mut Walk) -> (Sole, bool) {
    let mut met = false;
    let Some(first) = next_input(inputs, &mut met) else {
        return (Sole::Not(0), met);
    };
    let mut count = 1;
    while next_input(inputs, &mut met).is_some() {
        count += 1;
    }
    (if count == 1 { Sole::One(first) } else { Sole::Not(count) }, met)
}

/// The paths a command reads: the ones named, or `-` for the standard input
/// when none is named.
fn named_or_stdin(paths: &[String]) -> Vec<String> {
    if paths.is_empty() { vec!["-".to_string()] } else { paths.to_vec() }
}

/// Prints the explanation of one span of one input: the whole input, the
/// span's start, and its end.
pub(crate) type ExplainSpan<'a> = dyn Fn(&[u8], usize, usize) + 'a;

/// Review the edits `edits_of` makes to every source, one at a time: each
/// is shown as its unified diff and, at the prompt, accepted, skipped or
/// given another replacement; `a` accepts it and every one after; `q`, or
/// the end of the answers, ends the session. The accepted edits are written
/// once the session has seen the last one, so a session that ends early
/// leaves every file as it was. The answers are read from the standard
/// input, the diffs and the prompts go to the standard output, and what was
/// written is reported on the standard error as `--in-place` reports it.
/// The walk's failure, `--binary`, the diff's context and the window each
/// edit is confined to are read from `how`, and `a_directory` with the
/// sources' count says whether one named file holding a NUL byte is refused
/// aloud; `dry_run` does not apply to a review.
pub(crate) fn review_sources(
    mut inputs: Walk,
    how: Editing<'_>,
    // Prints the explanation of one span of one input, under its diff. A
    // closure rather than an explainer, because an explainer is built per
    // input and a review holds several: the caller knows the pattern and can
    // build one where it is wanted, and this function knows only the edits.
    explain_span: Option<&ExplainSpan<'_>>,
    show_skipped: bool,
    mut edits_of: impl FnMut(&Source, Piece<'_>) -> Result<Vec<trex::files::Edit>, String>,
) -> ExitCode {
    use std::io::{BufRead, Write};

    let Editing { failed, a_directory, binary, read, command, verb, context, restrict, .. } = how;
    let mut failed = failed;
    // One named file holding a NUL byte is refused aloud, as a scan or an
    // edit to the standard output refuses it; a tree or a list of files
    // passes over one without a word.
    let lone = !a_directory && !inputs.several();
    let mut refused = false;
    // Every file's bytes and the edits of its text, read before the first
    // question so the session knows how many changes it asks about. A file with no
    // edit is dropped as soon as it is read.
    let mut queue: Vec<(Source, Vec<u8>, Vec<trex::files::Edit>)> = Vec::new();
    while let Some(source) = next_input(&mut inputs, &mut failed) {
        let src = &source;
        let raw = match read_source(src) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("trex: cannot read {}: {e}", src.name());
                failed = true;
                continue;
            }
        };
        if !binary && is_binary(&raw) {
            if lone {
                eprintln!("trex: {} holds a NUL byte and is binary; --binary {verb} it", src.name());
                failed = true;
                refused = true;
            }
            continue;
        }
        let edits = match edits_within(&read.text(&raw), restrict, |piece| edits_of(src, piece)) {
            Ok(edits) => edits,
            Err(e) => {
                eprintln!("trex: {}: {e}", src.name());
                failed = true;
                continue;
            }
        };
        if !edits.is_empty() {
            queue.push((source, raw, edits));
        }
    }
    let total: usize = queue.iter().map(|(_, _, edits)| edits.len()).sum();
    if total == 0 {
        // A refused file was never searched, so there is no match to deny.
        if !refused {
            println!("no match");
        }
        return if failed || how.require_match { ExitCode::FAILURE } else { ExitCode::SUCCESS };
    }
    /// Why the answers stopped before the review did.
    enum Stopped {
        /// The standard input ended.
        Ended,
        /// Writing a question or reading an answer failed.
        Failed(String),
    }
    let stdin = std::io::stdin();
    let mut answers = stdin.lock();
    let names: Vec<String> = queue.iter().map(|(src, _, _)| src.name()).collect();
    let texts: Vec<std::borrow::Cow<'_, [u8]>> = queue.iter().map(|(_, raw, _)| read.text(raw)).collect();
    let queued: Vec<trex::review::Queued<'_>> = queue
        .iter()
        .enumerate()
        .map(|(k, (_, _, edits))| trex::review::Queued { name: &names[k], text: &texts[k], edits })
        .collect();
    let reviewed = trex::review::review(&queued, |c| -> Result<trex::review::Answer, Stopped> {
        use trex::review::Answer;
        print!("{}", c.shown(context));
        if let Some(explain) = explain_span {
            explain(c.text, c.edit.start, c.edit.end);
        }
        let later = c.later;
        println!(
            "  template: {} ({later} later change{} share{} it)",
            trex::templates::silhouette_name(c.template),
            if later == 1 { "" } else { "s" },
            if later == 1 { "s" } else { "" }
        );
        loop {
            print!(
                "[{}/{}] accept, skip or edit this change, all of this template, none of it, accept all, or quit [y/n/e/t/T/a/q]? ",
                c.index, c.total
            );
            if let Err(e) = std::io::stdout().flush() {
                return Err(Stopped::Failed(format!("cannot write the standard output: {e}")));
            }
            let mut line = String::new();
            match answers.read_line(&mut line) {
                Ok(0) => return Err(Stopped::Ended),
                Ok(_) => {}
                Err(e) => return Err(Stopped::Failed(format!("cannot read an answer: {e}"))),
            }
            match line.trim().to_ascii_lowercase().as_str() {
                "y" | "yes" => return Ok(Answer::Accept),
                "n" | "no" => return Ok(Answer::Skip),
                "e" | "edit" => match edited_replacement(command, &c.edit.replacement, &mut answers) {
                    Ok(replacement) => return Ok(Answer::Replace(replacement)),
                    Err(e) => eprintln!("trex {command}: {e}"),
                },
                // `t` and `T` are case sensitive, so the answer is read from
                // the untouched line rather than the folded one: a reviewer
                // typing `T` means the opposite of `t`, and folding the case
                // would silently accept what they meant to skip.
                _ if line.trim() == "t" => return Ok(Answer::AcceptTemplate),
                _ if line.trim() == "T" => return Ok(Answer::SkipTemplate),
                "a" | "all" => return Ok(Answer::AcceptAll),
                "q" | "quit" => return Ok(Answer::Quit),
                other => println!(
                    "{other:?} is not an answer: y accepts, n skips, e edits, t takes every change of this template, T skips them, a accepts all, q quits"
                ),
            }
        }
    });
    let reviewed = match reviewed {
        Ok(Some(reviewed)) => reviewed,
        Ok(None) => {
            eprintln!("trex {command}: quit; every file is left as it was");
            return ExitCode::SUCCESS;
        }
        Err(Stopped::Ended) => {
            println!();
            eprintln!("trex {command}: the answers ended; every file is left as it was");
            return ExitCode::SUCCESS;
        }
        Err(Stopped::Failed(e)) => {
            eprintln!("trex {command}: {e}");
            return ExitCode::FAILURE;
        }
    };
    // What a template answer passed over. The count is always reported,
    // because a reviewer who answered for a template should know how much it
    // carried; the positions are listed only when asked for, since a list at
    // the end of a long review is where a reviewer is least likely to read one.
    if !reviewed.skipped.is_empty() {
        let n = reviewed.skipped.len();
        let plural = if n == 1 { "" } else { "s" };
        eprintln!("trex {command}: {n} change{plural} skipped by a template answer");
        if show_skipped {
            for s in &reviewed.skipped {
                eprintln!("  {} [{}..{}]", names[s.input], s.start, s.end);
            }
        }
    }
    for ((src, raw, _), kept) in queue.iter().zip(&reviewed.kept) {
        if kept.is_empty() {
            continue;
        }
        let path = match src.written_to() {
            Ok(path) => path,
            Err(why) => {
                eprintln!("trex: {why}");
                failed = true;
                continue;
            }
        };
        match std::fs::write(path, trex::files::written(raw, kept, read)) {
            Ok(()) => {
                let plural = if kept.len() == 1 { "" } else { "s" };
                eprintln!("{}: {} replacement{plural}", src.name(), kept.len());
            }
            Err(e) => {
                eprintln!("trex: cannot write {}: {e}", src.name());
                failed = true;
            }
        }
    }
    if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

/// The replacement the user gives an edit under review: through the editor
/// `VISUAL` or `EDITOR` names, opened on a file holding the proposed
/// replacement and read back with its final newline dropped, or as one line
/// typed at the prompt where neither is set. `command` is the one reviewing,
/// which a notice names.
fn edited_replacement(
    command: &str,
    proposed: &[u8],
    answers: &mut impl std::io::BufRead,
) -> Result<Vec<u8>, String> {
    use std::io::Write;

    let editor = ["VISUAL", "EDITOR"].iter().find_map(|name| std::env::var_os(name).filter(|v| !v.is_empty()));
    let Some(editor) = editor else {
        print!("replacement: ");
        std::io::stdout().flush().map_err(|e| format!("cannot write the standard output: {e}"))?;
        let mut line = String::new();
        match answers.read_line(&mut line) {
            Ok(0) => return Err("the answers ended before a replacement was given".to_string()),
            Ok(_) => {}
            Err(e) => return Err(format!("cannot read the replacement: {e}")),
        }
        let line = line.strip_suffix('\n').unwrap_or(&line);
        let line = line.strip_suffix('\r').unwrap_or(line);
        return Ok(line.as_bytes().to_vec());
    };
    let editor = editor.to_string_lossy().into_owned();
    let mut words = editor.split_whitespace();
    let Some(program) = words.next() else {
        return Err("the editor variable holds only whitespace".to_string());
    };
    // Under one parent with the rest of the crate's scratch, so what trex
    // leaves in a shared temp directory is one place to look rather than a name
    // per caller. `write` does not make a parent, so the parent is made first.
    let root = std::env::temp_dir().join("trex");
    std::fs::create_dir_all(&root)
        .map_err(|e| format!("cannot make {}: {e}", root.display()))?;
    let path = root.join(format!("edit-{}.txt", std::process::id()));
    std::fs::write(&path, proposed).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    let status = std::process::Command::new(program)
        .args(words)
        .arg(&path)
        .status()
        .map_err(|e| format!("cannot run the editor {program}: {e}"))?;
    if !status.success() {
        return Err(format!("the editor {program} exited with {status}; the change is asked about again"));
    }
    let edited = std::fs::read(&path).map_err(|e| format!("cannot read {} back: {e}", path.display()))?;
    if let Err(e) = std::fs::remove_file(&path) {
        eprintln!("trex {command}: cannot remove {}: {e}", path.display());
    }
    let edited = edited.strip_suffix(b"\r\n").or_else(|| edited.strip_suffix(b"\n")).unwrap_or(&edited);
    Ok(edited.to_vec())
}

/// The one input a command writing to the standard output reads: the inline
/// text, or the single source, decoded, cut to the window `select` names in
/// `unit` where it names one, read as `asked` says. A directory or several
/// inputs have no one output to go to, so they are refused naming the flags
/// that take them; `verb` is what `--binary` would let the command do to a
/// file that holds a NUL byte.
fn one_input(
    command: &str,
    verb: &str,
    text: &Option<Vec<u8>>,
    one: &Sole,
    asked: trex::window::Asked,
    select: Option<trex::window::Select>,
    unit: &trex::records::RecordUnit,
) -> Result<Part, String> {
    match (text, one) {
        (Some(t), _) => Part::of_text(t.clone(), select, unit).map_err(|e| format!("trex {command}: --text: {e}")),
        (None, Sole::One(one)) => {
            let part = match read_part(one, select, unit, asked) {
                Ok(part) => part,
                Err(e) => return Err(format!("trex: cannot read {}: {e}", one.name())),
            };
            if !asked.binary && part.binary {
                return Err(format!(
                    "trex: {} holds a NUL byte and is binary; --binary {verb} it",
                    one.name()
                ));
            }
            Ok(part)
        }
        (None, Sole::Not(0)) => Err(format!("trex {command}: no input to {command}")),
        (None, Sole::Not(many)) => Err(format!(
            "trex {command}: {many} inputs need --in-place or --dry-run; the standard output holds one"
        )),
    }
}

/// How an edit of many sources runs: what the walk already reported, whether
/// the report names each file changed, which inputs it reads, and what it
/// writes.
#[derive(Clone, Copy)]
pub(crate) struct Editing<'a> {
    /// Whether the walk that found the sources already reported an error.
    pub(crate) failed: bool,
    pub(crate) a_directory: bool,
    /// `--binary`: a file holding a NUL byte is edited all the same.
    pub(crate) binary: bool,
    /// How a file's bytes are read, which is what the edits' offsets count.
    pub(crate) read: trex::files::ReadAs,
    /// The command editing, which a review's notices name: `rewrite`,
    /// `redact` or `scan`.
    pub(crate) command: &'a str,
    /// What `--binary` lets the command do to a file holding a NUL byte, as
    /// the notice refusing one named file says it: `rewrites`, `redacts` or
    /// `fixes`.
    pub(crate) verb: &'a str,
    /// `--dry-run`: the unified diff, and nothing written.
    pub(crate) dry_run: bool,
    /// `--require-match`: the run fails where no input has a match.
    pub(crate) require_match: bool,
    /// The lines of context the diff shows around each change.
    pub(crate) context: usize,
    /// The part of each file an edit is confined to, where a window was
    /// named; the file keeps every other byte as it was.
    pub(crate) restrict: Option<Restrict<'a>>,
}

/// Applies the edits `edits_of` makes to every input the walk hands over,
/// either in place or as the unified diff a dry run prints. The files are
/// read and edited across the cores one batch at a time. A batch is what the
/// walk hands over before it opens another container, and its files are
/// reported in path order. A file that cannot be read or written is
/// reported, and the rest are still edited.
pub(crate) fn edit_sources(
    mut inputs: Walk,
    how: Editing<'_>,
    edits_of: impl Fn(&Source, Piece<'_>) -> Result<Vec<trex::files::Edit>, String> + Sync,
) -> ExitCode {
    let several = how.a_directory || inputs.several();
    let mut edited = Edited { failed: how.failed, ..Edited::default() };
    while let Some(batch) = inputs.next_batch() {
        let mut sources: Vec<Source> = Vec::with_capacity(batch.len());
        for found in batch {
            match found {
                Ok(source) => sources.push(source),
                Err(e) => {
                    eprintln!("trex: {e}");
                    edited.failed = true;
                }
            }
        }
        let mut changes: Vec<Change> = sources.iter().map(|_| Change::Pending).collect();
        across_cores(&mut changes, FILE_NS, |k, slot| {
            let src = &sources[k];
            *slot = change_of(src, how, |piece| edits_of(src, piece));
        });
        edited.report(&sources, &changes, several, how.verb);
    }
    edited.status(how)
}

/// Like [`edit_sources`], but edits one input after another on this thread.
/// It is for edits that carry state from one input to the next, which need
/// the inputs' own order rather than the order the cores finish in. For
/// example, a pseudonym numbered by when its value was first seen would get a
/// different number under a different schedule, and a redaction that names
/// the same value differently on two runs cannot be diffed against itself.
pub(crate) fn edit_sources_in_order(
    mut inputs: Walk,
    how: Editing<'_>,
    mut edits_of: impl FnMut(&Source, Piece<'_>) -> Result<Vec<trex::files::Edit>, String>,
) -> ExitCode {
    let several = how.a_directory || inputs.several();
    let mut edited = Edited { failed: how.failed, ..Edited::default() };
    while let Some(src) = next_input(&mut inputs, &mut edited.failed) {
        let change = change_of(&src, how, |piece| edits_of(&src, piece));
        edited.report(std::slice::from_ref(&src), std::slice::from_ref(&change), several, how.verb);
    }
    edited.status(how)
}

/// What an edit of the inputs of one run came to.
#[derive(Default)]
struct Edited {
    /// Whether an input could not be read or written.
    failed: bool,
    /// Whether an input has a match, and its new text could not be written.
    not_written: bool,
    /// How many inputs were searched.
    searched: usize,
    /// How many of those have a change.
    changed: usize,
    /// The name of the last input searched.
    name: String,
}

impl Edited {
    /// Reports each source's change, in path order: the diff of a dry run on
    /// the standard output, and on the standard error the count of the
    /// replacements written and each error. `several` is whether the run edits
    /// a tree or a list of files.
    fn report(&mut self, sources: &[Source], changes: &[Change], several: bool, verb: &str) {
        for (src, change) in sources.iter().zip(changes) {
            match change {
                // One named file holding a NUL byte is refused aloud, as a scan
                // or an edit to the standard output refuses it; a tree or a list
                // of files passes over one without a word.
                Change::Binary if !several => {
                    eprintln!("trex: {} holds a NUL byte and is binary; --binary {verb} it", src.name());
                    self.failed = true;
                    continue;
                }
                Change::Pending | Change::Binary => continue,
                Change::Failed(e) => {
                    eprintln!("trex: {e}");
                    self.failed = true;
                    continue;
                }
                Change::NotWritten(e) => {
                    eprintln!("trex: {e}");
                    self.failed = true;
                    self.not_written = true;
                    continue;
                }
                Change::Unchanged => {}
                Change::Diff(diff) => {
                    if diff.is_empty() {
                        crate::out::say!("trex: the new text of {} is the same, so there is no diff", src.name());
                    }
                    print!("{diff}");
                    self.changed += 1;
                }
                Change::Written(n) => {
                    let plural = if *n == 1 { "" } else { "s" };
                    eprintln!("{}: {n} replacement{plural}", src.name());
                    self.changed += 1;
                }
            }
            self.searched += 1;
            self.name = src.name();
        }
    }

    /// The exit status of the run. A run without a match says so first, except
    /// where an error is why nothing was searched.
    fn status(self, how: Editing<'_>) -> ExitCode {
        if self.changed == 0 && !self.not_written && (self.searched > 0 || !self.failed) {
            crate::out::say!("{}", nothing_changed(how.command, self.searched, &self.name));
        }
        let unmatched = how.require_match && self.changed == 0;
        if self.failed || unmatched { ExitCode::FAILURE } else { ExitCode::SUCCESS }
    }
}

/// What `command` says after a run that changed none of the `searched` inputs,
/// the last of which is `name`.
fn nothing_changed(command: &str, searched: usize, name: &str) -> String {
    let none = if command == "scan" { "no fix" } else { "no match" };
    let inputs = if searched == 1 { name.to_string() } else { format!("{searched} files") };
    format!("trex {command}: {none} in {inputs}, so nothing is changed")
}

/// The exit status of a run of `command` that wrote its one input, `one`, to
/// the standard output. `unmatched` is the text of an input in which nothing
/// matched, written as it is, and a run with one reports that first. The status
/// is 1 where an error was reported before, as `failed` says, and where nothing
/// matched under `--require-match`.
fn end_of_one(command: &str, one: &Sole, unmatched: Option<&[u8]>, failed: bool, require_match: bool) -> ExitCode {
    if let Some(text) = unmatched {
        let name = match one {
            Sole::One(source) if *source != Source::Stdin => source.name(),
            Sole::One(_) | Sole::Not(_) => "the input".to_string(),
        };
        crate::out::close_line_of(text);
        crate::out::say!("{}", nothing_changed(command, 1, &name));
    }
    if failed || (require_match && unmatched.is_some()) { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

/// What editing one source came to: unreadable, binary and so skipped,
/// unchanged, the diff a dry run prints, or written with the edits `edits`
/// makes of its text as `how` reads it, confined to its window where one was
/// named.
fn change_of(
    src: &Source,
    how: Editing<'_>,
    edits: impl FnOnce(Piece<'_>) -> Result<Vec<trex::files::Edit>, String>,
) -> Change {
    let Editing { binary, read, dry_run, context, restrict, .. } = how;
    let raw = match read_source(src) {
        Ok(b) => b,
        Err(e) => return Change::Failed(format!("cannot read {}: {e}", src.name())),
    };
    if !binary && is_binary(&raw) {
        return Change::Binary;
    }
    let input = read.text(&raw);
    let edits = match edits_within(&input, restrict, edits) {
        Ok(edits) => edits,
        Err(e) => return Change::Failed(format!("{}: {e}", src.name())),
    };
    if edits.is_empty() {
        return Change::Unchanged;
    }
    if dry_run {
        return Change::Diff(trex::files::unified_diff(&src.name(), &input, &edits, context));
    }
    let out = trex::files::written(&raw, &edits, read);
    let path = match src.written_to() {
        Ok(path) => path,
        Err(why) => return Change::NotWritten(why),
    };
    match std::fs::write(path, &out) {
        Ok(()) => Change::Written(edits.len()),
        Err(e) => Change::NotWritten(format!("cannot write {}: {e}", src.name())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use trex::route_table::ScanRoute;

    /// Each route a scan of a held file can take finds what a scan of the bytes
    /// finds: the windows and the chunks wherever they take the pattern, the bytes
    /// through the device's engine, and the lattice, the first time as it keeps
    /// the lex and the second as it reads the lex it kept. A raw search's routes
    /// take no token pattern.
    #[test]
    fn every_route_of_a_held_scan_finds_what_a_scan_of_the_bytes_finds() {
        let mut text = Vec::new();
        for line in 0..4000u32 {
            if line % 997 == 0 {
                text.extend_from_slice(format!("{line} Bulkington walked the deck\n").as_bytes());
            } else {
                text.extend_from_slice(b"the quick brown fox jumps over the lazy dog 42\n");
            }
        }
        let lattice = std::sync::Arc::new(trex::lattice::Lattice::new());
        assert!(lattice.keep_scan_tokens(trex::lattice::tokens::scan_reading(&text)).is_ok(), "the token reading is kept");
        let mut windows_answered = 0;
        let mut chunks_answered = 0;
        for source in [r"\W \N", r"\W \W \N", r"\N", "\"Bulkington\" \\W", "(?orbit:case \"BULKINGTON\") \\W", r"(\W \N \W)~1"] {
            let pattern = trex::parse(source).unwrap_or_else(|why| panic!("{source:?} does not parse: {why:?}"));
            let want = trex::scan(&pattern, &text);
            for route in ScanRoute::ALL {
                for pass in 0..2 {
                    match trex::engine::scan_by_route(route, &pattern, &trex::lattice::Input::with(&text, std::sync::Arc::clone(&lattice))) {
                        Some(spans) => {
                            assert_eq!(spans, want, "{source} by {route:?}, pass {pass}");
                            windows_answered += usize::from(route == ScanRoute::Windows);
                            chunks_answered += usize::from(route == ScanRoute::Chunks);
                        }
                        None => assert!(
                            matches!(
                                route,
                                ScanRoute::Windows | ScanRoute::Chunks | ScanRoute::EveryRun | ScanRoute::Waiting | ScanRoute::Opening | ScanRoute::Column | ScanRoute::Walk | ScanRoute::Raw
                            ),
                            "{source} by {route:?}: only the windows, the chunks and a raw search's routes decline"
                        ),
                    }
                }
            }
        }
        assert!(windows_answered > 0, "the windows answered a pattern");
        assert!(chunks_answered > 0, "the chunks answered a pattern");
        assert!(lattice.keeps().parts, "the lattice route kept the lex");
    }

    /// Edits written between the input's own bytes give the input with the
    /// edits made, whether an edit shortens, lengthens, inserts or empties,
    /// and an input with no edits is written as it is.
    #[test]
    fn edits_written_between_the_inputs_bytes_give_the_edited_input() {
        let input = b"alpha beta gamma delta";
        let edit = |start: usize, end: usize, replacement: &str| trex::files::Edit {
            start,
            end,
            replacement: replacement.as_bytes().to_vec(),
        };
        let edits = [edit(0, 5, "A"), edit(6, 10, "BETA!"), edit(11, 11, "<"), edit(16, 17, ""), edit(22, 22, ".")];
        let mut out = Vec::new();
        assert!(write_edited(&mut out, input, &edits).is_ok(), "a Vec takes every write");
        assert_eq!(String::from_utf8_lossy(&out), "A BETA! <gammadelta.");
        let mut unedited = Vec::new();
        assert!(write_edited(&mut unedited, input, &[]).is_ok(), "a Vec takes every write");
        assert_eq!(unedited, input);
    }

    /// The lines a count finds one at a time are the lines the line unit
    /// lists, empty ones and a last one with no newline included, and a count
    /// over them counts the lines with a match, inverts and stops at a cap as
    /// grep's does.
    #[test]
    fn a_count_walks_the_lines_the_line_unit_lists() {
        let unit = trex::records::RecordUnit::Line;
        for text in ["", "\n", "\n\n", "a", "a\n", "a\n\nb", "a\nb\n\n", "one needle\ntwo\n\nneedle three needle\nfour"] {
            let input = text.as_bytes();
            let listed = unit.records(input).expect("the line unit lists lines");
            assert_eq!(lines_of(input).collect::<Vec<_>>(), listed, "{text:?}");
        }
        let input = b"one needle\ntwo\n\nneedle three needle\nfour";
        let pattern = trex::parse("\"needle\"").expect("the pattern parses");
        let matches: Vec<trex::Match> = trex::captures_iter(&pattern, input).collect();
        assert_eq!(matches.len(), 3);
        let count = |invert: bool, cap: Option<usize>| records_touched(&unit, input, &matches, invert, cap, None).expect("lines are read");
        assert_eq!(count(false, None), 2, "two of the five lines hold a match");
        assert_eq!(count(true, None), 3, "three hold no match, the empty line among them");
        assert_eq!(count(false, Some(1)), 1, "the count stops at its cap");
    }
}
