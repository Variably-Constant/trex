//! A compiled pattern and the matching every cmdlet shares.
//!
//! A pattern is compiled against the atoms in force when it is compiled: the
//! library a cmdlet was given, or the session's. A `Trex.Pattern` keeps the
//! atoms it was compiled against, so it matches the same way wherever it is
//! passed later, whatever the session has declared since.
//!
//! A declared shape or kind decides where tokens begin and end, so a pattern
//! compiled with one scans on the path that lexes with them; every other
//! pattern takes the routed scan, which may use the device.
//!
//! -Bytes compiles a pattern as a raw search, a byte-pattern matched anywhere
//! in the input, which keeps how it reads a file. A string has no offset
//! inside a character, so a raw search's span there raises over a string and
//! takes -Path or -InputBytes, whose offsets count bytes.

use std::sync::Arc;

use pwrs::prelude::*;
use trex::files::ReadAs;

pub(crate) use trex::Engine;

use crate::atoms::{TrexLibrary, atoms_for};
use crate::common::{OffsetUnit, Offsets, arg_err, exact_bytes, over_text, parse_err, value_of, whole_characters};
use crate::window::Read;

/// A pattern, the atoms it reads, its source, and how a raw search reads a
/// file, `None` for a token pattern.
#[derive(Clone)]
pub(crate) struct Compiled {
    pub(crate) source: String,
    pub(crate) inner: trex::ast::Pattern,
    pub(crate) shapes: trex::ShapeSet,
    pub(crate) raw_read: Option<ReadAs>,
    /// The grammar the source was read in.
    pub(crate) reading: trex::pattern_reading::Grammar,
    /// Why it was read in that grammar, with the switch for the other.
    pub(crate) reason: String,
}

/// The switch that names the other grammar than `grammar`.
fn other_switch(grammar: trex::pattern_reading::Grammar) -> &'static str {
    match grammar {
        trex::pattern_reading::Grammar::Tokens => "for a regular expression, give -Bytes or write it /PATTERN/",
        trex::pattern_reading::Grammar::Bytes => "for a TREX pattern, give -Tokens",
    }
}

impl Compiled {
    /// `source` read by trex's inference against `shapes`, as `trex PATTERN`
    /// reads one: a token pattern compiled as [`Self::new`] compiles it, or a
    /// raw search that reads a file as its own bytes. `library` says a
    /// -Library was given, a switch only a token pattern takes, which counts
    /// as a sign for that grammar, and a byte reading refuses it by name.
    pub(crate) fn inferred(source: &str, shapes: trex::ShapeSet, library: bool) -> PsResult<Self> {
        use trex::pattern_reading::{Grammar, ReadError, SwitchSigns, read_against, source_of};
        let signs = SwitchSigns { tokens: usize::from(library), bytes: 0 };
        let reading = match read_against(source, None, &shapes, signs, None) {
            Ok(reading) => reading,
            Err(refused) => {
                let one = refused.only_one_refused(source).filter(|_grammar| !library);
                let by_both = refused.refused_by_both(source);
                let (pos, mut msg) = match refused {
                    // Neither kind of pattern takes the source, each for its own reason.
                    ReadError::Neither { tokens, bytes } if tokens != bytes => {
                        (tokens.pos, format!("{}; read as a regular expression: {} (byte {})", tokens.msg, bytes.msg, bytes.pos))
                    }
                    ReadError::Neither { tokens: why, .. } | ReadError::Hinted(_, why) | ReadError::Signed(_, why) => (why.pos, why.msg),
                };
                if let Some(grammar) = one {
                    msg = format!("{msg}\nThis is read as {}; {}", grammar.described(), other_switch(grammar));
                } else if by_both {
                    msg = format!("{msg}\nTo find this text itself, put it in quotes: {}", trex::escape(source));
                }
                return Err(parse_err(source, &trex::ParseError { pos, msg }));
            }
        };
        let reason = format!("{}; {}", reading.reason(source, None), other_switch(reading.grammar));
        match reading.grammar {
            Grammar::Tokens => {
                let compiled = Compiled::new(&source_of(source, &reading), shapes)?;
                Ok(Compiled { source: source.to_string(), reason, ..compiled })
            }
            // -Library says the source is meant as a token pattern, so where
            // the token grammar refused it, its refusal is the error.
            Grammar::Bytes if library => match &reading.other_refused {
                Some(refused) => Err(parse_err(source, refused)),
                None => Err(arg_err(
                    "TrexBytes",
                    format!("-Library is for a TREX pattern, and this pattern is read as a regular expression: {reason}"),
                )),
            },
            Grammar::Bytes => {
                let compiled = Compiled::new(&source_of(source, &reading), trex::ShapeSet::raw())?;
                Ok(Compiled { source: source.to_string(), raw_read: Some(ReadAs::Bytes), reason, ..compiled })
            }
        }
    }

