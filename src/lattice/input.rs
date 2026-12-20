//! An input and its lattice: the readings TREX keeps of it.
//!
//! A reading is what TREX works out about an input: its byte cuts, the token
//! reading of its lines, where the lexer can start in each chunk, and the lex a
//! scan made. An [`Input`] keeps each one
//! in its [`Lattice`] the first time an operation asks for it, so a later
//! operation on the same input reuses it instead of reading the input again.
//! Readings are kept within the process's memory limit
//! ([`crate::lattice::memory`]). A reading that does not fit, or that was
//! dropped to make room, is made for the operation that asks for it. A reading
//! is the same whether or not it was kept.
//!
//! A reading made elsewhere, by the device or by threads that give way to an
//! ask, is kept with the lattice's keep methods, such as [`Lattice::keep_cuts`],
//! [`Lattice::keep_sketch`] and [`Lattice::keep_line_tokens`]. A caller that
//! answers from kept readings before it has the bytes reads them through
//! [`Lattice::kept`].

// Each read of a kept cell is unsafe: `Kept::get` is sound only with a guard of
// the readers the cell's dropped readings go into. Every cell here belongs to a
// `Lattice`, and every guard it is read with is that lattice's own, from
// `Lattice::read` or `self.readers.read()`.
#![allow(unsafe_code)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use crate::byte_search::GramSketch;
use crate::kind_route::KindRuns;
use crate::lattice::kept::{Kept, Readers, Reading};
use crate::lattice::key::{ContentKey, Digest};
use crate::lattice::memory::{Accountant, PROCESS};
use crate::lattice::restarts::Restarts;
use crate::lattice::tokens::{self, TokenPresence};
use crate::lattice::words::{self, WordPresence};
use crate::lattice::{Cut, Feeds, FirstNul, Monoid, Present, Pyramid, Utf8Edges, Utf16Units, per_chunk};
use crate::lexer::Significant;
use crate::set_once::SetOnce;
use crate::token::Token;

/// The significant parts of a lex that a lattice keeps. When the lattice lets
/// them go, they go back to the lexer's held workspace on the thread that lets
/// them go, where it has no parts, so that thread's next lex writes into their
/// pages rather than into fresh ones.
struct KeptParts(Vec<Significant>);

impl Drop for KeptParts {
    fn drop(&mut self) {
        crate::parallel_lex::give_back_parts(std::mem::take(&mut self.0));
    }
}

/// How many bytes the significant parts of a lex take: each part's two arrays
/// at their capacity, and the array of parts at its capacity.
fn parts_bytes(parts: &Vec<Significant>) -> usize {
    parts.capacity() * std::mem::size_of::<Significant>() + parts.iter().map(|part| (part.kinds.capacity() << 2) + (part.spans.capacity() << 3)).sum::<usize>()
}

/// How many bytes the tokens of a lex take: the vector at its capacity.
fn tokens_bytes(tokens: &Vec<Token>) -> usize {
    tokens.capacity() * std::mem::size_of::<Token>()
}

/// `tokens` as a lattice keeps them, their significant ones not yet counted.
fn kept_tokens(tokens: Vec<Token>) -> KeptTokens {
    KeptTokens { tokens, significant: AtomicUsize::new(NOT_COUNTED) }
}

/// What a [`KeptTokens`] has for its count of significant tokens until they are
/// counted. No lex has that many tokens.
const NOT_COUNTED: usize = usize::MAX;

/// Every token of an input's whole default lex, and how many of them are
/// significant. The chunk route's prices read that count on every scan, and the
/// first to read it counts the tokens, so a scan that keeps a lex and asks no
/// price does not walk them. When the lattice lets them go, the tokens go back
/// to the lexer's held workspace on the thread that lets them go, where it has
/// no stream, as kept parts do.
struct KeptTokens {
    tokens: Vec<Token>,
    significant: AtomicUsize,
}

impl KeptTokens {
    /// How many of the tokens are significant, counted by the first call. Two
    /// threads that call it at once each count, and store the same number.
    fn significant(&self) -> usize {
        let read = self.significant.load(Ordering::Relaxed);
        if read != NOT_COUNTED {
            return read;
        }
        let counted = self.tokens.iter().filter(|token| token.is_significant()).count();
        self.significant.store(counted, Ordering::Relaxed);
        counted
    }
}

impl Drop for KeptTokens {
    fn drop(&mut self) {
        crate::parallel_lex::give_back_tokens(std::mem::take(&mut self.tokens));
    }
}

/// Bytes the memory limit admitted for a reading being made, given back when this
/// is dropped unless the reading was kept.
struct Admitted {
    accountant: &'static Accountant,
    bytes: usize,
    kept: bool,
}

impl Drop for Admitted {
    fn drop(&mut self) {
        if !self.kept {
            self.accountant.give_back(self.bytes);
        }
    }
}

/// An input's byte cuts: a pyramid of each over its whole chunks.
#[derive(Debug)]
pub struct ByteCuts {
    /// The line feeds of a span, behind an `Arc` so a search can share them.
    pub feeds: Arc<Pyramid<Feeds>>,
    /// Where a span's first NUL is.
    pub first_nul: Pyramid<FirstNul>,
    /// Which byte values a span contains.
    pub present: Pyramid<Present>,
    /// What a span does to a reader of UTF-8.
    pub utf8: Pyramid<Utf8Edges>,
}

/// The four byte cuts of one piece of an input, read together.
type Four = ((Feeds, FirstNul), (Present, Utf8Edges));

impl ByteCuts {
    /// Every byte cut of `bytes`, each whole chunk read once for all four, across
    /// the cores.
    #[must_use]
    pub fn of(bytes: &[u8]) -> ByteCuts {
        ByteCuts::split(&Pyramid::<Four>::of(bytes))
    }

    /// Every byte cut of `bytes` and the key of its bytes, each whole chunk read
    /// once for all of them, across the cores.
    #[must_use]
    pub fn with_key(bytes: &[u8]) -> (ByteCuts, ContentKey) {
        let read = per_chunk(bytes, |chunk| (Four::of(chunk), Digest::of(chunk)), (Four::identity(), Digest::default()));
        let (cuts, digests): (Vec<Four>, Vec<Digest>) = read.into_iter().unzip();
        (ByteCuts::split(&Pyramid::over(cuts)), ContentKey::of_digests(&digests, bytes))
    }

    /// The pyramid of each cut out of `all`, the pyramid of the four together.
    fn split(all: &Pyramid<Four>) -> ByteCuts {
        ByteCuts {
            feeds: Arc::new(all.map(|((feeds, _nul), _rest)| *feeds)),
            first_nul: all.map(|((_feeds, nul), _rest)| *nul),
            present: all.map(|(_lines, (present, _utf8))| *present),
            utf8: all.map(|(_lines, (_present, utf8))| *utf8),
        }
    }

    /// How many bytes the four pyramids take.
    #[must_use]
    pub fn size(&self) -> usize {
        self.feeds.size() + self.first_nul.size() + self.present.size() + self.utf8.size()
    }
}

/// The readings kept of one input. Each is made the first time it is asked
/// for, and kept if it fits the process's memory limit.
pub struct Lattice {
    /// The memory limit its readings count against.
    accountant: &'static Accountant,
    /// The operations reading it, and the readings dropped while they read.
    readers: Readers,
    /// When it was last read, on its accountant's clock.
    last_read: AtomicU64,
    /// Whether its accountant knows it keeps readings.
    noted: AtomicBool,
    /// Whether a whole lex of its input did not fit the memory limit.
    whole_lex_refused: AtomicBool,
    /// Whether a scan offered a whole lex of its input, kept or not.
    whole_lex_offered: AtomicBool,
    /// Whether a scan read its input by it.
    scanned: AtomicBool,
    /// Each byte cut in a cell of its own, so a cut is made only when an
    /// operation needs it.
    feeds: Kept<Arc<Pyramid<Feeds>>>,
    first_nul: Kept<Pyramid<FirstNul>>,
    present: Kept<Pyramid<Present>>,
    utf8: Kept<Pyramid<Utf8Edges>>,
    /// Which three-byte runs each slot of the input contains.
    sketch: Kept<GramSketch>,
    /// Which token kinds and texts the lines starting in each chunk contain,
    /// each line lexed alone, as a token search reads lines.
    lines: Kept<Pyramid<TokenPresence>>,
    /// Which of grep's word runs start in each chunk, as a search under `-w`
    /// reads a word.
    words: Kept<Pyramid<WordPresence>>,
    /// Which token kinds and texts start in each chunk, the whole input lexed
    /// at once, as a scan reads it.
    scans: Kept<Pyramid<TokenPresence>>,
    /// Where the lexer can start in each chunk.
    restarts: Kept<Restarts>,
    /// How many UTF-16 code units each chunk's text makes.
    units: Kept<Pyramid<Utf16Units>>,
    /// The significant parts of the input's whole default lex, as the
    /// single-pass engine read them.
    parts: Kept<KeptParts>,
    /// Every token of the input's whole default lex, as the set engine read
    /// them.
    tokens: Kept<KeptTokens>,
    /// A mark for each of those tokens and for the slices of those it reads
    /// whole, as the split's column reads a raw search: kept beside the
    /// tokens, made only where they are kept, and dropped with them.
    column: Kept<crate::split::Column>,
    /// The runs of the kinds of the input's whole default lex, each stretch of
    /// tokens of one kind in a row one run, as a scan of an open run read them,
    /// where they are long enough to keep; `None` kept where they are not, so
    /// they are counted once.
    runs: Kept<Option<KindRuns>>,
    /// The readings of the axes and of detection on the chunk grid.
    axes: crate::lattice::axes::Cells,
    /// The key of the input's bytes, which tells the bytes from which the
    /// readings were made apart from a buffer that changed since.
    key: Kept<ContentKey>,
    /// The readings of the input through each lens expression asked for.
    lenses: crate::lattice::lenses::Cells,
    /// What a time assertion read of the input as its stream: the units where
    /// its sub-pattern matches, and those units placed for a scanned input,
    /// kept so a later pattern naming the same bytes reads them again.
    time_units: Kept<Arc<crate::timeline::KeptUnits>>,
    time_placing: Kept<Arc<crate::timeline::KeptPlacing>>,
    /// The input's stamps in the order it writes them, read with one clock.
    event_times: Kept<Arc<crate::event_time::EventTimes>>,
    /// The input's lines read as records of fields under one orbit group.
    record_orbits: Kept<Arc<crate::record_orbit::GroupedRecords>>,
}

impl Default for Lattice {
    fn default() -> Self {
        Lattice::new()
    }
}

impl Lattice {
    /// A lattice with no reading kept, under the process's memory limit.
    #[must_use]
    pub fn new() -> Lattice {
        Lattice::new_in(&PROCESS)
    }

    /// A lattice with no reading kept, under `accountant`'s memory limit.
    pub(crate) fn new_in(accountant: &'static Accountant) -> Lattice {
        Lattice {
            accountant,
            readers: Readers::new(accountant.counter()),
            last_read: AtomicU64::new(0),
            noted: AtomicBool::new(false),
            whole_lex_refused: AtomicBool::new(false),
            whole_lex_offered: AtomicBool::new(false),
            scanned: AtomicBool::new(false),
            feeds: Kept::new(),
            first_nul: Kept::new(),
            present: Kept::new(),
            utf8: Kept::new(),
            sketch: Kept::new(),
            lines: Kept::new(),
            words: Kept::new(),
            scans: Kept::new(),
            restarts: Kept::new(),
            units: Kept::new(),
            parts: Kept::new(),
            tokens: Kept::new(),
            column: Kept::new(),
            runs: Kept::new(),
            axes: crate::lattice::axes::Cells::new(),
            key: Kept::new(),
            lenses: crate::lattice::lenses::Cells::new(),
            time_units: Kept::new(),
            time_placing: Kept::new(),
            event_times: Kept::new(),
            record_orbits: Kept::new(),
        }
    }

