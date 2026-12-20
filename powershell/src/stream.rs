//! Scanning input that arrives in pieces. A stream scanner takes each chunk
//! as it comes and hands back the matches no later chunk can change, then
//! at the end the rest, so the matches over a stream are the ones a scan of
//! the whole input finds, with only the undecided tail of the stream kept.
//!
//! A chunk is a string or a byte[]. Under -Bytes the scanner runs raw searches:
//! byte[] chunks are read as they are, at byte offsets, and string chunks at
//! UTF-16 offsets, so one scanner takes one kind. A token scanner decodes a
//! byte[] as a file is decoded, and takes either.

use pwrs::prelude::*;

use crate::common::{OffsetUnit, Offsets, arg_err, exact_bytes, inside_character, over_text, parse_err, split_character};
use crate::pattern::Given;

/// One match a stream scanner committed.
#[psclass(name = "Trex.StreamMatch", columns = ["Start", "Length", "Text", "Pattern"])]
#[derive(Clone, Default)]
pub struct TrexStreamMatch {
    /// Where the match starts in the whole stream, in UTF-16 code units, or
    /// in bytes where -Bytes read byte[] chunks.
    pub start: i64,
    /// How many of those units it spans.
    pub length: i64,
    /// The matched text. A byte that is not text reads as U+FFFD.
    pub text: String,
    /// The matched bytes, as a byte[], under -Bytes; `$null` otherwise.
    pub bytes: PsObject,
    /// The pattern of a set that made the match, as it was given; empty for
    /// a scanner of one pattern.
    pub pattern: String,
}

/// A scan fed a stream a chunk at a time.
#[psclass(name = "Trex.StreamScanner", mode = proxy)]
pub struct TrexStreamScanner {
    /// The patterns scanned, as given, one per line.
    pub source: String,
    #[psfield(skip)]
    scanner: Option<trex::streaming::StreamScanner>,
    #[psfield(skip)]
    names: Vec<String>,
    #[psfield(skip)]
    held: Vec<u8>,
    #[psfield(skip)]
    held_at: usize,
    #[psfield(skip)]
    units_at: i64,
    /// Whether the patterns are raw searches.
    #[psfield(skip)]
    raw: bool,
    /// What the stream's offsets count, which the first chunk decides.
    #[psfield(skip)]
    offsets: Option<OffsetUnit>,
    /// What a token scanner decodes a byte[] chunk with.
    #[psfield(skip)]
    decoder: trex::encoding::Incremental,
    /// The opening bytes of a character a byte[] chunk ended inside, held
    /// until the rest arrives.
    #[psfield(skip)]
    carry: Vec<u8>,
}

impl TrexStreamScanner {
    /// A scanner of `patterns`, each compiled with the atoms TREX ships, or
    /// under `raw` as a raw search: one pattern alone, or several as one set
    /// whose every match names its member.
    fn over(patterns: &[String], raw: bool) -> PsResult<Self> {
        let mut compiled = Vec::with_capacity(patterns.len());
        for source in patterns {
            let parsed = if raw { trex::parse_bytes(source) } else { trex::parse(source) };
            compiled.push(over_text(parsed.map_err(|e| parse_err(source, &e))?)?);
        }
        let scanner = match compiled.len() {
            0 => return Err(arg_err("TrexNoPattern", "a pattern is required")),
            1 => trex::streaming::StreamScanner::new(compiled.remove(0)),
            _ => trex::streaming::StreamScanner::over_set(trex::PatternSet::named(compiled, patterns.to_vec())),
        };
        Ok(TrexStreamScanner {
            source: patterns.join("\n"),
            scanner: Some(scanner),
            names: if patterns.len() > 1 { patterns.to_vec() } else { Vec::new() },
            held: Vec::new(),
            held_at: 0,
            units_at: 0,
            raw,
            offsets: None,
            decoder: trex::encoding::Incremental::from_start(),
            carry: Vec::new(),
        })
    }

    /// The matches `found` as the module writes them; then the held bytes
    /// before `cut`, which no later match can reach, are let go. A raw
    /// search's match of string chunks that starts or ends inside a character
    /// is refused, as a scan refuses one.
    fn committed(&mut self, found: Vec<(usize, trex::Span)>, cut: usize) -> PsResult<Vec<TrexStreamMatch>> {
        let unit = self.offsets.unwrap_or(OffsetUnit::Utf16);
        let mut units = Offsets::new(&self.held, unit);
        let mut out = Vec::with_capacity(found.len());
        for (member, span) in found {
            let (s, e) = (span.start() - self.held_at, span.end() - self.held_at);
            if self.raw
                && unit != OffsetUnit::Bytes
                && (inside_character(&self.held, s) || inside_character(&self.held, e))
            {
                return Err(split_character());
            }
            let (us, ue) = (units.at(s), units.at(e));
            out.push(TrexStreamMatch {
                start: self.units_at + us as i64,
                length: (ue - us) as i64,
                text: String::from_utf8_lossy(&self.held[s..e]).into_owned(),
                bytes: exact_bytes(self.raw, &self.held[s..e])?,
                pattern: match self.names.get(member) {
                    Some(name) => name.clone(),
                    None => String::new(),
                },
            });
        }
        let released = cut.saturating_sub(self.held_at).min(self.held.len());
        self.units_at += units.at(released) as i64;
        self.held.drain(..released);
        self.held_at += released;
        Ok(out)
    }

