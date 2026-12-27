//! An input read as it arrives: a file followed as it grows, the part read
//! and every byte the file gains after it scanned as one stream, or the
//! strings piped into Select-TrexMatch, scanned as the lines of one input.
//! For Select-TrexMatch each match is handed back once nothing that arrives
//! later can change it, placed at the input's own line, byte offset and
//! UTF-16 offset, or under a raw search of a file at its byte offset; for
//! Edit-TrexText and Protect-TrexText -Follow each line of the rewritten text
//! is, as a string.

use std::path::PathBuf;

use pwrs::prelude::*;
use trex::files::ReadAs;

use crate::common::OffsetUnit;
use crate::matching::Scanning;
use crate::pattern::Compiled;
use crate::window::Read;

/// The matches a followed file settled at once: the text they were found
/// in, placed as the file places it, and each match with the member of a set
/// that made it.
pub(crate) struct Batch {
    pub(crate) read: Read,
    pub(crate) found: Vec<(Option<usize>, trex::Match)>,
}

/// What a file gained, as what follows it reads it: `incoming` decoded as
/// its opening declared, unless a raw search reads the file's own bytes. A
/// character cut between two pieces waits in `decoder` until the rest arrives.
pub(crate) fn gained(incoming: &[u8], raw: Option<ReadAs>, decoder: &mut trex::encoding::Incremental) -> Vec<u8> {
    if raw == Some(ReadAs::Bytes) { incoming.to_vec() } else { decoder.decode_whole(incoming) }
}

/// One file -Follow scans as it grows, or the one input strings piped in
/// make, which has no path.
pub(crate) struct FollowedScan {
    pub(crate) path: PathBuf,
    pub(crate) shown: String,
    /// Where following the file picks up: the end of the part read.
    offset: usize,
    decoder: trex::encoding::Incremental,
    stream: trex::HeldStream,
    /// How a raw search reads the file, `None` for token patterns.
    raw: Option<ReadAs>,
    /// What the input's offsets count.
    offsets: OffsetUnit,
    /// How many of those units of the file come up to what has been pushed.
    units_through: usize,
    /// How many matches have been written, for -MaxCount.
    pub(crate) written: usize,
    /// Which members of a set have written a match, for -SingleMatch.
    pub(crate) members_seen: Vec<bool>,
}

impl FollowedScan {
    /// The file at `path` scanned from `read`, the part of it read, which is
    /// pushed with [`Self::push_text`], on, what it gains read as `raw` says.
    pub(crate) fn new(
        path: PathBuf,
        shown: String,
        read: &Read,
        sc: &Scanning,
        raw: Option<ReadAs>,
    ) -> PsResult<FollowedScan> {
        let members = match sc {
            Scanning::One(_) => 1,
            Scanning::Set(set) => set.len(),
        };
        Ok(FollowedScan {
            path,
            shown,
            offset: read.input_len,
            decoder: trex::encoding::Incremental::resuming(read.encoding, read.input_len),
            stream: trex::HeldStream::new(stream_scanner(sc), read.base()?, read.line_base),
            raw,
            offsets: read.offsets,
            units_through: read.units_ahead()?,
            written: 0,
            members_seen: vec![false; members],
        })
    }

    /// Where following the file picks up.
    pub(crate) fn offset(&self) -> usize {
        self.offset
    }

    /// Scan `text`, the file's next whole characters, or the next of its bytes
    /// for a raw search of them, and the matches it settles.
    pub(crate) fn push_text(&mut self, text: &[u8], sc: &Scanning) -> Option<Batch> {
        self.units_through += self.offsets.count_lossy(text);
        let committed = self.stream.push(text);
        let held = self.stream.held().to_vec();
        batch_of(committed, held, self.stream.base(), self.stream.lines_before(), self.units_through, self.offsets, sc)
    }

    /// Scan `bytes`, what the file gained, read as [`gained`] reads it, and
    /// the matches they settle.
    pub(crate) fn push_bytes(&mut self, bytes: &[u8], sc: &Scanning) -> Option<Batch> {
        let text = gained(bytes, self.raw, &mut self.decoder);
        self.push_text(&text, sc)
    }

    /// The input ended: the matches its stream held until then, the stream
    /// left empty.
    pub(crate) fn finish(&mut self, sc: &Scanning) -> Option<Batch> {
        let fresh = trex::HeldStream::new(stream_scanner(sc), 0, Some(0));
        let ended = std::mem::replace(&mut self.stream, fresh).finish();
        batch_of(ended.matches, ended.held, ended.base, ended.lines_before, self.units_through, self.offsets, sc)
    }

    /// The file was truncated, replaced or removed: the matches in what was
    /// left of its text, and the stream begun again at the start of the file
    /// now under its name.
    pub(crate) fn restart(&mut self, sc: &Scanning) -> Vec<Batch> {
        let cut_short = std::mem::replace(&mut self.decoder, trex::encoding::Incremental::from_start()).finish();
        let mut batches: Vec<Batch> = self.push_text(&cut_short, sc).into_iter().collect();
        batches.extend(self.finish(sc));
        self.units_through = 0;
        batches
    }
}