    /// A guard for an operation reading this lattice, stamped as its latest read.
    fn read(&self) -> Reading<'_> {
        self.last_read.store(self.accountant.tick(), Ordering::SeqCst);
        self.readers.read()
    }

    /// When it was last read, on its accountant's clock.
    pub(crate) fn last_read(&self) -> u64 {
        self.last_read.load(Ordering::SeqCst)
    }

    /// Whether it keeps any reading now.
    pub(crate) fn keeps_any(&self) -> bool {
        self.keeps() != Keeps::default()
    }

    /// Drop every reading it keeps, each freed once no operation reads it, and
    /// the notes of the scans that read it and of a whole lex offered or refused,
    /// which described the bytes as they were: whether any reading was kept.
    pub(crate) fn drop_all(&self) -> bool {
        self.whole_lex_refused.store(false, Ordering::Release);
        self.whole_lex_offered.store(false, Ordering::Release);
        self.scanned.store(false, Ordering::Release);
        let dropped = [
            self.feeds.drop_into(&self.readers),
            self.first_nul.drop_into(&self.readers),
            self.present.drop_into(&self.readers),
            self.utf8.drop_into(&self.readers),
            self.sketch.drop_into(&self.readers),
            self.lines.drop_into(&self.readers),
            self.words.drop_into(&self.readers),
            self.scans.drop_into(&self.readers),
            self.restarts.drop_into(&self.readers),
            self.units.drop_into(&self.readers),
            self.parts.drop_into(&self.readers),
            self.tokens.drop_into(&self.readers),
            self.column.drop_into(&self.readers),
            self.runs.drop_into(&self.readers),
            self.time_units.drop_into(&self.readers),
            self.time_placing.drop_into(&self.readers),
            self.event_times.drop_into(&self.readers),
            self.record_orbits.drop_into(&self.readers),
        ];
        let axes = self.axes.drop_into(&self.readers);
        let key = self.key.drop_into(&self.readers).is_some();
        let lenses = self.lenses.drop_into(&self.readers);
        dropped.iter().any(Option::is_some) || axes || key || lenses
    }

    /// Keep the value `make` makes, counted as `bytes`, in `cell` of this
    /// lattice, where no reading is kept there and it fits the memory limit.
    /// `make` runs only then. Returns whether it was kept.
    fn keep_made<T: Send + Sync + 'static>(self: &Arc<Self>, cell: &Kept<T>, bytes: usize, make: impl FnOnce() -> T) -> bool {
        if cell.is_kept() || !self.accountant.admit(bytes) {
            return false;
        }
        self.accountant.note(self, &self.noted);
        // The bytes go back unless the value is kept: where another keep came first,
        // and where `make` unwinds.
        let mut admitted = Admitted { accountant: self.accountant, bytes, kept: false };
        match cell.keep(make(), bytes) {
            Ok(()) => {
                admitted.kept = true;
                true
            }
            Err(raced) => {
                drop(raced);
                false
            }
        }
    }

    /// Keep `value`, counted as `bytes`, in `cell` of this lattice, where it
    /// fits the memory limit.
    ///
    /// # Errors
    ///
    /// `value` itself, given back, where it is not kept: it does not fit the
    /// memory limit, or a reading is kept in `cell` already.
    fn keep_in<T: Send + Sync + 'static>(self: &Arc<Self>, cell: &Kept<T>, value: T, bytes: usize) -> Result<(), T> {
        if !self.accountant.admit(bytes) {
            return Err(value);
        }
        self.accountant.note(self, &self.noted);
        match cell.keep(value, bytes) {
            Ok(()) => Ok(()),
            Err(value) => {
                self.accountant.give_back(bytes);
                Err(value)
            }
        }
    }

    /// Keep `cuts`, made elsewhere from this lattice's input. Each cut is
    /// kept where it fits the memory limit and no such cut is kept already.
    /// Returns whether all four were kept.
    pub fn keep_cuts(self: &Arc<Self>, cuts: ByteCuts) -> bool {
        let ByteCuts { feeds, first_nul, present, utf8 } = cuts;
        let (nul_bytes, present_bytes, utf8_bytes) = (first_nul.size(), present.size(), utf8.size());
        let kept = [
            self.keep_feeds(feeds).is_ok(),
            self.keep_in(&self.first_nul, first_nul, nul_bytes).is_ok(),
            self.keep_in(&self.present, present, present_bytes).is_ok(),
            self.keep_in(&self.utf8, utf8, utf8_bytes).is_ok(),
        ];
        kept.iter().all(|was| *was)
    }

    /// Keep `feeds`, the line feeds of each chunk of this lattice's input, made
    /// elsewhere.
    ///
    /// # Errors
    ///
    /// `feeds` itself, given back, where it is not kept: it does not fit the
    /// memory limit, or line feeds are kept already.
    pub fn keep_feeds(self: &Arc<Self>, feeds: Arc<Pyramid<Feeds>>) -> Result<(), Arc<Pyramid<Feeds>>> {
        let bytes = feeds.size();
        self.keep_in(&self.feeds, feeds, bytes)
    }

    /// Keep `sketch`, the trigram sketch of this lattice's input, made
    /// elsewhere.
    ///
    /// # Errors
    ///
    /// `sketch` itself, given back, where it is not kept: it does not fit the
    /// memory limit, or a sketch is kept already.
    pub fn keep_sketch(self: &Arc<Self>, sketch: GramSketch) -> Result<(), GramSketch> {
        let bytes = sketch.size();
        self.keep_in(&self.sketch, sketch, bytes)
    }

    /// Keep `reading`, the token reading of the lines of this lattice's input,
    /// made elsewhere.
    ///
    /// # Errors
    ///
    /// `reading` itself, given back, where it is not kept: it does not fit the
    /// memory limit, or a token reading of the lines is kept already.
    pub fn keep_line_tokens(self: &Arc<Self>, reading: Pyramid<TokenPresence>) -> Result<(), Pyramid<TokenPresence>> {
        let bytes = reading.size();
        self.keep_in(&self.lines, reading, bytes)
    }

    /// Keep `reading`, the word reading of this lattice's input, made
    /// elsewhere.
    ///
    /// # Errors
    ///
    /// `reading` itself, given back, where it is not kept: it does not fit the
    /// memory limit, or a word reading is kept already.
    pub fn keep_words(self: &Arc<Self>, reading: Pyramid<WordPresence>) -> Result<(), Pyramid<WordPresence>> {
        let bytes = reading.size();
        self.keep_in(&self.words, reading, bytes)
    }

    /// Keep `reading`, the token reading a scan of this lattice's input reads,
    /// made elsewhere.
    ///
    /// # Errors
    ///
    /// `reading` itself, given back, where it is not kept: it does not fit the
    /// memory limit, or a scan's token reading is kept already.
    pub fn keep_scan_tokens(self: &Arc<Self>, reading: Pyramid<TokenPresence>) -> Result<(), Pyramid<TokenPresence>> {
        let bytes = reading.size();
        self.keep_in(&self.scans, reading, bytes)
    }

    /// Keep `key`, the key of the bytes of this lattice's input, where none is
    /// kept and it fits the memory limit. Returns whether it was kept.
    pub fn keep_key(self: &Arc<Self>, key: ContentKey) -> bool {
        self.keep_in(&self.key, key, std::mem::size_of::<ContentKey>()).is_ok()
    }

    /// How many bytes the kept readings take. Measuring does not count as a
    /// read, so it moves no lattice ahead of another in the order in which they
    /// give way.
    #[must_use]
    pub fn size(&self) -> usize {
        let kept = KeptReadings { lattice: self, reading: self.readers.read() };
        let cuts = kept.feeds().map_or(0, |feeds| feeds.size())
            + kept.first_nul().map_or(0, Pyramid::size)
            + kept.present().map_or(0, Pyramid::size)
            + kept.utf8().map_or(0, Pyramid::size);
        cuts + kept.sketch().map_or(0, GramSketch::size)
            + kept.line_tokens().map_or(0, Pyramid::size)
            + kept.words().map_or(0, Pyramid::size)
            + kept.scan_tokens().map_or(0, Pyramid::size)
            + kept.restarts().map_or(0, Restarts::size)
            + kept.utf16_units().map_or(0, Pyramid::size)
            // SAFETY: `kept.reading` is a guard of this lattice's readers, which
            // every drop of its cells goes into.
            + unsafe { self.parts.get(&kept.reading) }.map_or(0, |parts| parts_bytes(&parts.0))
            // SAFETY: as above.
            + unsafe { self.tokens.get(&kept.reading) }.map_or(0, |held| tokens_bytes(&held.tokens))
            // SAFETY: as above.
            + unsafe { self.event_times.get(&kept.reading) }.map_or(0, |times| times.size())
            // SAFETY: as above.
            + unsafe { self.record_orbits.get(&kept.reading) }.map_or(0, |records| records.size())
            + kept.column().map_or(0, crate::split::Column::bytes)
            + kept.kind_runs().map_or(0, KindRuns::size)
            + kept.content_key().map_or(0, |_key| std::mem::size_of::<ContentKey>())
            + self.axes.size(&kept.reading)
            + self.lenses.size(&kept.reading)
    }

    /// Whether a whole lex of the input did not fit the memory limit and none is
    /// kept, so a scan of it reads its regions by the scan's token reading
    /// rather than out of a kept lex.
    #[doc(hidden)]
    #[must_use]
    pub fn refused_a_whole_lex(&self) -> bool {
        self.whole_lex_refused.load(Ordering::Acquire) && !self.parts.is_kept() && !self.tokens.is_kept()
    }

    /// Whether the significant tokens of an input of `len` bytes, lexed whole
    /// into the parts a scan keeps, cannot fit the memory limit however much else
    /// gives way. The lexer reserves room for a token in every
    /// [`crate::lexer::TOKEN_BYTES_ESTIMATE`] bytes of each chunk, a kind and a
    /// span of twelve bytes, and kept parts count at what was reserved or more:
    /// close to `len` over that estimate times twelve bytes, at the least. Parts
    /// counting more than the limit are never kept.
    #[doc(hidden)]
    #[must_use]
    pub fn whole_lex_cannot_fit(&self, len: u64) -> bool {
        let token = (std::mem::size_of::<u32>() + std::mem::size_of::<(u32, u32)>()) as u64;
        (len / crate::lexer::TOKEN_BYTES_ESTIMATE as u64).saturating_mul(token) > self.accountant.budget()
    }

    /// Note that a scan offered a whole lex, and whether it was `kept`: one not
    /// kept where none is kept already did not fit the memory limit.
    fn note_whole_lex(&self, kept: bool) {
        self.whole_lex_offered.store(true, Ordering::Release);
        if !kept && !self.parts.is_kept() && !self.tokens.is_kept() {
            self.whole_lex_refused.store(true, Ordering::Release);
        }
    }

    /// Note that a scan reads the input by this lattice.
    #[doc(hidden)]
    pub fn note_a_scan(&self) {
        self.scanned.store(true, Ordering::Release);
    }

    /// Whether a scan read the input by this lattice and none offered a whole
    /// lex of it, kept or not, as where every scan of it is a raw search, which
    /// lexes nothing.
    #[doc(hidden)]
    #[must_use]
    pub fn scanned_without_a_whole_lex(&self) -> bool {
        self.scanned.load(Ordering::Acquire) && !self.whole_lex_offered.load(Ordering::Acquire)
    }

    /// Which readings this lattice keeps now, a yes or no for each. Looking
    /// does not count as a read, so it moves no lattice ahead of another in the
    /// order in which they give way. It hands out no reading: [`Lattice::kept`]
    /// does.
    #[must_use]
    pub fn keeps(&self) -> Keeps {
        let axes = &self.axes;
        // Whether any text layer keeps the reading `kept` looks at.
        let layered = |kept: fn(&crate::lattice::axes::LayerCells) -> bool| axes.text_layers().any(kept);
        Keeps {
            feeds: self.feeds.is_kept(),
            first_nul: self.first_nul.is_kept(),
            present: self.present.is_kept(),
            utf8: self.utf8.is_kept(),
            sketch: self.sketch.is_kept(),
            line_tokens: self.lines.is_kept(),
            words: self.words.is_kept(),
            scan_tokens: self.scans.is_kept(),
            restarts: self.restarts.is_kept(),
            utf16_units: self.units.is_kept(),
            parts: self.parts.is_kept(),
            tokens: self.tokens.is_kept(),
            kind_runs: self.runs.is_kept(),
            content_key: self.key.is_kept(),
            lens_readings: self.lenses.kept_count(),
            byte_counts: axes.byte_counts.is_kept(),
            line_ends: axes.line_ends.is_kept(),
            magnitude_profiles: axes.magnitude.iter().any(Kept::is_kept) || layered(|l| l.magnitude.is_kept()),
            stress_profiles: axes.stress.iter().any(Kept::is_kept) || layered(|l| l.stress.is_kept()),
            spectral_profiles: axes.spectral.iter().any(Kept::is_kept) || layered(|l| l.spectral.is_kept()),
            echo_profiles: axes.echo.iter().any(Kept::is_kept) || layered(|l| l.echo.is_kept()),
            observation_profiles: axes.observation.iter().any(Kept::is_kept) || layered(|l| l.observation.is_kept()),
            seam_profiles: axes.seam.iter().any(Kept::is_kept) || layered(|l| l.seam.is_kept()),
            flow_profiles: axes.flow.iter().any(Kept::is_kept) || layered(|l| l.flow.is_kept()),
            number_profiles: axes.numbers.iter().any(Kept::is_kept) || layered(|l| l.numbers.is_kept()),
            lean_profiles: axes.lean.iter().any(Kept::is_kept) || layered(|l| l.lean.is_kept()),
            byte_lean_profiles: axes.byte_lean.iter().any(Kept::is_kept) || layered(|l| l.byte_lean.is_kept()),
            observation_field: axes.observation_field.is_kept(),
            shape_field: axes.shape_field.is_kept(),
            magnitude_field: axes.magnitude_field.is_kept(),
            stress_field: axes.stress_field.is_kept(),
            flow_field: axes.flow_field.is_kept(),
            spectral_field: axes.spectral_field.is_kept(),
            seam_field: axes.seam_field.is_kept(),
            echo_field: axes.echo_field.is_kept(),
            relation_field: axes.relation_field.is_kept(),
            relation_report: axes.relation_report.is_kept(),
            reference_profiles: axes.references.iter().any(Kept::is_kept) || layered(|l| l.references.is_kept()),
            references_field: axes.references_field.is_kept(),
            indent_profiles: axes.indentation.iter().any(Kept::is_kept) || layered(|l| l.indentation.is_kept()),
            bracket_profiles: axes.brackets.iter().any(Kept::is_kept) || layered(|l| l.brackets.is_kept()),
            memory: axes.memory.is_kept(),
            token_units: axes.token_units.is_kept(),
            fluctuation_profiles: axes.fluctuation.iter().any(Kept::is_kept) || layered(|l| l.fluctuation.is_kept()),
            byte_fluctuation_profiles: axes.byte_fluctuation.iter().any(Kept::is_kept) || layered(|l| l.byte_fluctuation.is_kept()),
            copy_profiles: axes.copies.iter().any(Kept::is_kept) || layered(|l| l.copies.is_kept()),
            copy_field: axes.copy_field.is_kept(),
            surprisal_profiles: axes.surprisals.iter().any(Kept::is_kept) || layered(|l| l.surprisals.is_kept()),
            surprisal_field: axes.surprisal_field.is_kept(),
            gravity_readings: axes.gravity.iter().any(Kept::is_kept) || layered(|l| l.gravity.is_kept()),
            significant_tokens: axes.significant.is_kept(),
            supertokens: axes.units.is_kept(),
            text_layers: axes.text_layers().filter(|l| l.units.is_kept()).count(),
            time_units: self.time_units.is_kept(),
            time_placing: self.time_placing.is_kept(),
            event_times: self.event_times.is_kept(),
            record_orbits: self.record_orbits.is_kept(),
        }
    }

    /// The readings this lattice keeps now, for a caller that answers from them
    /// before it has the input's bytes, such as one that rules a file out by
    /// its sketch before opening it. A reading that is not kept reads `None`,
    /// and none is made. The read counts as the lattice's latest.
    #[must_use]
    pub fn kept(&self) -> KeptReadings<'_> {
        KeptReadings { lattice: self, reading: self.read() }
    }
}