    /// `source` compiled against `shapes`. With nothing declared and no
    /// directory to read a relative `@file` from this is the plain parse;
    /// otherwise it is the parse `--lib` makes, so a pattern reads the same
    /// on the command line and here. Atoms made for a raw search compile it as
    /// one.
    pub(crate) fn new(source: &str, shapes: trex::ShapeSet) -> PsResult<Self> {
        let declares =
            !shapes.is_empty() || !shapes.lets().is_empty() || shapes.base_dir().is_some() || shapes.is_raw();
        let inner = if declares {
            trex::parser::parse_with_shapes(source, &shapes).map_err(|e| parse_err(source, &e))?
        } else {
            trex::parse(source).map_err(|e| parse_err(source, &e))?
        };
        let reading = if shapes.is_raw() { trex::pattern_reading::Grammar::Bytes } else { trex::pattern_reading::Grammar::Tokens };
        Ok(Compiled { source: source.to_string(), inner: over_text(inner)?, shapes, raw_read: None, reading, reason: String::new() })
    }

    /// [`Self::new`], its grammar named by `switch`, -Tokens or -Bytes.
    pub(crate) fn named(source: &str, shapes: trex::ShapeSet, switch: &str) -> PsResult<Self> {
        let compiled = Compiled::new(source, shapes)?;
        let reason = format!("{switch} is given; {}", other_switch(compiled.reading));
        Ok(Compiled { reason, ..compiled })
    }

    /// Whether the scan must lex with the declarations.
    fn shaped(&self) -> bool {
        !self.shapes.is_empty()
    }

    /// Whether this is a raw search.
    pub(crate) fn is_raw(&self) -> bool {
        matches!(self.inner, trex::ast::Pattern::Raw(_))
    }

    /// What a method was `given`, as this pattern reads it: a string as it
    /// is, an array as a file containing it is read, and a `Trex.Input` as the
    /// string it was made from, its text lent and not copied.
    fn read_of(&self, given: Given) -> Read {
        match given {
            Given::Text(text) => Read::whole(text),
            Given::Array(bytes) => Read::of_held(bytes, self.raw_read),
            Given::Input(kept) => Read::of_input(kept),
        }
    }

    /// Refuse a search over a string whose match, or a register it bound,
    /// starts or ends inside a character, which a string written out cannot
    /// represent; `offsets` is what the input's offsets count.
    pub(crate) fn refuse_split(&self, bytes: &[u8], offsets: OffsetUnit) -> PsResult<()> {
        if offsets == OffsetUnit::Bytes || !self.inner.can_split_a_character() {
            return Ok(());
        }
        self.found(bytes).iter().try_for_each(|m| whole_characters(bytes, m))
    }

    /// Every leftmost, non-overlapping match: by the library's plain scan, which
    /// reads the lex it kept of a buffer handed to it again, and never starts the
    /// device.
    pub(crate) fn spans(&self, bytes: &[u8]) -> Vec<trex::Span> {
        if self.shaped() {
            trex::scan_with_shapes(&self.inner, bytes, &self.shapes)
        } else {
            trex::scan(&self.inner, bytes)
        }
    }

    /// [`Self::spans`] of everything in `read`. Where `read` is the whole
    /// of a `Trex.Input`, the scan reads what the input keeps, such as its
    /// lex, and keeps what it makes; a pattern compiled with declared atoms
    /// lexes with them, which no input keeps.
    pub(crate) fn spans_of(&self, read: &Read) -> Vec<trex::Span> {
        match read.kept() {
            Some(kept) if !self.shaped() => trex::scan_in(&self.inner, &kept.whole()),
            Some(_) | None => self.spans(&read.bytes),
        }
    }

    /// `spans` with every register resolved, a register bound under a
    /// repetition keeping each binding.
    pub(crate) fn resolved(&self, bytes: &[u8], spans: &[trex::Span]) -> Vec<trex::Match> {
        if self.shaped() {
            trex::captures_with_shapes_and_lists(&self.inner, bytes, &self.shapes, spans)
        } else {
            trex::captures_with_lists(&self.inner, bytes, spans)
        }
    }

    /// Every match with its registers resolved.
    pub(crate) fn found(&self, bytes: &[u8]) -> Vec<trex::Match> {
        if bytes.len() > u32::MAX as usize {
            return self.found_wide(bytes, None);
        }
        let spans = self.spans(bytes);
        self.resolved(bytes, &spans)
    }

    /// Every match of `bytes`, an input past the 4 GiB a span can address,
    /// or the first `limit` of them, with every register resolved and every
    /// binding made under a repetition kept, as
    /// [`trex::streaming::captures_streamed`] reads them: a stream a piece at
    /// a time, cutting inside a line where the pattern lets it, each batch
    /// resolved over the bytes it keeps and moved to the input's offsets. No
    /// piece is pushed once `limit` matches are in.
    ///
    /// # Panics
    ///
    /// Where no match of the pattern can settle before its input ends, since
    /// the stream then keeps the whole input, past what a span can address.
    pub(crate) fn found_wide(&self, bytes: &[u8], limit: Option<usize>) -> Vec<trex::Match> {
        trex::streaming::captures_streamed(&self.inner, bytes, &self.shapes, true, limit)
    }

    /// Every match with its registers resolved, the scan run as `engine`
    /// says, beside a note of how it ran where there is one to say: that
    /// the device ran or could not, the two grains' timing, or that declared
    /// atoms took the scan to the path that lexes with them, which none of
    /// the engine's choices carries. Every choice finds the same matches.
    pub(crate) fn found_by(&self, bytes: &[u8], engine: Engine) -> (Vec<trex::Match>, Option<String>) {
        if bytes.len() > u32::MAX as usize {
            return (self.found_wide(bytes, None), None);
        }
        let (spans, note) = self.spans_by(bytes, engine);
        (self.resolved(bytes, &spans), note)
    }