/// The edits a followed rewrite makes at the matches a push committed: from
/// the text held, the committed spans over it, and the units of the file
/// ahead of the held text where they are counted, to edits of the held text.
pub(crate) type EditsAt<'a> =
    dyn FnMut(&[u8], &[trex::Span], Option<usize>) -> PsResult<Vec<trex::files::Edit>> + 'a;

/// The edits a followed redaction makes at the matches a push settled, those
/// inside quoted strings among them: from the text held and the matches in it,
/// to edits of the held text.
pub(crate) type MatchEdits<'a> = dyn FnMut(&[u8], &[trex::Match]) -> PsResult<Vec<trex::files::Edit>> + 'a;

/// How -Follow edits a file.
pub(crate) enum Edits<'e, 'f> {
    Rewrite(&'e mut EditsAt<'f>),
    Redaction(&'e mut MatchEdits<'f>),
}

/// The error of a -Follow for which `why` says what needs the whole input.
pub(crate) fn no_follow(why: &str) -> PsError {
    PsError::new(ErrorCategory::InvalidOperation, "TrexFollow", format!("{why}, and a followed file has no end; run it without -Follow"))
        .with_exception("System.InvalidOperationException")
        .terminating()
}

/// One file -Follow rewrites as it grows, which writes the rewritten text a
/// line at a time: each line once nothing that arrives later can change it.
pub(crate) struct FollowedEdit {
    pub(crate) path: PathBuf,
    pub(crate) shown: String,
    /// Where following the file picks up: the end of the part read.
    offset: usize,
    decoder: trex::encoding::Incremental,
    /// The file's text edited as it arrives, its offsets counted from the
    /// part read, and the matches edited, which -MaxCount caps.
    stream: trex::EditStream,
    /// How a raw search reads the file, `None` for a token pattern.
    raw: Option<ReadAs>,
    /// What the file's offsets count.
    offsets: OffsetUnit,
    /// How many of those units of the file come up to what has been pushed,
    /// where the part read had those ahead of it counted.
    units_through: Option<usize>,
    /// The rewritten bytes of a line whose end has not arrived.
    pending: Vec<u8>,
}

impl FollowedEdit {
    /// The file at `path` rewritten for `c` from `read`, the part of it read,
    /// which is pushed with [`Self::push_text`], on.
    pub(crate) fn new(path: PathBuf, shown: String, read: &Read, c: &Compiled) -> FollowedEdit {
        FollowedEdit {
            path,
            shown,
            offset: read.input_len,
            decoder: trex::encoding::Incremental::resuming(read.encoding, read.input_len),
            // The stream's offsets only say how far it has written, so they
            // count from the part read; the edits place a match by its units.
            stream: trex::EditStream::new(edit_scanner(c), 0, 0),
            raw: c.raw_read,
            offsets: read.offsets,
            units_through: read.unit_base,
            pending: Vec::new(),
        }
    }

    /// Where following the file picks up.
    pub(crate) fn offset(&self) -> usize {
        self.offset
    }

    /// Edit `text`, the file's next text, a rewrite replacing no more than
    /// `limit` matches in all: the lines it completes.
    pub(crate) fn push_text(
        &mut self,
        text: &[u8],
        limit: Option<usize>,
        edits: &mut Edits<'_, '_>,
    ) -> PsResult<Vec<String>> {
        let offsets = self.offsets;
        if let Some(units) = self.units_through.as_mut() {
            *units += offsets.count_lossy(text);
        }
        let units_through = self.units_through;
        let out = match edits {
            Edits::Rewrite(edits) => {
                let mut placed = |held: &[u8], _base: usize, spans: &[trex::Span]| {
                    edits(held, spans, units_through.map(|u| u - offsets.count_lossy(held)))
                };
                self.stream.push(text, limit, &mut placed)?
            }
            Edits::Redaction(edits) => self.stream.push_with_strings(text, &mut **edits)?,
        };
        Ok(self.lines_of(&out))
    }

    /// Edit `bytes`, what the file gained, read as [`gained`] reads it.
    pub(crate) fn push_bytes(
        &mut self,
        bytes: &[u8],
        limit: Option<usize>,
        edits: &mut Edits<'_, '_>,
    ) -> PsResult<Vec<String>> {
        let text = gained(bytes, self.raw, &mut self.decoder);
        self.push_text(&text, limit, edits)
    }

