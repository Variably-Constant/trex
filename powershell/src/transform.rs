//! Rewriting and redacting what a pattern matches.
//!
//! Text piped in comes back rewritten. A file named with `-Path` comes back
//! as its rewritten text, or with `-InPlace` is written back where it has a
//! match, or with `-Diff` is described by the unified diff it would take, or
//! with `-Interactive` has each change put to the person at the host's
//! prompt first. A script block given in place of a template runs once per
//! match on the pipeline thread, with the match as `$_` and as its first
//! argument, the way a `-replace` script block reads one.
//!
//! -Head, -Tail and -Lines confine the edits to a part of each input: text
//! written out is that part alone, and a file written back or described by
//! its diff changes only there. -Follow writes a file's edited text as it
//! grows, a line at a time.
//!
//! -Bytes reads the pattern as a raw search and a file as its own bytes. A
//! file written back keeps every byte no edit replaced, and what is written
//! out as a string reads a byte that is not text as U+FFFD.

use std::path::{Path, PathBuf};

use pwrs::prelude::*;
use trex::files::ReadAs;

use crate::atoms::TrexLibrary;
use crate::common::{OffsetUnit, Offsets, arg_err, walk_under};
use crate::follow::{Edits, EditsAt, FollowedEdit};
use crate::matching::{Backend, files_of, next_file, read_whole, resolved};
use crate::pattern::{Compiled, Engine, Placed, TrexMatch, pattern_arg, raw_read_of, splice};
use crate::window::{Part, Read, read_growing};

/// A text to edit: its bytes, what the input's offsets count, and how many of
/// those units of the input are ahead of it, where they are counted.
#[derive(Clone, Copy)]
struct Text<'a> {
    bytes: &'a [u8],
    offsets: OffsetUnit,
    ahead: Option<usize>,
}

impl<'a> Text<'a> {
    /// Everything in `read`.
    fn of(read: &'a Read) -> Self {
        Text { bytes: &read.bytes, offsets: read.offsets, ahead: read.unit_base }
    }
}

/// The edits made to a text.
type EditsOf<'a> = dyn FnMut(Text<'_>) -> PsResult<Vec<trex::files::Edit>> + 'a;

/// Writes `edited`, the text a string or a `Trex.Input` was edited into: as a
/// string, or where the input answers as bytes, as a mapped file does, as a
/// byte[] containing the edited bytes exactly.
fn written_out(ps: &Pipeline<'_>, read: &Read, edited: Vec<u8>) -> PsResult<()> {
    if read.offsets == OffsetUnit::Bytes {
        return ps.write(PsArray(edited));
    }
    ps.write(String::from_utf8_lossy(&edited).into_owned())
}

/// The template -Template gives, read against the pattern's registers and the
/// kind each binds.
fn parse_template(c: &Compiled, template: &str) -> PsResult<trex::Template> {
    trex::Template::parse_of_kinds(template, &c.inner.capture_kinds())
        .map_err(|e| arg_err("TrexTemplateError", format!("template error at byte {}: {}", e.pos, e.msg)))
}

/// The edits a script block makes at `found`, matches each beside the bytes
/// it spans: it runs once per match with the match as `$_` and as `$args[0]`,
/// and what it writes replaces it. A match's Start counts from the input's
/// start, `ahead` units before the text the matches were found in. Under a
/// `raw` search a block may write bytes.
fn block_edits(
    block: &PsScriptBlock,
    found: Placed,
    ahead: Option<usize>,
    raw: bool,
) -> PsResult<Vec<trex::files::Edit>> {
    let ahead = ahead.ok_or_else(crate::window::unplaced)?;
    let mut edits = Vec::with_capacity(found.len());
    for (span, m) in found {
        let replacement = run_block(block, m.moved(ahead), raw)?;
        edits.push(trex::files::Edit { start: span.start, end: span.end, replacement });
    }
    Ok(edits)
}

/// The block run with `m` as `$_` and as its first argument, and what it
/// wrote as bytes: its last output as a string's UTF-8, an empty string where
/// it wrote nothing, or under a `raw` search the bytes it wrote.
fn run_block(block: &PsScriptBlock, m: TrexMatch, raw: bool) -> PsResult<Vec<u8>> {
    let arg = m.into_ps()?;
    let variables =
        PsType::from_name("System.Collections.Generic.List[System.Management.Automation.PSVariable]").new(&[])?;
    let dollar_under =
        PsType::from_name("System.Management.Automation.PSVariable").new(&["_".to_string().into_ps()?, arg.clone()])?;
    variables.call("Add", &[dollar_under])?;
    let functions = PsHashtable::new()?.into_ps()?;
    let results = block.0.call("InvokeWithContext", &[functions, variables, arg])?;
    let outputs = <Vec<PsObject> as FromPs>::from_ps(&results)?;
    if raw && let Some(bytes) = bytes_written(&outputs)? {
        return Ok(bytes);
    }
    match outputs.last() {
        Some(last) if !last.is_null() => Ok(String::from_ps(last)?.into_bytes()),
        Some(_) | None => Ok(Vec::new()),
    }
}

/// The bytes `outputs`, what a block wrote, makes up: one byte array whole, or
/// every output a byte, as PowerShell enumerates an array a block returns.
/// None for anything else, or where it wrote nothing.
fn bytes_written(outputs: &[PsObject]) -> PsResult<Option<Vec<u8>>> {
    if let [one] = outputs
        && !one.is_null()
        && one.type_name()? == "System.Byte[]"
    {
        return Ok(Some(<Vec<u8> as FromPs>::from_ps(one)?));
    }
    if outputs.is_empty() {
        return Ok(None);
    }
    let mut bytes = Vec::with_capacity(outputs.len());
    for output in outputs {
        if output.is_null() || output.type_name()? != "System.Byte" {
            return Ok(None);
        }
        bytes.push(u8::from_ps(output)?);
    }
    Ok(Some(bytes))
}

/// Where the result for a file goes.
#[derive(Clone, Copy)]
enum FileOut {
    /// Out as the file's rewritten text.
    Text,
    /// Out as the unified diff the file would take.
    Diff,
    /// Back into the file, where it has a match.
    InPlace,
    /// Back into the file, each change first put to the person at the
    /// host's prompt; with the positions a template answer skipped listed, and a
    /// scan's explanation under each change, where asked.
    Review { show_skipped: bool, explain: bool },
}

/// The lines a review writes under a change to explain it: from the text the
/// change is in and where its match starts and ends.
pub(crate) type ExplainChange<'a> = dyn Fn(&[u8], usize, usize) -> Vec<String> + 'a;

/// The explanation of a match of `c` at `start..end` of `text`, as the lines
/// `scan --explain` prints under a match, `what` naming the scan that found it.
fn explanation_lines(c: &Compiled, text: &[u8], start: usize, end: usize, what: &str) -> Vec<String> {
    let explainer = trex::explain::Explainer::new(&c.inner, text, &c.shapes);
    trex::report::explanation_lines(&explainer.explain(&trex::Match::plain(start, end), what))
}