    /// [`Self::found_by`], and the input's log entries where it matched or
    /// `always` says: read over the default lex the scan read the input
    /// through, as [`trex::scan_engine_entries`] reads them, or over a lex
    /// of their own where the declarations decide the scan's lex.
    pub(crate) fn found_by_entries(
        &self,
        bytes: &[u8],
        engine: Engine,
        always: bool,
    ) -> (Vec<trex::Match>, Option<String>, Result<Option<trex::measured::LogEntries>, String>) {
        if bytes.len() > u32::MAX as usize {
            let found = self.found_wide(bytes, None);
            let read = if always || !found.is_empty() {
                Err(format!("the input is {} bytes, past the 4 GiB its log entries are read within", bytes.len()))
            } else {
                Ok(None)
            };
            return (found, None, read);
        }
        if self.shaped() {
            let spans = self.spans(bytes);
            let read = if always || !spans.is_empty() { trex::measured::log_entries(bytes) } else { Ok(None) };
            let note = (!engine.is_plain()).then(|| SHAPED_LEX.to_string());
            return (self.resolved(bytes, &spans), note, read);
        }
        let (spans, ran, read) = trex::scan_engine_entries(&self.inner, bytes, &engine, always);
        let note = if engine.is_plain() { None } else { ran_note(ran, spans.len()) };
        (self.resolved(bytes, &spans), note, read)
    }

    /// Every leftmost, non-overlapping match, the scan run as `engine` says,
    /// beside the note [`Self::found_by`] gives of how it ran.
    pub(crate) fn spans_by(&self, bytes: &[u8], engine: Engine) -> (Vec<trex::Span>, Option<String>) {
        if engine.is_plain() {
            return (self.spans(bytes), None);
        }
        if self.shaped() {
            return (self.spans(bytes), Some(SHAPED_LEX.to_string()));
        }
        let (spans, ran) = trex::scan_engine(&self.inner, bytes, &engine);
        let note = ran_note(ran, spans.len());
        (spans, note)
    }

    /// The edits that replace the matches of `bytes`, found as `engine` says,
    /// with `template` rendered at each, the first `limit` of them where one
    /// is given, as every surface rewrites a file; beside the note of how the
    /// scan ran.
    pub(crate) fn template_edits_by(
        &self,
        bytes: &[u8],
        template: &trex::Template,
        limit: Option<usize>,
        engine: Engine,
    ) -> (Vec<trex::files::Edit>, Option<String>) {
        let (edits, ran) = trex::rewrite::edits_by(&self.inner, template, bytes, &self.shapes, &engine, limit);
        let note = if self.shaped() && !engine.is_plain() {
            Some(SHAPED_LEX.to_string())
        } else {
            ran.and_then(|ran| ran_note(ran, edits.len()))
        };
        (edits, note)
    }

    /// Whether anything matches.
    pub(crate) fn is_match(&self, bytes: &[u8]) -> bool {
        if bytes.len() > u32::MAX as usize && self.shaped() {
            !self.found_wide(bytes, Some(1)).is_empty()
        } else if self.shaped() {
            !self.spans(bytes).is_empty()
        } else {
            trex::is_match(&self.inner, bytes)
        }
    }

    /// The first match, found without scanning past it where the pattern
    /// allows.
    pub(crate) fn first(&self, bytes: &[u8]) -> Option<trex::Span> {
        if self.shaped() { self.spans(bytes).into_iter().next() } else { trex::find(&self.inner, bytes) }
    }

    /// The text between the matches of `read`, at most `limit` pieces, the
    /// last containing the rest of the text after the cut.
    pub(crate) fn split(&self, read: &Read, limit: Option<usize>) -> PsResult<Vec<String>> {
        self.refuse_split(&read.bytes, read.offsets)?;
        let bytes = read.bytes.as_slice();
        let mut out = Vec::new();
        if limit == Some(0) {
            return Ok(out);
        }
        let mut at = 0usize;
        // Past the 4 GiB a span can address the matches come from the
        // stream, no further than the last piece needs.
        let separators: Vec<(usize, usize)> = if bytes.len() > u32::MAX as usize {
            self.found_wide(bytes, limit.map(|n| n - 1)).iter().map(|m| (m.start, m.end)).collect()
        } else {
            self.spans(bytes).iter().map(|s| (s.start(), s.end())).collect()
        };
        for (start, end) in separators {
            if limit.is_some_and(|n| out.len() + 1 >= n) {
                break;
            }
            out.push(String::from_utf8_lossy(&bytes[at..start]).into_owned());
            at = end;
        }
        out.push(String::from_utf8_lossy(&bytes[at..]).into_owned());
        Ok(out)
    }