    /// Whether a chunk whose offsets count `unit` belongs in this stream, the
    /// first chunk deciding what its offsets count.
    fn counting(&mut self, unit: OffsetUnit) -> PsResult<()> {
        match self.offsets {
            Some(held) if held != unit => Err(PsError::new(
                ErrorCategory::InvalidOperation,
                "TrexStreamChunk",
                "a raw scanner's offsets count UTF-16 code units over strings and bytes over a byte[], and one stream counts one; feed it one kind of chunk",
            )
            .with_exception("System.InvalidOperationException")),
            _ => {
                self.offsets = Some(unit);
                Ok(())
            }
        }
    }

    /// `chunk` as this stream reads it: a string's bytes, and a byte[] as a
    /// raw search reads it or decoded as a file is. A `Trex.Input` is
    /// refused: it holds a whole text with the readings kept of it, where a
    /// chunk is a piece of a stream, and read as a string it would be its
    /// name.
    fn read_chunk(&mut self, chunk: &PsObject) -> PsResult<Vec<u8>> {
        match Given::of(chunk)? {
            Given::Text(text) => {
                self.counting(OffsetUnit::Utf16)?;
                Ok(text.into_bytes())
            }
            Given::Input(_) => Err(arg_err(
                "TrexStreamChunk",
                "a stream reads a string or a byte[] as a chunk, and was handed a Trex.Input, which holds a whole text; push the string the input was made from",
            )),
            Given::Array(bytes) if self.raw => {
                self.counting(OffsetUnit::Bytes)?;
                Ok(bytes)
            }
            Given::Array(bytes) => {
                self.counting(OffsetUnit::Utf16)?;
                Ok(crate::follow::gained(&bytes, None, &mut self.decoder, &mut self.carry))
            }
        }
    }

    fn finished() -> PsError {
        PsError::new(ErrorCategory::InvalidOperation, "TrexStreamFinished", "the stream is finished; begin another scanner")
            .with_exception("System.ObjectDisposedException")
    }
}

#[psmethods]
impl TrexStreamScanner {
    /// A scanner of one pattern, compiled with the atoms TREX ships;
    /// New-TrexStreamScanner takes several as a set.
    pub fn new(pattern: String) -> PsResult<Self> {
        TrexStreamScanner::over(&[pattern], false)
    }

    /// Feeds the next chunk of the stream, a string or a byte[], and gives
    /// back the matches no later chunk can change.
    pub fn push(&mut self, chunk: PsObject) -> PsResult<Vec<TrexStreamMatch>> {
        if self.scanner.is_none() {
            return Err(TrexStreamScanner::finished());
        }
        let bytes = self.read_chunk(&chunk)?;
        let Some(scanner) = self.scanner.as_mut() else {
            return Err(TrexStreamScanner::finished());
        };
        self.held.extend_from_slice(&bytes);
        scanner.push(&bytes);
        let found = scanner.drain_committed_with_members();
        let cut = scanner.base();
        self.committed(found, cut)
    }

    /// Ends the stream and gives back every match not given yet.
    pub fn finish(&mut self) -> PsResult<Vec<TrexStreamMatch>> {
        let Some(mut scanner) = self.scanner.take() else {
            return Err(TrexStreamScanner::finished());
        };
        // A character a byte[] chunk ended inside and no chunk finished is
        // what a file cut there would contain.
        if !self.carry.is_empty() {
            let cut_short = String::from_utf8_lossy(&std::mem::take(&mut self.carry)).into_owned();
            self.held.extend_from_slice(cut_short.as_bytes());
            scanner.push(cut_short.as_bytes());
        }
        let found = scanner.finish_with_members();
        self.committed(found, usize::MAX)
    }
}

/// Begins a scan of input that arrives in pieces: a Trex.StreamScanner
/// whose Push method takes each chunk and gives back the matches no later
/// chunk can change, and whose Finish method gives back the rest.
///
/// The matches over the whole stream are the ones Select-TrexMatch finds in
/// it at once, each at its offset into the whole stream in UTF-16 code
/// units, and the scanner keeps only the part of the stream a match may
/// still reach. Several patterns scan as one set, each match naming its
/// pattern. The patterns are compiled with the atoms TREX ships, since the
/// stream is lexed as it arrives, with no declarations in force.
///
/// A chunk is a string, or a byte[] decoded as a file is. -Bytes makes a
/// scanner of raw searches: a byte[] chunk is read as it is, at byte offsets,
/// each match's Bytes with its bytes, and one scanner takes strings or
/// byte[] chunks, not both.
///
/// # Examples
/// $s = New-TrexStreamScanner '\E'
/// Get-Content ./big.log -ReadCount 1000 | ForEach-Object { $s.Push(($_ -join "`n") + "`n") }
/// $s.Finish()
/// $raw = New-TrexStreamScanner -Bytes '\xFF\xD8\xFF'
/// $raw.Push([IO.File]::ReadAllBytes('./part1.bin'))
#[cmdlet(verb = "New", noun = "TrexStreamScanner", alias = "New-TxStreamScanner", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/streams/#new-trexstreamscanner", output = ["Trex.StreamScanner"])]
#[derive(Default)]
pub struct NewTrexStreamScanner {
    /// The patterns to scan for, as TREX source text; several scan as one
    /// set.
    #[param(mandatory, position = 0)]
    pub pattern: Vec<String>,
    /// Reads each pattern as a raw search: a byte-pattern matched anywhere in
    /// the stream, with no token kinds.
    #[param]
    pub bytes: bool,
}

impl Cmdlet for NewTrexStreamScanner {
    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        ps.write(TrexStreamScanner::over(&self.pattern, self.bytes)?)
    }
}