/// Which of -InPlace, -Diff and -Interactive was asked for, and what a review
/// writes beside each change: -ShowSkipped and -Explain, which only a review
/// reads.
fn file_out(in_place: bool, diff: bool, interactive: bool, show_skipped: bool, explain: bool) -> PsResult<FileOut> {
    let mut asked = Vec::new();
    if in_place {
        asked.push("-InPlace");
    }
    if diff {
        asked.push("-Diff");
    }
    if interactive {
        asked.push("-Interactive");
    }
    if let [a, b, ..] = asked.as_slice() {
        return Err(arg_err("TrexFileOut", format!("{a} and {b} each say what becomes of the files; give one")));
    }
    if show_skipped && !interactive {
        return Err(arg_err(
            "TrexShowSkipped",
            "-ShowSkipped lists the changes a template answer skipped, which only -Interactive gives",
        ));
    }
    if explain && !interactive {
        return Err(arg_err(
            "TrexExplain",
            "-Explain puts a scan's explanation under each change -Interactive asks about; give -Interactive",
        ));
    }
    Ok(if in_place {
        FileOut::InPlace
    } else if diff {
        FileOut::Diff
    } else if interactive {
        FileOut::Review { show_skipped, explain }
    } else {
        FileOut::Text
    })
}

/// Write `bytes` over the file at `path`.
fn write_back(path: &Path, bytes: &[u8]) -> PsResult<()> {
    std::fs::write(path, bytes).map_err(|e| crate::common::write_err("TrexWrite", &path.display().to_string(), &e))
}

/// The error for an edit of an input that is read, not written, a member of an
/// archive or a compressed file: `why`, as
/// [`written_to`](trex::files::Source::written_to) says it.
pub(crate) fn not_written(why: String) -> PsError {
    PsError::new(ErrorCategory::InvalidOperation, "TrexArchiveMember", why).with_exception("System.InvalidOperationException")
}

/// What a read of one file found, its error written to the error stream as a
/// read that found nothing, so the files after it are still read. A file left
/// unread for a NUL byte is named in a warning where it was `named` outright,
/// as Get-TrexLine names one, and passed over where a walk found it.
fn read_or_warned<T>(ps: &Pipeline<'_>, read: Result<Option<T>, PsError>, named: bool, shown: &str) -> PsResult<Option<T>> {
    match read {
        Ok(Some(found)) => Ok(Some(found)),
        Ok(None) => {
            if named {
                ps.warning(&crate::common::binary_notice(shown))?;
            }
            Ok(None)
        }
        Err(e) => {
            ps.write_error(&crate::common::going_on(e))?;
            Ok(None)
        }
    }
}

impl Part {
    /// Refuse -Follow where it cannot follow: a part that ends before the
    /// file does, or files written back or described rather than written
    /// out. `what` is what the text written is, as "rewritten".
    fn check_follow(&self, out: FileOut, what: &str) -> PsResult<()> {
        if self.select.is_some_and(|w| !w.runs_to_end()) {
            return Err(arg_err(
                "TrexFollow",
                format!(
                    "-Follow writes the {what} text a file gains past the part read, and -Head or a -Lines range with a last line ends before the file does; follow a -Tail, a -Lines range with no last line, or the whole file"
                ),
            ));
        }
        if !matches!(out, FileOut::Text) {
            return Err(arg_err(
                "TrexFollow",
                format!("-Follow writes the {what} text of a file as it grows, and takes no -InPlace, -Diff or -Interactive"),
            ));
        }
        Ok(())
    }

    /// The edits `edits_of` makes to this part of `bytes`, a whole input, as
    /// edits of the whole: it reads the part alone, with the units ahead of
    /// it where `placed` counts them.
    fn edits_within(&self, bytes: &[u8], placed: bool, edits_of: &mut EditsOf<'_>) -> PsResult<Vec<trex::files::Edit>> {
        let offsets = self.file_offsets();
        let Some(select) = self.select else {
            return edits_of(Text { bytes, offsets, ahead: Some(0) });
        };
        let range = trex::window::range_of(bytes, select, &self.unit).map_err(crate::common::records_err)?;
        let ahead = placed.then(|| offsets.count_lossy(&bytes[..range.start]));
        let mut edits = edits_of(Text { bytes: &bytes[range.clone()], offsets, ahead })?;
        for e in &mut edits {
            e.start += range.start;
            e.end += range.start;
        }
        Ok(edits)
    }
}

/// How a cmdlet reads its files: the paths, whether read as written, the
/// walk's options, whether a file containing a NUL byte is read, the part of
/// each file edited, and whether the edits place what they see, which
/// counts the units ahead of a tail for them.
struct Reading {
    paths: Vec<String>,
    literal: bool,
    opts: trex::files::WalkOptions,
    binary: bool,
    part: Part,
    placed: bool,
}

impl Reading {
    // Each is one of the cmdlet's own parameters, read once here.
    #[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
    fn of(
        path: &[String],
        literal_path: &[String],
        hidden: bool,
        no_ignore: bool,
        no_open: bool,
        binary: bool,
        part: &Part,
        placed: bool,
    ) -> Self {
        let (paths, literal) =
            if literal_path.is_empty() { (path.to_vec(), false) } else { (literal_path.to_vec(), true) };
        Reading {
            paths,
            literal,
            opts: walk_under(
                trex::files::WalkOptions { hidden, no_ignore, no_open, ..trex::files::WalkOptions::default() },
                part.raw,
                binary,
            ),
            binary,
            part: part.clone(),
            placed,
        }
    }
}

/// One file's changes waiting for a review: its bytes, which the accepted
/// ones are written into, how they are read as its text, that text, the
/// edits of it, and what its offsets count.
pub(crate) struct Pending {
    pub(crate) path: PathBuf,
    pub(crate) raw: Vec<u8>,
    pub(crate) read: ReadAs,
    pub(crate) text: Vec<u8>,
    pub(crate) edits: Vec<trex::files::Edit>,
    pub(crate) offsets: OffsetUnit,
}

/// Writes the edits a review accepted back into each file, asking first
/// under -Confirm and saying what it would do under -WhatIf: `action` so
/// many `what`, as "Rewrite 2 match(es)".
pub(crate) fn write_reviewed(
    ps: &Pipeline<'_>,
    queue: &[Pending],
    kept: Vec<Vec<trex::files::Edit>>,
    action: &str,
    what: &str,
) -> PsResult<()> {
    for (p, kept) in queue.iter().zip(kept) {
        if kept.is_empty() {
            continue;
        }
        let shown = p.path.display().to_string();
        if ps.should_process(&shown, &format!("{action} {} {what}", kept.len()))? {
            write_back(&p.path, &trex::files::written(&p.raw, &kept, p.read))?;
        }
    }
    Ok(())
}