    /// `read` with each match, or the first `limit`, replaced by `template`
    /// rendered at it, as a string, a stray byte a raw search kept read as
    /// U+FFFD.
    pub(crate) fn replace(&self, read: &Read, template: &str, limit: Option<usize>) -> PsResult<String> {
        let t = trex::Template::parse_of_kinds(template, &self.inner.capture_kinds())
            .map_err(|e| arg_err("TrexTemplateError", format!("template error at byte {}: {}", e.pos, e.msg)))?;
        self.refuse_split(&read.bytes, read.offsets)?;
        let bytes = read.bytes.as_slice();
        let out = if self.shaped() {
            let mut edits = trex::rewrite::edits_with_shapes(&self.inner, &t, bytes, &self.shapes);
            if let Some(n) = limit {
                edits.truncate(n);
            }
            splice(bytes, &edits)
        } else {
            match limit {
                Some(n) => trex::rewrite_n(&self.inner, &t, bytes, n),
                None => trex::rewrite(&self.inner, &t, bytes),
            }
        };
        if self.is_raw() || read.offsets == OffsetUnit::Bytes {
            return Ok(String::from_utf8_lossy(&out).into_owned());
        }
        String::from_utf8(out).map_err(|e| arg_err("TrexTemplateError", format!("the rewritten text is not UTF-8: {e}")))
    }

    /// The matches of everything in `read`, as objects, each beside the
    /// bytes it spans, which a caller that read a file turns into a line and
    /// a column; `path`, `line` and `column` are left for that caller to
    /// fill. The scan reads what a `Trex.Input` keeps where `read` is the
    /// whole of one.
    pub(crate) fn matches_of(&self, read: &Read, limit: Option<usize>) -> PsResult<Placed> {
        if read.bytes.len() > u32::MAX as usize {
            return self.placed(&read.bytes, read.offsets, &self.found_wide(&read.bytes, limit));
        }
        let mut spans = self.spans_of(read);
        if let Some(n) = limit {
            spans.truncate(n);
        }
        self.matches_at(&read.bytes, read.offsets, &spans)
    }

    /// The matches of `bytes`, whose offsets count `offsets`, as
    /// [`Self::matches_of`] gives them, with the scan run as `engine` says,
    /// beside the note of how it ran.
    pub(crate) fn matches_by(
        &self,
        bytes: &[u8],
        offsets: OffsetUnit,
        limit: Option<usize>,
        engine: Engine,
    ) -> PsResult<(Placed, Option<String>)> {
        if bytes.len() > u32::MAX as usize {
            return Ok((self.placed(bytes, offsets, &self.found_wide(bytes, limit))?, None));
        }
        let (mut spans, note) = self.spans_by(bytes, engine);
        if let Some(n) = limit {
            spans.truncate(n);
        }
        Ok((self.matches_at(bytes, offsets, &spans)?, note))
    }

    /// The matches of `bytes`, whose offsets count `offsets`, at `spans`,
    /// found by this pattern, as [`Self::matches_of`] gives them.
    pub(crate) fn matches_at(&self, bytes: &[u8], offsets: OffsetUnit, spans: &[trex::Span]) -> PsResult<Placed> {
        self.placed(bytes, offsets, &self.resolved(bytes, spans))
    }

    /// `found`, matches of `bytes` whose offsets count `offsets`, as
    /// [`Self::matches_of`] gives them.
    pub(crate) fn placed(&self, bytes: &[u8], offsets: OffsetUnit, found: &[trex::Match]) -> PsResult<Placed> {
        let kinds = self.inner.capture_kinds();
        let mut units = Offsets::new(bytes, offsets);
        // A match carries its bytes where a raw search made it and where the
        // input answers as bytes, as a mapped file does.
        let raw = self.is_raw() || offsets == OffsetUnit::Bytes;
        let splits = self.inner.can_split_a_character();
        let mut out = Vec::with_capacity(found.len());
        for m in found {
            if splits && offsets != OffsetUnit::Bytes {
                whole_characters(bytes, m)?;
            }
            out.push((m.start..m.end, TrexMatch::of(bytes, &mut units, m, &kinds, &self.shapes, raw)?));
        }
        Ok(out)
    }
}

/// Matches as objects, each beside the bytes it spans.
pub(crate) type Placed = Vec<(std::ops::Range<usize>, TrexMatch)>;

/// What a method was handed to read: a string, a byte array, or what a
/// `Trex.Input` keeps, kept for the call.
pub(crate) enum Given {
    Text(String),
    Array(Vec<u8>),
    Input(Arc<crate::input::Kept>),
}

impl Given {
    /// `obj` as a method reads it: a `Trex.Input` as what it keeps, a byte
    /// array as it is, an array of bytes as the `object[]` a pipeline gathers
    /// them into, and anything else as the string it converts to, `$null` as
    /// an empty one. Any other array is refused, since the string it converts
    /// to is the text of its items.
    pub(crate) fn of(obj: &PsObject) -> PsResult<Given> {
        if obj.is_null() {
            return Ok(Given::Text(String::new()));
        }
        if let Some(kept) = crate::input::kept_of(obj)? {
            return Ok(Given::Input(kept));
        }
        let type_name = obj.type_name()?;
        if type_name == "System.Byte[]" {
            return Ok(Given::Array(<Vec<u8> as FromPs>::from_ps(obj)?));
        }
        if type_name.ends_with("[]") {
            let items = <Vec<PsObject> as FromPs>::from_ps(obj)?;
            let mut bytes = Vec::with_capacity(items.len());
            for item in &items {
                if item.is_null() || item.type_name()? != "System.Byte" {
                    return Err(arg_err("TrexInput", format!("this reads a string or a byte[], and was given a {type_name}")));
                }
                bytes.push(u8::from_ps(item)?);
            }
            return Ok(Given::Array(bytes));
        }
        Ok(Given::Text(String::from_ps(obj)?))
    }