/// Which readings a [`Lattice`] keeps, as [`Lattice::keeps`] tells it: each
/// field is `true` where that reading is kept.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Keeps {
    /// The line feeds of each chunk.
    pub feeds: bool,
    /// Where each chunk's first NUL is.
    pub first_nul: bool,
    /// Which byte values each chunk contains.
    pub present: bool,
    /// What each chunk does to a reader of UTF-8.
    pub utf8: bool,
    /// The trigram sketch.
    pub sketch: bool,
    /// The token reading of the lines.
    pub line_tokens: bool,
    /// The word reading.
    pub words: bool,
    /// The token reading a scan reads.
    pub scan_tokens: bool,
    /// Where the lexer can start in each chunk.
    pub restarts: bool,
    /// How many UTF-16 code units each chunk's text makes.
    pub utf16_units: bool,
    /// The significant parts of the input's whole default lex.
    pub parts: bool,
    /// Every token of the input's whole default lex.
    pub tokens: bool,
    /// The runs of the kinds of the input's whole default lex, or the finding
    /// that its stream has too few tokens per run to keep them.
    pub kind_runs: bool,
    /// The key of the input's bytes.
    pub content_key: bool,
    /// How many readings through a lens expression are kept.
    pub lens_readings: usize,
    /// How many of each byte value each chunk contains.
    pub byte_counts: bool,
    /// How each chunk's lines end.
    pub line_ends: bool,
    /// Each chunk's or each supertoken's magnitude profile.
    pub magnitude_profiles: bool,
    /// Each chunk's or each supertoken's stress profile.
    pub stress_profiles: bool,
    /// Each chunk's or each supertoken's spectral profile.
    pub spectral_profiles: bool,
    /// Each chunk's or each supertoken's echo profile.
    pub echo_profiles: bool,
    /// Each chunk's or each supertoken's observation profile.
    pub observation_profiles: bool,
    /// Each chunk's or each supertoken's seam profile.
    pub seam_profiles: bool,
    /// Each chunk's or each supertoken's flow profile.
    pub flow_profiles: bool,
    /// Each chunk's or each supertoken's number profile.
    pub number_profiles: bool,
    /// Each chunk's or each supertoken's lean over its significant tokens.
    pub lean_profiles: bool,
    /// Each whole chunk's or each supertoken's lean over its bytes.
    pub byte_lean_profiles: bool,
    /// The observation field of the bytes.
    pub observation_field: bool,
    /// The shape field of the significant tokens.
    pub shape_field: bool,
    /// The magnitude field of the significant tokens.
    pub magnitude_field: bool,
    /// The stress field of the significant tokens.
    pub stress_field: bool,
    /// The flow of magnitude over the significant tokens.
    pub flow_field: bool,
    /// The spectral field of the bytes.
    pub spectral_field: bool,
    /// The seam field of the bytes.
    pub seam_field: bool,
    /// The echo field of the input's lex under the default settings.
    pub echo_field: bool,
    /// The relation field of the input's lex.
    pub relation_field: bool,
    /// The relation axis's numbers over the input's lex.
    pub relation_report: bool,
    /// Each chunk's or each supertoken's reference profile.
    pub reference_profiles: bool,
    /// The claims of the input's runs of digits.
    pub references_field: bool,
    /// The indentation of each whole chunk's lines or each supertoken's.
    pub indent_profiles: bool,
    /// Each chunk's or each supertoken's bracket profile.
    pub bracket_profiles: bool,
    /// What the input remembers over its bytes and its tokens.
    pub memory: bool,
    /// The memory reading's units and values of the significant tokens.
    pub token_units: bool,
    /// Each whole chunk's or each supertoken's fluctuation over its
    /// significant tokens' values.
    pub fluctuation_profiles: bool,
    /// Each whole chunk's or each supertoken's fluctuation over its bytes.
    pub byte_fluctuation_profiles: bool,
    /// Each whole chunk's or each supertoken's copy profile, or that the
    /// input has none.
    pub copy_profiles: bool,
    /// Each byte's longest earlier copy and the parse over them, or that the
    /// input has none.
    pub copy_field: bool,
    /// Each whole chunk's or each supertoken's surprisal profile, or that the
    /// input has none.
    pub surprisal_profiles: bool,
    /// Each byte's cost under the model built from the input's own counts, or
    /// that the input has none.
    pub surprisal_field: bool,
    /// The gravity readings at any grain.
    pub gravity_readings: bool,
    /// The significant tokens of the input's whole default lex, from which the
    /// shape, magnitude, stress and flow fields are read.
    pub significant_tokens: bool,
    /// The supertokens of the input's whole default lex, over which the
    /// profiles at the supertoken grain are read.
    pub supertokens: bool,
    /// How many text layers' units are kept, over which the profiles at each
    /// of those layers are read.
    pub text_layers: usize,
    /// The units a time assertion read of the input as its stream.
    pub time_units: bool,
    /// Those units placed for a scanned input.
    pub time_placing: bool,
    /// The input's stamps in the order it writes them.
    pub event_times: bool,
    /// The input's lines read as records of fields under one orbit group.
    pub record_orbits: bool,
}

/// The readings a [`Lattice`] keeps, read with no bytes in hand. Each one read
/// here stays whole until this ends.
pub struct KeptReadings<'l> {
    lattice: &'l Lattice,
    reading: Reading<'l>,
}

impl KeptReadings<'_> {
    /// The line feeds of each chunk, where kept.
    #[must_use]
    pub fn feeds(&self) -> Option<&Arc<Pyramid<Feeds>>> {
        // SAFETY: `self.reading` is a guard of this lattice's readers, which
        // every drop of its cells goes into.
        unsafe { self.lattice.feeds.get(&self.reading) }
    }

    /// Where each chunk's first NUL is, where kept.
    #[must_use]
    pub fn first_nul(&self) -> Option<&Pyramid<FirstNul>> {
        // SAFETY: as above.
        unsafe { self.lattice.first_nul.get(&self.reading) }
    }

    /// Which byte values each chunk contains, where kept.
    #[must_use]
    pub fn present(&self) -> Option<&Pyramid<Present>> {
        // SAFETY: as above.
        unsafe { self.lattice.present.get(&self.reading) }
    }

    /// What each chunk does to a reader of UTF-8, where kept.
    #[must_use]
    pub fn utf8(&self) -> Option<&Pyramid<Utf8Edges>> {
        // SAFETY: as above.
        unsafe { self.lattice.utf8.get(&self.reading) }
    }

    /// The trigram sketch, where kept.
    #[must_use]
    pub fn sketch(&self) -> Option<&GramSketch> {
        // SAFETY: as above.
        unsafe { self.lattice.sketch.get(&self.reading) }
    }

    /// The token reading of the lines, where kept.
    #[must_use]
    pub fn line_tokens(&self) -> Option<&Pyramid<TokenPresence>> {
        // SAFETY: as above.
        unsafe { self.lattice.lines.get(&self.reading) }
    }

    /// The word reading, where kept.
    #[must_use]
    pub fn words(&self) -> Option<&Pyramid<WordPresence>> {
        // SAFETY: as above.
        unsafe { self.lattice.words.get(&self.reading) }
    }

    /// The token reading a scan reads, where kept.
    #[must_use]
    pub fn scan_tokens(&self) -> Option<&Pyramid<TokenPresence>> {
        // SAFETY: as above.
        unsafe { self.lattice.scans.get(&self.reading) }
    }

    /// Where the lexer can start in each chunk, where kept.
    #[must_use]
    pub fn restarts(&self) -> Option<&Restarts> {
        // SAFETY: as above.
        unsafe { self.lattice.restarts.get(&self.reading) }
    }

    /// How many UTF-16 code units each chunk's text makes, where kept.
    #[must_use]
    pub fn utf16_units(&self) -> Option<&Pyramid<Utf16Units>> {
        // SAFETY: as above.
        unsafe { self.lattice.units.get(&self.reading) }
    }

    /// The significant parts of the input's whole default lex, where kept.
    #[must_use]
    pub fn parts(&self) -> Option<&[Significant]> {
        // SAFETY: as above.
        unsafe { self.lattice.parts.get(&self.reading) }.map(|parts| parts.0.as_slice())
    }

    /// Every token of the input's whole default lex, where kept.
    #[must_use]
    pub fn tokens(&self) -> Option<&[Token]> {
        // SAFETY: as above.
        unsafe { self.lattice.tokens.get(&self.reading) }.map(|kept| kept.tokens.as_slice())
    }

    /// The column of those tokens, where kept.
    pub(crate) fn column(&self) -> Option<&crate::split::Column> {
        // SAFETY: `self.reading` is a guard of this lattice's readers, and
        // `drop_all` drops the column cell into those readers as it does the
        // tokens' cell beside it.
        unsafe { self.lattice.column.get(&self.reading) }
    }

    /// The runs of the kinds of the input's whole default lex, where kept.
    #[must_use]
    pub fn kind_runs(&self) -> Option<&KindRuns> {
        // SAFETY: as above.
        unsafe { self.lattice.runs.get(&self.reading) }.and_then(Option::as_ref)
    }

    /// The key of the input's bytes, where kept.
    #[must_use]
    pub fn content_key(&self) -> Option<&ContentKey> {
        // SAFETY: as above.
        unsafe { self.lattice.key.get(&self.reading) }
    }

    /// The input's reading through `expr` under `shapes` and `fields`, where
    /// kept.
    #[must_use]
    pub fn lens_reading(&self, expr: &crate::lens::Expr, shapes: &crate::custom::ShapeSet, fields: &[crate::detect::Field]) -> Option<Arc<crate::lens::Reading>> {
        let cell = self.lattice.lenses.existing(crate::lattice::lenses::key_of(expr, shapes, fields))?;
        // SAFETY: as above.
        unsafe { cell.get(&self.reading) }.cloned()
    }

    /// The cells of the axes' readings, with the guard they are read through.
    pub(super) fn cells(&self) -> (&crate::lattice::axes::Cells, &Reading<'_>) {
        (&self.lattice.axes, &self.reading)
    }
}

impl Drop for Lattice {
    fn drop(&mut self) {
        self.drop_all();
    }
}

/// The length from which [`Input::with_checked`] makes the key of an input's
/// bytes across the cores; below it the calling thread makes it. A pass across
/// the cores wakes every worker, and the call that reads the input next runs
/// slower while they settle; below this length that costs more than one core
/// takes to make the key.
const CHECK_ACROSS_FROM: usize = 8 << 20;

/// Where an input's bytes are.
enum Bytes<'b> {
    /// Bytes the caller has.
    Borrowed(&'b [u8]),
    /// A file the input mapped, whose map it owns.
    Mapped(memmap2::Mmap),
}

/// An input and the lattice of readings kept of it, whose readings an operation
/// reads through [`Input::read`].
pub struct Input<'b> {
    bytes: Bytes<'b>,
    lattice: Arc<Lattice>,
    /// Where [`Input::with_checked`] made the input: the check of the
    /// lattice's key against these bytes, made once, when a reading is first
    /// read or kept through the input.
    unchecked: Option<SetOnce<()>>,
}