/// The answers the review offers, each a label with its hot key marked and
/// what it does.
const ANSWERS: [(&str, &str); 7] = [
    ("&Yes", "Apply this change"),
    ("&No", "Skip this change"),
    ("&Edit", "Type another replacement for this change"),
    ("&Template", "Apply this change and every later one of the same template"),
    ("&Skip template", "Skip this change and every later one of the same template"),
    ("Yes to &All", "Apply this change and every one after it"),
    ("&Quit", "Stop, leaving every file as it was"),
];

/// Puts each change to the person at the host's prompt, file by file, and
/// gives back the edits accepted for each file, or none where they quit.
///
/// Each change is shown as its unified diff, `explain`'s lines under it where
/// given, and its template, the kinds of the tokens it replaces, and how many
/// later changes share that template, which is what an answer for the
/// template carries. A change whose template was answered for is decided by
/// that answer without being shown. The count of changes a template answer
/// skipped is always reported, and with `show_skipped` their positions too,
/// in the units each file's offsets count.
pub(crate) fn review(
    ps: &Pipeline<'_>,
    queue: &[Pending],
    context: usize,
    show_skipped: bool,
    explain: Option<&ExplainChange<'_>>,
) -> PsResult<Option<Vec<Vec<trex::files::Edit>>>> {
    use trex::review::Answer;
    let ui = ps.host_ui()?;
    let names: Vec<String> = queue.iter().map(|p| p.path.display().to_string()).collect();
    let queued: Vec<trex::review::Queued<'_>> = queue
        .iter()
        .zip(&names)
        .map(|(p, name)| trex::review::Queued { name, text: &p.text, edits: &p.edits })
        .collect();
    let reviewed = trex::review::review(&queued, |c| -> PsResult<Answer> {
        ui.write_line(c.shown(context).trim_end())?;
        if let Some(explain) = explain {
            for line in explain(c.text, c.edit.start, c.edit.end) {
                ui.write_line(&line)?;
            }
        }
        ui.write_line(&format!(
            "  template: {} ({} later change{} share{} it)",
            trex::templates::silhouette_name(c.template),
            c.later,
            if c.later == 1 { "" } else { "s" },
            if c.later == 1 { "s" } else { "" }
        ))?;
        Ok(match ui.prompt_for_choice(&format!("[{}/{}] {}", c.index, c.total, c.name), "Apply this change?", &ANSWERS, 1)? {
            0 => Answer::Accept,
            1 => Answer::Skip,
            2 => {
                ui.write_line("The replacement, on one line:")?;
                Answer::Replace(ui.read_line()?.into_bytes())
            }
            3 => Answer::AcceptTemplate,
            4 => Answer::SkipTemplate,
            5 => Answer::AcceptAll,
            _ => Answer::Quit,
        })
    })?;
    let Some(reviewed) = reviewed else {
        ps.warning("quit; every file is left as it was")?;
        return Ok(None);
    };
    if !reviewed.skipped.is_empty() {
        let n = reviewed.skipped.len();
        ps.warning(&format!("{n} change{} skipped by a template answer", if n == 1 { "" } else { "s" }))?;
        if show_skipped {
            // The skipped changes come input by input in position order, so
            // one forward count of units per input places them all.
            let mut units = crate::common::units_of(&[]);
            let mut counting = None;
            for s in &reviewed.skipped {
                if counting != Some(s.input) {
                    counting = Some(s.input);
                    units = Offsets::new(&queue[s.input].text, queue[s.input].offsets);
                }
                ps.warning(&format!("  {} [{}..{}]", names[s.input], units.at(s.start), units.at(s.end)))?;
            }
        }
    }
    Ok(Some(reviewed.kept))
}

/// Writes `diff`, that of the file `shown`; a file whose new text is the same
/// has none, which a warning says.
pub(crate) fn write_diff(out: &impl Streams, shown: &str, diff: String) -> PsResult<()> {
    if diff.is_empty() {
        return out.warning(&format!("the new text of {shown} is the same, so there is no diff"));
    }
    out.write(diff)
}

/// How many files an edit searched, over every path piped in, and whether one
/// of them had a match.
#[derive(Default)]
struct Searched {
    files: usize,
    /// The name of the last one.
    last: String,
    matched: bool,
}

impl Searched {
    /// Counts the file `name`, which had a match where `matched` says so.
    fn count(&mut self, name: &str, matched: bool) {
        self.files += 1;
        self.last = name.to_string();
        self.matched |= matched;
    }

    /// Adds the files of `more`, which were searched after these.
    fn add(&mut self, more: Searched) {
        self.files += more.files;
        self.matched |= more.matched;
        if more.files > 0 {
            self.last = more.last;
        }
    }

    /// Writes a warning where files were searched and none had a match.
    fn warn_unmatched(&self, ps: &Pipeline<'_>) -> PsResult<()> {
        if self.matched || self.files == 0 {
            return Ok(());
        }
        let inputs = if self.files == 1 { self.last.clone() } else { format!("{} files", self.files) };
        ps.warning(&format!("no match in {inputs}, so nothing is changed"))
    }
}

/// Each file's edited text, its diff, or the file itself written back, from
/// the edits `edits_of` makes: written out, a file's part is read alone and
/// written edited; written back or described by its diff, the whole file is
/// read and the edits are confined to its part. Under a review, every
/// file's changes are read before the first question, so the review knows
/// how many there are, and the accepted ones are written once it has seen
/// the last. The files searched are counted in what is handed back.
fn over_files(
    ps: &Pipeline<'_>,
    reading: &Reading,
    out: FileOut,
    context: usize,
    action: &str,
    edits_of: &mut EditsOf<'_>,
    explain: &ExplainChange<'_>,
) -> PsResult<Searched> {
    let mut searched = Searched::default();
    let mut queue: Vec<Pending> = Vec::new();
    let given: Vec<PathBuf> =
        resolved(ps, &reading.paths, reading.literal)?.into_iter().map(PathBuf::from).collect();
    let mut inputs = files_of(ps, &reading.paths, reading.literal, &reading.opts)?;
    while let Some(source) = next_file(ps, &mut inputs)? {
        if ps.stopping() {
            break;
        }
        if source == trex::files::Source::Stdin {
            continue;
        }
        let shown = source.name();
        let edits_of: &mut EditsOf<'_> = &mut |text: Text<'_>| {
            let edits = edits_of(text)?;
            searched.count(&shown, !edits.is_empty());
            Ok(edits)
        };
        // A member of an archive is one the walk found, never one named.
        let named = source.whole_file().is_some_and(|path| given.iter().any(|given| given == path));
        let raw_read = reading.part.raw;
        match out {
            FileOut::Text => {
                let read = reading.part.read(&source, reading.binary, reading.placed);
                let Some(read) = read_or_warned(ps, read, named, &shown)? else {
                    continue;
                };
                let edits = edits_of(Text::of(&read))?;
                ps.write(String::from_utf8_lossy(&splice(&read.bytes, &edits)).into_owned())?;
            }
            FileOut::Diff => {
                let whole = read_whole(&source, reading.binary, raw_read);
                let Some((_, text)) = read_or_warned(ps, whole, named, &shown)? else {
                    continue;
                };
                let edits = reading.part.edits_within(&text, reading.placed, edits_of)?;
                if !edits.is_empty() {
                    write_diff(ps, &shown, trex::files::unified_diff(&shown, &text, &edits, context))?;
                }
            }
            FileOut::InPlace => {
                let whole = read_whole(&source, reading.binary, raw_read);
                let Some((raw, text)) = read_or_warned(ps, whole, named, &shown)? else {
                    continue;
                };
                let edits = reading.part.edits_within(&text, reading.placed, edits_of)?;
                if edits.is_empty() {
                    continue;
                }
                let path = match source.written_to() {
                    Ok(path) => path,
                    Err(why) => {
                        ps.write_error(&not_written(why))?;
                        continue;
                    }
                };
                if ps.should_process(&shown, &format!("{action} {} match(es)", edits.len()))? {
                    write_back(path, &trex::files::written(&raw, &edits, reading.part.read_as()))?;
                }
            }
            FileOut::Review { .. } => {
                let whole = read_whole(&source, reading.binary, raw_read);
                let Some((raw, text)) = read_or_warned(ps, whole, named, &shown)? else {
                    continue;
                };
                let edits = reading.part.edits_within(&text, reading.placed, edits_of)?;
                if edits.is_empty() {
                    continue;
                }
                let path = match source.written_to() {
                    Ok(path) => path.to_path_buf(),
                    Err(why) => {
                        ps.write_error(&not_written(why))?;
                        continue;
                    }
                };
                let (read, offsets) = (reading.part.read_as(), reading.part.file_offsets());
                queue.push(Pending { path, raw, read, text, edits, offsets });
            }
        }
    }
    if let FileOut::Review { show_skipped, explain: explaining } = out
        && !queue.is_empty()
        && let Some(kept) = review(ps, &queue, context, show_skipped, explaining.then_some(explain))?
    {
        write_reviewed(ps, &queue, kept, action, "match(es)")?;
    }
    Ok(searched)
}