    /// `obj` as a pattern's method reads it: as [`Given::of`] reads it, and a
    /// string handed again through the input the module made for it, as
    /// [`crate::remembered`] says.
    pub(crate) fn remembered(obj: &PsObject) -> PsResult<Given> {
        if !obj.is_null() && obj.type_name()? == "System.String" {
            return Ok(match crate::remembered::read(&PsString::from_ps(obj)?)? {
                crate::remembered::Remembered::Kept(kept) => Given::Input(kept),
                crate::remembered::Remembered::Plain(text) => Given::Text(text),
            });
        }
        Given::of(obj)
    }
}

/// What a scan of a pattern compiled with declared atoms says when an engine
/// choice was made: the choices do not carry the declarations.
const SHAPED_LEX: &str =
    "declared atoms decide this lex, which -Backend, -DualGrain and -ChunkSize do not carry; the scan lexed with them";

/// What a scan through an engine says about how it ran, `matches` the matches it
/// found; nothing for a chunked scan or a routed one on the CPU.
fn ran_note(ran: trex::Ran, matches: usize) -> Option<String> {
    let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
    match ran {
        trex::Ran::Device => Some(format!("the device scanned, {matches} matches")),
        trex::Ran::DeviceDeclined => Some(
            "the device does not take this scan, since the pattern is outside what it runs, no device is present, or the build carries none; the CPU scanned".to_string(),
        ),
        trex::Ran::DualGrain(t) => Some(format!(
            "dual grain: {} chunks; byte grain busy {:.2} ms, token grain busy {:.2} ms, wall {:.2} ms; overlap at least {:.2} ms",
            t.chunks,
            ms(t.producer_busy),
            ms(t.consumer_busy),
            ms(t.wall),
            ms(t.overlap())
        )),
        trex::Ran::Routed(trex::BackendUsed::Split) => {
            Some(format!("split across the cores and the device, {matches} matches"))
        }
        trex::Ran::Chunked | trex::Ran::Routed(_) => None,
    }
}

/// `input` with each edit's bytes in its place and the gaps copied verbatim.
pub(crate) fn splice(input: &[u8], edits: &[trex::files::Edit]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut at = 0;
    for e in edits {
        out.extend_from_slice(&input[at..e.start]);
        out.extend_from_slice(&e.replacement);
        at = e.end;
    }
    out.extend_from_slice(&input[at..]);
    out
}

/// One saved name of a match, with its text and value.
#[psclass(name = "Trex.Capture", show = "{Name}={Text}")]
#[derive(Clone, Default)]
pub struct TrexCapture {
    /// The saved name.
    pub name: String,
    /// The saved text; where a repetition saves the name several times, the
    /// last text. A byte that is not text reads as U+FFFD.
    pub text: String,
    /// The saved bytes, as a byte[], under -Bytes and through a Trex.Input
    /// that maps a file; `$null` otherwise.
    pub bytes: PsObject,
    /// Where the text starts in the input, in UTF-16 code units, or in bytes
    /// where -Bytes read a file or an array and through a Trex.Input that maps
    /// a file.
    pub start: i64,
    /// How many of those units the text spans.
    pub length: i64,
    /// The kind of the saved token, such as `ip` or `timestamp`, or the
    /// declared name of a shape or kind; empty where it can be of several
    /// kinds.
    pub kind: String,
    /// The text parsed as its kind: a number as `long` or `decimal`, a
    /// duration as `TimeSpan`, an instant as `DateTimeOffset`, an address
    /// or a version as its canonical text; `$null` where it has none.
    pub value: PsObject,
    /// Every text saved as this name, where a repetition saves it several
    /// times, first one first.
    pub items: Vec<String>,
}

/// One match.
#[psclass(name = "Trex.Match")]
#[derive(Clone, Default)]
pub struct TrexMatch {
    /// The file the match is in, or empty for text.
    pub path: String,
    /// The line the match starts on, counting from 1.
    pub line_number: i64,
    /// The character the match starts at within its line, counting from 1.
    pub column: i64,
    /// Where the match starts in the input, in UTF-16 code units, so
    /// `$input.Substring($m.Start, $m.Length)` is the match; in bytes where
    /// -Bytes read a file or an array and through a Trex.Input that maps a
    /// file.
    pub start: i64,
    /// How many of those units the match spans.
    pub length: i64,
    /// The matched text. A byte that is not text reads as U+FFFD.
    pub text: String,
    /// The matched bytes, as a byte[], under -Bytes and through a Trex.Input
    /// that maps a file; `$null` otherwise.
    pub bytes: PsObject,
    /// Where the match's longest reading ends, exclusive, in the units Start
    /// counts, under -LongestEnd; `$null` otherwise.
    pub longest_end: PsObject,
    /// A hashtable from each saved name to its text, so `$m.Captures.name`
    /// reads one, and to `$null` where the match saved nothing as that name.
    /// The names are sorted, as Groups lists them. On PowerShell 7 it is
    /// PowerShell's own ordered hashtable, and on Windows PowerShell 5.1,
    /// which has none, the PWRS runtime's Pwrs.OrderedHashtable.
    pub captures: PsObject,
    /// Each name that the match saved, sorted, capitals ahead of small
    /// letters, with its position, its kind and its value. CaptureNames of
    /// the pattern gives the order in the pattern.
    pub groups: Vec<TrexCapture>,
    /// The pattern's name within a pattern set, or empty.
    pub pattern: String,
    /// The lines before the match's line, with -Context.
    pub pre_context: Vec<String>,
    /// The lines after the match's line, with -Context.
    pub post_context: Vec<String>,
    /// What the match is made of, a Trex.Explanation, with -Explain;
    /// `$null` otherwise.
    pub explanation: PsObject,
}