impl Input<'static> {
    /// The file at `path`, opened and mapped, with no reading kept yet.
    ///
    /// The file is mapped, not read. A file rewritten while it is mapped is the
    /// caller's to avoid, as with any map: what the input reads then, and what its
    /// readings say about it, are not defined.
    ///
    /// # Errors
    ///
    /// The file cannot be opened, or mapped.
    pub fn from_file(path: impl AsRef<std::path::Path>) -> std::io::Result<Input<'static>> {
        let file = std::fs::File::open(path)?;
        let len = file.metadata()?.len();
        let bytes = if len == 0 {
            // An empty file has no pages to map, and a map of one fails on Windows.
            Bytes::Borrowed(&[])
        } else {
            // SAFETY: the map is read only, and the input owns it for as long as any
            // byte is read through it. A file rewritten while it is mapped is the
            // caller's to avoid, as the function's documentation says.
            Bytes::Mapped(unsafe { memmap2::Mmap::map(&file) }?)
        };
        Ok(Input { bytes, lattice: Arc::new(Lattice::new()), unchecked: None })
    }
}

impl<'b> Input<'b> {
    /// `bytes` with no reading kept yet.
    #[must_use]
    pub fn new(bytes: &'b [u8]) -> Input<'b> {
        Input { bytes: Bytes::Borrowed(bytes), lattice: Arc::new(Lattice::new()), unchecked: None }
    }

    /// `bytes` with `lattice` kept of them. The lattice must be of these very
    /// bytes, which a keeper tells by a file's length and when it was last
    /// written; [`Input::with_checked`] tells it by the bytes themselves.
    #[must_use]
    pub fn with(bytes: &'b [u8], lattice: Arc<Lattice>) -> Input<'b> {
        Input { bytes: Bytes::Borrowed(bytes), lattice, unchecked: None }
    }

    /// `bytes` with `lattice`, checked against them by their key, for a caller
    /// whose buffer may have changed since the lattice was made of it. Where the
    /// lattice keeps the key of other bytes, or keeps readings and no key to say
    /// whose they are, it drops every reading first, so no operation reads a
    /// reading of other bytes. The check is made when a reading is first read
    /// or kept through the input, so an operation that reads none makes no key.
    /// It makes the key of `bytes`, on the calling thread below 8 MB and across
    /// the cores from there, and the lattice keeps it where it fits the memory
    /// limit.
    #[must_use]
    pub fn with_checked(bytes: &'b [u8], lattice: Arc<Lattice>) -> Input<'b> {
        Input { bytes: Bytes::Borrowed(bytes), lattice, unchecked: Some(SetOnce::new()) }
    }

    /// The check [`Input::with_checked`] puts off, made the first time this is
    /// called: where the lattice keeps the key of other bytes, or readings and
    /// no key, every reading is dropped and the key of these bytes kept.
    fn checked(&self) {
        let Some(once) = &self.unchecked else {
            return;
        };
        once.get_or_build(|| {
            let bytes = self.bytes();
            let key = if bytes.len() < CHECK_ACROSS_FROM { ContentKey::of_here(bytes) } else { ContentKey::of(bytes) };
            if self.lattice.kept().content_key() != Some(&key) {
                self.lattice.drop_all();
                self.lattice.keep_key(key);
            }
        });
    }

    /// The input.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        match &self.bytes {
            Bytes::Borrowed(bytes) => bytes,
            Bytes::Mapped(map) => map,
        }
    }

    /// The lattice kept of the input, to keep past the input.
    #[must_use]
    pub fn lattice(&self) -> &Arc<Lattice> {
        &self.lattice
    }

    /// Read the input's readings for one operation: a reading kept now stays
    /// whole until the read ends.
    #[must_use]
    pub fn read(&self) -> Read<'_, 'b> {
        Read {
            input: self,
            reading: self.lattice.read(),
            feeds: SetOnce::new(),
            first_nul: SetOnce::new(),
            present: SetOnce::new(),
            utf8: SetOnce::new(),
            sketch: SetOnce::new(),
            lines: SetOnce::new(),
            words: SetOnce::new(),
            scans: SetOnce::new(),
            tokens: SetOnce::new(),
            column: SetOnce::new(),
            runs: SetOnce::new(),
            axes: crate::lattice::axes::Owned::default(),
            restarts: SetOnce::new(),
            units: SetOnce::new(),
            key: SetOnce::new(),
        }
    }
}

/// What an operation can be given to read: a byte slice, read as it is, or an
/// [`Input`], read through its lattice. Every operation that takes one, such
/// as [`crate::scan_in`], takes either.
///
/// Only those two types implement it. A caller with bytes of its own kind
/// gives them as an [`Input`], through [`Input::with`] or [`Input::new`].
pub trait AsInput: sealed::Sealed {
    /// What an operation reads. Only this crate can make the token, so only it
    /// can call this.
    #[doc(hidden)]
    fn given(&self, token: sealed::Token) -> sealed::Given<'_>;
}

/// What only this crate names: the trait that keeps [`AsInput`] to its two
/// types, and what an operation reads through it.
pub(crate) mod sealed {
    /// Implemented by the two types that take [`super::AsInput`].
    pub trait Sealed {}

    /// What only this crate can make, so only it can ask what an input was given.
    pub struct Token(pub(crate) ());

    /// What an operation was given to read.
    pub enum Given<'i> {
        /// Bytes, read as they are.
        Bytes(&'i [u8]),
        /// An input, read through its lattice.
        Input(&'i super::Input<'i>),
    }
}

impl sealed::Sealed for [u8] {}

impl AsInput for [u8] {
    fn given(&self, _token: sealed::Token) -> sealed::Given<'_> {
        sealed::Given::Bytes(self)
    }
}

impl sealed::Sealed for Input<'_> {}

impl AsInput for Input<'_> {
    fn given(&self, _token: sealed::Token) -> sealed::Given<'_> {
        sealed::Given::Input(self)
    }
}

/// The whole default lex of `bytes`, the tokens [`crate::lexer::lex`] gives:
/// across the cores, or by the serial lexer below the size at which the parallel
/// lexer starts.
#[must_use]
pub fn whole_lex(bytes: &[u8]) -> Vec<Token> {
    if bytes.len() < crate::parallel_lex::active_parallel_threshold() {
        crate::lexer::lex(bytes)
    } else {
        crate::parallel_lex::lex_parallel(bytes)
    }
}

/// The significant tokens of [`whole_lex`] of `bytes`, in the room the lex took:
/// the tokens from which the shape, magnitude, stress and flow fields of `bytes`
/// are read, which their queries by byte offset take.
#[must_use]
pub fn significant_lex(bytes: &[u8]) -> Vec<Token> {
    whole_lex(bytes).into_iter().filter(Token::is_significant).collect()
}

/// One operation's read of an input. A reading it asks for comes from the
/// lattice where one is kept. Otherwise it is made, and kept if it fits the
/// memory limit; if it does not fit, it is made for this read alone.
pub struct Read<'i, 'b> {
    input: &'i Input<'b>,
    reading: Reading<'i>,
    feeds: SetOnce<Arc<Pyramid<Feeds>>>,
    first_nul: SetOnce<Pyramid<FirstNul>>,
    present: SetOnce<Pyramid<Present>>,
    utf8: SetOnce<Pyramid<Utf8Edges>>,
    sketch: SetOnce<GramSketch>,
    lines: SetOnce<Pyramid<TokenPresence>>,
    words: SetOnce<Pyramid<WordPresence>>,
    scans: SetOnce<Pyramid<TokenPresence>>,
    tokens: SetOnce<KeptTokens>,
    column: SetOnce<crate::split::Column>,
    runs: SetOnce<Option<KindRuns>>,
    axes: crate::lattice::axes::Owned,
    restarts: SetOnce<Restarts>,
    units: SetOnce<Pyramid<Utf16Units>>,
    key: SetOnce<ContentKey>,
}

/// The four byte cuts of an input, as one read keeps them.
pub struct Cuts<'r> {
    /// The line feeds of each chunk, behind an `Arc` so a search can keep them
    /// past its read.
    pub feeds: &'r Arc<Pyramid<Feeds>>,
    /// Where each chunk's first NUL is.
    pub first_nul: &'r Pyramid<FirstNul>,
    /// Which byte values each chunk holds.
    pub present: &'r Pyramid<Present>,
    /// What each chunk does to a reader of UTF-8.
    pub utf8: &'r Pyramid<Utf8Edges>,
}

impl Cuts<'_> {
    /// How many bytes the four pyramids take.
    #[must_use]
    pub fn size(&self) -> usize {
        self.feeds.size() + self.first_nul.size() + self.present.size() + self.utf8.size()
    }
}