/// Reads the one file -Follow edits from `reading`, writes the lines of its
/// part read that nothing arriving later can change, and hands back the
/// file, to follow on from once the pipeline's input ends; none where the
/// paths name no file. `already` says an earlier input named the file
/// followed, which makes any file here a second.
fn start_following(
    ps: &Pipeline<'_>,
    reading: &Reading,
    already: bool,
    c: &Compiled,
    limit: Option<usize>,
    edits: &mut Edits<'_, '_>,
) -> PsResult<Option<FollowedEdit>> {
    let mut files: Vec<PathBuf> = Vec::new();
    let mut members = 0usize;
    let mut inputs = files_of(ps, &reading.paths, reading.literal, &reading.opts)?;
    while let Some(source) = next_file(ps, &mut inputs)? {
        match source {
            trex::files::Source::File(path) => files.push(path),
            trex::files::Source::Member { .. } => members += 1,
            trex::files::Source::Stdin => {}
        }
    }
    let path = match (files.as_slice(), members) {
        ([], 0) => return Ok(None),
        ([], _) => {
            return Err(arg_err(
                "TrexFollow",
                "-Follow writes one file's text as it grows, and a member of an archive or a compressed file is read whole",
            ));
        }
        ([path], 0) if !already => path.clone(),
        (more, members) => {
            return Err(arg_err(
                "TrexFollow",
                format!(
                    "-Follow writes one file's text as it grows, and {} files were given",
                    more.len() + members + usize::from(already)
                ),
            ));
        }
    };
    if let Some(why) = trex::streaming::waits_for_the_end([&c.inner]) {
        return Err(crate::follow::no_follow(&why));
    }
    let shown = path.display().to_string();
    let part = &reading.part;
    let Some(read) = read_growing(&path, part.select, &part.unit, reading.binary, reading.placed, part.raw)? else {
        return Err(PsError::new(
            ErrorCategory::InvalidData,
            "TrexBinary",
            crate::common::binary_notice(&shown),
        )
        .with_exception("System.IO.InvalidDataException"));
    };
    let mut followed = FollowedEdit::new(path, shown, &read, c);
    for line in followed.push_text(&read.bytes, limit, edits)? {
        ps.write(line)?;
    }
    Ok(Some(followed))
}

/// Follows `f`, the file -Follow edits, writing each line of its edited
/// text once nothing that arrives later can change it, until the pipeline
/// is stopped; a file truncated, replaced or removed is said so as a warning
/// and read again from its start, its -MaxCount count begun again unless
/// `keep_count` carries it on.
fn follow_on(
    ps: &Pipeline<'_>,
    f: &mut FollowedEdit,
    c: &Compiled,
    limit: Option<usize>,
    keep_count: bool,
    edits: &mut Edits<'_, '_>,
) -> PsResult<()> {
    let failed = |e: std::io::Error| {
        PsError::new(ErrorCategory::ReadError, "TrexFollow", format!("cannot follow {e}")).with_exception(crate::common::io_exception(&e))
    };
    let mut follower = trex::follow::Follower::new(&[(f.path.clone(), f.offset())]).map_err(failed)?;
    if let Some(why) = follower.unnotified() {
        ps.warning(&format!("no change notifications ({why}); looking at the file once a second"))?;
    }
    while !ps.stopping() {
        let Some((_, change)) = follower.poll().map_err(failed)? else {
            continue;
        };
        let lines = match change {
            trex::follow::Followed::Appended { bytes, .. } => f.push_bytes(&bytes, limit, edits)?,
            trex::follow::Followed::Truncated => {
                ps.warning(&format!("{}: truncated; reading it from its start", f.shown))?;
                f.restart(c, limit, keep_count, edits)?
            }
            trex::follow::Followed::Replaced => {
                ps.warning(&format!("{}: replaced by another file; reading that from its start", f.shown))?;
                f.restart(c, limit, keep_count, edits)?
            }
            trex::follow::Followed::Gone => {
                ps.warning(&format!("{}: removed; waiting for a file under its name", f.shown))?;
                f.restart(c, limit, keep_count, edits)?
            }
        };
        for line in lines {
            ps.write(line)?;
        }
    }
    Ok(())
}