impl TrexMatch {
    /// This match of a part of a longer input, as a match of that input: its
    /// start and each register's moved by `units`, the UTF-16 code units of
    /// the input ahead of the part.
    #[must_use]
    pub(crate) fn moved(mut self, units: usize) -> Self {
        let by = units as i64;
        self.start += by;
        for g in &mut self.groups {
            g.start += by;
        }
        self
    }

    /// The match `m` of `bytes`, each register with the kind `kinds` gives it,
    /// a declared one named as its declaration in `shapes` names it, and
    /// under a `raw` search the bytes of each beside its text.
    pub(crate) fn of(
        bytes: &[u8],
        units: &mut Offsets<'_>,
        m: &trex::Match,
        kinds: &[(String, Option<trex::token::TokenKind>)],
        shapes: &trex::ShapeSet,
        raw: bool,
    ) -> PsResult<Self> {
        let slice = |s: usize, e: usize| String::from_utf8_lossy(&bytes[s..e]).into_owned();
        let start = units.at(m.start);
        let end = units.at(m.end);
        let captures = captures_table()?;
        let mut groups = Vec::with_capacity(m.names().len());
        for (i, name) in m.names().iter().enumerate() {
            // A register that took no part in the match is $null in Captures
            // and has no entry in Groups, which lists what each register
            // bound.
            let Some(span) = m.capture(i) else {
                captures.set(name, PsObject::default())?;
                continue;
            };
            let (bs, be) = (span.start(), span.end());
            let items: Vec<String> = match m.list(name) {
                Some(all) => all.iter().map(|b| slice(b.start(), b.end())).collect(),
                None => Vec::new(),
            };
            let bound = slice(bs, be);
            let kind = kinds.iter().find(|(n, _)| n == name).and_then(|(_, k)| *k);
            let value = match kind {
                Some(k) => value_of(k, &bound)?,
                None => PsObject::default(),
            };
            let s = units.at(bs);
            let e = units.at(be);
            captures.set(name, bound.clone().into_ps()?)?;
            groups.push(TrexCapture {
                name: name.clone(),
                text: bound,
                bytes: exact_bytes(raw, &bytes[bs..be])?,
                start: s as i64,
                length: (e - s) as i64,
                kind: match kind {
                    Some(k) => shapes.kind_name(k),
                    None => String::new(),
                },
                value,
                items,
            });
        }
        Ok(TrexMatch {
            path: String::new(),
            line_number: 0,
            column: 0,
            start: start as i64,
            length: (end - start) as i64,
            text: slice(m.start, m.end),
            bytes: exact_bytes(raw, &bytes[m.start..m.end])?,
            longest_end: PsObject::default(),
            captures: captures.into_ps()?,
            groups,
            pattern: String::new(),
            pre_context: Vec::new(),
            post_context: Vec::new(),
            explanation: PsObject::default(),
        })
    }
}

/// An empty hashtable for the registers of one match, `Captures` on the
/// surface, which the caller sets in the order `Groups` lists them, sorted by
/// name. It keeps its names in that order on both PowerShells: PowerShell 7's
/// own OrderedHashtable, and on Windows PowerShell 5.1, which has none, the
/// PWRS runtime's Pwrs.OrderedHashtable. Either is a Hashtable to a script.
pub(crate) fn captures_table() -> PsResult<PsHashtable> {
    PsHashtable::ordered()
}

/// One token a match spans, as an explanation reads it.
#[psclass(name = "Trex.ExplainedToken", show = "{Kind} {Text}")]
#[derive(Clone, Default)]
pub struct TrexExplainedToken {
    /// The token's kind.
    pub kind: String,
    /// The token's text.
    pub text: String,
}

/// One reading of an axis the pattern reads, at a token of the match.
#[psclass(name = "Trex.Reading", show = "{Axis} {Text}: {Value}")]
#[derive(Clone, Default)]
pub struct TrexReading {
    /// The axis read.
    pub axis: String,
    /// The token's text.
    pub text: String,
    /// The value the pattern compared, as the axis gives it.
    pub value: String,
    /// The values the reading gives, each under the name a report template
    /// uses after the dot in `${@axis.piece}`; empty for an axis that gives
    /// one value.
    pub parts: PsObject,
}

/// What a match is made of: the kinds of the tokens it spans, the check
/// each guarded kind passed, every axis the pattern read at them, and the
/// route the scan took.
#[psclass(name = "Trex.Explanation")]
#[derive(Clone, Default)]
pub struct TrexExplanation {
    /// The significant tokens the match spans, with their kinds.
    pub tokens: Vec<TrexExplainedToken>,
    /// The check each guarded token passed to be its kind, such as a card
    /// number's Luhn check.
    pub guards: Vec<String>,
    /// Each axis the pattern reads, at each token of the match.
    pub readings: Vec<TrexReading>,
    /// The rung of the scan ladder that answered the scan of the match's
    /// input, as the `trex` command's `--explain` names it.
    pub route: String,
}