impl<'i> Read<'i, '_> {
    /// The input.
    #[must_use]
    pub fn bytes(&self) -> &'i [u8] {
        self.input.bytes()
    }

    /// The line feeds of each chunk, made on the first ask.
    #[must_use]
    pub fn feeds(&self) -> &Arc<Pyramid<Feeds>> {
        self.kept_or_made(&self.input.lattice.feeds, &self.feeds, || Arc::new(Pyramid::of(self.input.bytes())), |feeds| feeds.size())
    }

    /// Where each chunk's first NUL is, made on the first ask.
    #[must_use]
    pub fn first_nul(&self) -> &Pyramid<FirstNul> {
        self.kept_or_made(&self.input.lattice.first_nul, &self.first_nul, || Pyramid::of(self.input.bytes()), Pyramid::size)
    }

    /// Which byte values each chunk holds, made on the first ask.
    #[must_use]
    pub fn present(&self) -> &Pyramid<Present> {
        self.kept_or_made(&self.input.lattice.present, &self.present, || Pyramid::of(self.input.bytes()), Pyramid::size)
    }

    /// What each chunk does to a reader of UTF-8, made on the first ask.
    #[must_use]
    pub fn utf8(&self) -> &Pyramid<Utf8Edges> {
        self.kept_or_made(&self.input.lattice.utf8, &self.utf8, || Pyramid::of(self.input.bytes()), Pyramid::size)
    }

    /// All four byte cuts. Where two or more are not made yet, they are made in
    /// one pass over the bytes, across the cores, and each is kept on its own.
    /// That pass also makes the key of the bytes where the input borrows them,
    /// so a caller can hand them in again with the lattice, and no key is made
    /// yet; a file the input mapped is not handed in again.
    #[must_use]
    pub fn cuts(&self) -> Cuts<'_> {
        let lattice = &self.input.lattice;
        let made = [
            self.has(&lattice.feeds, &self.feeds),
            self.has(&lattice.first_nul, &self.first_nul),
            self.has(&lattice.present, &self.present),
            self.has(&lattice.utf8, &self.utf8),
        ];
        if made.iter().filter(|was| !**was).count() >= 2 {
            let borrowed = matches!(self.input.bytes, Bytes::Borrowed(_));
            let ByteCuts { feeds, first_nul, present, utf8 } = if borrowed && !self.has(&lattice.key, &self.key) {
                let (cuts, key) = ByteCuts::with_key(self.input.bytes());
                self.given(&lattice.key, &self.key, key, |_key| std::mem::size_of::<ContentKey>());
                cuts
            } else {
                ByteCuts::of(self.input.bytes())
            };
            self.given(&lattice.feeds, &self.feeds, feeds, |feeds| feeds.size());
            self.given(&lattice.first_nul, &self.first_nul, first_nul, Pyramid::size);
            self.given(&lattice.present, &self.present, present, Pyramid::size);
            self.given(&lattice.utf8, &self.utf8, utf8, Pyramid::size);
        }
        Cuts { feeds: self.feeds(), first_nul: self.first_nul(), present: self.present(), utf8: self.utf8() }
    }

    /// The key of the input's bytes, made on the first ask: in the byte cuts'
    /// pass where [`Read::cuts`] made it, else alone across the cores.
    #[must_use]
    pub fn content_key(&self) -> &ContentKey {
        self.kept_or_made(&self.input.lattice.key, &self.key, || ContentKey::of(self.input.bytes()), |_key| std::mem::size_of::<ContentKey>())
    }

    /// The input's reading through the lens expression `expr`, under the
    /// declared shapes `shapes` and the fields `fields` detection gave the bytes,
    /// as [`crate::lens::read_member`] reads it: the kept one where the lattice
    /// keeps it, else made now and kept whole where it fits the memory limit,
    /// so a later ask through the same lens costs an `Arc` clone.
    ///
    /// # Errors
    ///
    /// What the lens expression could not read, as [`crate::lens::read_member`]
    /// says it.
    pub fn lens_reading(&self, expr: &crate::lens::Expr, shapes: &crate::custom::ShapeSet, fields: &[crate::detect::Field]) -> Result<Arc<crate::lens::Reading>, crate::spill::ReadError> {
        self.input.checked();
        let lattice = &self.input.lattice;
        let cell = lattice.lenses.cell(crate::lattice::lenses::key_of(expr, shapes, fields));
        // SAFETY: `self.reading` is a guard of this lattice's readers, which
        // every drop of its cells goes into.
        if let Some(kept) = unsafe { cell.get(&self.reading) } {
            return Ok(Arc::clone(kept));
        }
        let made = Arc::new(crate::lens::read_member(self.input.bytes(), expr, shapes, fields)?);
        let bytes = crate::lattice::lenses::size_of(&made);
        match lattice.keep_in(&cell, Arc::clone(&made), bytes) {
            Ok(()) => {}
            // Kept by another ask first, or past the memory limit: this ask's
            // own reading serves it.
            Err(_raced_or_over) => {}
        }
        Ok(made)
    }

    /// What a time assertion read of the input as its stream, where kept.
    pub(crate) fn time_units(&self) -> Option<Arc<crate::timeline::KeptUnits>> {
        self.input.checked();
        // SAFETY: `self.reading` is a guard of this lattice's readers, which
        // every drop of its cells goes into.
        unsafe { self.input.lattice.time_units.get(&self.reading) }.cloned()
    }

    /// Keep `units`, what a time assertion read of the input as its stream,
    /// where none are kept and they fit the memory limit.
    pub(crate) fn keep_time_units(&self, units: Arc<crate::timeline::KeptUnits>) {
        self.input.checked();
        let bytes = units.size();
        let lattice = &self.input.lattice;
        // Kept by another ask first, or past the memory limit: the units serve
        // the ask that made them alone.
        if let Err(given_back) = lattice.keep_in(&lattice.time_units, units, bytes) {
            drop(given_back);
        }
    }

    /// The kept units placed for a scanned input, where kept.
    pub(crate) fn time_placing(&self) -> Option<Arc<crate::timeline::KeptPlacing>> {
        self.input.checked();
        // SAFETY: as above.
        unsafe { self.input.lattice.time_placing.get(&self.reading) }.cloned()
    }

    /// Keep `placing`, the kept units placed for a scanned input, where none is
    /// kept and it fits the memory limit.
    pub(crate) fn keep_time_placing(&self, placing: Arc<crate::timeline::KeptPlacing>) {
        self.input.checked();
        let bytes = placing.size();
        let lattice = &self.input.lattice;
        // Kept by another ask first, or past the memory limit: the placing
        // serves the ask that made it alone.
        if let Err(given_back) = lattice.keep_in(&lattice.time_placing, placing, bytes) {
            drop(given_back);
        }
    }

    /// The input's stamps in the order it writes them, read with `clock`: the
    /// ones kept where they were read with that clock, else read now and kept
    /// where none are kept and they fit the memory limit.
    ///
    /// # Errors
    ///
    /// What [`crate::event_time::EventTimes::read`] refuses.
    pub fn event_times(&self, clock: crate::typed::Clock) -> Result<Arc<crate::event_time::EventTimes>, String> {
        self.input.checked();
        // SAFETY: as above.
        if let Some(kept) = unsafe { self.input.lattice.event_times.get(&self.reading) }
            && kept.clock == clock
        {
            return Ok(Arc::clone(kept));
        }
        let made = Arc::new(crate::event_time::EventTimes::read(self.input.bytes(), clock)?);
        let lattice = &self.input.lattice;
        // Kept by another ask first, under another clock, or past the memory
        // limit: the reading serves this ask alone.
        if let Err(given_back) = lattice.keep_in(&lattice.event_times, Arc::clone(&made), made.size()) {
            drop(given_back);
        }
        Ok(made)
    }

    /// The input's lines read as records of fields under `group`: the
    /// reading kept where it was read under that group, else read now and
    /// kept where none is kept and it fits the memory limit.
    #[must_use]
    pub fn record_orbits(&self, group: crate::orbit::OrbitGroup) -> Arc<crate::record_orbit::GroupedRecords> {
        self.input.checked();
        // SAFETY: as above.
        if let Some(kept) = unsafe { self.input.lattice.record_orbits.get(&self.reading) }
            && kept.group == group
        {
            return Arc::clone(kept);
        }
        let made = Arc::new(crate::record_orbit::GroupedRecords::read(self.input.bytes(), group));
        let lattice = &self.input.lattice;
        // Kept by another ask first, under another group, or past the memory
        // limit: the reading serves this ask alone.
        if let Err(given_back) = lattice.keep_in(&lattice.record_orbits, Arc::clone(&made), made.size()) {
            drop(given_back);
        }
        made
    }

    /// The trigram sketch, made on the first ask.
    #[must_use]
    pub fn sketch(&self) -> &GramSketch {
        self.kept_or_made(&self.input.lattice.sketch, &self.sketch, || GramSketch::of(self.input.bytes()), GramSketch::size)
    }

    /// The token reading of the input's lines, made across the cores on the
    /// first ask.
    #[must_use]
    pub fn line_tokens(&self) -> &Pyramid<TokenPresence> {
        self.kept_or_made(&self.input.lattice.lines, &self.lines, || tokens::lines_reading(self.input.bytes()), Pyramid::size)
    }

    /// The word reading of the input, made across the cores on the first ask.
    #[must_use]
    pub fn words(&self) -> &Pyramid<WordPresence> {
        self.kept_or_made(&self.input.lattice.words, &self.words, || words::words_reading(self.input.bytes()), Pyramid::size)
    }

    /// The token reading a scan reads, the whole input lexed at once, made on
    /// the first ask.
    #[must_use]
    pub fn scan_tokens(&self) -> &Pyramid<TokenPresence> {
        self.kept_or_made(&self.input.lattice.scans, &self.scans, || tokens::scan_reading(self.input.bytes()), Pyramid::size)
    }

    /// The token reading a scan reads, where it is kept or this read has it.
    /// None is made here, since making one lexes the whole input.
    #[must_use]
    pub fn kept_scan_tokens(&self) -> Option<&Pyramid<TokenPresence>> {
        self.input.checked();
        // SAFETY: `self.reading` is a guard of this lattice's readers, which
        // every drop of its cells goes into.
        unsafe { self.input.lattice.scans.get(&self.reading) }.or_else(|| self.scans.get())
    }

    /// Keep `reading`, the scan's token reading of this input, made out of its
    /// kept lex, where none is kept and it fits the memory limit; else keep it
    /// for this read.
    pub(crate) fn keep_scan_tokens(&self, reading: Pyramid<TokenPresence>) {
        self.given(&self.input.lattice.scans, &self.scans, reading, Pyramid::size);
    }

    /// Which byte values each chunk contains, where they are kept or this read
    /// has them. None is made here.
    #[must_use]
    pub fn kept_present(&self) -> Option<&Pyramid<Present>> {
        self.input.checked();
        // SAFETY: `self.reading` is a guard of this lattice's readers, which
        // every drop of its cells goes into.
        unsafe { self.input.lattice.present.get(&self.reading) }.or_else(|| self.present.get())
    }

    /// Where the lexer can start in each chunk, made across the cores on the
    /// first ask.
    #[must_use]
    pub fn restarts(&self) -> &Restarts {
        self.kept_or_made(&self.input.lattice.restarts, &self.restarts, || Restarts::of(self.input.bytes()), Restarts::size)
    }

    /// Where the lexer can start in each chunk, where kept or this read has
    /// them. None is made here.
    pub(crate) fn kept_restarts(&self) -> Option<&Restarts> {
        self.input.checked();
        // SAFETY: `self.reading` is a guard of this lattice's readers, which
        // every drop of its cells goes into.
        unsafe { self.input.lattice.restarts.get(&self.reading) }.or_else(|| self.restarts.get())
    }

    /// How many UTF-16 code units each chunk's text makes, made across the
    /// cores on the first ask.
    #[must_use]
    pub fn utf16_units(&self) -> &Pyramid<Utf16Units> {
        self.kept_or_made(&self.input.lattice.units, &self.units, || Pyramid::of(self.input.bytes()), Pyramid::size)
    }

    /// Whether `cell` keeps a reading, or this read has its own in `own`.
    fn has<T: Send + Sync + 'static>(&self, cell: &Kept<T>, own: &SetOnce<T>) -> bool {
        self.input.checked();
        // SAFETY: `self.reading` is a guard of this lattice's readers, which
        // every drop of its cells goes into.
        unsafe { cell.get(&self.reading) }.is_some() || own.get().is_some()
    }

    /// Keep `made`, a reading made with others in one pass, in `cell` where it
    /// fits the memory limit, else keep it in `own` for this read. Where one is
    /// kept already, in either, `made` is dropped.
    fn given<T: Send + Sync + 'static>(&self, cell: &Kept<T>, own: &SetOnce<T>, made: T, weigh: impl Fn(&T) -> usize) {
        if self.has(cell, own) {
            return;
        }
        let bytes = weigh(&made);
        if let Err(made) = self.input.lattice.keep_in(cell, made, bytes)
            && let Err(raced) = own.set(made)
        {
            drop(raced);
        }
    }

    /// The significant parts of the input's whole default lex, where they are
    /// kept: what the single-pass engine reads in place of a lex.
    #[must_use]
    pub fn kept_parts(&self) -> Option<&[Significant]> {
        self.input.checked();
        // SAFETY: `self.reading` is a guard of this lattice's readers, which
        // every drop of its cells goes into.
        unsafe { self.input.lattice.parts.get(&self.reading) }.map(|parts| parts.0.as_slice())
    }

    /// Keep the significant parts of a whole default lex of this input in
    /// `owned`, the lexer's own buffers, where none are kept and they fit the
    /// memory limit. They are taken out of `owned` only then, with no copy
    /// made, and counted at their buffers' capacity. Returns whether they were
    /// kept.
    pub(crate) fn keep_lexer_parts(&self, owned: &mut crate::parallel_lex::OwnedParts) -> bool {
        self.input.checked();
        let lattice = &self.input.lattice;
        let kept = lattice.keep_made(&lattice.parts, owned.held_bytes(), || KeptParts(owned.take()));
        lattice.note_whole_lex(kept);
        kept
    }

    /// Every token of the input's whole default lex, where they are kept: what
    /// the set engine reads in place of a lex.
    #[must_use]
    pub fn kept_tokens(&self) -> Option<&[Token]> {
        self.input.checked();
        // SAFETY: `self.reading` is a guard of this lattice's readers, which
        // every drop of its cells goes into.
        unsafe { self.input.lattice.tokens.get(&self.reading) }.map(|kept| kept.tokens.as_slice())
    }

    /// How many of the kept tokens are significant, where they are kept:
    /// counted by the first call, and read without walking them after it.
    pub(crate) fn kept_significant_tokens(&self) -> Option<usize> {
        self.input.checked();
        // SAFETY: as in `Read::kept_tokens`.
        unsafe { self.input.lattice.tokens.get(&self.reading) }.map(KeptTokens::significant)
    }

    /// Keep every token of a whole default lex of this input in `owned`, the
    /// lexer's own stream, where none are kept and they fit the memory limit.
    /// The stream is taken out of `owned` only then, with no copy made, and
    /// counted at its buffer's capacity. Returns whether it was kept.
    pub(crate) fn keep_lexer_tokens(&self, owned: &mut crate::parallel_lex::OwnedTokens) -> bool {
        self.input.checked();
        let lattice = &self.input.lattice;
        let kept = lattice.keep_made(&lattice.tokens, owned.held_bytes(), || kept_tokens(owned.take()));
        lattice.note_whole_lex(kept);
        kept
    }

    /// Every token of the input's whole default lex, the one a scan keeps,
    /// made on the first ask where none is kept: from the significant parts a
    /// scan kept, with no second lex, where it kept them; else lexed across the
    /// cores, or by the serial lexer below the size at which the parallel lexer
    /// starts.
    #[must_use]
    pub fn tokens(&self) -> &[Token] {
        let made = || match self.kept_parts() {
            Some(parts) => kept_tokens(crate::lattice::forms::tokens_of_parts(parts, self.bytes())),
            None => kept_tokens(whole_lex(self.bytes())),
        };
        &self.kept_or_made(&self.input.lattice.tokens, &self.tokens, made, |kept| tokens_bytes(&kept.tokens)).tokens
    }

    /// The column of [`Self::tokens`], with the slices of each token it reads
    /// whole, as the split's column reads a raw search: made on the first
    /// ask, and kept beside the tokens where they are kept and it fits the
    /// memory limit, for this read alone where they are not.
    #[must_use]
    pub fn column(&self) -> &crate::split::Column {
        let tokens = self.tokens();
        let made = || crate::split::Column::with_slices(self.bytes(), tokens);
        if !self.input.lattice.tokens.is_kept() {
            return self.column.get_or_build(made);
        }
        self.kept_or_made(&self.input.lattice.column, &self.column, made, crate::split::Column::bytes)
    }

    /// The runs of the kinds of the input's whole default lex where they are
    /// long enough to keep, made on the first ask from `parts`, which are that
    /// lex's significant parts, across the cores ([`KindRuns::if_long_enough`]);
    /// `None` where the stream has too few tokens per run, which is kept too, so
    /// the runs are counted once.
    #[must_use]
    pub fn kind_runs(&self, parts: &[Significant]) -> Option<&KindRuns> {
        let made = || KindRuns::if_long_enough(parts);
        self.kept_or_made(&self.input.lattice.runs, &self.runs, made, |runs| runs.as_ref().map_or(0, KindRuns::size))
            .as_ref()
    }

    /// The cells of the axes' readings.
    pub(super) fn cells(&self) -> &crate::lattice::axes::Cells {
        &self.input.lattice.axes
    }

    /// What this read has of the axes' readings where none is kept.
    pub(super) fn owned(&self) -> &crate::lattice::axes::Owned {
        &self.axes
    }

    /// The reading `cell` keeps, else one `make` makes. A made reading is kept
    /// where it fits the memory limit, and kept in `own` for this read where it
    /// does not.
    pub(super) fn kept_or_made<'s, T: Send + Sync + 'static>(
        &'s self,
        cell: &'s Kept<T>,
        own: &'s SetOnce<T>,
        make: impl Fn() -> T,
        weigh: impl Fn(&T) -> usize,
    ) -> &'s T {
        match self.kept_or_tried(cell, own, || Ok::<T, std::convert::Infallible>(make()), weigh) {
            Ok(reading) => reading,
            Err(never) => match never {},
        }
    }

    /// The reading `cell` keeps, or the one `own` holds for this read, where
    /// either does. None is made here.
    pub(super) fn kept_only<'s, T: Send + Sync + 'static>(&'s self, cell: &'s Kept<T>, own: &'s SetOnce<T>) -> Option<&'s T> {
        self.input.checked();
        // SAFETY: `self.reading` is a guard of this lattice's readers, which
        // every drop of its cells goes into.
        unsafe { cell.get(&self.reading) }.or_else(|| own.get())
    }

    /// The reading `cell` keeps, else one `make` makes, as
    /// [`Self::kept_or_made`] gives it, for a reading whose making can fail:
    /// its error comes back, and nothing is kept.
    pub(super) fn kept_or_tried<'s, T: Send + Sync + 'static, E>(
        &'s self,
        cell: &'s Kept<T>,
        own: &'s SetOnce<T>,
        make: impl Fn() -> Result<T, E>,
        weigh: impl Fn(&T) -> usize,
    ) -> Result<&'s T, E> {
        self.input.checked();
        // SAFETY: `self.reading` is a guard of this lattice's readers, which
        // every drop of its cells goes into.
        if let Some(kept) = unsafe { cell.get(&self.reading) } {
            return Ok(kept);
        }
        if let Some(made) = own.get() {
            return Ok(made);
        }
        let made = make()?;
        let bytes = weigh(&made);
        if let Err(made) = self.input.lattice.keep_in(cell, made, bytes) {
            // SAFETY: as above.
            if let Some(kept) = unsafe { cell.get(&self.reading) } {
                return Ok(kept);
            }
            return Ok(own.get_or_build(|| made));
        }
        // SAFETY: as above.
        match unsafe { cell.get(&self.reading) } {
            Some(kept) => Ok(kept),
            // Dropped again to make room before this read could take it.
            None => match own.get() {
                Some(made) => Ok(made),
                None => {
                    let made = make()?;
                    Ok(own.get_or_build(|| made))
                }
            },
        }
    }
}