/// Replaces each match of a TREX pattern with a rendered template or with
/// what a script block returns for it.
///
/// With -Template, `${name}` writes a saved text, `${0}` the whole match,
/// `${name:upper}` the text in capitals and `${ip:octet1-2}` a part of it. With
/// -ScriptBlock, the block runs once per match with the Trex.Match as `$_`,
/// and its last output replaces the match. Text piped in comes back
/// rewritten; -Path writes each file's rewritten text, -InPlace writes the
/// files that have a match back where they are, and -Diff writes the unified
/// diff each would take. Where no file has a match, a warning at the end says
/// that nothing is changed. -MaxCount replaces only the first matches of each
/// input. -Backend says which engine finds them, as Select-TrexMatch's does.
/// A file named outright that holds a NUL byte is left as it is and named in
/// a warning, unless -Binary asks for it; a walk passes over one.
///
/// -Head, -Tail and -Lines rewrite the first lines of each input, its last,
/// or a range of them, counted in records of -Record where it names one: the
/// text written is that part alone, rewritten, and a file written back or
/// described by its diff changes only there. -First and -Last are -Head and
/// -Tail. -Follow writes a file's rewritten text as it grows, after its
/// tail, its open range or the whole of it, a line at a time, until the
/// pipeline is stopped; a file truncated, replaced or removed starts its
/// -MaxCount count again unless -KeepCount carries it on.
///
/// -Interactive puts each change to the person first, as its diff and the
/// template of the tokens it replaces, with a scan's explanation of its match
/// under -Explain: they apply it, skip it, type another replacement, answer
/// for every later change of the same template, apply everything after it,
/// or quit, which leaves every file as it was. The changes accepted are
/// written once the last has been answered, and how many a template answer
/// skipped is said as a warning, with where under -ShowSkipped.
///
/// -Bytes reads the pattern as a regular expression, as Select-TrexMatch's does,
/// and -InputBytes reads a byte[] as a file containing those bytes is read. A file
/// written back keeps every byte no edit replaced. What is written out, a
/// file's text, a diff or a followed line, is a string, a byte that is not text
/// read as U+FFFD. Under -Bytes a script block's match has Bytes, and the
/// block may write bytes: a byte array, whole or enumerated, replaces the match
/// exactly, so `{ $_.Bytes }` leaves it as it was. Through a Trex.Input that
/// maps a file, every match is placed in bytes and has its Bytes, a script
/// block may write bytes as under -Bytes, and the rewritten bytes are written
/// out as a byte[], exactly.
///
/// # Examples
/// 'mail bob@x.com now' | Edit-TrexText '\E:e' '[${e:domain}]'
/// 'a 1 b 22' | Edit-TrexText '\N' -ScriptBlock { [int]$_.Text * 2 }
/// Edit-TrexText '\E:e' '<redacted>' -Path ./logs -InPlace -WhatIf
/// Edit-TrexText '"http:"' 'https:' -Path ./docs -Interactive
/// Edit-TrexText '\E:e' '<redacted>' -Path app.log -Tail 20 -Follow
/// Edit-TrexText -Bytes '\xFF\xFE' '' -Path ./data.bin -InPlace
#[cmdlet(verb = "Edit", noun = "TrexText", alias = "Edit-TxText", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/rewriting/#edit-trextext", supports_should_process, confirm_impact = "Medium", default_parameter_set = "TemplatePiped", output = ["System.String", "System.Byte[]"])]
#[derive(Default)]
pub struct EditTrexText {
    /// The pattern: TREX source text, or a Trex.Pattern.
    #[param(mandatory, position = 0)]
    pub pattern: PsObject,
    /// The template rendered in place of each match.
    #[param(mandatory, position = 1, set = ["Template", "TemplateInput", "TemplatePath", "TemplateLiteralPath", "TemplateBytes", "TemplatePiped"])]
    pub template: String,
    /// A script block run once per match, with the match as `$_`; its last
    /// output replaces the match, or under -Bytes the bytes it writes.
    #[param(mandatory, set = ["Block", "BlockInput", "BlockPath", "BlockLiteralPath", "BlockBytes", "BlockPiped"])]
    pub script_block: PsScriptBlock,
    /// The text to rewrite; each string piped in is rewritten on its own.
    #[param(mandatory, set = ["Template", "Block"], attribute(type = "System.Management.Automation.AllowEmptyStringAttribute"))]
    pub input_object: PsString,
    /// A string piped in, read as the text -InputObject takes.
    #[param(mandatory, set = ["TemplatePiped", "BlockPiped"], value_from_pipeline, dont_show, allow_empty_string)]
    pub piped_line: String,
    /// A Trex.Input from New-TrexInput to rewrite, read in place as the
    /// string it was made from; each input piped in is rewritten on its own.
    #[param(mandatory, value_from_pipeline, set = ["TemplateInput", "BlockInput"])]
    pub input: Option<PsProxy<crate::input::TrexInput>>,
    /// Files or directories to rewrite; wildcards expand.
    #[param(mandatory, set = ["TemplatePath", "BlockPath"], supports_wildcards)]
    pub path: Vec<String>,
    /// Files or directories to rewrite, read as written, as Get-ChildItem
    /// pipes them.
    #[param(mandatory, set = ["TemplateLiteralPath", "BlockLiteralPath"], literal_path)]
    pub literal_path: Vec<String>,
    /// A byte[] to rewrite, read as a file containing those bytes is read, its
    /// text written out as a string. Name this parameter: piping an array
    /// reads each byte as the text of a number.
    #[param(mandatory, set = ["TemplateBytes", "BlockBytes"], allow_empty_collection)]
    pub input_bytes: Option<Vec<u8>>,
    /// Reads the pattern given as text as a regular expression, which
    /// matches anywhere in the input and reads a file as its own bytes, a
    /// byte order mark among them, binary or not, at byte offsets.
    #[param]
    pub bytes: bool,
    /// With -Bytes, reads a file decoded, as the scan of a TREX pattern reads
    /// one, in place of its own bytes.
    #[param]
    pub decode: bool,
    /// Writes each file that has a match back where it is.
    #[param(set = ["TemplatePath", "BlockPath", "TemplateLiteralPath", "BlockLiteralPath"])]
    pub in_place: bool,
    /// Writes the unified diff each file would take instead of its text.
    #[param(set = ["TemplatePath", "BlockPath", "TemplateLiteralPath", "BlockLiteralPath"])]
    pub diff: bool,
    /// Puts each change to the person before it is written.
    #[param(set = ["TemplatePath", "BlockPath", "TemplateLiteralPath", "BlockLiteralPath"])]
    pub interactive: bool,
    /// Lists the position of each change a template answer skipped, beside
    /// the count -Interactive always reports.
    #[param(set = ["TemplatePath", "BlockPath", "TemplateLiteralPath", "BlockLiteralPath"])]
    pub show_skipped: bool,
    /// Writes under each change -Interactive asks about what a scan's
    /// explanation says about its match.
    #[param(set = ["TemplatePath", "BlockPath", "TemplateLiteralPath", "BlockLiteralPath"])]
    pub explain: bool,
    /// Lines of context around each change in a diff; 3 when absent.
    #[param(set = ["TemplatePath", "BlockPath", "TemplateLiteralPath", "BlockLiteralPath"])]
    pub context: Option<u32>,
    /// Reads hidden files and directories a walk would skip.
    #[param(set = ["TemplatePath", "BlockPath", "TemplateLiteralPath", "BlockLiteralPath"])]
    pub hidden: bool,
    /// Reads files an ignore rule excludes.
    #[param(set = ["TemplatePath", "BlockPath", "TemplateLiteralPath", "BlockLiteralPath"])]
    pub no_ignore: bool,
    /// Reads an archive, a compressed file or an executable as the bytes that
    /// it is. Otherwise a compressed file is the text inside it, and each
    /// member of the others is an input of its own, named a.zip/dir/file or
    /// app.exe/.text.
    #[param(set = ["TemplatePath", "BlockPath", "TemplateLiteralPath", "BlockLiteralPath"])]
    pub no_open: bool,
    /// Reads files that hold a NUL byte, which a walk treats as binary.
    #[param(set = ["TemplatePath", "BlockPath", "TemplateLiteralPath", "BlockLiteralPath", "TemplateBytes", "BlockBytes"])]
    pub binary: bool,
    /// Replaces only the first this many matches of each input.
    #[param]
    pub max_count: Option<u32>,
    /// The engine that finds the matches: Auto when absent, Cpu, or Gpu,
    /// which falls back to the CPU with a note where the device cannot take
    /// the scan.
    #[param]
    pub backend: Option<Backend>,
    /// Keeps a followed file's -MaxCount count when it is truncated, replaced
    /// or removed, in place of starting it again for the file then under its
    /// name.
    #[param(set = ["TemplatePath", "BlockPath", "TemplateLiteralPath", "BlockLiteralPath"])]
    pub keep_count: bool,
    /// Rewrites the first this many lines of each input, or records of
    /// -Record, reading a file no further.
    #[param(alias = ["First"])]
    pub head: Option<u32>,
    /// Rewrites the last this many lines of each input, or records of -Record,
    /// reading a file backward from its end.
    #[param(alias = ["Last"])]
    pub tail: Option<u32>,
    /// Rewrites a range of lines, or records of -Record, counted from one:
    /// `"100..200"`, `"100.."`, `"..200"`, `"7"`, or PowerShell's `100..200`.
    #[param]
    pub lines: Option<PsObject>,
    /// What -Head, -Tail and -Lines count: a line when absent, or a unit
    /// Find-TrexRecord reads, such as `paragraph` or `block`.
    #[param]
    pub record: Option<String>,
    /// Writes a file's rewritten text as it grows, a line at a time, after
    /// its tail, its open range or the whole of it, until the pipeline is
    /// stopped.
    #[param(alias = ["Wait"], set = ["TemplatePath", "BlockPath", "TemplateLiteralPath", "BlockLiteralPath"])]
    pub follow: bool,
    /// The atoms a source-text pattern is compiled against, in place of the
    /// session's.
    #[param]
    pub library: Option<PsProxy<TrexLibrary>>,
    compiled: Option<Compiled>,
    template_read: Option<trex::Template>,
    engine: Engine,
    part: Part,
    followed: Option<FollowedEdit>,
    searched: Searched,
}