/// An explanation as the object a match carries.
pub(crate) fn explanation_of(e: &trex::explain::Explanation) -> PsResult<PsObject> {
    let mut readings = Vec::with_capacity(e.readings.len());
    for r in &e.readings {
        let mut parts = std::collections::HashMap::new();
        for (name, value) in &r.parts {
            parts.insert(name.to_string(), value.clone());
        }
        readings.push(TrexReading {
            axis: r.axis.to_string(),
            text: r.text.clone(),
            value: r.value.clone(),
            parts: parts.into_ps()?,
        });
    }
    TrexExplanation {
        tokens: e.tokens.iter().map(|(kind, text)| TrexExplainedToken { kind: kind.clone(), text: text.clone() }).collect(),
        guards: e.guards.clone(),
        readings,
        route: e.route.clone(),
    }
    .into_ps()
}

/// A compiled TREX pattern and the atoms it was compiled against.
#[psclass(name = "Trex.Pattern", mode = proxy)]
pub struct TrexPattern {
    /// The pattern's source text.
    pub source: String,
    /// The names under which the pattern saves text, in its order.
    pub capture_names: Vec<String>,
    /// What the source was read as: `tokens` for a TREX pattern, `bytes` for a
    /// regular expression.
    pub reading: String,
    /// Why the source was read as that: the switch that asks for it, or what in
    /// the source decides, as `trex --explain` prints it, and the switch for
    /// the other kind of pattern.
    pub reason: String,
    #[psfield(skip)]
    pub(crate) compiled: Compiled,
}

impl TrexPattern {
    pub(crate) fn of(compiled: Compiled) -> Self {
        let reading = match compiled.reading {
            trex::pattern_reading::Grammar::Tokens => "tokens",
            trex::pattern_reading::Grammar::Bytes => "bytes",
        };
        TrexPattern {
            source: compiled.source.clone(),
            capture_names: compiled.inner.capture_names(),
            reading: reading.to_string(),
            reason: compiled.reason.clone(),
            compiled,
        }
    }
}

#[psmethods]
impl TrexPattern {
    /// Reads `source` by inference with the atoms TREX ships and none
    /// declared; New-TrexPattern reads it against the session's or a
    /// library's.
    pub fn new(source: String) -> PsResult<Self> {
        Ok(TrexPattern::of(Compiled::inferred(&source, trex::ShapeSet::new(), false)?))
    }

    /// Whether the pattern matches anywhere in `input`, a string, a byte[] or
    /// a Trex.Input.
    pub fn is_match(&self, input: PsObject) -> PsResult<bool> {
        let read = self.compiled.read_of(Given::remembered(&input)?);
        Ok(self.compiled.is_match(&read.bytes))
    }

    /// The first match in `input`, a string, a byte[] or a Trex.Input, or
    /// `$null`.
    pub fn find(&self, input: PsObject) -> PsResult<Option<TrexMatch>> {
        let read = self.compiled.read_of(Given::remembered(&input)?);
        if read.bytes.len() > u32::MAX as usize {
            return Ok(self.compiled.matches_of(&read, Some(1))?.into_iter().next().map(|(_, m)| m));
        }
        let Some(span) = self.compiled.first(&read.bytes) else {
            return Ok(None);
        };
        Ok(self.compiled.matches_at(&read.bytes, read.offsets, &[span])?.into_iter().next().map(|(_, m)| m))
    }

    /// Every match in `input`, a string, a byte[] or a Trex.Input. Through a
    /// Trex.Input the scan reads the lex the input keeps and keeps the one it
    /// makes.
    pub fn find_all(&self, input: PsObject) -> PsResult<Vec<TrexMatch>> {
        let read = self.compiled.read_of(Given::remembered(&input)?);
        Ok(self.compiled.matches_of(&read, None)?.into_iter().map(|(_, m)| m).collect())
    }

    /// `input`, a string, a byte[] or a Trex.Input, as a string with each
    /// match replaced by `template` rendered at it: `${name}` a saved text,
    /// `${0}` the match, `${ip:octet1-2}` a part of a saved text.
    pub fn replace(&self, input: PsObject, template: String) -> PsResult<String> {
        self.compiled.replace(&self.compiled.read_of(Given::remembered(&input)?), &template, None)
    }

    /// The text between the matches in `input`, a string, a byte[] or a
    /// Trex.Input.
    pub fn split(&self, input: PsObject) -> PsResult<Vec<String>> {
        self.compiled.split(&self.compiled.read_of(Given::remembered(&input)?), None)
    }
}

/// How -Bytes and -Decode say a raw search reads its input: `None` for a token
/// pattern, as its bytes, or decoded as a scan reads it. -Decode with no
/// -Bytes is refused, and -Library beside -Bytes, since a raw search reads no
/// token shapes or kinds.
pub(crate) fn raw_read_of(
    bytes: bool,
    decode: bool,
    library: &Option<PsProxy<TrexLibrary>>,
) -> PsResult<Option<ReadAs>> {
    if decode && !bytes {
        return Err(arg_err("TrexBytes", "-Decode goes with -Bytes; it reads the input as text, as a scan does"));
    }
    if bytes && library.is_some() {
        return Err(arg_err(
            "TrexBytes",
            "-Bytes takes no -Library; a regular expression reads bytes, not tokens, so it cannot use a declaration",
        ));
    }
    Ok(bytes.then_some(if decode { ReadAs::Decoded } else { ReadAs::Bytes }))
}