impl crate::kind_route::RunsOf for Read<'_, '_> {
    fn kind_runs(&self, parts: &[Significant]) -> Option<&KindRuns> {
        Read::kind_runs(self, parts)
    }

    fn kept_tokens(&self) -> Option<&[Token]> {
        Read::kept_tokens(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lattice::memory::Memory;
    use crate::lattice::{CHUNK, Cut};

    /// Bytes with line feeds, NULs, characters of several bytes and bytes that
    /// make no character, `len` of them from `seed`.
    fn mixed(len: usize, seed: u64) -> Vec<u8> {
        let units: [&[u8]; 9] = [b"word ", b"line\n", b"\0", "\u{e9}".as_bytes(), "\u{20ac}".as_bytes(), b"\xff", b"\x80", b"amy@x.com ", b"42 "];
        let mut state = seed;
        let mut out = Vec::with_capacity(len + 16);
        while out.len() < len {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            out.extend_from_slice(units[(state >> 59) as usize % units.len()]);
        }
        out.truncate(len);
        out
    }

    /// A reading whose making unwinds gives back the memory admitted for it and
    /// leaves nothing kept, and the next one made is kept and counted.
    #[test]
    fn a_reading_whose_making_unwinds_gives_its_memory_back() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        let lattice = Arc::new(Lattice::new_in(&HERE));
        let cell: Kept<u64> = Kept::new();
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| lattice.keep_made(&cell, 4096, || -> u64 { std::panic::resume_unwind(Box::new(())) })));
        assert!(unwound.is_err());
        assert_eq!(HERE.kept(), 0, "nothing stays counted for a reading never made");
        assert!(!cell.is_kept());
        assert!(lattice.keep_made(&cell, 64, || 7));
        assert_eq!(HERE.kept(), 64);
    }

    /// The four pyramids read in one pass read every span as each cut alone
    /// reads it.
    #[test]
    fn reading_all_four_cuts_at_once_matches_reading_each_alone() {
        let bytes = mixed(11 * CHUNK + 333, 9);
        let cuts = ByteCuts::of(&bytes);
        for at in (0..bytes.len()).step_by(401) {
            for len in [0, 1, CHUNK, 3 * CHUNK + 7, bytes.len()] {
                let end = (at + len).min(bytes.len());
                let span = &bytes[at..end];
                assert_eq!(cuts.feeds.span(span, at), Feeds::of(span), "line feeds {at}..{end}");
                assert_eq!(cuts.first_nul.span(span, at), FirstNul::of(span), "first NUL {at}..{end}");
                assert_eq!(cuts.present.span(span, at), Present::of(span), "byte values {at}..{end}");
                assert_eq!(cuts.utf8.span(span, at), Utf8Edges::of(span), "UTF-8 {at}..{end}");
            }
        }
        assert!(cuts.size() > 0);
    }

    /// A reading is made on its first ask and the same one read by every later
    /// read of the input, through any input over the same lattice, and counted.
    #[test]
    fn a_reading_is_built_once_and_reused() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        let bytes = mixed(5 * CHUNK + 9, 3);
        let input = Input::with(&bytes, Arc::new(Lattice::new_in(&HERE)));
        assert!(!input.lattice().keeps_any());
        let first: *const Pyramid<Present> = input.read().cuts().present;
        let read = input.read();
        assert!(std::ptr::eq(first, read.cuts().present), "the cuts are kept, so read again");
        let again = Input::with(&bytes, Arc::clone(input.lattice()));
        assert!(std::ptr::eq(first, again.read().present()));
        let lines: *const Pyramid<TokenPresence> = again.read().line_tokens();
        assert!(std::ptr::eq(lines, read.line_tokens()));
        assert_eq!(read.line_tokens().chunks(), tokens::lines_reading(&bytes).chunks());
        let key = std::mem::size_of::<ContentKey>();
        assert_eq!(input.lattice().size(), read.cuts().size() + read.line_tokens().size() + key, "the cuts, the key made with them, the lines' tokens");
        assert_eq!(HERE.kept(), input.lattice().size() as u64, "the accountant counts what the lattice keeps");
    }

    /// The cuts made in one pass for an input from no file make the key of its
    /// bytes in that pass, the key a pass of its own makes, and a later ask reads
    /// the kept one.
    #[test]
    fn the_cuts_of_an_input_from_no_file_make_its_key_in_the_same_pass() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        for len in [0, CHUNK - 3, 6 * CHUNK, 6 * CHUNK + 5] {
            let bytes = mixed(len, 21);
            let (cuts, key) = ByteCuts::with_key(&bytes);
            assert_eq!(key, ContentKey::of(&bytes), "{len} bytes: the key made beside the cuts");
            assert_eq!(cuts.present.span(&bytes, 0), Present::of(&bytes));
            let input = Input::with(&bytes, Arc::new(Lattice::new_in(&HERE)));
            assert!(input.read().cuts().size() > 0 || len < CHUNK);
            let kept: *const ContentKey = input.lattice().kept().content_key().expect("the key is kept with the cuts");
            assert!(std::ptr::eq(kept, input.read().content_key()), "{len} bytes: the kept key is read, not made again");
            assert_eq!(*input.read().content_key(), key);
        }
    }

    /// A lattice handed to bytes through `with_checked` keeps its readings for
    /// the bytes it was made of, and drops them for other bytes, or where it
    /// keeps no key to say whose they are, when a reading is first read
    /// through the input; an input through which nothing is read makes no key
    /// and drops nothing.
    #[test]
    fn a_checked_input_drops_the_readings_of_other_bytes_and_keeps_those_of_its_own() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        let bytes = mixed(5 * CHUNK + 9, 3);
        let lattice = Arc::new(Lattice::new_in(&HERE));
        let present: *const Pyramid<Present> = Input::with_checked(&bytes, Arc::clone(&lattice)).read().cuts().present;
        assert!(lattice.keeps().content_key && lattice.keeps().present);
        let again = Input::with_checked(&bytes, Arc::clone(&lattice));
        assert!(std::ptr::eq(present, again.read().present()), "the same bytes keep their readings");
        let mut changed = bytes.clone();
        changed[3 * CHUNK] ^= 1;
        let other = Input::with_checked(&changed, Arc::clone(&lattice));
        assert!(lattice.keeps().present, "nothing is dropped before a reading is read through the input");
        assert_eq!(lattice.kept().content_key(), Some(&ContentKey::of(&bytes)), "no key is made before a reading is read");
        assert!(other.read().kept_present().is_none(), "the readings of other bytes are dropped at the first read");
        assert!(!lattice.keeps().present, "the readings of other bytes are dropped");
        assert_eq!(lattice.kept().content_key(), Some(&ContentKey::of(&changed)), "the key of the bytes now");
        assert_eq!(other.read().cuts().present.span(&changed, 0), Present::of(&changed));
        let unkeyed = Arc::new(Lattice::new_in(&HERE));
        assert!(unkeyed.keep_cuts(ByteCuts::of(&bytes)), "readings made elsewhere, with no key");
        let checked = Input::with_checked(&bytes, Arc::clone(&unkeyed));
        assert!(checked.read().kept_present().is_none(), "readings with no key to say whose they are are dropped at the first read");
        assert!(!unkeyed.keeps().present, "readings with no key to say whose they are are dropped");
        assert_eq!(checked.read().cuts().present.span(&bytes, 0), Present::of(&bytes));
    }

    /// A reading made elsewhere is kept and read as the input's own, and a second
    /// one is given back.
    #[test]
    fn a_reading_built_elsewhere_is_used_and_not_rebuilt() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        let bytes = mixed(4 * CHUNK + 1, 5);
        let lattice = Arc::new(Lattice::new_in(&HERE));
        assert!(lattice.keep_cuts(ByteCuts::of(&bytes)), "nothing kept yet");
        let input = Input::with(&bytes, Arc::clone(&lattice));
        let read = input.read();
        let kept: *const Pyramid<Feeds> = Arc::as_ptr(read.feeds());
        assert!(std::ptr::eq(kept, Arc::as_ptr(input.read().cuts().feeds)));
        assert!(!lattice.keep_cuts(ByteCuts::of(&bytes)), "a second set of cuts is given back");
        lattice.keep_line_tokens(tokens::lines_reading(&bytes)).expect("no token reading kept yet");
        let lines: *const Pyramid<TokenPresence> = input.read().line_tokens();
        assert!(std::ptr::eq(lines, read.line_tokens()));
        lattice.keep_words(words::words_reading(&bytes)).expect("no word reading kept yet");
        let runs: *const Pyramid<WordPresence> = input.read().words();
        assert!(std::ptr::eq(runs, read.words()));
        lattice.keep_sketch(GramSketch::of(&bytes)).expect("no sketch kept yet");
        let sketch: *const GramSketch = input.read().sketch();
        assert!(std::ptr::eq(sketch, read.sketch()));
        match lattice.keep_sketch(GramSketch::of(&bytes)) {
            Ok(()) => panic!("a second sketch was kept"),
            Err(given_back) => assert_eq!(given_back, *read.sketch(), "the sketch given back is the one made"),
        }
    }

    /// A reading that does not fit the memory limit is made for the read that
    /// asks for it, is not kept, and reads as a kept one would.
    #[test]
    fn a_reading_that_does_not_fit_is_made_for_its_read_alone() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(0));
        let bytes = mixed(4 * CHUNK + 1, 7);
        let input = Input::with(&bytes, Arc::new(Lattice::new_in(&HERE)));
        let read = input.read();
        assert_eq!(read.cuts().present.span(&bytes, 0), Present::of(&bytes));
        let first: *const Pyramid<Present> = read.present();
        assert!(std::ptr::eq(first, read.cuts().present), "one read makes a reading once");
        assert!(!input.lattice().keeps_any(), "nothing is kept");
        assert_eq!(HERE.kept(), 0);
    }

    /// A cut asked for alone is made alone. The cuts one read asks for together
    /// are made in one pass and each kept on its own, and a cut kept already is
    /// read, not made again.
    #[test]
    fn a_cut_is_made_on_its_first_need_and_kept_in_a_cell_of_its_own() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        let bytes = mixed(6 * CHUNK + 5, 13);
        let input = Input::with(&bytes, Arc::new(Lattice::new_in(&HERE)));
        let feeds: *const Pyramid<Feeds> = Arc::as_ptr(input.read().feeds());
        let kept = input.lattice().kept();
        assert!(kept.feeds().is_some(), "the line feeds are kept");
        assert!(kept.first_nul().is_none() && kept.present().is_none() && kept.utf8().is_none(), "no other cut was made");
        drop(kept);
        let read = input.read();
        let cuts = read.cuts();
        assert!(std::ptr::eq(feeds, Arc::as_ptr(cuts.feeds)), "the kept line feeds are read, not made again");
        assert_eq!(cuts.present.span(&bytes, 0), Present::of(&bytes));
        assert_eq!(cuts.utf8.span(&bytes, 0), Utf8Edges::of(&bytes));
        assert!(std::ptr::eq(cuts.present, input.read().present()), "the cuts made together are each kept");
        assert!(input.lattice().keeps().content_key, "the cuts of an input from no file make its key with them");
        let key = std::mem::size_of::<ContentKey>();
        assert_eq!(input.lattice().size(), cuts.size() + key);
        assert_eq!(HERE.kept(), (cuts.size() + key) as u64);
    }

    /// The sketch and a scan's token reading are made on their first need and
    /// kept, and the lattice reads them back with no bytes in hand. A reading no
    /// one asked for is not made.
    #[test]
    fn the_sketch_and_the_scan_reading_are_kept_and_read_without_the_bytes() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        let bytes = mixed(9 * CHUNK + 77, 17);
        let lattice = Arc::new(Lattice::new_in(&HERE));
        assert!(lattice.kept().sketch().is_none());
        let input = Input::with(&bytes, Arc::clone(&lattice));
        assert_eq!(*input.read().sketch(), GramSketch::of(&bytes));
        let made = tokens::scan_reading(&bytes);
        let read = input.read();
        assert_eq!(read.scan_tokens().chunks(), made.chunks());
        for chunk in 0..made.chunks() {
            assert_eq!(read.scan_tokens().chunk(chunk), made.chunk(chunk), "chunk {chunk}");
        }
        drop(read);
        let kept = lattice.kept();
        assert_eq!(kept.sketch(), Some(&GramSketch::of(&bytes)));
        assert!(kept.scan_tokens().is_some());
        assert!(kept.line_tokens().is_none(), "the lines' token reading was not asked for");
        assert!(kept.feeds().is_none(), "no cut was asked for");
    }

    /// Where the lexer can start is made on its first need and kept, read back
    /// with no bytes in hand, and counted against the memory limit.
    #[test]
    fn the_restart_points_are_kept_and_read_without_the_bytes() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        let bytes = mixed(9 * CHUNK + 77, 19);
        let lattice = Arc::new(Lattice::new_in(&HERE));
        assert!(lattice.kept().restarts().is_none());
        let input = Input::with(&bytes, Arc::clone(&lattice));
        let made: *const Restarts = input.read().restarts();
        assert_eq!(*input.read().restarts(), Restarts::of(&bytes));
        assert!(std::ptr::eq(made, input.read().restarts()), "kept, so read again");
        let kept = lattice.kept();
        assert_eq!(kept.restarts(), Some(&Restarts::of(&bytes)));
        assert!(kept.feeds().is_none(), "no cut was asked for");
        drop(kept);
        assert_eq!(lattice.size(), Restarts::of(&bytes).size());
        assert_eq!(HERE.kept(), lattice.size() as u64);
    }

    /// An input opened from a file reads the file's bytes, and a scan through it
    /// finds what a scan of the bytes finds, the first time and again over the
    /// lex it kept. An empty file opens as an empty input, and a file that is not
    /// there is an error.
    #[test]
    fn an_input_opened_from_a_file_reads_the_file() {
        let dir = std::env::temp_dir().join(format!("trex_input_from_file_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder for the test");
        let full = dir.join("full.txt");
        let text: &[u8] = b"the whale and the sea 42\nmail amy@example.com now\n";
        std::fs::write(&full, text).expect("the file writes");
        let empty = dir.join("empty.txt");
        std::fs::write(&empty, b"").expect("the empty file writes");
        {
            let input = Input::from_file(&full).expect("the file opens");
            assert_eq!(input.bytes(), text);
            assert_eq!(input.read().bytes(), text);
            for source in [r"\W \N", r"\E", "\"whale\" \\W"] {
                let pattern = crate::parse(source).expect(source);
                let want = crate::scan(&pattern, text);
                assert_eq!(crate::scan_in(&pattern, &input), want, "{source}");
                assert_eq!(crate::scan_in(&pattern, &input), want, "{source}, again over what the lattice kept");
            }
            assert!(input.lattice().keeps().parts, "a scan through it kept the lex");
            let nothing = Input::from_file(&empty).expect("an empty file opens");
            assert_eq!(nothing.bytes(), b"");
            assert!(crate::scan_in(&crate::parse(r"\W").expect("parses"), &nothing).is_empty());
            let missing = dir.join("no such file");
            assert!(Input::from_file(&missing).is_err(), "a file that is not there is an error, not an empty input");
        }
        std::fs::remove_file(&full).expect("the file is removed with the map let go");
        std::fs::remove_file(&empty).expect("the empty file is removed");
        std::fs::remove_dir(&dir).expect("the test's folder is removed");
    }

    /// A scan of an open run through an input keeps the runs of its kinds with
    /// the lex where they are long enough, and later scans of open runs read
    /// those runs. Where the stream has about one token per run, the scan keeps
    /// the finding that they are too short and walks the tokens. Each scan finds
    /// what the serial sweep over the bytes finds, before anything is kept and
    /// after.
    #[test]
    fn a_scan_of_an_open_run_keeps_the_runs_its_kinds_make_where_they_are_long() {
        for (line, long) in [("a b 1 c d e 2 2 f , g h\n", true), ("a 1 b , c 2 d . e 3\n", false)] {
            let text = line.repeat(20_000);
            let input = Input::new(text.as_bytes());
            let tokens = crate::lexer::lex(text.as_bytes());
            assert!(!input.lattice().keeps().kind_runs, "nothing is kept before a scan");
            for source in [r"\W+ \N", r"\W+", r"\N+ \W", r"\W+ \P \W"] {
                let pattern = crate::parse(source).expect(source);
                let want =
                    crate::nfa::scan_nfa_over_serial(&pattern, text.as_bytes(), &tokens).expect("the engine takes it");
                assert!(!want.is_empty(), "{source} matches {line:?}");
                assert_eq!(crate::scan_in(&pattern, &input), want, "{source} over {line:?}");
                assert!(input.lattice().keeps().kind_runs, "{source}: the runs, or that they are too short, are kept");
                assert_eq!(crate::scan_in(&pattern, &input), want, "{source} over {line:?}, again");
            }
            let read = input.read();
            let parts = read.kept_parts().expect("the lex is kept beside the runs");
            match read.kind_runs(parts) {
                Some(runs) => {
                    assert!(long, "{line:?} has about one token per run, so its runs are too short to keep");
                    assert_eq!(*runs, KindRuns::of(parts), "the kept runs are the runs of the kept lex");
                }
                None => assert!(!long, "{line:?} has runs long enough to keep"),
            }
        }
    }

    #[test]
    fn a_scan_over_the_kept_lex_finds_what_a_scan_of_the_bytes_finds() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        let bytes: &[u8] = include_bytes!("../../tests/documented/moby.txt");
        let input = Input::with(bytes, Arc::new(Lattice::new_in(&HERE)));
        let sources = [
            r"\W \N",
            r"\W \W \N",
            r"\W{2,4}",
            "(?orbit:case \"AHAB\") \\W",
            "\"whale\" \\W",
            r"\E",
            r"\N",
            r"\W+ \N",
            r"(\W \N \W)~1",
            r"\W:a \W:b \W:c \W:d =a",
            r"\B",
        ];
        for source in sources {
            let pattern = crate::parse(source).expect(source);
            let want = crate::scan(&pattern, bytes);
            assert_eq!(crate::scan_in(&pattern, &input), want, "{source}: a scan of the input");
            assert_eq!(crate::scan_in(&pattern, &input), want, "{source}: a scan again, over what the lattice kept");
            assert_eq!(crate::scan_in(&pattern, bytes), want, "{source}: a scan of the bytes through the same call");
        }
        let read = input.read();
        assert!(read.kept_parts().is_some(), "a scan the kind route lexed for kept its parts");
        assert!(read.kept_tokens().is_some(), "a scan the set engine lexed for kept its tokens");
        assert!(input.lattice().size() > 0);
    }

    /// Where the lattice keeps a lex, the kind route, the single-pass engine
    /// and the set engine each read it and lex nothing, and the windows around
    /// a literal give way to it where walking it costs less. Here the lattice keeps
    /// the lex of other bytes. They have the same tokens in another order. A
    /// scan that read the kept lex finds the matches in those other bytes. A
    /// scan that lexed again would find the matches in its own bytes.
    #[test]
    fn each_engine_reads_the_kept_lex_and_lexes_nothing() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        let own: &[u8] = b"aaa 111 bbb ccc";
        let other: &[u8] = b"aaa bbb 111 ccc";
        let input = Input::with(own, Arc::new(Lattice::new_in(&HERE)));
        let read = input.read();
        assert!(read.keep_lexer_parts(&mut crate::parallel_lex::lex_significant_parts_owned(other)));
        assert!(read.keep_lexer_tokens(&mut crate::parallel_lex::lex_parallel_owned(other)));
        drop(read);
        // Read by the kind route, the kind route's run, the single-pass engine
        // and the set engine, in that order. Last is a literal: walking a kept
        // lex this short costs less than searching the bytes for the literal,
        // so its windows give way and the single-pass engine reads the kept lex.
        for source in [r"\W \N", r"\W{2,3}", r"\W+ \N", r"(\W \N \W)~1", "\"aaa\" \\W"] {
            let pattern = crate::parse(source).expect(source);
            let theirs = crate::scan(&pattern, other);
            assert_ne!(theirs, crate::scan(&pattern, own), "{source}: the two inputs have different matches");
            assert_eq!(crate::scan_in(&pattern, &input), theirs, "{source}: the scan read the kept lex");
        }
    }

    /// A scan that keeps the lex it read takes the lexer's own buffers, and the
    /// memory limit counts their capacity: after the keep, the bytes counted for
    /// the lex are the capacities of its arrays. That is so for the significant
    /// parts the kind routes and the single-pass engine keep and for the set
    /// engine's tokens, over an input the parallel lexer cuts into parts and one
    /// the serial lexer reads whole.
    #[test]
    fn a_kept_lex_is_counted_at_its_buffers_capacity() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        let line: &[u8] = b"alpha 12 beta, gamma 345 delta = epsilon 6.\n";
        let big: Vec<u8> = line.iter().copied().cycle().take(line.len() << 12).collect();
        let small: Vec<u8> = big[..line.len() << 4].to_vec();
        let threshold = crate::parallel_lex::active_parallel_threshold();
        assert!(big.len() > threshold && small.len() < threshold, "one input for each lexer");
        let parts_held = |parts: &Vec<Significant>| {
            parts.capacity() * std::mem::size_of::<Significant>()
                + parts.iter().map(|part| part.kinds.capacity() * std::mem::size_of::<u32>() + part.spans.capacity() * std::mem::size_of::<(u32, u32)>()).sum::<usize>()
        };
        // The open run route, the kind route, the kind route's run, the
        // single-pass engine and the set engine.
        let keeps = [(r"\W+ \N", false), (r"\W \N", false), (r"\W{2,3}", false), (r"\W \W? \N", false), (r"(\W \N \W)~1", true)];
        for bytes in [&big, &small] {
            for (source, tokens) in keeps {
                let pattern = crate::parse(source).expect(source);
                let input = Input::with(bytes, Arc::new(Lattice::new_in(&HERE)));
                assert_eq!(crate::scan_in(&pattern, &input), crate::scan(&pattern, bytes), "{source}: the scan's matches");
                let lattice = input.lattice();
                let read = input.read();
                // SAFETY: `read.reading` is a guard of this lattice's readers,
                // which every drop of its cells goes into.
                let (parts, kept) = unsafe { (lattice.parts.get(&read.reading), lattice.tokens.get(&read.reading)) };
                let held = match (parts, kept, tokens) {
                    (Some(parts), None, false) => parts_held(&parts.0),
                    (None, Some(kept), true) => kept.tokens.capacity() * std::mem::size_of::<Token>(),
                    (parts, kept, _tokens) => panic!("{source}: kept parts {}, tokens {}", parts.is_some(), kept.is_some()),
                };
                drop(read);
                let cell = if tokens { lattice.tokens.drop_into(&lattice.readers) } else { lattice.parts.drop_into(&lattice.readers) };
                assert_eq!(cell, Some(held), "{source}, {} bytes: the lex is counted at its arrays' capacity", bytes.len());
            }
        }
    }

    /// A lattice that lets its kept parts go gives them back to the thread's
    /// held workspace, which the keep left with none, so the thread's next lex
    /// writes into their pages.
    #[test]
    fn kept_parts_let_go_go_back_to_the_threads_held_workspace() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        let bytes = b"alpha 12 beta 34 gamma 56\n".repeat(1 << 12);
        let pattern = crate::parse(r"\W \N").expect("the pattern parses");
        let input = Input::with(&bytes, Arc::new(Lattice::new_in(&HERE)));
        let spans = crate::scan_in(&pattern, &input);
        assert!(input.lattice().keeps().parts, "the scan kept its parts");
        assert_eq!(crate::parallel_lex::held_parts(), 0, "the keep took the thread's parts");
        drop(input);
        assert!(crate::parallel_lex::held_parts() > 0, "the parts let go are the thread's again");
        assert_eq!(spans, crate::scan(&pattern, &bytes), "the scan's matches");
    }

    /// A lattice that lets its kept token stream go gives it back to the
    /// thread's held workspace, which the keep left with none, so the thread's
    /// next lex writes into its pages.
    #[test]
    fn a_kept_token_stream_let_go_goes_back_to_the_threads_held_workspace() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        let bytes = b"alpha 12 beta 34 gamma 56\n".repeat(1 << 12);
        let pattern = crate::parse(r"(\W \N \W)~1").expect("the pattern parses");
        let input = Input::with(&bytes, Arc::new(Lattice::new_in(&HERE)));
        let spans = crate::scan_in(&pattern, &input);
        assert!(input.lattice().keeps().tokens, "the scan kept its token stream");
        assert_eq!(crate::parallel_lex::held_tokens(), 0, "the keep took the thread's stream");
        drop(input);
        assert!(crate::parallel_lex::held_tokens() > 0, "the stream let go is the thread's again");
        assert_eq!(spans, crate::scan(&pattern, &bytes), "the scan's matches");
    }

    /// A balanced group reads the bracket pairs in the kept lex and lexes
    /// nothing: here the lattice keeps the lex of other bytes, whose pairs are
    /// elsewhere, and the scan finds the groups of those bytes.
    #[test]
    fn a_balanced_group_reads_the_kept_lex() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        let own: &[u8] = b"(aaa) bbb [ccc]";
        let other: &[u8] = b"aaa (bbb) [ccc]";
        let input = Input::with(own, Arc::new(Lattice::new_in(&HERE)));
        assert!(input.read().keep_lexer_tokens(&mut crate::parallel_lex::lex_parallel_owned(other)));
        let pattern = crate::parse(r"\B").expect("a balanced group");
        let theirs = crate::scan(&pattern, other);
        assert_ne!(theirs, crate::scan(&pattern, own), "the two inputs have different groups");
        assert_eq!(crate::scan_in(&pattern, &input), theirs, "the scan read the kept lex");
    }

    /// A whole lex that does not fit the memory limit is noted as refused until
    /// the lattice's readings are dropped, and one kept is not.
    #[test]
    fn a_whole_lex_that_does_not_fit_is_noted_as_refused() {
        let bytes: &[u8] = b"aaa 111 bbb ccc ddd eee fff ggg hhh iii";
        static SMALL: Accountant = Accountant::new(false);
        SMALL.set(Memory::Bytes(64));
        let lattice = Arc::new(Lattice::new_in(&SMALL));
        let input = Input::with(bytes, Arc::clone(&lattice));
        assert!(!lattice.refused_a_whole_lex(), "no lex was offered yet");
        assert!(!input.read().keep_lexer_parts(&mut crate::parallel_lex::lex_significant_parts_owned(bytes)), "the parts do not fit 64 bytes");
        assert!(lattice.refused_a_whole_lex(), "the lex that did not fit is noted");
        lattice.drop_all();
        assert!(!lattice.refused_a_whole_lex(), "dropped with the lattice's readings, the note described the bytes as they were");
        static LARGE: Accountant = Accountant::new(false);
        LARGE.set(Memory::Bytes(1 << 30));
        let lattice = Arc::new(Lattice::new_in(&LARGE));
        let input = Input::with(bytes, Arc::clone(&lattice));
        assert!(input.read().keep_lexer_parts(&mut crate::parallel_lex::lex_significant_parts_owned(bytes)), "the parts fit");
        assert!(!lattice.refused_a_whole_lex(), "a kept lex is not a refusal");
    }

    /// Whether a whole lex cannot fit is known from the input's length before
    /// any lex: the parts lexed take at least the bytes the bound counts, a limit
    /// under the bound keeps no parts, and one far above it keeps them.
    #[test]
    fn a_whole_lex_known_not_to_fit_before_any_lex_is_not_kept() {
        let bytes: &[u8] = b"aaa 111 bbb ccc ddd eee fff ggg hhh iii";
        let len = bytes.len() as u64;
        let bound = len / crate::lexer::TOKEN_BYTES_ESTIMATE as u64 * (std::mem::size_of::<u32>() + std::mem::size_of::<(u32, u32)>()) as u64;
        let held = crate::parallel_lex::lex_significant_parts_owned(bytes).held_bytes() as u64;
        assert!(held >= bound, "the parts take {held} bytes, the bound counts {bound}");
        static UNDER: Accountant = Accountant::new(false);
        UNDER.set(Memory::Bytes(bound - 1));
        let lattice = Arc::new(Lattice::new_in(&UNDER));
        assert!(lattice.whole_lex_cannot_fit(len), "a limit under the bound");
        let input = Input::with(bytes, Arc::clone(&lattice));
        assert!(!input.read().keep_lexer_parts(&mut crate::parallel_lex::lex_significant_parts_owned(bytes)), "parts past the limit are not kept");
        static OVER: Accountant = Accountant::new(false);
        OVER.set(Memory::Bytes(1 << 30));
        let lattice = Arc::new(Lattice::new_in(&OVER));
        assert!(!lattice.whole_lex_cannot_fit(len), "a limit far above the bound");
        let input = Input::with(bytes, Arc::clone(&lattice));
        assert!(input.read().keep_lexer_parts(&mut crate::parallel_lex::lex_significant_parts_owned(bytes)), "the parts fit");
    }

    /// A lattice that notes a scan, with no whole lex offered to it, says so, and
    /// a whole lex offered, kept or not, takes that back, as dropping the readings
    /// forgets the scan.
    #[test]
    fn a_scan_that_offered_no_whole_lex_is_noted() {
        let bytes: &[u8] = b"aaa 111 bbb ccc ddd eee fff ggg hhh iii";
        static LARGE: Accountant = Accountant::new(false);
        LARGE.set(Memory::Bytes(1 << 30));
        let lattice = Arc::new(Lattice::new_in(&LARGE));
        assert!(!lattice.scanned_without_a_whole_lex(), "no scan yet");
        lattice.note_a_scan();
        assert!(lattice.scanned_without_a_whole_lex(), "a scan, and no whole lex offered");
        lattice.drop_all();
        assert!(!lattice.scanned_without_a_whole_lex(), "dropped with the lattice's readings, the scan's note described the bytes as they were");
        lattice.note_a_scan();
        let input = Input::with(bytes, Arc::clone(&lattice));
        assert!(input.read().keep_lexer_parts(&mut crate::parallel_lex::lex_significant_parts_owned(bytes)), "the parts fit");
        assert!(!lattice.scanned_without_a_whole_lex(), "a whole lex offered and kept");
        static SMALL: Accountant = Accountant::new(false);
        SMALL.set(Memory::Bytes(64));
        let lattice = Arc::new(Lattice::new_in(&SMALL));
        lattice.note_a_scan();
        let input = Input::with(bytes, Arc::clone(&lattice));
        assert!(!input.read().keep_lexer_parts(&mut crate::parallel_lex::lex_significant_parts_owned(bytes)), "the parts do not fit 64 bytes");
        assert!(!lattice.scanned_without_a_whole_lex(), "a whole lex offered and not kept");
    }

    /// The column of the whole lex is kept in a cell of its own beside the
    /// tokens it marks: made on its first need, read again rather than made
    /// again, counted in the lattice's size and by the memory limit, and
    /// given back with every other reading when the lattice drops what it
    /// keeps. Where the tokens are not kept, it is made for its read alone.
    #[test]
    fn the_column_is_kept_beside_the_tokens_and_given_back_with_them() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        let bytes = mixed(2 * CHUNK + 5, 17);
        let input = Input::with(&bytes, Arc::new(Lattice::new_in(&HERE)));
        let read = input.read();
        assert!(!read.tokens().is_empty(), "the lex is made and kept");
        // SAFETY: `read.reading` is a guard of this lattice's readers, which
        // every drop of its cells goes into.
        let tokens = tokens_bytes(&unsafe { input.lattice().tokens.get(&read.reading) }.expect("the tokens are kept").tokens);
        let column: *const crate::split::Column = read.column();
        let column_bytes = read.column().bytes();
        assert!(column_bytes > 0, "the column marks each token");
        drop(read);
        assert!(std::ptr::eq(column, input.read().column()), "the kept column is read, not made again");
        assert_eq!(input.lattice().size(), tokens + column_bytes, "the tokens and their column");
        assert_eq!(HERE.kept(), (tokens + column_bytes) as u64, "the accountant counts the column");
        assert!(input.lattice().drop_all());
        assert_eq!(input.lattice().size(), 0);
        assert_eq!(HERE.kept(), 0, "dropping what the lattice keeps gives the column's bytes back");
        static NONE: Accountant = Accountant::new(false);
        NONE.set(Memory::Bytes(0));
        let unkept = Input::with(&bytes, Arc::new(Lattice::new_in(&NONE)));
        assert_eq!(unkept.read().column().bytes(), column_bytes, "made for its read alone");
        assert_eq!(unkept.lattice().size(), 0);
        assert_eq!(NONE.kept(), 0);
    }

    /// To make room for a new reading, the readings of the lattice read least
    /// recently are dropped first, and what is kept stays within the limit.
    #[test]
    fn the_least_recently_read_lattice_gives_way() {
        static HERE: Accountant = Accountant::new(false);
        let bytes = mixed(8 * CHUNK, 11);
        let size = ByteCuts::of(&bytes).size() as u64;
        HERE.set(Memory::Bytes(size * 2 + size / 2));
        let inputs: Vec<Input<'_>> = (0..3).map(|_| Input::with(&bytes, Arc::new(Lattice::new_in(&HERE)))).collect();
        assert!(inputs[0].read().cuts().size() > 0);
        assert!(inputs[1].read().cuts().size() > 0);
        assert!(inputs[0].read().cuts().size() > 0, "read again, so the second is the least recently read");
        assert!(inputs[2].read().cuts().size() > 0);
        assert!(inputs[0].lattice().keeps_any(), "read recently, kept");
        assert!(!inputs[1].lattice().keeps_any(), "read least recently, dropped");
        assert!(inputs[2].lattice().keeps_any(), "the newest reading is kept");
        assert!(HERE.kept() <= HERE.budget(), "{} bytes kept against a limit of {}", HERE.kept(), HERE.budget());
    }

    /// Looking at what a lattice keeps through [`Lattice::keeps`] is not a
    /// read: the lattice read least recently gives way however often it is
    /// looked at. A look through [`Lattice::kept`] is a read, and moves it.
    #[test]
    fn a_look_at_what_a_lattice_keeps_is_not_a_read() {
        static HERE: Accountant = Accountant::new(false);
        static THERE: Accountant = Accountant::new(false);
        let bytes = mixed(8 * CHUNK, 11);
        let size = ByteCuts::of(&bytes).size() as u64;
        for accountant in [&HERE, &THERE] {
            accountant.set(Memory::Bytes(size * 2 + size / 2));
        }
        let quiet: Vec<Input<'_>> = (0..3).map(|_| Input::with(&bytes, Arc::new(Lattice::new_in(&HERE)))).collect();
        assert!(quiet[0].read().cuts().size() > 0);
        assert!(quiet[1].read().cuts().size() > 0);
        let keeps = quiet[0].lattice().keeps();
        assert!(keeps.feeds && keeps.first_nul && keeps.present && keeps.utf8, "the four cuts are kept: {keeps:?}");
        assert!(
            !keeps.sketch && !keeps.line_tokens && !keeps.scan_tokens && !keeps.restarts && !keeps.parts && !keeps.tokens,
            "and nothing else: {keeps:?}"
        );
        assert_eq!(quiet[0].lattice().keeps(), keeps, "looked at again");
        assert!(quiet[2].read().cuts().size() > 0);
        assert_eq!(quiet[0].lattice().keeps(), Keeps::default(), "read least recently however often looked at, dropped");
        assert!(quiet[1].lattice().keeps_any(), "read after it, kept");
        assert!(quiet[2].lattice().keeps_any(), "the newest reading is kept");
        let counted: Vec<Input<'_>> = (0..3).map(|_| Input::with(&bytes, Arc::new(Lattice::new_in(&THERE)))).collect();
        assert!(counted[0].read().cuts().size() > 0);
        assert!(counted[1].read().cuts().size() > 0);
        assert!(counted[0].lattice().kept().feeds().is_some(), "a look through kept() reads the line feeds");
        assert!(counted[2].read().cuts().size() > 0);
        assert!(counted[0].lattice().keeps_any(), "read again through kept(), kept");
        assert!(!counted[1].lattice().keeps_any(), "read least recently, dropped");
    }
}