impl EditTrexText {
    /// The edits a followed rewrite makes at the matches its stream
    /// commits: the template rendered at each, or the script block run for
    /// each.
    fn stream_edits<'a>(&'a self, c: &'a Compiled) -> Box<EditsAt<'a>> {
        let block = (!self.script_block.0.is_null()).then_some(&self.script_block);
        let template = self.template_read.as_ref();
        let offsets = self.part.file_offsets();
        Box::new(move |held: &[u8], spans: &[trex::Span], ahead: Option<usize>| match (block, template) {
            (Some(block), _) => block_edits(block, c.matches_at(held, offsets, spans)?, ahead, c.is_raw()),
            (None, Some(t)) => Ok(trex::rewrite::edits_at(&c.inner, t, held, &c.shapes, spans)),
            (None, None) => Err(arg_err("TrexTemplateError", "the template was not read")),
        })
    }
}

impl Cmdlet for EditTrexText {
    fn begin(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let asked = raw_read_of(self.bytes, self.decode, &self.library)?;
        let c = pattern_arg(ps, &self.pattern, &self.library, asked)?;
        let out = file_out(self.in_place, self.diff, self.interactive, self.show_skipped, self.explain)?;
        self.part = Part::of(self.head, self.tail, &self.lines, &self.record)?.under(c.raw_read);
        let backend = self.backend.unwrap_or(Backend::Auto);
        if self.follow {
            self.part.check_follow(out, "rewritten")?;
            if backend == Backend::Gpu {
                return Err(arg_err(
                    "TrexFollow",
                    "-Follow rewrites what a file gains with the stream scanner on the CPU, and takes no -Backend Gpu",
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
        self.engine = Engine { backend: backend.trex(), ..Engine::PLAIN };
        if self.script_block.0.is_null() {
            let template = parse_template(&c, &self.template)?;
            if self.follow && template.reads_longest() {
                return Err(arg_err(
                    "TrexFollow",
                    "a followed file never ends, so no match's longest end is ever known, and a template writing ${0:longest} reads one",
                ));
            }
            self.template_read = Some(template);
        }
        self.compiled = Some(c);
        Ok(())
    }

    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let Some(c) = &self.compiled else {
            return Err(arg_err("TrexNoPattern", "the pattern was not compiled"));
        };
        let limit = self.max_count.map(|n| n as usize);
        let block = (!self.script_block.0.is_null()).then_some(&self.script_block);
        let template = self.template_read.as_ref();
        let engine = self.engine;
        let mut edits_of = |text: Text<'_>| -> PsResult<Vec<trex::files::Edit>> {
            let (edits, note) = match (block, template) {
                (Some(block), _) => {
                    let (found, note) = c.matches_by(text.bytes, text.offsets, limit, engine)?;
                    // The block may write bytes where the input answers as
                    // bytes, as under a raw search.
                    let raw = c.is_raw() || text.offsets == OffsetUnit::Bytes;
                    (block_edits(block, found, text.ahead, raw)?, note)
                }
                (None, Some(t)) => {
                    c.refuse_split(text.bytes, text.offsets)?;
                    c.template_edits_by(text.bytes, t, limit, engine)
                }
                (None, None) => return Err(arg_err("TrexTemplateError", "the template was not read")),
            };
            if let Some(note) = note {
                ps.verbose(&note)?;
            }
            Ok(edits)
        };
        if let Some(array) = &self.input_bytes {
            let Some(read) = self.part.of_array(array, self.binary)? else {
                return ps.warning(&crate::common::binary_notice("-InputBytes"));
            };
            let edits = edits_of(Text::of(&read))?;
            return ps.write(String::from_utf8_lossy(&splice(&read.bytes, &edits)).into_owned());
        }
        if self.path.is_empty() && self.literal_path.is_empty() {
            let read = self.part.of_given(crate::remembered::Handed::of(&self.input_object, &self.piped_line), &self.input)?;
            let edits = edits_of(Text::of(&read))?;
            return written_out(ps, &read, splice(&read.bytes, &edits));
        }
        let out = file_out(self.in_place, self.diff, self.interactive, self.show_skipped, self.explain)?;
        let context = self.context.map_or(3, |n| n as usize);
        // A script block reads each match's Start, which counts the text
        // ahead of a tail.
        let reading =
            Reading::of(&self.path, &self.literal_path, self.hidden, self.no_ignore, self.no_open, self.binary, &self.part, block.is_some());
        if self.follow {
            let mut edits = self.stream_edits(c);
            let started =
                start_following(ps, &reading, self.followed.is_some(), c, limit, &mut Edits::Rewrite(&mut *edits))?;
            drop(edits);
            if started.is_some() {
                self.followed = started;
            }
            return Ok(());
        }
        let explain = |text: &[u8], start: usize, end: usize| {
            explanation_lines(c, text, start, end, "the rewrite's own scan")
        };
        self.searched.add(over_files(ps, &reading, out, context, "Rewrite", &mut edits_of, &explain)?);
        Ok(())
    }

    fn end(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        crate::notes::write(ps)?;
        self.searched.warn_unmatched(ps)?;
        let Some(mut followed) = self.followed.take() else {
            return Ok(());
        };
        let Some(c) = &self.compiled else {
            return Err(arg_err("TrexNoPattern", "the pattern was not compiled"));
        };
        let limit = self.max_count.map(|n| n as usize);
        let mut edits = self.stream_edits(c);
        follow_on(ps, &mut followed, c, limit, self.keep_count, &mut Edits::Rewrite(&mut *edits))
    }
}

/// Masks each match of a TREX pattern, keeping the fields named.
///
/// Every character of a match becomes the mask, `*` when -Mask is not given,
/// except the fields -Keep names, which stay unmasked: `card:last4`
/// keeps a card's last four digits, `ip:octet1-2` an address's first two
/// octets, `e:domain` a mail domain. -Mask takes one character, a token that
/// stands in for each masked run, `shape`, which masks letters and digits and
/// keeps every other character so the text still lexes as it did, or
/// `pseudonym`, which gives each distinct value a stable name per kind. The
/// text inside quotes is searched too, as in `{"email":"ann@example.com"}`, so
/// one pattern can mask more than Select-TrexMatch finds.
///
/// Text piped in comes back masked; -Path writes each file's masked text,
/// -InPlace writes the files back, and -Diff writes the unified diff. Where no
/// file has a match, a warning at the end says that nothing is changed. A file
/// named outright that holds a NUL byte is left as it is and named in a
/// warning, unless -Binary asks for it; a walk passes over one.
///
/// -Interactive puts each masking to the person first, as Edit-TrexText's
/// -Interactive puts a change, with a scan's explanation of its match under
/// -Explain and where a template answer skipped one under -ShowSkipped.
///
/// -Head, -Tail and -Lines mask the first lines of each input, its last, or
/// a range of them, counted in records of -Record where it names one: the text
/// written is that part alone, masked, so nothing outside it is written
/// unmasked, and a file written back or described by its diff changes only
/// there. -First and -Last are -Head and -Tail. -Follow writes a file's
/// masked text as it grows, after its tail, its open range or the whole of
/// it, a line at a time, until the pipeline is stopped.
///
/// -Bytes reads the pattern as a regular expression, as Select-TrexMatch's does,
/// and -InputBytes reads a byte[] as a file containing those bytes is read. A file
/// written back keeps every byte no mask replaced, and what is written out is
/// a string, a byte that is not text read as U+FFFD. Through a Trex.Input that
/// maps a file, the masked bytes are written out as a byte[], exactly.
///
/// # Examples
/// 'mail bob@x.com now' | Protect-TrexText '\E:e' -Keep e:domain
/// 'card 4111 1111 1111 1111' | Protect-TrexText '\{creditcard}:c' -Keep c:last4
/// Protect-TrexText '\I' -Mask pseudonym -Path ./access.log -InPlace
/// Protect-TrexText '\I' -Mask pseudonym -Path ./access.log -Tail 50 -Follow
/// Protect-TrexText -Bytes 'key=[0-9a-f]+' -Path ./dump.bin -InPlace
#[cmdlet(verb = "Protect", noun = "TrexText", alias = "Protect-TxText", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/rewriting/#protect-trextext", supports_should_process, confirm_impact = "Medium", default_parameter_set = "Piped", output = ["System.String", "System.Byte[]"])]
#[derive(Default)]
pub struct ProtectTrexText {
    /// The pattern: TREX source text, or a Trex.Pattern.
    #[param(mandatory, position = 0)]
    pub pattern: PsObject,
    /// The text to mask; each string piped in is masked on its own.
    #[param(mandatory, set = "Text", attribute(type = "System.Management.Automation.AllowEmptyStringAttribute"))]
    pub input_object: PsString,
    /// A string piped in, read as the text -InputObject takes.
    #[param(mandatory, set = "Piped", value_from_pipeline, dont_show, allow_empty_string)]
    pub piped_line: String,
    /// A Trex.Input from New-TrexInput to mask, read in place as the string
    /// it was made from; each input piped in is masked on its own.
    #[param(mandatory, value_from_pipeline, set = "Input")]
    pub input: Option<PsProxy<crate::input::TrexInput>>,
    /// Files or directories to mask; wildcards expand.
    #[param(mandatory, set = "Path", supports_wildcards)]
    pub path: Vec<String>,
    /// Files or directories to mask, read as written, as Get-ChildItem pipes
    /// them.
    #[param(mandatory, set = "LiteralPath", literal_path)]
    pub literal_path: Vec<String>,
    /// A byte[] to mask, read as a file containing those bytes is read, its text
    /// written out as a string. Name this parameter: piping an array reads
    /// each byte as the text of a number.
    #[param(mandatory, set = "InputBytes", allow_empty_collection)]
    pub input_bytes: Option<Vec<u8>>,
    /// Reads the pattern given as text as a regular expression, which
    /// matches anywhere in the input and reads a file as its own bytes, a
    /// byte order mark among them, binary or not, at byte offsets.
    #[param]
    pub bytes: bool,
    /// With -Bytes, reads a file decoded, as the scan of a TREX pattern reads
    /// one, in place of its own bytes.
    #[param]
    pub decode: bool,
    /// The parts that stay readable, each as a saved name and a part of it:
    /// `card:last4`, `ip:octet1-2`, `e:domain`.
    #[param]
    pub keep: Vec<String>,
    /// What stands in for a masked character: one character, a token for
    /// each run, `shape`, or `pseudonym`; `*` when absent.
    #[param]
    pub mask: Option<String>,
    /// Writes each file that has a match back where it is.
    #[param(set = ["Path", "LiteralPath"])]
    pub in_place: bool,
    /// Writes the unified diff each file would take instead of its text.
    #[param(set = ["Path", "LiteralPath"])]
    pub diff: bool,
    /// Puts each masking to the person before it is written.
    #[param(set = ["Path", "LiteralPath"])]
    pub interactive: bool,
    /// Lists the position of each masking a template answer skipped, beside
    /// the count -Interactive always reports.
    #[param(set = ["Path", "LiteralPath"])]
    pub show_skipped: bool,
    /// Writes under each masking -Interactive asks about what a scan's
    /// explanation says about its match.
    #[param(set = ["Path", "LiteralPath"])]
    pub explain: bool,
    /// Lines of context around each change in a diff; 3 when absent.
    #[param(set = ["Path", "LiteralPath"])]
    pub context: Option<u32>,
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
    /// Masks the first this many lines of each input, or records of -Record,
    /// reading a file no further.
    #[param(alias = ["First"])]
    pub head: Option<u32>,
    /// Masks the last this many lines of each input, or records of -Record,
    /// reading a file backward from its end.
    #[param(alias = ["Last"])]
    pub tail: Option<u32>,
    /// Masks a range of lines, or records of -Record, counted from one:
    /// `"100..200"`, `"100.."`, `"..200"`, `"7"`, or PowerShell's `100..200`.
    #[param]
    pub lines: Option<PsObject>,
    /// What -Head, -Tail and -Lines count: a line when absent, or a unit
    /// Find-TrexRecord reads, such as `paragraph` or `block`.
    #[param]
    pub record: Option<String>,
    /// Writes a file's masked text as it grows, a line at a time, after its
    /// tail, its open range or the whole of it, until the pipeline is
    /// stopped.
    #[param(alias = ["Wait"], set = ["Path", "LiteralPath"])]
    pub follow: bool,
    /// The atoms a source-text pattern is compiled against, in place of the
    /// session's.
    #[param]
    pub library: Option<PsProxy<TrexLibrary>>,
    compiled: Option<Compiled>,
    masking: Option<Masking>,
    part: Part,
    followed: Option<FollowedEdit>,
    searched: Searched,
}

/// What a redaction writes over each match, and the parts of it that stay
/// readable.
struct Masking {
    mask: trex::Mask,
    keeps: Vec<trex::Keep>,
    /// For each kept part, whether a warning named a value that does not have
    /// it.
    warned: Vec<bool>,
    /// Whether a warning said that the text inside quotes is not searched.
    unsearched_said: bool,
}

impl Masking {
    /// The edits that mask the matches of `text`, those inside quoted strings
    /// among them, a pseudonym naming a declared kind by its declaration. A
    /// warning, given once, names a condition for which the strings are not
    /// searched.
    fn edits(&mut self, ps: &Pipeline<'_>, c: &Compiled, text: Text<'_>) -> PsResult<Vec<trex::files::Edit>> {
        c.refuse_split(text.bytes, text.offsets)?;
        if !self.unsearched_said
            && let Some(condition) = trex::quoted::not_searched(&c.inner, text.bytes)
        {
            self.unsearched_said = true;
            ps.warning(&format!(
                "{condition} compares with the rest of the input, so the text inside quotes is not searched; without this condition it is"
            ))?;
        }
        let found = trex::quoted::with_matches_in_strings(&c.inner, text.bytes, &c.shapes, c.found(text.bytes));
        self.edits_of(ps, c, text.bytes, &found)
    }

    /// The edits that mask `found`, with a warning for each kept part, given
    /// once, where a value does not have it.
    fn edits_of(
        &mut self,
        ps: &Pipeline<'_>,
        c: &Compiled,
        bytes: &[u8],
        found: &[trex::Match],
    ) -> PsResult<Vec<trex::files::Edit>> {
        for (keep, warned) in self.keeps.iter().zip(&mut self.warned) {
            if !*warned && keep.misfits(found, bytes) > 0 {
                *warned = true;
                ps.warning(&format!(
                    "-Keep {}: a value does not have this part, so all of the value is masked",
                    keep.written()
                ))?;
            }
        }
        Ok(trex::redactions_with_shapes(bytes, found, &self.keeps, &mut self.mask, &c.inner, &c.shapes))
    }
}

impl Cmdlet for ProtectTrexText {
    fn begin(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let asked = raw_read_of(self.bytes, self.decode, &self.library)?;
        let c = pattern_arg(ps, &self.pattern, &self.library, asked)?;
        let joined = self.keep.join(",");
        let keeps = trex::Keep::parse_list_of_kinds(&joined, &c.inner.capture_kinds())
            .map_err(|e| arg_err("TrexKeepError", format!("-Keep error at byte {}: {}", e.pos, e.msg)))?;
        let mask = match &self.mask {
            Some(m) => m.clone(),
            None => "*".to_string(),
        };
        let mask = trex::Mask::parse(&mask).map_err(|e| arg_err("TrexMaskError", e))?;
        self.masking = Some(Masking { mask, warned: vec![false; keeps.len()], keeps, unsearched_said: false });
        let out = file_out(self.in_place, self.diff, self.interactive, self.show_skipped, self.explain)?;
        self.part = Part::of(self.head, self.tail, &self.lines, &self.record)?.under(c.raw_read);
        if self.follow {
            self.part.check_follow(out, "masked")?;
        }
        self.compiled = Some(c);
        Ok(())
    }

    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let (Some(c), Some(masking)) = (&self.compiled, &mut self.masking) else {
            return Err(arg_err("TrexNoPattern", "the pattern was not compiled"));
        };
        if let Some(array) = &self.input_bytes {
            let Some(read) = self.part.of_array(array, self.binary)? else {
                return ps.warning(&crate::common::binary_notice("-InputBytes"));
            };
            let edits = masking.edits(ps, c, Text::of(&read))?;
            return ps.write(String::from_utf8_lossy(&splice(&read.bytes, &edits)).into_owned());
        }
        if self.path.is_empty() && self.literal_path.is_empty() {
            let read = self.part.of_given(crate::remembered::Handed::of(&self.input_object, &self.piped_line), &self.input)?;
            let edits = masking.edits(ps, c, Text::of(&read))?;
            return written_out(ps, &read, splice(&read.bytes, &edits));
        }
        let out = file_out(self.in_place, self.diff, self.interactive, self.show_skipped, self.explain)?;
        let context = self.context.map_or(3, |n| n as usize);
        let reading =
            Reading::of(&self.path, &self.literal_path, self.hidden, self.no_ignore, self.no_open, self.binary, &self.part, false);
        if self.follow {
            let mut edits = |held: &[u8], found: &[trex::Match]| masking.edits_of(ps, c, held, found);
            let edits = &mut Edits::Redaction(&mut edits);
            let started = start_following(ps, &reading, self.followed.is_some(), c, None, edits)?;
            if started.is_some() {
                self.followed = started;
            }
            return Ok(());
        }
        let mut edits_of = |text: Text<'_>| masking.edits(ps, c, text);
        let explain = |text: &[u8], start: usize, end: usize| {
            let found_in = trex::quoted::text_around(text, start, end);
            let (start, end) = (start - found_in.start, end - found_in.start);
            explanation_lines(c, &text[found_in], start, end, "the redaction's own scan")
        };
        self.searched.add(over_files(ps, &reading, out, context, "Mask", &mut edits_of, &explain)?);
        Ok(())
    }

    fn end(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        crate::notes::write(ps)?;
        self.searched.warn_unmatched(ps)?;
        let Some(mut followed) = self.followed.take() else {
            return Ok(());
        };
        let (Some(c), Some(masking)) = (&self.compiled, &mut self.masking) else {
            return Err(arg_err("TrexNoPattern", "the pattern was not compiled"));
        };
        let mut edits = |held: &[u8], found: &[trex::Match]| masking.edits_of(ps, c, held, found);
        follow_on(ps, &mut followed, c, None, false, &mut Edits::Redaction(&mut edits))
    }
}