    /// The file was truncated, replaced or removed: the rest of its text
    /// rewritten, every line of it, the last whether or not its end arrived,
    /// and the stream begun again at the start of the file now under its
    /// name. That file is a new input, whose -MaxCount
    /// count starts again unless `keep_count` carries the old one's on.
    pub(crate) fn restart(
        &mut self,
        c: &Compiled,
        limit: Option<usize>,
        keep_count: bool,
        edits: &mut Edits<'_, '_>,
    ) -> PsResult<Vec<String>> {
        let cut_short = std::mem::replace(&mut self.decoder, trex::encoding::Incremental::from_start()).finish();
        let mut lines = self.push_text(&cut_short, limit, edits)?;
        let offsets = self.offsets;
        let units_through = self.units_through;
        let ended = std::mem::replace(&mut self.stream, trex::EditStream::new(edit_scanner(c), 0, 0));
        let (out, edited) = match edits {
            Edits::Rewrite(edits) => {
                let mut placed = |held: &[u8], _base: usize, spans: &[trex::Span]| {
                    edits(held, spans, units_through.map(|u| u - offsets.count_lossy(held)))
                };
                ended.finish(limit, &mut placed)?
            }
            Edits::Redaction(edits) => (ended.finish_with_strings(&mut **edits)?, 0),
        };
        if keep_count {
            self.stream = trex::EditStream::new(edit_scanner(c), 0, edited);
        }
        lines.extend(self.lines_of(&out));
        if !self.pending.is_empty() {
            let last = std::mem::take(&mut self.pending);
            lines.push(line_of(&last));
        }
        self.units_through = self.units_through.map(|_| 0);
        Ok(lines)
    }

    /// The lines `out`, the next of the rewritten text, completes, each
    /// without its ending; a line whose end has not arrived is kept for the
    /// next.
    fn lines_of(&mut self, out: &[u8]) -> Vec<String> {
        self.pending.extend_from_slice(out);
        let Some(last) = self.pending.iter().rposition(|&b| b == b'\n') else {
            return Vec::new();
        };
        let done: Vec<u8> = self.pending.drain(..=last).collect();
        done[..last].split(|&b| b == b'\n').map(line_of).collect()
    }
}

/// A line of rewritten text as a string, without the carriage return a CRLF
/// file ends it with, a byte that is not text read as U+FFFD.
fn line_of(line: &[u8]) -> String {
    String::from_utf8_lossy(line.strip_suffix(b"\r").unwrap_or(line)).into_owned()
}

/// The stream scanner a followed rewrite runs: the pattern under its
/// declarations.
fn edit_scanner(c: &Compiled) -> trex::StreamScanner {
    trex::StreamScanner::with_shapes(c.inner.clone(), c.shapes.clone())
}

/// The stream scanner a followed file is scanned by: the one pattern under
/// its declarations, or the set.
fn stream_scanner(sc: &Scanning) -> trex::StreamScanner {
    match sc {
        Scanning::One(c) => trex::StreamScanner::with_shapes(c.inner.clone(), c.shapes.clone()),
        Scanning::Set(set) => trex::StreamScanner::over_set((**set).clone()),
    }
}

/// `committed`, spans over `held` with the member that made each, as a
/// batch: the held text placed at `base`, after `lines_before` lines and
/// before whatever of the `units_through` units of `offsets` the held text
/// does not make up, and each span's registers resolved over it.
fn batch_of(
    committed: Vec<(usize, trex::Span)>,
    held: Vec<u8>,
    base: usize,
    lines_before: Option<usize>,
    units_through: usize,
    offsets: OffsetUnit,
    sc: &Scanning,
) -> Option<Batch> {
    if committed.is_empty() {
        return None;
    }
    let units_ahead = units_through - offsets.count_lossy(&held);
    let mut found: Vec<(Option<usize>, trex::Match)> = Vec::with_capacity(committed.len());
    match sc {
        Scanning::One(c) => {
            let spans: Vec<trex::Span> = committed.iter().map(|&(_, s)| s).collect();
            let resolved = trex::captures_with_shapes_and_lists(&c.inner, &held, &c.shapes, &spans);
            found.extend(resolved.into_iter().map(|m| (None, m)));
        }
        Scanning::Set(set) => {
            let mut members: Vec<usize> = committed.iter().map(|&(member, _)| member).collect();
            members.sort_unstable();
            members.dedup();
            let mut placed: Vec<(usize, usize, trex::Match)> = Vec::with_capacity(committed.len());
            for member in members {
                let at: Vec<usize> = (0..committed.len()).filter(|&k| committed[k].0 == member).collect();
                let spans: Vec<trex::Span> = at.iter().map(|&k| committed[k].1).collect();
                let pattern = &set.patterns()[member];
                let resolved = trex::captures_with_shapes_and_lists(pattern, &held, set.shapes(), &spans);
                placed.extend(at.into_iter().zip(resolved).map(|(k, m)| (k, member, m)));
            }
            placed.sort_by_key(|&(k, _, _)| k);
            found.extend(placed.into_iter().map(|(_, member, m)| (Some(member), m)));
        }
    }
    let end = base + held.len();
    let read = Read {
        bytes: crate::window::Lent::Own(held),
        byte_base: Some(base),
        line_base: lines_before,
        unit_base: Some(units_ahead),
        offsets,
        input_len: end,
        encoding: trex::encoding::Encoding::Utf8,
    };
    Some(Batch { read, found })
}