/// The atoms a pattern given as text compiles against: those of the library
/// given or the session's, or under a raw search none. A library made with
/// New-TrexLibrary -Bytes contains raw searches, which a token pattern cannot
/// read, so it is refused here.
pub(crate) fn atoms_under(
    ps: &Pipeline<'_>,
    library: &Option<PsProxy<TrexLibrary>>,
    raw: Option<ReadAs>,
) -> PsResult<trex::ShapeSet> {
    if raw.is_some() {
        return Ok(trex::ShapeSet::raw());
    }
    let set = atoms_for(ps, library)?;
    if set.is_raw() {
        return Err(arg_err(
            "TrexBytes",
            "this library has regular expressions, which a TREX pattern cannot use; for a regular expression, give -Bytes and no -Library",
        ));
    }
    Ok(set)
}

/// The pattern a cmdlet was given: a `Trex.Pattern`, used as compiled, or
/// source text, compiled here against the library given or the session's
/// atoms, or as a raw search where `raw` says how one reads. A compiled token
/// pattern is refused under `raw`, which would read its file as a raw search
/// reads one.
pub(crate) fn pattern_arg(
    ps: &Pipeline<'_>,
    given: &PsObject,
    library: &Option<PsProxy<TrexLibrary>>,
    raw: Option<ReadAs>,
) -> PsResult<Compiled> {
    if given.is_null() {
        return Err(arg_err("TrexNoPattern", "a pattern is required"));
    }
    if given.type_name()? == "Trex.Pattern" {
        let proxy = PsProxy::<TrexPattern>::from_ps(given)?;
        let mut compiled = proxy.with(|p| p.compiled.clone())?;
        if raw.is_some() {
            if !compiled.is_raw() {
                return Err(arg_err(
                    "TrexBytes",
                    "this Trex.Pattern is a TREX pattern, and -Bytes needs a regular expression; make one with New-TrexPattern -Bytes",
                ));
            }
            compiled.raw_read = raw;
        }
        return Ok(compiled);
    }
    let source = String::from_ps(given)?;
    if raw.is_none() {
        return Compiled::inferred(&source, atoms_under(ps, library, None)?, library.is_some());
    }
    let mut compiled = Compiled::named(&source, atoms_under(ps, library, raw)?, "-Bytes")?;
    compiled.raw_read = raw;
    Ok(compiled)
}

/// Compiles a TREX pattern against the atoms in force, for reuse across
/// commands and as an object with IsMatch, Find, FindAll, Replace and Split
/// methods.
///
/// The source is read by its form, as `trex PATTERN` reads it: as a TREX
/// pattern or as a regular expression. -Tokens asks for a TREX pattern and
/// -Bytes for a regular expression, and the properties Reading and Reason tell
/// which of the two it is, and why. The pattern keeps the atoms it was
/// compiled against, so it matches the same way wherever it is passed later. A
/// regular expression matches anywhere in the input, and keeps how -Bytes and
/// -Decode read a file. Each method takes a string, a byte[] read as a file
/// containing those bytes is read, or a Trex.Input from New-TrexInput, read as
/// the string it was made from.
///
/// # Examples
/// $email = New-TrexPattern '\E:e'
/// $email.Find('ping bob@x.com').Captures.e
/// Select-TrexMatch $email -Path ./logs
/// $marker = New-TrexPattern -Bytes '\xFF\xD8\xFF'
/// $marker.IsMatch([IO.File]::ReadAllBytes('./photo.jpg'))
#[cmdlet(verb = "New", noun = "TrexPattern", alias = "New-TxPattern", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/matching/#new-trexpattern", output = ["Trex.Pattern"])]
#[derive(Default)]
pub struct NewTrexPattern {
    /// The pattern's source text.
    #[param(mandatory, position = 0, value_from_pipeline)]
    pub pattern: String,
    /// The atoms to compile against, in place of the session's.
    #[param]
    pub library: Option<PsProxy<TrexLibrary>>,
    /// Compiles a regular expression, which matches anywhere in the input and
    /// reads a file as its own bytes, a byte order mark among them, binary or
    /// not, at byte offsets.
    #[param]
    pub bytes: bool,
    /// Compiles a TREX pattern, whatever the form of the source.
    #[param]
    pub tokens: bool,
    /// With -Bytes, reads a file decoded, as the scan of a TREX pattern reads
    /// one, in place of its own bytes.
    #[param]
    pub decode: bool,
}

impl Cmdlet for NewTrexPattern {
    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        if self.bytes && self.tokens {
            return Err(arg_err(
                "TrexGrammar",
                "-Bytes and -Tokens name two kinds of pattern; give one, or neither, and the form of the pattern decides",
            ));
        }
        let raw = raw_read_of(self.bytes, self.decode, &self.library)?;
        let compiled = if raw.is_some() {
            let mut compiled = Compiled::named(&self.pattern, atoms_under(ps, &self.library, raw)?, "-Bytes")?;
            compiled.raw_read = raw;
            compiled
        } else if self.tokens {
            Compiled::named(&self.pattern, atoms_under(ps, &self.library, None)?, "-Tokens")?
        } else {
            Compiled::inferred(&self.pattern, atoms_under(ps, &self.library, None)?, self.library.is_some())?
        };
        ps.write(TrexPattern::of(compiled))
    }
}
