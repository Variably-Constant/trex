//! A raw search: a byte-pattern, as [`crate::bytepat::parse_raw`] reads one,
//! matched anywhere in an input's bytes.
//!
//! The pattern is compiled to a program of byte steps, a class split into the
//! byte ranges of its characters' UTF-8 forms, and the program runs as a set
//! of threads kept in priority order, one step a byte, so a search never
//! backtracks. One pass gives both match rules. The matches follow
//! leftmost-first, the order in which a pattern's alternatives and
//! quantifiers prefer their readings, and each carries its longest end from
//! the same start, the end leftmost-longest gives: the threads ranked below
//! the first match go on running, marked so they can only lengthen it.
//!
//! An empty match where the previous match ended is skipped, as the regex
//! crate skips one, and an empty match is found only at a character's edge, a
//! stray byte counting as a character, so after one the search steps a
//! character. `.`, a negated class, `\D`, `\W` and `\S` take one character,
//! or one stray byte where no character starts or runs on; a non-empty match
//! starts or ends inside a character only where `\xHH` or a class's byte
//! asks for that byte. Where every match opens with the same bytes, the
//! search goes to their next occurrence with [`crate::byte_simd::find`].
//!
//! A pattern with lookaround, a reference to a group or an atomic group, and
//! one read under the backtracking empty-loop reading whose loops can run
//! empty, runs on a set engine instead, which is to these threads what the
//! token patterns' set engine is to their single-pass engine: the same match
//! rules behind every method here, with a polynomial worst case where the
//! threads' is linear.
//!
//! Two pieces of a token pattern run these programs too. [`BoundBytes`] is a
//! byte-pattern between backticks with named groups, read over one token, and
//! [`ByteSpan`] the pattern of a `\{bytes:...}` atom, which offers every token
//! edge its readings reach, best preferred first.
//!
//! ```
//! use trex::byte_search::RawRegex;
//!
//! // `a|ab` prefers `a`; the longest match from the same start is `ab`.
//! let re = RawRegex::new(b"a|ab").expect("a raw search");
//! let m = re.find_at(b"xaby", 0).expect("a match");
//! assert_eq!((m.start, m.end, m.longest_end), (1, 2, 3));
//!
//! // Groups capture by number and by name, and `.` takes a stray byte.
//! let re = RawRegex::new(br"(?<key>\w+)=(.)").expect("a raw search");
//! let m = re.find_at(b"id=\xff;", 0).expect("a match");
//! assert_eq!(m.groups, [Some((0, 2)), Some((3, 4))]);
//! assert_eq!(re.names(), [("key".to_string(), 1)]);
//!
//! // A lookahead reads past the match, and a reference repeats a group.
//! let re = RawRegex::new(br"(\w)\1(?=!)").expect("a raw search");
//! let m = re.find_at(b"aa bb!", 0).expect("a match");
//! assert_eq!((m.start, m.end), (3, 5));
//! ```

use std::borrow::Borrow;
use std::sync::Arc;

use crate::ast::EmptyLoop;
use crate::byte_nfa::ByteClass;
use crate::bytepat::{self, BytePat, ByteClassKind, Capture, Look};
use crate::engine::Span;

mod ends;
mod lines;
mod place_map;
mod scout;
mod set_engine;
mod sketch;

pub use ends::EndSearch;
pub use lines::LineSearch;
pub use place_map::PlaceMap;
pub use scout::Scout;
pub use sketch::GramSketch;

/// One step of a compiled pattern. The steps from `Close` on are the set
/// engine's: a program holding one runs there.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Inst {
    /// Take one byte `class` holds.
    Byte { class: ByteClass, next: usize },
    /// Take one stray byte, one no character starts at or runs on through,
    /// that `except` does not hold.
    Stray { except: ByteClass, next: usize },
    /// Go on at both, `first` preferred.
    Split { first: usize, second: usize },
    /// Record the position in `slot`.
    Save { slot: usize, next: usize },
    /// Go on where `look` holds.
    Look { look: Look, next: usize },
    /// A match.
    Match,
    /// Close `group`: its span is from the position in the slot `open` to this
    /// one, the span it held until now staying readable while it runs.
    Close { group: usize, open: usize, next: usize },
    /// Go on where `body` reads from here, or where it does not if `negated`.
    Ahead { body: usize, negated: bool, next: usize },
    /// Go on where `body` reads to here from `least` to `most` bytes back, or
    /// where it does not if `negated`.
    Behind { body: usize, negated: bool, least: usize, most: Option<usize>, next: usize },
    /// Go on from where the reading of `body` it prefers ends.
    Atomic { body: usize, next: usize },
    /// Take what `group` last took, and under `fold` the characters those
    /// fold with.
    BackRef { group: usize, fold: Option<bytepat::ByteFold>, next: usize },
    /// Begin a run of loop `id`, marked as having taken nothing.
    Iterate { id: usize, next: usize },
    /// End a run of loop `id`: leave the loop where the run took nothing, and
    /// go on at `again` where it took a byte.
    Iterated { id: usize, exit: usize, again: usize },
    /// The end of a body.
    Done,
}

/// A byte-pattern compiled for a raw search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawRegex {
    insts: Vec<Inst>,
    start: usize,
    /// How many groups capture, numbered from 1.
    groups: usize,
    /// Each named group's name and number, in the order the pattern opens them.
    names: Vec<(String, usize)>,
    /// The groups every match takes, by number from 1, ascending.
    certain: Vec<usize>,
    /// The bytes every match opens with.
    prefix: Vec<u8>,
    /// The longest run of bytes every match holds.
    required: Vec<u8>,
    /// Whether `required` is the whole pattern.
    literal: bool,
    /// Runs of bytes, folded to ASCII lower case, one of which every match holds.
    folded: Vec<Vec<u8>>,
    /// Every run of bytes every match holds beside `prefix`, the longest
    /// first, each with when a call looks for it.
    runs: Vec<Held>,
    /// What the set engine holds beside the steps, for a pattern it runs.
    set: Option<Box<set_engine::Program>>,
}

/// A run of bytes every match holds, made ready to be found, with where a
/// match that holds it can start.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Held {
    finder: crate::byte_simd::Finder,
    /// The fewest bytes from a match's start to the run.
    least: usize,
    /// The most, `None` where no count bounds it.
    most: Option<usize>,
    /// The bytes that can come between a match's start and the run.
    before: Before,
    /// When a call looks for the run.
    when: When,
}

/// When a call looks for a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum When {
    /// From the call's first start: the run is a bounded distance from a
    /// match's start, or each part ahead of it names the bytes it takes.
    AtOnce,
    /// Once the threads begun at one start of the call have read more than
    /// this many bytes: the run is any distance from a match's start behind
    /// a wide part, the first of which begins after at most this many bytes
    /// of a match, so threads that read further have come into that part.
    After(usize),
    /// At no time: the run is any distance off behind a wide part, and no
    /// count bounds the bytes ahead of that part.
    Never,
}

/// Which of a raw search's runs a call jumps by: the forms of the search a
/// scan's route table times against each other, each finding what the search
/// finds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Jump {
    /// The runs a call looks for from its first start: a run a bounded
    /// distance from a match's start, and one behind parts that name the
    /// bytes they take. The fixed rule's form, which every search but a
    /// route the table chose takes.
    Plain,
    /// Every run, each looked for from the call's first start.
    EveryRun,
    /// The plain form's runs, and a run any distance off behind a wide part
    /// once the threads begun at one start of the call have read into that
    /// part.
    Waiting,
    /// No run: the search by the bytes every match opens with alone.
    Opening,
}

impl Jump {
    /// Whether a call of this form looks for a run that is looked for `when`,
    /// the threads begun at the call's last start having read `taken` bytes.
    fn looks(self, when: When, taken: usize) -> bool {
        match (self, when) {
            (Jump::Opening, _any_run) => false,
            (Jump::EveryRun, _any_run) => true,
            (Jump::Plain | Jump::Waiting, When::AtOnce) => true,
            (Jump::Waiting, When::After(read)) => taken > read,
            (Jump::Plain, When::After(_read)) => false,
            (Jump::Plain | Jump::Waiting, When::Never) => false,
        }
    }

    /// Whether a call of this form reads otherwise than the plain form does
    /// for a search with `runs`: where it does not, the two are one route.
    fn reads_apart(self, runs: &[Held]) -> bool {
        match self {
            Jump::Plain => false,
            Jump::EveryRun => runs.iter().any(|run| run.when != When::AtOnce),
            Jump::Waiting => runs.iter().any(|run| matches!(run.when, When::After(_read))),
            Jump::Opening => runs.iter().any(|run| run.when == When::AtOnce),
        }
    }
}

impl Held {
    /// The earliest start, at `at` or after it, of a match that holds this
    /// run at `place`: every byte from the start to the run is one that can
    /// come before it, and the run is no further from the start than its most.
    fn floor(&self, input: &[u8], place: usize, at: usize) -> usize {
        let low = self.most.map_or(at, |most| at.max(place.saturating_sub(most)));
        match &self.before {
            Before::Any => low,
            Before::AllBut(left_out) => crate::byte_simd::nth_byte_back(&input[low..place], *left_out, 1).map_or(low, |last| low + last + 1),
            Before::Among(bits) => {
                let mut start = place;
                while start > low && bytepat::marked(bits, input[start - 1]) {
                    start -= 1;
                }
                start
            }
        }
    }
}

/// The bytes that can come between a match's start and a run it holds, in the
/// form the earliest start is read by.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Before {
    /// Any byte: nothing between rules a start out.
    Any,
    /// Any byte but this one, whose last place before the run is found a
    /// block of bytes at a time.
    AllBut(u8),
    /// The bytes whose bits are set, a bit a byte, read back from the run a
    /// byte at a time.
    Among([u64; 4]),
}

impl Before {
    /// `set` in the form it is read by, `None` being any byte: a set that
    /// leaves no byte out is any byte too, and one that leaves out a single
    /// byte is told from the rest.
    fn of(set: Option<[u64; 4]>) -> Before {
        let Some(bits) = set else { return Before::Any };
        let mut left_out = (0..=u8::MAX).filter(|&byte| !bytepat::marked(&bits, byte));
        match (left_out.next(), left_out.next()) {
            (None, _no_other) => Before::Any,
            (Some(byte), None) => Before::AllBut(byte),
            (Some(_first), Some(_second)) => Before::Among(bits),
        }
    }
}

/// Where a call last found a run: the place, the earliest start that can
/// hold the run there, and how far off the place lay from where the call
/// looked for it; and whether the call looks for the run yet.
#[derive(Clone, Copy, Default)]
struct Sighting {
    seen: bool,
    place: usize,
    floor: usize,
    off: usize,
    come: bool,
}

/// How many runs' places a call holds without the heap. A search keeps every
/// run every match holds and jumps by them all; a call of a search with more
/// runs than this holds their places on the heap.
const NEAR_RUNS: usize = 4;

/// Room for the sightings of `runs` runs: in `near` where they fit, and else
/// in `far`.
fn sightings_of<'s>(near: &'s mut [Sighting; NEAR_RUNS], far: &'s mut Vec<Sighting>, runs: usize) -> &'s mut [Sighting] {
    match near.get_mut(..runs) {
        Some(near) => near,
        None => {
            far.resize(runs, Sighting::default());
            far.as_mut_slice()
        }
    }
}

/// Every run each match of `pattern` holds beside its opening bytes
/// `prefix`, `lengths` being the lengths in `pattern`, made ready to be
/// found: the longest first and the earlier of two as long, a run that is the
/// opening bytes or the start of them left out, each with when a call looks
/// for it. The plain form looks for none any distance off behind a wide part:
/// finding it reads the input once more, and where the bytes between it and
/// a start are all ones that part takes, no start is ruled out by it.
fn held(pattern: &BytePat, lengths: &mut bytepat::Lengths<'_>, prefix: &[u8]) -> Vec<Held> {
    let mut runs = bytepat::held_runs(pattern, lengths);
    runs.retain(|run| !(run.most == Some(0) && prefix.starts_with(&run.bytes)));
    runs.sort_by_key(|run| std::cmp::Reverse(run.bytes.len()));
    runs.into_iter()
        .map(|run| Held {
            finder: crate::byte_simd::Finder::new(&run.bytes),
            least: run.least,
            most: run.most,
            before: Before::of(run.before),
            when: match (run.most, run.wide) {
                (Some(_bounded), _wide_or_not) => When::AtOnce,
                (None, bytepat::Wide::No) => When::AtOnce,
                (None, bytepat::Wide::After(Some(read))) => When::After(read),
                (None, bytepat::Wide::After(None)) => When::Never,
            },
        })
        .collect()
}

impl RawRegex {
    /// The next place a match can start, at `at` or after it and no later
    /// than `last`, for a search with no thread alive there: `None` where no
    /// match starts in between.
    ///
    /// A match opens with the opening bytes and holds each kept run, so the
    /// place is one the opening bytes occur at from which every run is within
    /// reach: the run occurs at or after the place plus its fewest, and the
    /// place is at or after the earliest start that can hold the run there.
    /// A place short of that start cannot open a match, nor can any place
    /// between the two, so the search moves up to the furthest such start
    /// the runs sighted give and looks for the opening bytes again.
    ///
    /// `sightings` holds where the call last found each run, so a stretch of
    /// the input is read once for a run. A run with no sighting ahead of the
    /// place is looked for again, one at a time: first a run never looked
    /// for, then the run that lay furthest off the last time. So a run the
    /// input seldom holds is asked before one it holds everywhere, whichever
    /// the pattern writes first, and where it occurs no more the search ends.
    ///
    /// Where `last` is short of the input's end, a run is read only where its
    /// most bounds it, in the window a start by `last` allows.
    ///
    /// The runs looked for are those `jump` names. `taken` is how many bytes
    /// the threads begun at the start this call last gave had read when the
    /// last of them ended, 0 where it has given none: a run that waits on the
    /// threads is looked for from the first time they have read past what it
    /// waits for.
    fn next_start(&self, input: &[u8], mut at: usize, last: usize, taken: usize, jump: Jump, sightings: &mut [Sighting]) -> Option<usize> {
        let open = last >= input.len();
        for (run, sighting) in self.runs.iter().zip(sightings.iter_mut()) {
            sighting.come |= jump.looks(run.when, taken);
        }
        'place: loop {
            if !self.prefix.is_empty() {
                let window = last.saturating_add(self.prefix.len()).min(input.len());
                match crate::byte_simd::find(&input[at.min(window)..window], &self.prefix) {
                    Some(k) if at + k <= last => at += k,
                    _none_in_time => return None,
                }
            } else if at > last {
                return None;
            }
            loop {
                // The furthest start the runs sighted ahead give, and the
                // run to look for next among the others.
                let mut reach = at;
                let mut next: Option<(usize, usize)> = None;
                for (index, (run, sighting)) in self.runs.iter().zip(sightings.iter()).enumerate() {
                    if !sighting.come || (!open && run.most.is_none()) {
                        continue;
                    }
                    if sighting.seen && sighting.place >= at.saturating_add(run.least) {
                        reach = reach.max(sighting.floor);
                        continue;
                    }
                    let off = if sighting.seen { sighting.off } else { usize::MAX };
                    if next.is_none_or(|(_index, furthest)| off > furthest) {
                        next = Some((index, off));
                    }
                }
                if reach > at {
                    at = reach;
                    continue 'place;
                }
                let Some((index, _off)) = next else { return Some(at) };
                let run = &self.runs[index];
                let end = match run.most {
                    Some(most) if !open => last.saturating_add(most).saturating_add(run.finder.needle().len()).min(input.len()),
                    _open_or_bounded_by_nothing => input.len(),
                };
                let from = at.saturating_add(run.least);
                if from > end {
                    return None;
                }
                let off = run.finder.find(&input[from..end])?;
                sightings[index] = Sighting { seen: true, place: from + off, floor: run.floor(input, from + off, at), off, come: true };
            }
        }
    }
}

/// One match of a raw search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawMatch {
    /// Where the match starts.
    pub start: usize,
    /// Where it ends, by leftmost-first.
    pub end: usize,
    /// Where the longest match from the same start ends, by leftmost-longest:
    /// at `end` or after it.
    pub longest_end: usize,
    /// Each capturing group's span, by number from 1; `None` for a group the
    /// match did not take.
    pub groups: Vec<Option<(usize, usize)>>,
}

/// A raw search as a [`crate::ast::Pattern`] keeps it: the source it was read
/// from, and its program, which every cursor running it shares.
#[derive(Clone)]
pub struct RawSearch {
    source: String,
    regex: Arc<RawRegex>,
    /// What the search is against the token cut, where the split reads it.
    split: Option<Arc<crate::split::Split>>,
    /// Each group's register name, sorted as a match holds its registers: a
    /// named group's name, any other's number.
    names: Arc<[String]>,
    /// The group, by number from 0, each of `names` is.
    order: Vec<usize>,
}

impl std::fmt::Debug for RawSearch {
    /// The source alone, which the program is compiled from.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("RawSearch").field(&self.source).finish()
    }
}

impl PartialEq for RawSearch {
    /// Two searches are one where they hold one source and one program. What
    /// a source was read under shows in its program, and where two readings
    /// compile alike, as they do for a pattern with no loop that can run
    /// empty, the two find the same matches. The split is made of those too.
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source && self.regex == other.regex && self.names == other.names && self.order == other.order
    }
}

impl Eq for RawSearch {}

impl RawSearch {
    /// The raw search `src` spells, refused where it nests deeper than `limit`
    /// groups, with `(?i)` in force from its start where `fold` holds and
    /// `(?U)` where `swap_greed` does.
    ///
    /// # Errors
    ///
    /// The first construct [`crate::bytepat::parse_raw`] refuses, or the limit,
    /// at the byte the reading stopped at.
    pub fn parse(src: &str, limit: u32, fold: bool, swap_greed: bool) -> Result<RawSearch, crate::parser::ParseError> {
        RawSearch::parse_reading(src, limit, fold.then_some(bytepat::ByteFold::Simple), swap_greed, EmptyLoop::Thompson)
    }

    /// [`Self::parse`] with the fold named, `(?ia)` in force from the start
    /// under [`bytepat::ByteFold::Ascii`], and its empty loops read as `empty`
    /// says, which the search holds at every entry point from then on.
    ///
    /// # Errors
    ///
    /// As [`Self::parse`].
    pub(crate) fn parse_reading(
        src: &str,
        limit: u32,
        fold: Option<bytepat::ByteFold>,
        swap_greed: bool,
        empty: EmptyLoop,
    ) -> Result<RawSearch, crate::parser::ParseError> {
        let pattern = bytepat::parse_raw_at(src.as_bytes(), limit, fold, swap_greed)
            .map_err(|(pos, msg)| crate::parser::ParseError { pos, msg })?;
        let regex = RawRegex::compile_reading(&pattern, empty);
        let written = regex.capture_names();
        let mut order: Vec<usize> = (0..written.len()).collect();
        order.sort_by(|&a, &b| written[a].cmp(&written[b]));
        let names = order.iter().map(|&k| written[k].clone()).collect();
        let regex = Arc::new(regex);
        let split = crate::split::Split::of_search(&pattern, &regex).map(Arc::new);
        Ok(RawSearch { source: src.to_string(), regex, split, names, order })
    }

    /// What the search is against the token cut, where it is one of the
    /// shapes the split reads: made once where the search is read, so a
    /// route that reads by it parses nothing again.
    pub(crate) fn split(&self) -> Option<&crate::split::Split> {
        self.split.as_deref()
    }

    /// The source the search was read from.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The compiled search.
    #[must_use]
    pub fn regex(&self) -> &RawRegex {
        &self.regex
    }

    /// The register names every match binds, in the order the pattern writes
    /// its groups.
    #[must_use]
    pub fn certain_names(&self) -> Vec<String> {
        let names = self.regex.capture_names();
        self.regex.certain_groups().iter().map(|&k| names[k - 1].clone()).collect()
    }

    /// The compiled search, shared, for a cursor that outlives the borrow of
    /// its pattern.
    #[must_use]
    pub fn shared(&self) -> Arc<RawRegex> {
        Arc::clone(&self.regex)
    }

    /// `m` as a [`crate::engine::Match`]: its span, and each group's span under
    /// its register name, where a group the match did not take holds an empty
    /// span at the input's start and is named as one that took no part, as a
    /// token pattern's register that bound nothing is.
    #[must_use]
    pub fn to_match(&self, m: &RawMatch) -> crate::engine::Match {
        if self.order.is_empty() {
            return crate::engine::Match::plain(m.start, m.end);
        }
        let no_part: Vec<usize> = self.order.iter().enumerate().filter(|&(_, &k)| m.groups[k].is_none()).map(|(i, _)| i).collect();
        if self.order.iter().all(|&k| m.groups[k].is_none_or(|(_, e)| e <= u32::MAX as usize)) {
            let spans: Vec<Span> = self.order.iter().map(|&k| m.groups[k].map_or(Span { start: 0, end: 0 }, |(s, e)| span(s, e))).collect();
            return crate::engine::Match::bound(m.start, m.end, crate::engine::Regs::from_slice(&spans), Arc::clone(&self.names))
                .with_no_part(no_part);
        }
        let wide: Vec<crate::engine::WideSpan> = self
            .order
            .iter()
            .map(|&k| m.groups[k].map_or(crate::engine::WideSpan { start: 0, end: 0 }, |(start, end)| crate::engine::WideSpan { start, end }))
            .collect();
        let unset = vec![Span { start: 0, end: 0 }; wide.len()];
        crate::engine::Match::bound(m.start, m.end, crate::engine::Regs::from_slice(&unset), Arc::clone(&self.names))
            .with_no_part(no_part)
            .with_wide(wide)
    }
}

/// One end the readings of a pattern reach from a start, and what the
/// preferred reading to it took.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Reached {
    /// Where the reading ends.
    pub(crate) end: usize,
    /// Each capturing group's span, by number from 1, `None` for a group the
    /// reading did not take; empty where the groups were not asked for.
    pub(crate) groups: Vec<Option<(usize, usize)>>,
}

/// What the readings of one start came to.
#[derive(Clone, Debug)]
pub(crate) struct Ends {
    /// Every end, the one the pattern prefers first.
    pub(crate) reached: Vec<Reached>,
    /// How many ends are preferred above the first reading that turned on a byte
    /// `input` does not hold: a stream's later bytes can change that reading and
    /// those below it, never those above.
    pub(crate) open: Option<usize>,
}

/// A byte-pattern between backticks with named groups: a token it matches
/// binds the part each group took as a register of the token pattern.
///
/// A token matches by the byte-pattern's whole-token test. The spans come from
/// a program that reads a token as that test does, run once the test has
/// passed, so they cost a pattern nothing on a token it does not match.
#[derive(Clone, PartialEq, Eq)]
pub struct BoundBytes {
    pattern: BytePat,
    regex: Arc<RawRegex>,
    /// Each named group's register and number, in the order the pattern opens
    /// them.
    names: Vec<(String, usize)>,
}

impl std::fmt::Debug for BoundBytes {
    /// The pattern alone, which the program is compiled from.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("BoundBytes").field(&self.pattern).finish()
    }
}

impl BoundBytes {
    /// The named groups of `pattern`, a byte-pattern as a token reads one,
    /// its empty loops read as `empty` says.
    #[must_use]
    pub fn new(pattern: BytePat, empty: EmptyLoop) -> BoundBytes {
        let regex = RawRegex::compile_token(&pattern, empty);
        let names = regex.names.clone();
        BoundBytes { pattern, regex: Arc::new(regex), names }
    }

    /// Whether `text`, one token's bytes, matches whole.
    #[must_use]
    pub fn matches_whole(&self, text: &[u8]) -> bool {
        self.pattern.matches_whole(text)
    }

    /// The pattern with nothing bound, which matches the same tokens.
    #[must_use]
    pub fn plain(&self) -> BytePat {
        self.pattern.without_names()
    }

    /// The registers the named groups bind, in the order the pattern opens
    /// them.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.names.iter().map(|(name, _)| name.as_str())
    }

    /// The registers every token this matches binds.
    #[must_use]
    pub fn certain_names(&self) -> Vec<String> {
        certain_of(&self.regex, &self.names)
    }

    /// Each register with the span its group took in `text`, one token's
    /// bytes, by the reading the pattern prefers among those taking the whole
    /// token. A group that reading did not take is left out, and so is every
    /// group where no reading takes the whole token.
    pub(crate) fn bound_in(&self, text: &[u8]) -> Vec<(&str, (usize, usize))> {
        let ends = self.regex.ends_from(text, 0, text.len(), true, &mut |at| at == text.len());
        ends.reached.first().map_or_else(Vec::new, |reading| bound_of(&self.names, reading))
    }

    /// `rename` applied to every register this binds.
    pub(crate) fn rename(&mut self, rename: &dyn Fn(&mut String)) {
        self.names.iter_mut().for_each(|(name, _)| rename(name));
    }
}

/// The byte-pattern of a `\{bytes:...}` atom: a raw search run from a token's
/// first byte, offering every token edge its readings reach, in the order the
/// pattern prefers them.
///
/// Inside it the language is a raw search's whole, and every assertion reads
/// the input around the span. Only a named group binds, as between backticks.
#[derive(Clone, PartialEq, Eq)]
pub struct ByteSpan {
    source: String,
    regex: Arc<RawRegex>,
    /// Each named group's register and number, in the order the pattern opens
    /// them.
    names: Vec<(String, usize)>,
    /// Whether a reading can take no byte.
    empty: bool,
    /// Whether a reading begins and ends at any byte, inside a token as at its
    /// edges, rather than from a token's first byte to a token's edge.
    any_byte: bool,
    /// The bytes a reading can begin with, as a set of 256 bits; every byte
    /// where a reading can take none.
    starts: [u64; 4],
}

impl std::fmt::Debug for ByteSpan {
    /// The source alone, which the program is compiled from.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("ByteSpan").field(&self.source).finish()
    }
}

impl ByteSpan {
    /// The atom whose pattern is `src`, written inside `outer` groups of a
    /// token pattern nesting at most `limit` deep, with `(?U)` in force from
    /// its start where `swap_greed` holds and its empty loops read as `empty`
    /// says; its readings begin and end at any byte where `any_byte` is true.
    ///
    /// # Errors
    ///
    /// The first construct [`crate::bytepat::parse_raw`] refuses, or the limit,
    /// with the byte of `src` the reading stopped at.
    pub(crate) fn parse(
        src: &str,
        outer: u32,
        limit: u32,
        swap_greed: bool,
        empty: EmptyLoop,
        any_byte: bool,
    ) -> Result<ByteSpan, (usize, String)> {
        let pattern = bytepat::parse_raw_within(src.as_bytes(), outer, limit, swap_greed)?;
        let regex = RawRegex::compile_reading(&pattern, empty);
        let names = regex.names.clone();
        Ok(ByteSpan {
            source: src.to_string(),
            empty: bytepat::nullable(&pattern),
            starts: bytepat::first_bytes(&pattern),
            regex: Arc::new(regex),
            names,
            any_byte,
        })
    }

    /// The bytes a reading can begin with, as a set of 256 bits.
    #[must_use]
    pub(crate) fn starts(&self) -> [u64; 4] {
        self.starts
    }

    /// The spans a raw search of the pattern finds from byte `from` on,
    /// leftmost first and apart: what a `(?bytes:...)` leaf that is a whole
    /// pattern matches, where every reading of it takes a byte.
    #[must_use]
    pub(crate) fn matches_from(&self, input: &[u8], from: usize) -> Vec<Span> {
        self.regex.matches_from(input, from, None).map(|m| span(m.start, m.end)).collect()
    }

    /// The first span a raw search of the pattern finds at or after byte
    /// `at`, as [`Self::matches_from`] reads the leaf.
    #[must_use]
    pub(crate) fn first_from(&self, input: &[u8], at: usize) -> Option<Span> {
        self.regex.find_at(input, at).map(|m| span(m.start, m.end))
    }

    /// Whether a reading begins and ends at any byte, inside a token as at its
    /// edges: `(?bytes:...)`, where `\{bytes:...}` reads from a token's first
    /// byte to a token's edge.
    #[must_use]
    pub fn any_byte(&self) -> bool {
        self.any_byte
    }

    /// The source the pattern was read from.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Whether the source is spaces alone, which match only themselves.
    #[must_use]
    pub(crate) fn is_of_spaces(&self) -> bool {
        !self.source.is_empty() && self.source.chars().all(char::is_whitespace)
    }

    /// Whether a reading can take no byte, and so no token.
    #[must_use]
    pub fn can_be_empty(&self) -> bool {
        self.empty
    }

    /// The registers the named groups bind, in the order the pattern opens
    /// them.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.names.iter().map(|(name, _)| name.as_str())
    }

    /// The registers every match binds.
    #[must_use]
    pub fn certain_names(&self) -> Vec<String> {
        certain_of(&self.regex, &self.names)
    }

    /// The same atom binding nothing, which offers the same ends.
    #[must_use]
    pub fn unbound(&self) -> ByteSpan {
        ByteSpan { names: Vec::new(), ..self.clone() }
    }

    /// How many bytes before a position a reading from there reads by its
    /// lookbehinds.
    #[must_use]
    pub(crate) fn reaches_back(&self) -> usize {
        self.regex.reaches_back()
    }

    /// Every position from `from` to `limit` a reading begun at `from` ends at
    /// that `edge` takes, the one the pattern prefers first.
    pub(crate) fn ends_from(&self, input: &[u8], from: usize, limit: usize, edge: &mut dyn FnMut(usize) -> bool) -> Ends {
        self.regex.ends_from(input, from, limit, !self.names.is_empty(), edge)
    }

    /// Each register with the span its group took in `reading`, a group the
    /// reading did not take left out.
    pub(crate) fn bound_in(&self, reading: &Reached) -> Vec<(&str, (usize, usize))> {
        bound_of(&self.names, reading)
    }

    /// `rename` applied to every register this binds.
    pub(crate) fn rename(&mut self, rename: &dyn Fn(&mut String)) {
        self.names.iter_mut().for_each(|(name, _)| rename(name));
    }
}

/// Which of `names`, each a register and a group's number, name groups every
/// match of `regex` takes.
fn certain_of(regex: &RawRegex, names: &[(String, usize)]) -> Vec<String> {
    names.iter().filter(|(_, k)| regex.certain.contains(k)).map(|(name, _)| name.clone()).collect()
}

/// Each of `names`, a register and a group's number, with the span `reading`
/// holds for its group, a group it did not take left out.
fn bound_of<'a>(names: &'a [(String, usize)], reading: &Reached) -> Vec<(&'a str, (usize, usize))> {
    names.iter().filter_map(|(name, k)| reading.groups[k - 1].map(|span| (name.as_str(), span))).collect()
}

/// `start..end` as a span.
pub(crate) fn span(start: usize, end: usize) -> Span {
    Span { start: start as u32, end: end as u32 }
}

/// Every match of a raw search in an input, leftmost-first, each starting
/// where the one before it ended: an empty match where the previous match
/// ended is skipped, the search stepping one character past it.
#[derive(Clone, Debug)]
pub struct RawMatches<'h, R> {
    regex: R,
    input: &'h [u8],
    at: usize,
    last_end: Option<usize>,
}

impl<'h, R: Borrow<RawRegex>> RawMatches<'h, R> {
    /// The matches of `regex` in `input` from `from` on, `last_end` the end of
    /// the match before them where one ended.
    #[must_use]
    pub fn new(regex: R, input: &'h [u8], from: usize, last_end: Option<usize>) -> Self {
        RawMatches { regex, input, at: from, last_end }
    }
}

impl<R: Borrow<RawRegex>> Iterator for RawMatches<'_, R> {
    type Item = RawMatch;

    fn next(&mut self) -> Option<RawMatch> {
        self.regex.borrow().next_match(self.input, &mut self.at, &mut self.last_end)
    }
}

/// How far a raw search over a stream has read, and the steps the threads
/// begun before that point wait at there. No match spans a point where none
/// is alive, so every match starting before the last such point ends before
/// it and is one a search of the whole stream finds, whatever bytes follow.
#[derive(Clone, Debug, Default)]
pub struct StreamState {
    /// The position read to, in the bytes [`RawRegex::advance`] is handed.
    at: usize,
    /// The steps the threads begun before `at` wait at there.
    alive: Vec<usize>,
    /// The last position read where no thread begun before it was alive.
    cut: usize,
    /// The states begun before `at` that wait at it, for a pattern the set
    /// engine runs.
    threads: Vec<set_engine::Thread>,
    /// One past the furthest byte those states and every state before them
    /// looked at, for a pattern the set engine runs.
    looked: usize,
}

impl StreamState {
    /// A stream's state begun afresh at `at`, as the reading goes on from the
    /// end of a match settled there: no thread begun before `at` is alive, so
    /// the cut is `at`.
    pub(crate) fn begun_at(at: usize) -> StreamState {
        StreamState { at, alive: Vec::new(), cut: at, threads: Vec::new(), looked: at }
    }

    /// The last position read where no thread begun before it was alive:
    /// every match starting before it ends before it.
    #[must_use]
    pub fn cut(&self) -> usize {
        self.cut
    }

    /// The state once the first `by` bytes of the stream's bytes are dropped,
    /// `by` at most [`Self::cut`].
    pub fn shift(&mut self, by: usize) {
        self.at -= by;
        self.cut -= by;
        self.looked = self.looked.saturating_sub(by);
        set_engine::shift(&mut self.threads, by);
    }
}

impl RawRegex {
    /// The raw search `src` spells.
    ///
    /// # Errors
    ///
    /// A message naming the first construct [`crate::bytepat::parse_raw`]
    /// refuses.
    pub fn new(src: &[u8]) -> Result<RawRegex, String> {
        Ok(RawRegex::compile(&bytepat::parse_raw(src)?))
    }

    /// The raw search of `pattern`, a byte-pattern read as
    /// [`crate::bytepat::parse_raw`] reads one.
    #[must_use]
    pub fn compile(pattern: &BytePat) -> RawRegex {
        RawRegex::compile_reading(pattern, EmptyLoop::Thompson)
    }

    /// [`Self::compile`] with the pattern's empty loops read as `empty` says.
    /// The two readings differ only for a loop that can run empty; a pattern
    /// holding none compiles the same under either.
    #[must_use]
    pub(crate) fn compile_reading(pattern: &BytePat, empty: EmptyLoop) -> RawRegex {
        RawRegex::compile_program(pattern, empty, false)
    }

    /// `pattern` compiled as a token reads it, its empty loops read as `empty`
    /// says: a class takes a whole character and never a stray byte.
    #[must_use]
    pub(crate) fn compile_token(pattern: &BytePat, empty: EmptyLoop) -> RawRegex {
        RawRegex::compile_program(pattern, empty, true)
    }

    /// The program of `pattern`, its empty loops read as `empty` says, read as
    /// a token reads it where `token` holds.
    fn compile_program(pattern: &BytePat, empty: EmptyLoop, token: bool) -> RawRegex {
        let mut names = Vec::new();
        let mut groups = 0;
        named_groups(pattern, &mut names, &mut groups);
        let mut certain = Vec::new();
        certain_groups(pattern, &mut certain);
        certain.sort_unstable();
        certain.dedup();
        let checks = empty == EmptyLoop::Perl && bytepat::empty_loop_needs_set_engine(pattern);
        let on_set_engine = checks || bytepat::needs_set_engine(pattern);
        let lengths = bytepat::Lengths::of_pattern(pattern, groups);
        let mut c = Compiler { insts: Vec::new(), set: on_set_engine, checks, token, groups, loops: 0, bodies: Vec::new(), lengths };
        let matched = c.push(Inst::Match);
        let close = c.push(Inst::Save { slot: 1, next: matched });
        let body = c.compile(pattern, close, true);
        let start = c.push(Inst::Save { slot: 0, next: body });
        let set = on_set_engine.then(|| {
            let mut held = Vec::new();
            let mut sets = Vec::new();
            groups_read_and_set(pattern, &mut held, &mut sets);
            held.sort_unstable();
            held.dedup();
            held.retain(|&k| k <= groups);
            let held = held.into_iter().flat_map(|k| [2 * k, 2 * k + 1, open_slot(groups, k)]).collect();
            let reaches_back = reach_back(pattern, &mut c.lengths);
            Box::new(set_engine::Program { bodies: std::mem::take(&mut c.bodies), held, width: open_slot(groups, groups) + 1, reaches_back })
        });
        let (required, literal) = pattern.required_bytes();
        let folded = pattern.folded_runs();
        let prefix = pattern.literal_prefix();
        let runs = held(pattern, &mut c.lengths, &prefix);
        RawRegex { insts: c.insts, start, groups, names, certain, prefix, required, literal, folded, runs, set }
    }

    /// The longest run of bytes every match holds, empty where no run is
    /// certain.
    #[must_use]
    pub fn required_bytes(&self) -> &[u8] {
        &self.required
    }

    /// Runs of bytes, folded to ASCII lower case, one of which every match holds,
    /// as [`crate::bytepat::BytePat::folded_runs`] gives them; empty where none is
    /// certain.
    #[must_use]
    pub fn folded_runs(&self) -> &[Vec<u8>] {
        &self.folded
    }

    /// Whether [`Self::required_bytes`] are the whole pattern, so a match is
    /// exactly where they occur.
    #[must_use]
    pub fn is_literal(&self) -> bool {
        self.literal
    }

    /// Whether the program holds a step that takes a stray byte, which a search
    /// by states leaves out.
    #[must_use]
    pub fn takes_stray_bytes(&self) -> bool {
        self.insts.iter().any(|inst| matches!(inst, Inst::Stray { .. }))
    }

    /// How many bytes before a position a search from there reads by its
    /// lookbehinds, beyond what a resumed search keeps for itself.
    #[must_use]
    pub(crate) fn reaches_back(&self) -> usize {
        self.set.as_ref().map_or(0, |set| set.reaches_back)
    }

    /// The groups every match takes, by number from 1, ascending: those under
    /// no `*`, `?` or count that may run zero times, nor any negative
    /// assertion, and present in every branch of each alternation around them.
    #[must_use]
    pub fn certain_groups(&self) -> &[usize] {
        &self.certain
    }

    /// How many groups capture, numbered from 1.
    #[must_use]
    pub fn groups(&self) -> usize {
        self.groups
    }

    /// Each named group's name and number, in the order the pattern opens
    /// them.
    #[must_use]
    pub fn names(&self) -> &[(String, usize)] {
        &self.names
    }

    /// The leftmost-first match in `input` starting at `from` or after it,
    /// look-around reading the bytes before `from` too; `None` where there is
    /// none, or `from` is past the input's end.
    #[must_use]
    pub fn find_at(&self, input: &[u8], from: usize) -> Option<RawMatch> {
        self.find_starting(input, from, input.len())
    }

    /// [`Self::find_at`] for a match starting no later than `last`, which stops
    /// reading once the readings begun by then have ended.
    #[must_use]
    pub fn find_starting(&self, input: &[u8], from: usize, last: usize) -> Option<RawMatch> {
        self.find_starting_by(input, from, last, Jump::Plain)
    }

    /// [`Self::find_starting`], reading the match's longest end only where
    /// `longest` asks for it: otherwise the readings ranked below the match
    /// end with it and its longest end is its end, so a lazy span's own
    /// reading stops at its match.
    #[must_use]
    pub fn find_starting_reading(&self, input: &[u8], from: usize, last: usize, longest: bool) -> Option<RawMatch> {
        let found = if longest {
            self.find_by::<false, true>(input, from, last, Jump::Plain)
        } else {
            self.find_by::<false, false>(input, from, last, Jump::Plain)
        };
        found.map(|(found, _settled)| found)
    }

    /// [`Self::find_starting`] jumping by the runs `jump` names: the match is
    /// the same whichever it names.
    pub(crate) fn find_starting_by(&self, input: &[u8], from: usize, last: usize, jump: Jump) -> Option<RawMatch> {
        self.find_by::<false, true>(input, from, last, jump).map(|(found, _settled)| found)
    }

    /// [`Self::find_starting_by`], and under `STREAM` whether the match is
    /// settled where `input` is the start of a stream with more to come:
    /// every thread ranked above it ended before the input did, and none of
    /// the bytes that decided it, an assertion's or a character's edge, is
    /// past the input's end. A thread ranked below the match can only lengthen
    /// its longest end, so where `LONGEST` does not ask for that end, as a
    /// stream never does, those threads end with the match and the longest
    /// end it gives is not the whole one. A lazy span's own reading is one of
    /// them, and under `.` taking every byte it would otherwise run to the
    /// input's end for every match.
    fn find_by<const STREAM: bool, const LONGEST: bool>(&self, input: &[u8], from: usize, last: usize, jump: Jump) -> Option<(RawMatch, bool)> {
        if from > input.len() {
            return None;
        }
        if let Some(set) = &self.set {
            return set_engine::find_at::<STREAM, LONGEST>(self, set, input, from, jump).filter(|(found, _settled)| found.start <= last);
        }
        BUFFERS.with(|kept| match kept.try_borrow_mut() {
            Ok(mut buffers) => {
                let found = self.find_in::<STREAM, LONGEST>(&mut buffers, input, from, last, jump);
                if buffers.bytes() > KEPT_BYTES {
                    *buffers = Buffers::default();
                }
                found
            }
            Err(_in_use) => self.find_in::<STREAM, LONGEST>(&mut Buffers::default(), input, from, last, jump),
        })
    }

    /// [`Self::find_by`] on the Pike VM, its threads run in `buffers`.
    fn find_in<const STREAM: bool, const LONGEST: bool>(&self, buffers: &mut Buffers, input: &[u8], from: usize, last: usize, jump: Jump) -> Option<(RawMatch, bool)> {
        let slots = 2 * (self.groups + 1);
        let Buffers { run, current, following } = buffers;
        run.reset(self.insts.len(), slots);
        current.clear();
        following.clear();
        // The slots of the leftmost-first match so far, and the longest end
        // from its start.
        let mut best: Option<Vec<Option<usize>>> = None;
        let mut longest = 0;
        let mut at = from;
        // The start the threads now ended were begun at.
        let mut began = from;
        let (mut near, mut far) = ([Sighting::default(); NEAR_RUNS], Vec::new());
        let sightings = sightings_of(&mut near, &mut far, self.runs.len());
        loop {
            // In a stream, what the assertions of the threads begun here read
            // on their way to their first steps, with the first of them: they
            // rank below every thread alive, so where one of those ends a
            // match here, what they read cannot change it.
            let mut begun: Option<(usize, usize)> = None;
            if best.is_none() && at <= last {
                // With no thread alive the next match opens at the next place
                // one can start, and no step is reached there yet. The last
                // thread ended on the byte before `at`, so the threads read
                // the bytes from where they began up to that one.
                if current.is_empty() {
                    run.visited.clear();
                    match self.next_start(input, at, last, at.saturating_sub(began + 1), jump, sightings) {
                        Some(start) => (at, began) = (start, start),
                        None => break,
                    }
                }
                run.scratch.fill(None);
                let (first, read) = (current.len(), run.read);
                run.add_reading::<STREAM>(self, current, self.start, false, input, at);
                if STREAM {
                    begun = Some((first, std::mem::replace(&mut run.read, read)));
                }
            }
            if current.is_empty() {
                if let Some((_, read)) = begun {
                    run.read = run.read.max(read);
                }
                // A match was found and every thread after it ended, or the
                // input is read to its end or past the last start; else no
                // thread began here, and the next position is tried.
                if best.is_some() || at >= input.len() || at >= last {
                    break;
                }
                at += 1;
                continue;
            }
            run.visited.clear();
            let mut above_begun = false;
            for i in 0..current.len() {
                if current.dead[i] {
                    continue;
                }
                let (pc, demoted) = (current.pcs[i], current.demoted[i]);
                match &self.insts[pc] {
                    Inst::Match => {
                        let began = current.slots(i, slots)[0].expect("a thread holds where it began");
                        if STREAM && began == at {
                            run.read = run.read.max(placing_read_end(input, at));
                        }
                        if began == at && inside_char(input, at) {
                            continue;
                        }
                        if demoted {
                            longest = longest.max(at);
                            continue;
                        }
                        let same_start = best.as_ref().is_some_and(|b| b[0] == Some(began));
                        longest = if same_start { longest.max(at) } else { at };
                        let mut found = current.slots(i, slots).to_vec();
                        found[1] = Some(at);
                        best = Some(found);
                        above_begun |= begun.is_some_and(|(first, _)| i < first);
                        // A thread ranked below this one ends no earlier
                        // leftmost-first match: from the same start it can
                        // only lengthen the longest end, and from a later
                        // start it can do neither. Where the longest end is
                        // not asked for, it ends either.
                        for j in i + 1..current.len() {
                            if LONGEST && current.slots(j, slots)[0] == Some(began) {
                                current.demoted[j] = true;
                            } else {
                                current.dead[j] = true;
                            }
                        }
                    }
                    Inst::Byte { class, next } if at < input.len() && class.has(input[at]) => {
                        run.scratch.copy_from_slice(current.slots(i, slots));
                        run.add_reading::<STREAM>(self, following, *next, demoted, input, at + 1);
                    }
                    Inst::Stray { except, next } => {
                        if STREAM {
                            run.read = run.read.max(placing_read_end(input, at));
                        }
                        if at < input.len() && stray_at(input, at) && !except.has(input[at]) {
                            run.scratch.copy_from_slice(current.slots(i, slots));
                            run.add_reading::<STREAM>(self, following, *next, demoted, input, at + 1);
                        }
                    }
                    _ => {}
                }
            }
            if let Some((_, read)) = begun
                && !above_begun
            {
                run.read = run.read.max(read);
            }
            if at >= input.len() {
                break;
            }
            // The steps reached are now those of the threads at the next
            // position, where a thread starting there is ranked below them.
            at += 1;
            std::mem::swap(current, following);
            following.clear();
        }
        let found = best?;
        let span = |k: usize| match (found[2 * k], found[2 * k + 1]) {
            (Some(s), Some(e)) => Some((s, e)),
            _ => None,
        };
        let (start, end) = span(0).expect("a match holds its start and its end");
        // The loop ends with threads still alive only at the input's end.
        let settled = !STREAM || (run.read <= input.len() && !current.waiting(self));
        Some((RawMatch { start, end, longest_end: longest, groups: (1..=self.groups).map(span).collect() }, settled))
    }

    /// The next match of an iteration over `input`, the bytes of a stream with
    /// more to come, that has reached `at`, the match before ending at
    /// `last_end`, where it is settled as [`Self::find_by`] reads it; both are
    /// moved past it. `None` where the next match is not settled yet, or there
    /// is none, and then `at` and `last_end` are left as they were.
    pub(crate) fn next_settled_match(&self, input: &[u8], at: &mut usize, last_end: &mut Option<usize>) -> Option<RawMatch> {
        let mut from = *at;
        loop {
            let (m, settled) = self.find_by::<true, false>(input, from, input.len(), Jump::Plain)?;
            if !settled {
                return None;
            }
            if m.start == m.end && *last_end == Some(m.end) {
                // Where the search steps on to is a character's edge, which a
                // byte still to come can move.
                if placing_read_end(input, m.end) > input.len() {
                    return None;
                }
                from = m.end + step_at(input, m.end);
                continue;
            }
            *at = m.end;
            *last_end = Some(m.end);
            return Some(m);
        }
    }

    /// Every position from `from` to `limit` a reading begun at `from` ends at
    /// that `edge` takes, in the order the pattern prefers those readings, each
    /// with its groups' spans where `groups` holds.
    ///
    /// No thread is cut when another matches, so a reading ranked below a
    /// match goes on to its own end, and a thread that ends keeps its place in
    /// the [`Preference`] chain among the threads still running. A position
    /// the pattern reaches by several readings is one end, the best of them.
    /// `edge` is asked about each end in ascending order, and assertions read
    /// the input past `limit`.
    pub(crate) fn ends_from(&self, input: &[u8], from: usize, limit: usize, groups: bool, edge: &mut dyn FnMut(usize) -> bool) -> Ends {
        if let Some(set) = &self.set {
            return set_engine::ends_from(self, set, input, from, limit, groups, edge);
        }
        let slots = 2 * (self.groups + 1);
        let mut run = Run::new(self.insts.len(), slots);
        let (mut current, mut following) = (Threads::default(), Threads::default());
        let (mut places, mut next_places) = (Vec::new(), Vec::new());
        let mut order = Preference::new();
        let mut reached = Vec::new();
        run.add(self, &mut current, self.start, false, input, from);
        let first = order.link_after(0);
        // An assertion reached at a position reads the character there at most.
        let asserts = self.insts.iter().any(|inst| matches!(inst, Inst::Look { .. }));
        let reads_on = |at: usize| asserts && bytepat::char_read_end(input, at) > input.len();
        if reads_on(from) {
            order.mark_open(first);
        }
        order.replace(first, current.len(), &mut places);
        let mut at = from;
        loop {
            run.visited.clear();
            for (i, &place) in places.iter().enumerate() {
                let taken = following.len();
                match &self.insts[current.pcs[i]] {
                    Inst::Match => {
                        if edge(at) {
                            order.hold(place, reached.len());
                            let spans = if groups { spans_of(current.slots(i, slots), self.groups) } else { Vec::new() };
                            reached.push(Reached { end: at, groups: spans });
                        } else {
                            order.remove(place);
                        }
                        continue;
                    }
                    Inst::Byte { class, next } => {
                        if at >= input.len() {
                            order.mark_open(place);
                        } else if at < limit && class.has(input[at]) {
                            run.scratch.copy_from_slice(current.slots(i, slots));
                            run.add(self, &mut following, *next, false, input, at + 1);
                            if reads_on(at + 1) {
                                order.mark_open(place);
                            }
                        }
                    }
                    Inst::Stray { except, next } => {
                        if placing_read_end(input, at) > input.len() {
                            order.mark_open(place);
                        }
                        if at < limit && stray_at(input, at) && !except.has(input[at]) {
                            run.scratch.copy_from_slice(current.slots(i, slots));
                            run.add(self, &mut following, *next, false, input, at + 1);
                            if reads_on(at + 1) {
                                order.mark_open(place);
                            }
                        }
                    }
                    _ => {}
                }
                order.replace(place, following.len() - taken, &mut next_places);
            }
            if following.is_empty() {
                let (reached, open) = order.in_order(reached);
                return Ends { reached, open };
            }
            at += 1;
            std::mem::swap(&mut current, &mut following);
            following.clear();
            std::mem::swap(&mut places, &mut next_places);
            next_places.clear();
        }
    }

    /// Every match in `input`, leftmost-first, each starting where the one
    /// before it ended: an empty match where the previous match ended is
    /// skipped, the search stepping one character past it.
    pub fn find_iter<'h>(&self, input: &'h [u8]) -> RawMatches<'h, &Self> {
        RawMatches::new(self, input, 0, None)
    }

    /// The next match of an iteration over `input` that has reached `at`, the
    /// match before ending at `last_end`, both moved past it: an empty match
    /// where the previous match ended is skipped, the search stepping one
    /// character past it.
    pub fn next_match(&self, input: &[u8], at: &mut usize, last_end: &mut Option<usize>) -> Option<RawMatch> {
        self.next_match_by::<true>(input, at, last_end, Jump::Plain)
    }

    /// [`Self::next_match`] jumping by the runs `jump` names, each match's
    /// longest end read where `LONGEST` asks for it and its end otherwise.
    fn next_match_by<const LONGEST: bool>(&self, input: &[u8], at: &mut usize, last_end: &mut Option<usize>, jump: Jump) -> Option<RawMatch> {
        loop {
            let (m, _settled) = self.find_by::<false, LONGEST>(input, *at, input.len(), jump)?;
            if m.start == m.end && *last_end == Some(m.end) {
                *at = m.end + step_at(input, m.end);
                continue;
            }
            *at = m.end;
            *last_end = Some(m.end);
            return Some(m);
        }
    }

    /// [`Self::find_iter`] from `from` on, `last_end` the end of the match
    /// before it where one ended there, so an empty match at it is skipped.
    pub fn find_iter_from<'h>(&self, input: &'h [u8], from: usize, last_end: Option<usize>) -> RawMatches<'h, &Self> {
        RawMatches::new(self, input, from, last_end)
    }

    /// The matches [`Self::find_iter_from`] finds, each with its end for its
    /// longest end: no reading ranked below a match goes on past it, so a
    /// lazy span's own reading ends with its match.
    pub(crate) fn matches_from<'h>(&'h self, input: &'h [u8], from: usize, last_end: Option<usize>) -> impl Iterator<Item = RawMatch> + 'h {
        let (mut at, mut last_end) = (from, last_end);
        std::iter::from_fn(move || self.next_match_by::<false>(input, &mut at, &mut last_end, Jump::Plain))
    }

    /// Every match in `input`, those [`Self::find_iter`] finds, the search
    /// jumping by the runs `jump` names, each with its end for its longest
    /// end as [`Self::matches_from`] gives it.
    pub(crate) fn matches_by(&self, input: &[u8], jump: Jump) -> Vec<RawMatch> {
        let (mut at, mut last_end, mut found) = (0, None, Vec::new());
        while let Some(m) = self.next_match_by::<false>(input, &mut at, &mut last_end, jump) {
            found.push(m);
        }
        found
    }

    /// Whether the search jumping by the runs `jump` names reads otherwise
    /// than by the plain form's: where it does not, the two are one route.
    pub(crate) fn reads_apart(&self, jump: Jump) -> bool {
        jump.reads_apart(&self.runs)
    }

    /// Each capturing group's register name, by number from 1: a named
    /// group's name, any other's number.
    #[must_use]
    pub fn capture_names(&self) -> Vec<String> {
        (1..=self.groups)
            .map(|k| self.names.iter().find(|(_, n)| *n == k).map_or_else(|| k.to_string(), |(name, _)| name.clone()))
            .collect()
    }

    /// Where the soonest-ending match at or after `from` ends, as the regex
    /// crate's `shortest_match_at` reads it: the first position any thread
    /// reaches the match at, whatever start it began at, which can come
    /// before the end of the match the pattern prefers.
    #[must_use]
    pub fn shortest_end(&self, input: &[u8], from: usize) -> Option<usize> {
        if from > input.len() {
            return None;
        }
        if let Some(set) = &self.set {
            return set_engine::shortest_end(self, set, input, from);
        }
        let mut seen = Visited::new(self.insts.len());
        let (mut alive, mut started, mut next) = (Vec::new(), Vec::new(), Vec::new());
        let matches = |pcs: &[usize]| pcs.iter().any(|&pc| matches!(self.insts[pc], Inst::Match));
        for at in from..=input.len() {
            if matches(&alive) {
                return Some(at);
            }
            seen.clear();
            for &pc in &alive {
                seen.insert(pc);
            }
            started.clear();
            self.reach(self.start, input, at, &mut seen, &mut started);
            // A thread beginning here that matches at once is an empty match,
            // found only at a character's edge.
            if matches(&started) && !inside_char(input, at) {
                return Some(at);
            }
            if at == input.len() {
                break;
            }
            seen.clear();
            next.clear();
            for &pc in alive.iter().chain(&started) {
                let to = match &self.insts[pc] {
                    Inst::Byte { class, next } if class.has(input[at]) => *next,
                    Inst::Stray { except, next } if stray_at(input, at) && !except.has(input[at]) => *next,
                    _ => continue,
                };
                self.reach(to, input, at + 1, &mut seen, &mut next);
            }
            std::mem::swap(&mut alive, &mut next);
        }
        None
    }

    /// Reads the stream's bytes `input` on from where `state` reached, as far
    /// as the bytes that decide each position have arrived, and moves the cut
    /// to the last point read where every thread begun before it has ended. A
    /// line feed answers what the bytes before it ask, so a line's matches are
    /// settled once the line ends. A pattern on the set engine decides each
    /// position the same way, and its cut also stays short of every byte the
    /// readings begun before it looked at.
    pub fn advance(&self, input: &[u8], state: &mut StreamState) {
        if let Some(set) = &self.set {
            set_engine::advance(self, set, input, state);
            return;
        }
        let mut seen = Visited::new(self.insts.len());
        let (mut now, mut following) = (Vec::new(), Vec::new());
        loop {
            let at = state.at;
            if state.alive.iter().all(|&pc| matches!(self.insts[pc], Inst::Match)) {
                state.cut = at;
            }
            if at >= input.len() {
                return;
            }
            now.clear();
            seen.clear();
            for &pc in &state.alive {
                seen.insert(pc);
                now.push(pc);
            }
            let mut read = self.reach(self.start, input, at, &mut seen, &mut now);
            seen.clear();
            following.clear();
            for &pc in &now {
                let to = match &self.insts[pc] {
                    Inst::Byte { class, next } if class.has(input[at]) => *next,
                    Inst::Stray { except, next } => {
                        read = read.max(placing_read_end(input, at));
                        if !stray_at(input, at) || except.has(input[at]) {
                            continue;
                        }
                        *next
                    }
                    // An empty match asks whether its position is inside a
                    // character, and the search steps a character on after one.
                    Inst::Match => {
                        read = read.max(placing_read_end(input, at));
                        continue;
                    }
                    _ => continue,
                };
                read = read.max(self.reach(to, input, at + 1, &mut seen, &mut following));
            }
            if read > input.len() {
                return;
            }
            std::mem::swap(&mut state.alive, &mut following);
            state.at += 1;
        }
    }

    /// Every step that takes a byte, or the match, reached from `pc` at `at`
    /// through the steps that take none, each pushed onto `out` once. Gives
    /// one past the last byte the assertions on the way read, which is past
    /// the end of `input` where one of them turns on a byte still to come.
    fn reach(&self, pc: usize, input: &[u8], at: usize, seen: &mut Visited, out: &mut Vec<usize>) -> usize {
        let mut read = 0;
        let mut stack = vec![pc];
        while let Some(pc) = stack.pop() {
            if !seen.insert(pc) {
                continue;
            }
            match &self.insts[pc] {
                Inst::Split { first, second } => {
                    stack.push(*second);
                    stack.push(*first);
                }
                Inst::Save { next, .. } => stack.push(*next),
                Inst::Look { look, next } => {
                    read = read.max(bytepat::look_read_end(*look, input, at));
                    if bytepat::look_holds(*look, input, at) {
                        stack.push(*next);
                    }
                }
                Inst::Byte { .. } | Inst::Stray { .. } | Inst::Match => out.push(pc),
                _ => unreachable!("a program holding a set engine step runs on the set engine"),
            }
        }
        read
    }
}

/// The slot that holds where group `k` of `groups` opened, past the two slots
/// each group's span takes.
fn open_slot(groups: usize, k: usize) -> usize {
    2 * (groups + 1) + k
}

/// The groups `p` numbers, how many, and the named ones with their numbers.
fn named_groups(p: &BytePat, names: &mut Vec<(String, usize)>, groups: &mut usize) {
    match p {
        BytePat::Group(inner, Capture { index, name }) => {
            if let Some(k) = *index {
                *groups = (*groups).max(k);
                if let Some(n) = name {
                    names.push((n.clone(), k));
                }
            }
            named_groups(inner, names, groups);
        }
        BytePat::Concat(parts) | BytePat::Alt(parts) => parts.iter().for_each(|q| named_groups(q, names, groups)),
        BytePat::Star(q) | BytePat::Plus(q) | BytePat::Opt(q) | BytePat::Repeat(q, ..) | BytePat::Lazy(q) | BytePat::Atomic(q) => named_groups(q, names, groups),
        BytePat::LookAhead { body, .. } | BytePat::LookBehind { body, .. } => named_groups(body, names, groups),
        BytePat::Empty
        | BytePat::Byte(_)
        | BytePat::Any
        | BytePat::AnyButLineFeed
        | BytePat::Class(..)
        | BytePat::Property(..)
        | BytePat::Builtin(_)
        | BytePat::Mixed { .. }
        | BytePat::BackRef { .. }
        | BytePat::Look(_) => {}
    }
}

/// The groups a reference in `p` reads, and the groups `p` can set.
fn groups_read_and_set(p: &BytePat, reads: &mut Vec<usize>, sets: &mut Vec<usize>) {
    match p {
        BytePat::BackRef { group, .. } => reads.push(*group),
        BytePat::Group(inner, Capture { index, .. }) => {
            sets.extend(*index);
            groups_read_and_set(inner, reads, sets);
        }
        BytePat::Concat(parts) | BytePat::Alt(parts) => parts.iter().for_each(|q| groups_read_and_set(q, reads, sets)),
        BytePat::Star(q) | BytePat::Plus(q) | BytePat::Opt(q) | BytePat::Repeat(q, ..) | BytePat::Lazy(q) | BytePat::Atomic(q) => groups_read_and_set(q, reads, sets),
        BytePat::LookAhead { body, .. } | BytePat::LookBehind { body, .. } => groups_read_and_set(body, reads, sets),
        BytePat::Empty
        | BytePat::Byte(_)
        | BytePat::Any
        | BytePat::AnyButLineFeed
        | BytePat::Class(..)
        | BytePat::Property(..)
        | BytePat::Builtin(_)
        | BytePat::Mixed { .. }
        | BytePat::Look(_) => {}
    }
}

/// How many bytes back of a position `p` reads by its lookbehinds, a nested
/// lookbehind reading back from where its own body begins.
fn reach_back(p: &BytePat, lengths: &mut bytepat::Lengths<'_>) -> usize {
    match p {
        BytePat::LookBehind { body, .. } => lengths.of(body).1.map_or(usize::MAX, |most| most.saturating_add(reach_back(body, lengths))),
        BytePat::LookAhead { body, .. } => reach_back(body, lengths),
        BytePat::Concat(parts) | BytePat::Alt(parts) => parts.iter().map(|q| reach_back(q, lengths)).max().unwrap_or(0),
        BytePat::Star(q) | BytePat::Plus(q) | BytePat::Opt(q) | BytePat::Repeat(q, ..) | BytePat::Group(q, _) | BytePat::Lazy(q) | BytePat::Atomic(q) => reach_back(q, lengths),
        BytePat::Empty
        | BytePat::Byte(_)
        | BytePat::Any
        | BytePat::AnyButLineFeed
        | BytePat::Class(..)
        | BytePat::Property(..)
        | BytePat::Builtin(_)
        | BytePat::Mixed { .. }
        | BytePat::BackRef { .. }
        | BytePat::Look(_) => 0,
    }
}

/// The groups every match of `p` takes, by number: a group outside any
/// quantifier that may run zero times, and in every branch of an alternation.
/// A positive assertion or an atomic group keeps the groups of the reading it
/// takes; a negative assertion keeps none.
fn certain_groups(p: &BytePat, out: &mut Vec<usize>) {
    match p {
        BytePat::Group(inner, Capture { index, .. }) => {
            out.extend(*index);
            certain_groups(inner, out);
        }
        BytePat::Plus(q) | BytePat::Lazy(q) | BytePat::Atomic(q) => certain_groups(q, out),
        BytePat::LookAhead { body, negated: false } | BytePat::LookBehind { body, negated: false } => certain_groups(body, out),
        BytePat::Repeat(q, low, _) if *low >= 1 => certain_groups(q, out),
        BytePat::Concat(parts) => parts.iter().for_each(|q| certain_groups(q, out)),
        BytePat::Alt(parts) => {
            let Some((first, rest)) = parts.split_first() else { return };
            let mut common = Vec::new();
            certain_groups(first, &mut common);
            for q in rest {
                let mut theirs = Vec::new();
                certain_groups(q, &mut theirs);
                common.retain(|k| theirs.contains(k));
            }
            out.extend(common);
        }
        BytePat::Star(_)
        | BytePat::Opt(_)
        | BytePat::Repeat(..)
        | BytePat::Empty
        | BytePat::Byte(_)
        | BytePat::Any
        | BytePat::AnyButLineFeed
        | BytePat::Class(..)
        | BytePat::Property(..)
        | BytePat::Builtin(_)
        | BytePat::Mixed { .. }
        | BytePat::LookAhead { .. }
        | BytePat::LookBehind { .. }
        | BytePat::BackRef { .. }
        | BytePat::Look(_) => {}
    }
}

/// The program as it is built: each fragment compiled to run on to the one
/// after it, so a fragment is compiled after its continuation.
struct Compiler<'p> {
    insts: Vec<Inst>,
    /// Whether the set engine runs this program.
    set: bool,
    /// Whether a loop that can run empty ends a run that took nothing, the
    /// backtracking reading.
    checks: bool,
    /// Whether the program reads a token, where a class takes no stray byte.
    token: bool,
    /// How many groups capture.
    groups: usize,
    /// How many loops carry a check so far.
    loops: usize,
    /// The bodies of the assertions and atomic groups so far.
    bodies: Vec<set_engine::Body>,
    /// How many bytes each pattern takes, for a lookbehind.
    lengths: bytepat::Lengths<'p>,
}

impl Compiler<'_> {
    fn push(&mut self, inst: Inst) -> usize {
        self.insts.push(inst);
        self.insts.len() - 1
    }

    /// The entry of `p` compiled to go on to `next`, its quantifier greedy
    /// where `greedy` holds.
    fn compile(&mut self, p: &BytePat, next: usize, greedy: bool) -> usize {
        match p {
            BytePat::Empty => next,
            BytePat::Byte(b) => self.push(Inst::Byte { class: ByteClass::just(*b), next }),
            BytePat::Builtin(kind) => self.push(Inst::Byte { class: builtin_class(*kind), next }),
            BytePat::Any => self.chars(&[('\0', char::MAX)], Some(ByteClass::none()), next),
            BytePat::AnyButLineFeed => self.chars(&[('\0', '\u{9}'), ('\u{b}', char::MAX)], Some(ByteClass::none()), next),
            BytePat::Class(ranges, false) => self.chars(ranges, None, next),
            BytePat::Class(ranges, true) => self.chars(&complement(ranges), Some(ByteClass::none()), next),
            BytePat::Property(class, false) => self.chars(bytepat::property_ranges(*class), None, next),
            BytePat::Property(class, true) => self.chars(&complement(bytepat::property_ranges(*class)), Some(ByteClass::none()), next),
            BytePat::Mixed { chars, bytes, negated: false } => {
                let as_chars = self.chars(chars, None, next);
                let as_bytes = self.push(Inst::Byte { class: byte_ranges(bytes), next });
                self.push(Inst::Split { first: as_chars, second: as_bytes })
            }
            BytePat::Mixed { chars, bytes, negated: true } => self.chars(&complement(chars), Some(byte_ranges(bytes)), next),
            BytePat::Concat(parts) => parts.iter().rev().fold(next, |n, q| self.compile(q, n, true)),
            BytePat::Alt(parts) => {
                let entries: Vec<usize> = parts.iter().map(|q| self.compile(q, next, true)).collect();
                self.prefer_in_order(&entries)
            }
            BytePat::Opt(inner) => {
                let take = self.compile(inner, next, true);
                self.push(choice(take, next, greedy))
            }
            BytePat::Star(inner) => {
                let fork = self.push(Inst::Match);
                let (take, _) = self.run_of(inner, fork, next);
                self.insts[fork] = choice(take, next, greedy);
                fork
            }
            BytePat::Plus(inner) => {
                // The first run is owed, so it takes no mark and its check,
                // finding none, goes on to the fork.
                let fork = self.push(Inst::Match);
                let (take, body) = self.run_of(inner, fork, next);
                self.insts[fork] = choice(take, next, greedy);
                body
            }
            BytePat::Repeat(inner, low, high) => {
                // The copies past the least, each optional, or an open star,
                // then the least.
                let mut tail = match high {
                    None => self.compile(&BytePat::Star(inner.clone()), next, greedy),
                    Some(high) => {
                        let mut tail = next;
                        for _ in *low..*high {
                            let (take, _) = self.run_of(inner, tail, next);
                            tail = self.push(choice(take, next, greedy));
                        }
                        tail
                    }
                };
                for _ in 0..*low {
                    tail = self.compile(inner, tail, true);
                }
                tail
            }
            BytePat::Lazy(inner) => self.compile(inner, next, false),
            BytePat::Group(inner, Capture { index: Some(k), .. }) if self.set => {
                let open = open_slot(self.groups, *k);
                let close = self.push(Inst::Close { group: *k, open, next });
                let body = self.compile(inner, close, true);
                self.push(Inst::Save { slot: open, next: body })
            }
            BytePat::Group(inner, Capture { index: Some(k), .. }) => {
                let close = self.push(Inst::Save { slot: 2 * k + 1, next });
                let body = self.compile(inner, close, true);
                self.push(Inst::Save { slot: 2 * k, next: body })
            }
            BytePat::Group(inner, Capture { index: None, .. }) => self.compile(inner, next, true),
            BytePat::Look(look) => self.push(Inst::Look { look: *look, next }),
            BytePat::LookAhead { body, negated } => {
                let body = self.body(body);
                self.push(Inst::Ahead { body, negated: *negated, next })
            }
            BytePat::LookBehind { body, negated } => {
                let (least, most) = self.lengths.of(body);
                let body = self.body(body);
                self.push(Inst::Behind { body, negated: *negated, least, most, next })
            }
            BytePat::BackRef { group, fold } => self.push(Inst::BackRef { group: *group, fold: *fold, next }),
            BytePat::Atomic(inner) => {
                let body = self.body(inner);
                self.push(Inst::Atomic { body, next })
            }
        }
    }

    /// One run of a loop over `inner`, going on at `again` and leaving for
    /// `exit`: the step a run opens at, and the step the body opens at, which
    /// differ where the run is marked so that its end can tell whether it
    /// took a byte. Only the backtracking reading looks, and only a body that
    /// can match nothing has anything to tell.
    fn run_of(&mut self, inner: &BytePat, again: usize, exit: usize) -> (usize, usize) {
        if !(self.checks && bytepat::nullable(inner)) {
            let body = self.compile(inner, again, true);
            return (body, body);
        }
        let id = self.loops;
        self.loops += 1;
        let check = self.push(Inst::Iterated { id, exit, again });
        let body = self.compile(inner, check, true);
        (self.push(Inst::Iterate { id, next: body }), body)
    }

    /// The body `p` of an assertion or an atomic group, compiled to end at a
    /// [`Inst::Done`], by its number among the bodies.
    fn body(&mut self, p: &BytePat) -> usize {
        let done = self.push(Inst::Done);
        let entry = self.compile(p, done, true);
        let (mut reads, mut sets) = (Vec::new(), Vec::new());
        groups_read_and_set(p, &mut reads, &mut sets);
        reads.retain(|&k| k <= self.groups);
        let spans = |groups: &[usize]| -> Vec<usize> {
            let mut slots: Vec<usize> = groups.iter().flat_map(|&k| [2 * k, 2 * k + 1]).collect();
            slots.sort_unstable();
            slots.dedup();
            slots
        };
        let sets = spans(&sets);
        let mut asks = spans(&reads);
        asks.extend_from_slice(&sets);
        asks.sort_unstable();
        asks.dedup();
        self.bodies.push(set_engine::Body { entry, asks, sets });
        self.bodies.len() - 1
    }

    /// Forks over `entries`, each preferred over those after it, built from
    /// the last so that any number of alternatives takes no deeper stack.
    fn prefer_in_order(&mut self, entries: &[usize]) -> usize {
        let Some((&last, rest)) = entries.split_last() else {
            return self.push(Inst::Byte { class: ByteClass::none(), next: 0 });
        };
        rest.iter().rev().fold(last, |after, &first| self.push(Inst::Split { first, second: after }))
    }

    /// One character in `ranges`, by the byte ranges of its UTF-8 forms, and
    /// where `stray` is given one stray byte it does not hold, each going on
    /// to `next`.
    fn chars(&mut self, ranges: &[(char, char)], stray: Option<ByteClass>, next: usize) -> usize {
        let mut sequences = Vec::new();
        for (lo, hi) in bytepat::merge_ranges(ranges.to_vec()) {
            utf8_sequences(u32::from(lo), u32::from(hi), &mut sequences);
        }
        let mut entries: Vec<usize> = Vec::with_capacity(sequences.len() + 1);
        for seq in &sequences {
            let entry = seq.iter().rev().fold(next, |n, &(lo, hi)| self.push(Inst::Byte { class: ByteClass::range(lo, hi), next: n }));
            entries.push(entry);
        }
        if let Some(except) = stray
            && !self.token
        {
            entries.push(self.push(Inst::Stray { except, next }));
        }
        self.prefer_in_order(&entries)
    }
}

/// A fork between `take` and `skip`, the first preferred where `greedy`
/// holds.
fn choice(take: usize, skip: usize, greedy: bool) -> Inst {
    if greedy { Inst::Split { first: take, second: skip } } else { Inst::Split { first: skip, second: take } }
}

/// The bytes an ASCII escape takes.
fn builtin_class(kind: ByteClassKind) -> ByteClass {
    let mut class = ByteClass::none();
    for b in 0..=255u8 {
        if bytepat::builtin_match(kind, b) {
            class.add(b);
        }
    }
    class
}

/// The bytes `ranges` names.
fn byte_ranges(ranges: &[(u8, u8)]) -> ByteClass {
    ranges.iter().fold(ByteClass::none(), |class, &(lo, hi)| class.union(ByteClass::range(lo, hi)))
}

/// The characters not in `ranges`.
fn complement(ranges: &[(char, char)]) -> Vec<(char, char)> {
    let mut out = Vec::new();
    let mut from = 0u32;
    for (lo, hi) in bytepat::merge_ranges(ranges.to_vec()) {
        let (lo, hi) = (u32::from(lo), u32::from(hi));
        if lo > from {
            push_code_range(&mut out, from, lo - 1);
        }
        from = hi + 1;
    }
    if from <= 0x10FFFF {
        push_code_range(&mut out, from, 0x10FFFF);
    }
    out
}

/// The characters from code point `lo` to `hi`, a span that may run over
/// the surrogates, which name no character, as ranges of characters.
fn push_code_range(out: &mut Vec<(char, char)>, lo: u32, hi: u32) {
    for (a, b) in [(lo, hi.min(0xD7FF)), (lo.max(0xE000), hi)] {
        if a <= b
            && let (Some(a), Some(b)) = (char::from_u32(a), char::from_u32(b))
        {
            out.push((a, b));
        }
    }
}

/// The byte ranges of the UTF-8 forms of the characters from code point `lo`
/// to `hi`: one sequence of one to four ranges for each run of characters
/// whose forms have one length and whose bytes, place by place, run over
/// whole ranges.
fn utf8_sequences(lo: u32, hi: u32, out: &mut Vec<Vec<(u8, u8)>>) {
    if lo > hi {
        return;
    }
    if lo <= 0xDFFF && hi >= 0xD800 {
        if lo < 0xD800 {
            utf8_sequences(lo, 0xD7FF, out);
        }
        if hi > 0xDFFF {
            utf8_sequences(0xE000, hi, out);
        }
        return;
    }
    for last in [0x7F, 0x7FF, 0xFFFF] {
        if lo <= last && last < hi {
            utf8_sequences(lo, last, out);
            utf8_sequences(last + 1, hi, out);
            return;
        }
    }
    if hi <= 0x7F {
        out.push(vec![(lo as u8, hi as u8)]);
        return;
    }
    for i in 1..4 {
        let low_bits = (1u32 << (6 * i)) - 1;
        if lo & !low_bits != hi & !low_bits {
            if lo & low_bits != 0 {
                utf8_sequences(lo, lo | low_bits, out);
                utf8_sequences((lo | low_bits) + 1, hi, out);
                return;
            }
            if hi & low_bits != low_bits {
                utf8_sequences(lo, (hi & !low_bits) - 1, out);
                utf8_sequences(hi & !low_bits, hi, out);
                return;
            }
        }
    }
    if let (Some(first), Some(last)) = (char::from_u32(lo), char::from_u32(hi)) {
        let (mut a, mut b) = ([0u8; 4], [0u8; 4]);
        let (a, b) = (first.encode_utf8(&mut a).as_bytes(), last.encode_utf8(&mut b).as_bytes());
        out.push(a.iter().zip(b).map(|(&x, &y)| (x, y)).collect());
    }
}

/// Whether the byte at `at` is a stray byte: no character starts at it, and
/// none starts before it and runs on through it.
fn stray_at(input: &[u8], at: usize) -> bool {
    bytepat::next_char(input, at).is_none() && !inside_char(input, at)
}

/// Whether `at` is between two bytes of one character.
fn inside_char(input: &[u8], at: usize) -> bool {
    (1..4).take_while(|&back| back <= at).any(|back| bytepat::next_char(input, at - back).is_some_and(|(_, width)| width > back))
}

/// One past the last byte [`stray_at`] and [`inside_char`] read to place `at`
/// among the characters around it; past the end of `input` where their answer
/// turns on a byte still to come.
fn placing_read_end(input: &[u8], at: usize) -> usize {
    (1..4)
        .take_while(|&back| back <= at)
        .fold(bytepat::char_read_end(input, at), |end, back| end.max(bytepat::char_read_end(input, at - back)))
}

/// How far one character, or one stray byte, takes the search from `at`;
/// one past the input's end.
fn step_at(input: &[u8], at: usize) -> usize {
    bytepat::next_char(input, at).map_or(1, |(_, width)| width)
}

/// The threads alive at one position, highest priority first: the step each
/// waits at, whether a match ranked above it was found, so it can only
/// lengthen that match, whether it was cut, and its slots.
#[derive(Default)]
struct Threads {
    pcs: Vec<usize>,
    demoted: Vec<bool>,
    dead: Vec<bool>,
    slots: Vec<Option<usize>>,
}

impl Threads {
    fn len(&self) -> usize {
        self.pcs.len()
    }

    /// Whether a thread still alive and not demoted waits for a byte of
    /// `regex`'s input: one ranked above a match found, which a byte still to
    /// come can carry to an end the pattern prefers.
    fn waiting(&self, regex: &RawRegex) -> bool {
        (0..self.len()).any(|i| !self.dead[i] && !self.demoted[i] && matches!(regex.insts[self.pcs[i]], Inst::Byte { .. } | Inst::Stray { .. }))
    }

    fn is_empty(&self) -> bool {
        self.pcs.is_empty()
    }

    fn clear(&mut self) {
        self.pcs.clear();
        self.demoted.clear();
        self.dead.clear();
        self.slots.clear();
    }

    fn slots(&self, i: usize, width: usize) -> &[Option<usize>] {
        &self.slots[i * width..(i + 1) * width]
    }

    fn push(&mut self, pc: usize, demoted: bool, slots: &[Option<usize>]) {
        self.pcs.push(pc);
        self.demoted.push(demoted);
        self.dead.push(false);
        self.slots.extend_from_slice(slots);
    }
}

/// What following a thread through the steps that take no byte needs: the
/// steps already reached at this position, a stack of steps to explore and
/// slots to restore, and the slots being filled; and, for a search that asks
/// for it, one past the last byte the assertions on the way have read.
#[derive(Default)]
struct Run {
    visited: Visited,
    stack: Vec<Frame>,
    scratch: Vec<Option<usize>>,
    read: usize,
}

/// One entry of [`Run`]'s stack: a step to explore, or a slot to put back.
enum Frame {
    Explore(usize),
    Restore(usize, Option<usize>),
}

thread_local! {
    /// The buffers [`RawRegex::find_by`] runs a program's threads in, kept on
    /// each thread from one search to the next, so a search allocates only
    /// where it needs more room than the searches before it on this thread
    /// made. Buffers grown past [`KEPT_BYTES`] are given back after their
    /// search, and a search that finds them in use runs in buffers of its own.
    static BUFFERS: std::cell::RefCell<Buffers> = std::cell::RefCell::new(Buffers::default());
}

/// The most bytes of buffers [`BUFFERS`] keeps on a thread after a search.
const KEPT_BYTES: usize = 1 << 20;

/// What a search runs a program's threads in: the run that follows a thread
/// through the steps that take no byte, and the threads alive at this
/// position and at the next.
#[derive(Default)]
struct Buffers {
    run: Run,
    current: Threads,
    following: Threads,
}

impl Buffers {
    /// The bytes its buffers have room for.
    fn bytes(&self) -> usize {
        let word = std::mem::size_of::<usize>();
        let slot = std::mem::size_of::<Option<usize>>();
        let threads = |t: &Threads| t.pcs.capacity() * word + t.demoted.capacity() + t.dead.capacity() + t.slots.capacity() * slot;
        let run = &self.run;
        threads(&self.current)
            + threads(&self.following)
            + (run.visited.sparse.capacity() + run.visited.dense.capacity()) * word
            + run.stack.capacity() * std::mem::size_of::<Frame>()
            + run.scratch.capacity() * slot
    }
}

impl Run {
    fn new(steps: usize, slots: usize) -> Run {
        Run { visited: Visited::new(steps), stack: Vec::new(), scratch: vec![None; slots], read: 0 }
    }

    /// As [`Self::new`] makes it for a program of `steps` steps whose matches
    /// hold `slots` slots, keeping the room its buffers have.
    fn reset(&mut self, steps: usize, slots: usize) {
        self.visited.reset(steps);
        self.stack.clear();
        self.scratch.clear();
        self.scratch.resize(slots, None);
        self.read = 0;
    }

    /// Follows the thread at step `pc` with the slots in `scratch` through
    /// every step that takes no byte at `at`, in priority order, adding a
    /// thread to `list` at each step that takes one and at the match. A step
    /// reached already at this position belongs to a thread added before,
    /// ranked higher.
    fn add(&mut self, regex: &RawRegex, list: &mut Threads, pc: usize, demoted: bool, input: &[u8], at: usize) {
        self.add_reading::<false>(regex, list, pc, demoted, input, at);
    }

    /// [`Self::add`], and where `READS` holds, `read` raised to one past the
    /// last byte each assertion on the way reads.
    fn add_reading<const READS: bool>(&mut self, regex: &RawRegex, list: &mut Threads, pc: usize, demoted: bool, input: &[u8], at: usize) {
        self.stack.push(Frame::Explore(pc));
        while let Some(frame) = self.stack.pop() {
            match frame {
                Frame::Restore(slot, old) => self.scratch[slot] = old,
                Frame::Explore(pc) => {
                    if !self.visited.insert(pc) {
                        continue;
                    }
                    match &regex.insts[pc] {
                        Inst::Split { first, second } => {
                            self.stack.push(Frame::Explore(*second));
                            self.stack.push(Frame::Explore(*first));
                        }
                        Inst::Save { slot, next } => {
                            self.stack.push(Frame::Restore(*slot, self.scratch[*slot]));
                            self.scratch[*slot] = Some(at);
                            self.stack.push(Frame::Explore(*next));
                        }
                        Inst::Look { look, next } => {
                            if READS {
                                self.read = self.read.max(bytepat::look_read_end(*look, input, at));
                            }
                            if bytepat::look_holds(*look, input, at) {
                                self.stack.push(Frame::Explore(*next));
                            }
                        }
                        Inst::Byte { .. } | Inst::Stray { .. } | Inst::Match => list.push(pc, demoted, &self.scratch),
                        _ => unreachable!("a program holding a set engine step runs on the set engine"),
                    }
                }
            }
        }
    }
}

/// The readings of one start in the order a pattern prefers them, kept as the
/// threads run.
///
/// Threads are ordered at each position, but an end reached early and an end
/// reached late are never in one list, so which is preferred is known only
/// through the threads between them. This chain holds that: each thread has a
/// link, the threads a thread goes on to take its link's place, and one that
/// ends keeps its link while its neighbors go on. When the threads are gone
/// the chain is the ends in order of preference, at a cost of one step per
/// thread per byte however many ends there are.
///
/// Link 0 joins the chain's ends, so a link always has two neighbors.
struct Preference {
    before: Vec<usize>,
    after: Vec<usize>,
    /// The index in the ends so far of what each link that ended holds.
    held: Vec<usize>,
    /// Links free to use again.
    spare: Vec<usize>,
}

impl Preference {
    fn new() -> Preference {
        Preference { before: vec![0], after: vec![0], held: vec![0], spare: Vec::new() }
    }

    /// A new link right after `link`.
    fn link_after(&mut self, link: usize) -> usize {
        let next = self.after[link];
        let new = match self.spare.pop() {
            Some(reused) => {
                self.before[reused] = link;
                self.after[reused] = next;
                reused
            }
            None => {
                self.before.push(link);
                self.after.push(next);
                self.held.push(0);
                self.before.len() - 1
            }
        };
        self.after[link] = new;
        self.before[next] = new;
        new
    }

    /// Takes `link` out, a thread that ended without an end to keep.
    fn remove(&mut self, link: usize) {
        let (before, after) = (self.before[link], self.after[link]);
        self.after[before] = after;
        self.before[after] = before;
        self.spare.push(link);
    }

    /// Puts `count` links in the place of `link`, a thread that went on to
    /// `count` threads, and pushes them in order onto `out`.
    fn replace(&mut self, link: usize, count: usize, out: &mut Vec<usize>) {
        if count == 0 {
            self.remove(link);
            return;
        }
        out.push(link);
        let mut last = link;
        for _following in 1..count {
            last = self.link_after(last);
            out.push(last);
        }
    }

    /// Keeps `link` in place for good, holding `end`, an index in the ends.
    fn hold(&mut self, link: usize, end: usize) {
        self.held[link] = end;
    }

    /// Marks the place just before `link`, a thread whose reading turned on a
    /// byte the input does not hold.
    fn mark_open(&mut self, link: usize) {
        let mark = self.link_after(self.before[link]);
        self.held[mark] = OPEN_READING;
    }

    /// `reached`, every thread having ended, in the chain's order, and how many
    /// of them are preferred above the first mark.
    fn in_order(&self, mut reached: Vec<Reached>) -> (Vec<Reached>, Option<usize>) {
        let mut out = Vec::with_capacity(reached.len());
        let mut open = None;
        let mut link = self.after[0];
        while link != 0 {
            match self.held[link] {
                OPEN_READING => open = open.or(Some(out.len())),
                end => out.push(std::mem::take(&mut reached[end])),
            }
            link = self.after[link];
        }
        (out, open)
    }
}

/// What a link of the [`Preference`] chain holds in place of an end, to mark a
/// reading that turned on a byte the input does not hold.
const OPEN_READING: usize = usize::MAX;

/// Each group's span in the slots `found`, by number from 1.
fn spans_of(found: &[Option<usize>], groups: usize) -> Vec<Option<(usize, usize)>> {
    (1..=groups)
        .map(|k| match (found[2 * k], found[2 * k + 1]) {
            (Some(start), Some(end)) => Some((start, end)),
            _ => None,
        })
        .collect()
}

/// The steps reached at one position, a sparse set cleared in constant time.
#[derive(Default)]
struct Visited {
    sparse: Vec<usize>,
    dense: Vec<usize>,
}

impl Visited {
    fn new(steps: usize) -> Visited {
        Visited { sparse: vec![0; steps], dense: Vec::with_capacity(steps) }
    }

    /// Emptied, with room for the steps of a program of `steps`. What
    /// `sparse` held before needs no clearing: a step is in the set only where
    /// `dense` names it, and `dense` starts empty.
    fn reset(&mut self, steps: usize) {
        if self.sparse.len() < steps {
            self.sparse.resize(steps, 0);
        }
        self.dense.clear();
    }

    /// Records `pc`; `false` where it was recorded already.
    fn insert(&mut self, pc: usize) -> bool {
        let k = self.sparse[pc];
        if k < self.dense.len() && self.dense[k] == pc {
            return false;
        }
        self.sparse[pc] = self.dense.len();
        self.dense.push(pc);
        true
    }

    fn clear(&mut self) {
        self.dense.clear();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use regex_automata::nfa::thompson::pikevm::PikeVM;
    use regex_automata::{Anchored, Input, MatchKind};

    fn spans(pat: &str, input: &[u8]) -> Vec<(usize, usize)> {
        RawRegex::new(pat.as_bytes()).expect(pat).find_iter(input).map(|m| (m.start, m.end)).collect()
    }

    /// A search run in the buffers a search of another program left on its
    /// thread, one with more steps and slots or one with fewer, finds every
    /// match, its groups and its longest end as a search on a thread of its
    /// own, whose buffers start empty, finds them.
    #[test]
    fn a_search_in_buffers_another_program_left_finds_what_fresh_buffers_find() {
        let wide = RawRegex::new(br"(a+)(b+)?(c|d)*(e(f)g)?[a-z]+\d{2,5}").expect("the wide pattern");
        let narrow = RawRegex::new(br"[A-Z][a-z]+ed\b").expect("the narrow pattern");
        let input: &[u8] = b"aabbccdefg12345 Created and Rolled, aaa99 x Opened; Tested abcd1234567 Sealed";
        let found = |regex: &RawRegex| -> Vec<RawMatch> { regex.find_iter(input).collect() };
        let (wide_fresh, narrow_fresh) = std::thread::scope(|scope| {
            let wide_alone = scope.spawn(|| found(&wide));
            let narrow_alone = scope.spawn(|| found(&narrow));
            (wide_alone.join().expect("the wide search's thread"), narrow_alone.join().expect("the narrow search's thread"))
        });
        assert!(!wide_fresh.is_empty() && !narrow_fresh.is_empty(), "each pattern matches the input");
        for round in 0..3 {
            assert_eq!(found(&wide), wide_fresh, "the wide search, round {round}");
            assert_eq!(found(&narrow), narrow_fresh, "the narrow search, round {round}");
        }
    }

    /// The bytes a pattern requires are those every match holds, with the
    /// assertions and the parts that can take nothing read as they are.
    #[test]
    fn required_bytes_are_the_run_every_match_holds() {
        let required = |pat: &str| {
            let re = RawRegex::new(pat.as_bytes()).expect(pat);
            (String::from_utf8_lossy(re.required_bytes()).into_owned(), re.is_literal())
        };
        let whole = |bytes: &str| (bytes.to_string(), true);
        let held = |bytes: &str| (bytes.to_string(), false);
        assert_eq!(required("abc"), whole("abc"));
        assert_eq!(required("(abc)"), whole("abc"));
        assert_eq!(required("(?>abc)"), whole("abc"));
        assert_eq!(required("a{1}"), whole("a"));
        assert_eq!(required("a\\bc"), held("ac"), "an assertion takes no byte and can still refuse");
        assert_eq!(required("(?=x)abc"), held("abc"));
        assert_eq!(required("abc(?!d)"), held("abc"));
        assert_eq!(required("\\d+abc\\d"), held("abc"));
        assert_eq!(required("ab(cd)+ef"), held("abcd"));
        assert_eq!(required("x(cd)+efgh"), held("cdefgh"));
        assert_eq!(required("x*abc"), held("abc"));
        assert_eq!(required("abc?"), held("ab"));
        assert_eq!(required("abc*d"), held("ab"));
        assert_eq!(required("a{3}"), held("a"));
        assert_eq!(required("(ab){2,}c"), held("abc"));
        assert_eq!(required("x?"), held(""));
        assert_eq!(required("a|b"), held(""));
        assert_eq!(required("(?:a|b)cd"), held("cd"));
        assert_eq!(required("(?i)abc"), held(""), "a folded letter is a class");
        assert_eq!(required("(a)\\1b"), held("a"), "a reference can take nothing");
        assert_eq!(required(".*"), held(""));
    }

    /// What a pattern requires is in every match the raw oracle's patterns
    /// make, and what it calls the whole pattern is every match it makes: a line
    /// these bytes are missing from is never read.
    #[test]
    fn every_match_of_the_oracles_searches_holds_what_its_pattern_requires() {
        let mut held = 0;
        for (src, input, reading) in crate::oracle::raw_search_cases() {
            let re = RawRegex::compile_reading(&bytepat::parse_raw(src.as_bytes()).expect(&src), reading);
            let needed = re.required_bytes();
            if needed.is_empty() {
                continue;
            }
            let found: Vec<RawMatch> = re.find_iter(&input).collect();
            for m in &found {
                assert!(crate::byte_simd::contains(&input[m.start..m.end], needed), "{src} over {input:?}");
                held += 1;
            }
            if re.is_literal() {
                let at: Vec<usize> = found.iter().map(|m| m.start).collect();
                let mut all = Vec::new();
                let mut from = 0;
                while let Some(k) = crate::byte_simd::find(&input[from..], needed) {
                    all.push(from + k);
                    from += k + needed.len();
                }
                assert_eq!(at, all, "{src} over {input:?}");
            }
        }
        assert!(held > 1_000, "{held} matches held");
    }

    fn first(pat: &str, input: &[u8]) -> RawMatch {
        RawRegex::new(pat.as_bytes()).expect(pat).find_at(input, 0).expect("a match")
    }

    /// The UTF-8 sequences of a range hold exactly its characters' forms:
    /// every character's form is in one sequence when the character is in the
    /// range, and in none when it is not.
    #[test]
    fn the_utf8_sequences_of_a_range_hold_its_characters_forms() {
        for (lo, hi) in [(0, 0x10FFFF), (0x80, 0x7FF), (0x61, 0x3B1), (0x7FF, 0x800), (0xD7FF, 0xE000), (0xFFFF, 0x10000), (0x1F600, 0x1F64F), (0x3B1, 0x3C9)] {
            let mut sequences = Vec::new();
            utf8_sequences(lo, hi, &mut sequences);
            for c in (0..=0x10FFFF_u32).filter_map(char::from_u32) {
                let mut buf = [0u8; 4];
                let form = c.encode_utf8(&mut buf).as_bytes();
                let holding = sequences.iter().filter(|s| s.len() == form.len() && s.iter().zip(form).all(|(&(a, b), &x)| a <= x && x <= b)).count();
                assert_eq!(holding, usize::from((lo..=hi).contains(&u32::from(c))), "U+{:04X} in {lo:X}..={hi:X}", u32::from(c));
            }
        }
    }

    /// A match takes the reading the pattern prefers and carries the longest
    /// end from its start, never one from a later start.
    #[test]
    fn a_match_takes_the_first_reading_and_carries_the_longest_end() {
        let ends = |m: RawMatch| (m.start, m.end, m.longest_end);
        assert_eq!(ends(first("a|ab|abc", b"abcd")), (0, 1, 3));
        assert_eq!(ends(first("a+?", b"aaab")), (0, 1, 3));
        assert_eq!(ends(first("aaaa|a", b"aaaa")), (0, 4, 4), "the first alternative, matched later, wins");
        assert_eq!(ends(first("abcd|bc", b"abcd")), (0, 4, 4), "an earlier start matched later wins over a later start matched first");
        assert_eq!(ends(first("ab|b.*", b"abxx")), (0, 2, 2), "the longest end keeps to the match's start");
        let m = first("(a|ab)(c|bcd)", b"abcd");
        assert_eq!((m.end, m.longest_end, m.groups), (4, 4, vec![Some((0, 1)), Some((1, 4))]));
    }

    /// Every end comes back once, in the order a backtracking search would try
    /// the readings, on both engines, with what the preferred reading to each
    /// end took.
    #[test]
    fn ends_come_in_the_order_the_readings_are_preferred() {
        let reached = |pat: &str, input: &[u8]| RawRegex::new(pat.as_bytes()).expect(pat).ends_from(input, 0, input.len(), true, &mut |_at| true).reached;
        let ends = |pat: &str, input: &[u8]| reached(pat, input).iter().map(|r| r.end).collect::<Vec<_>>();
        assert_eq!(ends("a|ab|abc", b"abc"), [1, 2, 3]);
        assert_eq!(ends("abc|ab|a", b"abc"), [3, 2, 1]);
        assert_eq!(ends("a*", b"aaa"), [3, 2, 1, 0]);
        assert_eq!(ends("a*?", b"aaa"), [0, 1, 2, 3]);
        assert_eq!(ends("(?:a|ab)(?:c|bcd)?", b"abcd"), [4, 1, 3, 2], "a then bcd, a alone, ab then c, ab alone");
        assert_eq!(ends("x", b"abc"), Vec::<usize>::new());
        assert_eq!(reached("(a|ab)(b?)", b"ab")[0], Reached { end: 2, groups: vec![Some((0, 1)), Some((1, 2))] }, "the preferred reading to an end");
        // The same on the set engine, by what only it runs.
        assert_eq!(ends("(?=a)(?:a|ab|abc)", b"abc"), [1, 2, 3]);
        assert_eq!(ends("(?=a)a*", b"aaa"), [3, 2, 1, 0]);
        assert_eq!(ends("(?=a)a*?", b"aaa"), [0, 1, 2, 3]);
        assert_eq!(ends("(?>a|ab)c?", b"abc"), [1], "an atomic group keeps the reading it prefers");
        assert_eq!(ends("(a|b)\\1?", b"aab"), [2, 1]);
        assert_eq!(ends("(a)(?:\\1|x)*", b"aaxa"), [4, 3, 2, 1], "a reading waiting on a reference keeps its place");
        assert_eq!(reached("(?=(a))a", b"a")[0].groups, [Some((0, 1))]);
    }

    /// `edge` decides which ends count, and a reading past `limit` is none.
    #[test]
    fn ends_keep_to_the_edges_and_the_limit() {
        let re = RawRegex::new(b"a*").expect("parses");
        let ends = re.ends_from(b"aaaa", 0, 3, false, &mut |at| at % 2 == 1);
        assert_eq!(ends.reached.iter().map(|r| r.end).collect::<Vec<_>>(), [3, 1]);
        let re = RawRegex::new(b"(?=a)a*").expect("parses");
        let ends = re.ends_from(b"aaaa", 0, 3, false, &mut |at| at % 2 == 1);
        assert_eq!(ends.reached.iter().map(|r| r.end).collect::<Vec<_>>(), [3, 1]);
        let re = RawRegex::new(b"a$").expect("parses");
        assert!(re.ends_from(b"aa", 0, 1, false, &mut |_at| true).reached.is_empty(), "an assertion reads past the limit");
    }

    /// A search for a match starting by `last` finds the match a search from
    /// the same place finds where that one starts by `last`, and none where it
    /// starts later: over every place to start from and every last start up to
    /// the input's end, one past it and the greatest `usize`, for patterns whose
    /// matches open with fixed bytes, which a search looks for only where they
    /// can start by `last`, and one whose matches do not. The inputs hold those
    /// bytes at their start, at their end, and on each side of every place.
    #[test]
    fn a_search_by_a_last_start_is_a_search_cut_there() {
        let cases: [(&str, &str); 5] = [
            (r"\bfoo\b", "foo xfoo foo_ foofoo foo, foo"),
            (r"foo\s+bar", "foo bar foobar foo  bar foo\tbar"),
            (r"zqx", "zq zqzqx zq zqx"),
            (r"zqx", "aaaaaaaaaaaaaaaaaaaaaaaa"),
            (r"(?i)\bfoo\b", "FOO foo Foo xfoo fOo"),
        ];
        for (source, text) in cases {
            let re = RawRegex::new(source.as_bytes()).expect(source);
            let input = text.as_bytes();
            for from in 0..=input.len() {
                for last in (from..=input.len()).chain([input.len() + 1, usize::MAX]) {
                    let cut = re.find_at(input, from).filter(|found| found.start <= last).map(|found| (found.start, found.end));
                    let found = re.find_starting(input, from, last).map(|found| (found.start, found.end));
                    assert_eq!(found, cut, "{source} over {text:?} from {from} with a last start of {last}");
                }
            }
        }
    }

    /// A walk says how many ends are preferred above the first reading that
    /// turned on a byte the input does not hold, so a stream can tell the ends no
    /// later byte can reach from those it can, on both engines.
    #[test]
    fn ends_say_which_readings_a_later_byte_can_change() {
        let open = |pat: &str, input: &[u8]| {
            let ends = RawRegex::new(pat.as_bytes()).expect(pat).ends_from(input, 0, input.len(), false, &mut |_at| true);
            (ends.reached.iter().map(|r| r.end).collect::<Vec<_>>(), ends.open)
        };
        assert_eq!(open("ax", b"ax"), (vec![2], None), "a whole match asks for nothing more");
        assert_eq!(open("(?=a)ax", b"ax"), (vec![2], None));
        assert_eq!(open("ax?", b"a"), (vec![1], Some(0)), "a greedy reading that wants a byte ranks above the end");
        assert_eq!(open("(?=a)ax?", b"a"), (vec![1], Some(0)));
        assert_eq!(open("ax??", b"a"), (vec![1], Some(1)), "a lazy one ranks below it");
        assert_eq!(open("(?=a)ax??", b"a"), (vec![1], Some(1)));
        assert_eq!(open(".*", b"ab"), (vec![2, 1, 0], Some(0)), "a dot still running ranks above every end");
        assert_eq!(open(".*?", b"ab"), (vec![0, 1, 2], Some(3)), "and below every end, read lazily");
        assert_eq!(open("(?-s).*", b"ab\ncd"), (vec![2, 1, 0], None), "a line feed ends it");
        assert_eq!(open("(?-s)(?=a).*", b"ab\ncd"), (vec![2, 1, 0], None));
        assert_eq!(open("a\\b", b"a b"), (vec![1], None), "a word edge reads the byte after it");
        assert_eq!(open("(?=a)a\\b", b"a b"), (vec![1], None));
        assert_eq!(open("a\\b", b"a"), (vec![1], Some(0)), "which the input may not hold");
        assert_eq!(open("(?=a)a\\b", b"a"), (vec![1], Some(0)));
        assert_eq!(open("a$", b"a"), (vec![1], Some(0)));
        assert_eq!(open("a(?=.*q)", b"ab"), (vec![], Some(0)), "a lookahead with no end yet has no answer yet");
        assert_eq!(open("a(?=.*q)", b"ab\nq"), (vec![1], Some(0)), "and one still running asks for the next byte");
        assert_eq!(open("a(?=(?-s).*?q)", b"abq c"), (vec![1], None), "and a lazy one ends at its first reading");
        assert_eq!(open("a|ab", b"a"), (vec![1], Some(1)), "a later branch ranks below the end before it");
        assert_eq!(open("ab|a", b"a"), (vec![1], Some(0)), "an earlier one above it");
    }

    /// Named groups bind what the reading the pattern prefers among those
    /// taking the whole token took, a class keeps off a stray byte as a token
    /// reads it, and a group no reading took binds nothing.
    #[test]
    fn a_token_binds_what_its_named_groups_took() {
        let bound = |pat: &[u8]| BoundBytes::new(bytepat::parse(pat).expect("parses"), EmptyLoop::Thompson);
        let version = bound(br"v(?<major>\d+)\.(?<minor>\d+)");
        assert_eq!(version.bound_in(b"v12.3"), [("major", (1, 3)), ("minor", (4, 5))]);
        assert!(version.bound_in(b"v12").is_empty());
        assert!(version.matches_whole(b"v12.3"));
        assert_eq!(version.names().collect::<Vec<_>>(), ["major", "minor"]);
        assert_eq!(version.certain_names(), ["major", "minor"]);
        assert_eq!(version.plain(), bytepat::parse(br"v(\d+)\.(\d+)").expect("parses"));
        assert_eq!(bound(b"(?<a>x|xy)(?<b>y?z)").bound_in(b"xyz"), [("a", (0, 1)), ("b", (1, 3))], "the first branch, since it reaches the token's end");
        assert_eq!(bound(b"(?<a>xy|x)(?<b>y?z)").bound_in(b"xyz"), [("a", (0, 2)), ("b", (2, 3))]);
        assert_eq!(bound(b"(?<a>x)|(?<b>y)").bound_in(b"y"), [("b", (0, 1))]);
        assert_eq!(bound(b"(?<a>x)|(?<b>y)").certain_names(), Vec::<String>::new());
        assert_eq!(bound(b"(?<c>.)+").bound_in(b"abc"), [("c", (2, 3))], "a group in a loop keeps its last pass");
        assert_eq!(bound(b"(a(?<n>\\d)):tag").bound_in(b"a1"), [("tag", (0, 2)), ("n", (1, 2))], "by where each group opens");
        let stray = bound(b"(?<c>.)");
        assert!(!stray.matches_whole(b"\xff"));
        assert!(stray.bound_in(b"\xff").is_empty(), "the program reads a stray byte as the whole-token test does");
        assert_eq!(bound(b"(?<c>[^a])").bound_in("\u{e9}".as_bytes()), [("c", (0, 2))]);
        assert_eq!(bound(b"(?<c>\\xC3)\\xA9").bound_in("\u{e9}".as_bytes()), [("c", (0, 1))], "\\xHH takes its byte inside a character");
    }

    /// An empty match where the previous match ended is skipped, as the regex
    /// crate skips one, and an empty match is found only at a character's
    /// edge.
    #[test]
    fn empty_matches_follow_the_regex_crate_and_keep_to_character_edges() {
        assert_eq!(spans("a*", b"baaa"), [(0, 0), (1, 4)]);
        assert_eq!(spans("a?", b"aab"), [(0, 1), (1, 2), (3, 3)]);
        assert_eq!(spans("", b"ab"), [(0, 0), (1, 1), (2, 2)]);
        assert_eq!(spans("x*", "\u{e9}".as_bytes()), [(0, 0), (2, 2)]);
        assert_eq!(spans("x*", b"a\xffb"), [(0, 0), (1, 1), (2, 2), (3, 3)], "a stray byte steps one byte");
        assert_eq!(spans("x*", b"\xe0\x80\x80"), [(0, 0), (1, 1), (2, 2), (3, 3)], "an overlong form is three stray bytes");
        assert_eq!(spans("\\B", "\u{e9}".as_bytes()), []);
    }

    /// `^` and `$` match at every line by default and at the input's ends
    /// under `(?-m)`; `.` matches a line feed by default.
    #[test]
    fn anchors_and_dot_follow_the_line_flags() {
        assert_eq!(spans("^b", b"a\nb"), [(2, 3)]);
        assert_eq!(spans("(?-m)^b", b"a\nb"), []);
        assert_eq!(spans("a$", b"a\na"), [(0, 1), (2, 3)]);
        assert_eq!(spans("(?-m)a$", b"a\na"), [(2, 3)]);
        assert_eq!(spans("\\Aa", b"a\na"), [(0, 1)]);
        assert_eq!(spans("a\\z", b"a\na"), [(2, 3)]);
        assert_eq!(spans("a.b", b"a\nb"), [(0, 3)]);
        assert_eq!(spans("(?-s)a.b", b"a\nb"), []);
    }

    /// `\b` and `\B` read letters and digits of any script and `_` as word
    /// characters, and the input's edges as none.
    #[test]
    fn word_boundaries_read_letters_of_any_script() {
        assert_eq!(spans("\\bfoo\\b", b"a foo b foobar"), [(2, 5)]);
        assert_eq!(spans("\\Bo", b"foo o"), [(1, 2), (2, 3)]);
        assert_eq!(spans("\\b\\w+\\b", "caf\u{e9} au".as_bytes()), [(6, 8)], "é is a word character, so caf ends at no boundary");
        assert_eq!(spans("\\b\u{3b2}", "\u{3b1}\u{3b2} \u{3b2}".as_bytes()), [(5, 7)]);
    }

    /// `.`, a negated class and `\W` take one character, or one stray byte
    /// where no character starts or runs on, and never part of a character;
    /// `\xHH` and a class's bytes take their byte wherever it is.
    #[test]
    fn a_character_or_a_stray_byte() {
        assert_eq!(spans(".", b"a\xffb"), [(0, 1), (1, 2), (2, 3)]);
        assert_eq!(spans(".", "\u{e9}a".as_bytes()), [(0, 2), (2, 3)]);
        assert_eq!(spans(".", b"\xe2\x82"), [(0, 1), (1, 2)], "a truncated character is stray bytes");
        assert_eq!(spans(".", b"\xe0\x80\x80\xf0\x8f\xbf\xbf"), (0..7).map(|k| (k, k + 1)).collect::<Vec<_>>(), "and so is an overlong form");
        assert_eq!(spans(".", b"\xed\xa0\x80"), [(0, 1), (1, 2), (2, 3)], "and a surrogate's form");
        assert_eq!(spans("[^a]", b"a\xff"), [(1, 2)]);
        assert_eq!(spans("[^\\x{e9}]", "\u{e9}".as_bytes()), [], "never the second byte of é");
        assert_eq!(spans("\\W+", "\u{e9}!".as_bytes()), [(0, 3)]);
        assert_eq!(spans("\\W", "\u{e9}!".as_bytes()), [(0, 2), (2, 3)]);
        assert_eq!(spans("\\xA9", "\u{e9}".as_bytes()), [(1, 2)]);
        assert_eq!(spans("[\\x80-\\xFF]+", b"\xc3\xa9\xe9z"), [(0, 3)]);
        assert_eq!(spans("[^\\x80-\\xFF]", b"\xe9a"), [(1, 2)], "a negated class's bytes leave out those stray bytes");
        assert_eq!(spans("[^\\x80-\\xFF]", "\u{e9}".as_bytes()), [(0, 2)], "and it still takes a character");
    }

    /// Groups capture by number, counted by opening parenthesis, and by name.
    #[test]
    fn groups_capture_by_number_and_by_name() {
        let re = RawRegex::new(b"(?<y>\\d{4})-(\\d{2})(?:-(\\d{2}))?").expect("compiles");
        assert_eq!((re.groups(), re.names()), (3, &[("y".to_string(), 1)][..]));
        let m = re.find_at(b"on 2026-11-03.", 0).expect("a match");
        assert_eq!((m.start, m.end, m.groups), (3, 13, vec![Some((3, 7)), Some((8, 10)), Some((11, 13))]));
        let m = re.find_at(b"on 2026-11.", 0).expect("a match");
        assert_eq!(m.groups, [Some((3, 7)), Some((8, 10)), None]);
        let re = RawRegex::new(b"(\\w+):key=(\\d+)").expect("compiles");
        assert_eq!(re.names(), [("key".to_string(), 1)]);
        assert_eq!(re.find_at(b"id=42", 0).expect("a match").groups, [Some((0, 2)), Some((3, 5))]);
    }

    /// Case folding, verbose mode and swapped greed apply to a raw search.
    #[test]
    fn the_flags_apply() {
        assert_eq!(spans("(?i)caf\u{e9}", "CAF\u{c9} caf\u{e9}".as_bytes()), [(0, 5), (6, 11)]);
        assert_eq!(spans("(?x) a b # c\n", b"ab a b"), [(0, 2)]);
        assert_eq!(spans("(?U)a+", b"aaa"), [(0, 1), (1, 2), (2, 3)]);
        assert_eq!(spans("(?U)a+?", b"aaa"), [(0, 3)]);
    }

    /// A raw search nested to the parser's limit compiles and matches, and
    /// any number of alternatives compiles into forks built without a deeper
    /// stack, each preferred over those after it.
    #[test]
    fn deep_nesting_and_many_alternatives_compile_and_match() {
        let limit = crate::parser::NEST_LIMIT as usize;
        let nested = format!("{}a{}", "(".repeat(limit - 1), ")".repeat(limit - 1));
        let m = first(&nested, b"xa");
        assert_eq!((m.start, m.end, m.groups.len()), (1, 2, limit - 1));
        let alternatives: Vec<String> = (0..50_000).map(|k| format!("w{k}")).collect();
        let re = RawRegex::new(alternatives.join("|").as_bytes()).expect("fifty thousand alternatives");
        let found: Vec<(usize, usize, usize)> = re.find_iter(b"w49999 w7").map(|m| (m.start, m.end, m.longest_end)).collect();
        assert_eq!(found, [(0, 2, 6), (7, 9, 9)], "w4 is preferred, and w49999 is the longest from the same start");
    }

    /// The prefilter goes to each occurrence of the bytes every match opens
    /// with, and a match there reads the bytes before it for its assertions.
    #[test]
    fn the_prefilter_keeps_every_match_and_its_look_behind() {
        assert_eq!(RawRegex::new(b"foo\\d").expect("compiles").prefix, b"foo");
        assert_eq!(spans("foo\\d", b"foo foo1 xfoo2"), [(4, 8), (10, 14)]);
        assert_eq!(spans("\\bfoo", b"xfoo foo"), [(5, 8)]);
        assert_eq!(spans("(?-m)^foo", b"foo foo"), [(0, 3)]);
    }

    /// `re` with its opening bytes and the first `most` of its runs to jump
    /// by, which are the longest; with a `most` of 0, by its opening bytes
    /// alone. It finds what `re` finds, and is what the runs are held to and
    /// timed against.
    fn keeping(re: &RawRegex, most: usize) -> RawRegex {
        let mut kept = re.clone();
        kept.runs.truncate(most);
        kept
    }

    /// Every run each match of the raw search `source` holds, as the search
    /// keeps them.
    fn every(source: &str) -> Vec<Held> {
        RawRegex::new(source.as_bytes()).expect(source).runs
    }

    /// Every byte but `left_out`, a bit a byte.
    fn all_but(left_out: u8) -> [u64; 4] {
        let mut bits = [0; 4];
        (0..=u8::MAX).filter(|&byte| byte != left_out).for_each(|byte| bytepat::mark(&mut bits, byte));
        bits
    }

    /// Whether `byte` is one `before` lets come between a start and a run.
    fn comes_before(before: &Before, byte: u8) -> bool {
        match before {
            Before::Any => true,
            Before::AllBut(left_out) => byte != *left_out,
            Before::Among(bits) => bytepat::marked(bits, byte),
        }
    }

    /// A search in one of its forms: its program and the runs a call of it
    /// jumps by.
    #[derive(Clone, Copy)]
    struct Form<'r> {
        regex: &'r RawRegex,
        jump: Jump,
    }

    impl Form<'_> {
        /// Every match in `input`, as [`RawRegex::find_iter`] finds them,
        /// longest ends and all.
        fn find_iter(self, input: &[u8]) -> std::vec::IntoIter<RawMatch> {
            let (mut at, mut last_end, mut found) = (0, None, Vec::new());
            while let Some(m) = self.regex.next_match_by::<true>(input, &mut at, &mut last_end, self.jump) {
                found.push(m);
            }
            found.into_iter()
        }

        /// The match [`RawRegex::find_at`] finds.
        fn find_at(self, input: &[u8], from: usize) -> Option<RawMatch> {
            self.regex.find_starting_by(input, from, input.len(), self.jump)
        }

        /// The match [`RawRegex::find_starting`] finds.
        fn find_starting(self, input: &[u8], from: usize, last: usize) -> Option<RawMatch> {
            self.regex.find_starting_by(input, from, last, self.jump)
        }

        /// The place [`RawRegex::next_start`] gives.
        fn next_start(self, input: &[u8], at: usize, last: usize, taken: usize, sightings: &mut [Sighting]) -> Option<usize> {
            self.regex.next_start(input, at, last, taken, self.jump, sightings)
        }
    }

    /// A search and the same search with each set of bytes that leaves one
    /// out read back from a run a byte at a time, the forms it is held and
    /// timed in, each finding what the search finds.
    struct Forms {
        re: RawRegex,
        walked: RawRegex,
    }

    impl Forms {
        /// The forms of the raw search `source`.
        fn of(source: &str) -> Forms {
            Forms::around(RawRegex::new(source.as_bytes()).expect(source))
        }

        /// The forms of `re`.
        fn around(re: RawRegex) -> Forms {
            let mut walked = re.clone();
            for run in &mut walked.runs {
                if let Before::AllBut(left_out) = run.before {
                    run.before = Before::Among(all_but(left_out));
                }
            }
            Forms { re, walked }
        }

        /// The search by the runs the fixed rule's form jumps by.
        fn plain(&self) -> Form<'_> {
            Form { regex: &self.re, jump: Jump::Plain }
        }

        /// The search by the plain form's runs and a run behind a wide part
        /// its threads have read into.
        fn waiting(&self) -> Form<'_> {
            Form { regex: &self.re, jump: Jump::Waiting }
        }

        /// The search by every run.
        fn every_run(&self) -> Form<'_> {
            Form { regex: &self.re, jump: Jump::EveryRun }
        }

        /// The search by every run, a set that leaves one byte out read back
        /// a byte at a time.
        fn walked(&self) -> Form<'_> {
            Form { regex: &self.walked, jump: Jump::EveryRun }
        }

        /// The search by its opening bytes alone.
        fn alone(&self) -> Form<'_> {
            Form { regex: &self.re, jump: Jump::Opening }
        }

        /// The forms that jump by runs, each with its name.
        fn with_runs(&self) -> [(&'static str, Form<'_>); 4] {
            [("as the crate makes it", self.plain()), ("waiting", self.waiting()), ("every run", self.every_run()), ("every run, walked", self.walked())]
        }
    }

    /// What a search keeps of a run every match holds: its bytes, how far
    /// from a match's start it can be, the bytes that can come between, and
    /// when a call looks for it. The opening bytes are not kept again, a run
    /// in one branch of several or under a repeat that may run no time is not
    /// held, the first run of a repeat's body is, and a run any distance off
    /// behind a wide part is held and not looked for by the plain form.
    #[test]
    fn a_search_keeps_the_runs_every_match_holds() {
        let kept = |pat: &str| -> Vec<(String, usize, Option<usize>)> {
            let at_once = every(pat).into_iter().filter(|run| run.when == When::AtOnce);
            at_once.map(|run| (String::from_utf8_lossy(run.finder.needle()).into_owned(), run.least, run.most)).collect()
        };
        let run = |bytes: &str, least: usize, most: Option<usize>| (bytes.to_string(), least, most);
        assert!(kept("foo").is_empty(), "the opening bytes are not kept again");
        assert!(kept("foo|bar").is_empty(), "a run in one branch of several is not held");
        assert_eq!(kept(r"\bfoo\s+bar\b"), [run("bar", 4, None)]);
        assert_eq!(kept("foo.{0,2}barbaz"), [run("barbaz", 3, Some(11))]);
        assert_eq!(kept(r"\w+@example"), [run("@example", 1, None)]);
        assert_eq!(kept("ab(cd)+ef"), [run("abcd", 0, Some(0)), run("ef", 4, None)]);
        assert_eq!(kept("x(?:foo|bar)yz"), [run("yz", 4, Some(4))]);
        assert_eq!(kept("a(?:bc)?def"), [run("def", 1, Some(3))]);
        assert_eq!(kept("(?i)foo bar"), [run(" ", 3, Some(3))], "a folded letter is a class, and the space is a byte");
        let in_order: Vec<String> = kept(r"a\s+bb\s+cccc\s+ddd\s+ee\s+f").into_iter().map(|(bytes, _least, _most)| bytes).collect();
        assert_eq!(in_order, ["cccc", "ddd", "bb", "ee", "f"], "every run is kept, the longest first and the earlier of two as long");
        // The plain form looks for no run any distance off behind a wide
        // part, and for one a bounded distance off.
        for wide in ["foo.*bar", r"foo[^\n]*bar", r"foo\S+bar", r"foo\d[^\n\r]*bar", r"foo[^\n]*bar\s+baz"] {
            assert!(kept(wide).is_empty(), "{wide}");
        }
        assert_eq!(kept(r"foo[^\n]{0,9}bar"), [run("bar", 3, Some(39))]);
        assert_eq!(kept(r"foo\s+bar[^\n]*baz"), [run("bar", 4, None)], "the run ahead of the wide part is looked for");
        // When a call looks for each run a match holds.
        let whens = |pat: &str| -> Vec<(String, When)> {
            every(pat).iter().map(|run| (String::from_utf8_lossy(run.finder.needle()).into_owned(), run.when)).collect()
        };
        let when = |bytes: &str, when: When| (bytes.to_string(), when);
        assert_eq!(whens(r"\bfoo\s+bar\b"), [when("bar", When::AtOnce)]);
        assert_eq!(whens("foo.{0,2}barbaz"), [when("barbaz", When::AtOnce)], "a bounded distance off, behind a dot");
        assert_eq!(whens("foo.*bar"), [when("bar", When::After(3))]);
        assert_eq!(whens(r"foo\d[^\n]*bar"), [when("bar", When::After(4))], "the wide part begins after the opening bytes and a digit");
        assert_eq!(whens(r"foo[^\n]*bar\s+baz"), [when("bar", When::After(3)), when("baz", When::After(3))]);
        assert_eq!(whens(r"\bfoo\s+\S+\s+bar\b"), [when("bar", When::Never)], "no count bounds the blanks ahead of the wide part");
        // The bytes that can come between a start and a run, and the form
        // they are read in.
        let before = |pat: &str| every(pat)[0].before.clone();
        let two_words = before(r"\bfoo\s+bar\b");
        assert!(b"fo \n".iter().all(|&byte| comes_before(&two_words, byte)));
        assert!([b'b', b'x', 0xC3].iter().all(|&byte| !comes_before(&two_words, byte)));
        assert_eq!(before("foo.{0,2}barbaz"), Before::Any, "a dot takes any byte");
        assert_eq!(before(r"foo[^\n]*bar"), Before::AllBut(b'\n'), "a negated class takes what it leaves in, past ASCII too");
        assert_eq!(before(r"foo\n[^\n]*bar"), Before::Any, "with the line feed the opening bytes hold, no byte is left out");
        let two_left_out = before(r"foo[^\n\r]*bar");
        assert!(matches!(two_left_out, Before::Among(_)) && !comes_before(&two_left_out, b'\r') && !comes_before(&two_left_out, b'\n') && comes_before(&two_left_out, 0xC3));
    }

    /// A match is found wherever its runs are: the rarer word right behind
    /// the opening word, far behind it, at the input's start and end and
    /// across a line feed; a start at the earliest place that can hold a run
    /// and at the latest; a run whose first place after a start is not the
    /// match's own; and no match where the opening word or the rarer word is
    /// missing. Each is searched with the runs and by the opening bytes
    /// alone. The spans are Python's, as byte offsets:
    /// `python -c "import re;t=INPUT;print([(len(t[:m.start()].encode()),len(t[:m.end()].encode())) for m in re.finditer(PATTERN,t,re.M|re.S|re.A)])"`.
    #[test]
    fn a_match_is_found_wherever_its_runs_are() {
        /// A pattern, an input and the spans Python finds.
        type Case = (&'static str, &'static str, &'static [(usize, usize)]);
        let two_words = r"\bfoo\s+bar\b";
        let cases: [Case; 19] = [
            (r"a\s+bb\s+cccc\s+ddd\s+ee\s+f", "a bb cccc ddd ee f x a bb cccc ddd ee a  bb\tcccc\nddd ee f", &[(0, 18), (38, 57)]),
            (two_words, "x foo bar", &[(2, 9)]),
            (two_words, "foo bar", &[(0, 7)]),
            (two_words, "foobar foo bar", &[(7, 14)]),
            (two_words, "foo foo foo  bar foo", &[(8, 16)]),
            (two_words, "bar bar bar", &[]),
            (two_words, "foo foo foo", &[]),
            (two_words, "foo\nbar foo\t\tbar", &[(0, 7), (8, 16)]),
            (r"\bbar\s+foo\b", "foo foo bar foo foo", &[(8, 15)]),
            ("foo.{0,3}bar", "foobar fooxxxbar fooxxxxbar", &[(0, 6), (7, 16)]),
            ("foo.{0,3}bar", "foo\u{1F600}\u{1F600}\u{1F600}bar foo\u{1F600}\u{1F600}\u{1F600}\u{1F600}bar", &[(0, 18)]),
            ("foo[a-z ]+bar", "foo bar baz bar. foo x bar", &[(0, 15), (17, 26)]),
            (r"\w+\s+bar", "a bar  bbb bar bar", &[(0, 5), (7, 14)]),
            (r"[a-z]+ing\b", "sing singing ing kings", &[(0, 4), (5, 12)]),
            ("ab(cd)+ef", "abcdef abef abcdcdef", &[(0, 6), (12, 20)]),
            (r"aba\s*ba", "ababa aba ba abab", &[(0, 5), (6, 12)]),
            (r"foo\s+bar\s+baz", "foo bar foo bar baz bar baz", &[(8, 19)]),
            (r"(?<=x)foo\s+bar", "foo bar xfoo bar", &[(9, 16)]),
            (r"foo\s+bar", "", &[]),
        ];
        for (src, input, expected) in cases {
            let re = RawRegex::new(src.as_bytes()).expect(src);
            let found = |re: &RawRegex| re.find_iter(input.as_bytes()).map(|m| (m.start, m.end)).collect::<Vec<_>>();
            assert_eq!(found(&re), expected, "{src} over {input:?}, with its runs");
            assert_eq!(found(&keeping(&re, 0)), expected, "{src} over {input:?}, by its opening bytes alone");
        }
    }

    /// A search looks first for a run it has not yet looked for, so a run
    /// the input does not hold ends it at once, wherever the pattern writes
    /// the run: here before and after a run the input holds a thousand
    /// times, none of whose places past the first few the search then reads.
    #[test]
    fn a_run_the_input_lacks_ends_the_search_at_once() {
        let input = "foo x bar ".repeat(1000);
        for src in [r"\bfoo\s+bar\s+qux\b", r"\bfoo\s+qux\s+bar\b", r"foo\s+bar\s+bar\s+qux"] {
            let re = RawRegex::new(src.as_bytes()).expect(src);
            let mut sightings = vec![Sighting::default(); re.runs.len()];
            assert_eq!(re.next_start(input.as_bytes(), 0, input.len(), 0, Jump::Plain, &mut sightings), None, "{src}");
            let furthest = sightings.iter().filter(|sighting| sighting.seen).map(|sighting| sighting.place).max();
            assert!(furthest.is_none_or(|place| place < 100), "{src}: its runs were sighted as far as {furthest:?}");
            assert!(re.find_iter(input.as_bytes()).next().is_none(), "{src}");
        }
    }

    /// A run that waits is looked for once a call's threads have read past
    /// where the wide part ahead of it begins, and not before: here the
    /// opening word, a digit, the rest of a line and a second word, over a
    /// line whose opening word no digit follows and whose second word is at
    /// its end. A first start is given back with the run not looked for;
    /// so is the next where the threads read no further than the digit's
    /// place; and where they read past it the run is looked for and found.
    /// The plain form does not look for the run, and each form finds the one
    /// match of a line whose opening word a digit follows.
    #[test]
    fn a_run_behind_a_wide_part_waits_for_the_threads() {
        let source = r"foo\d[^\n]*bar";
        let forms = Forms::of(source);
        assert_eq!(forms.re.runs.iter().map(|run| run.when).collect::<Vec<_>>(), [When::After(4)]);
        let line = format!("foo x{} bar", " y".repeat(500));
        let input = line.as_bytes();
        let looked_for = |form: Form<'_>, taken: usize| {
            let mut sightings = vec![Sighting::default(); 1];
            assert_eq!(form.next_start(input, 0, input.len(), taken, &mut sightings), Some(0), "the threads having read {taken} bytes");
            sightings[0].seen
        };
        assert!(!looked_for(forms.waiting(), 0) && !looked_for(forms.waiting(), 3) && !looked_for(forms.waiting(), 4));
        assert!(looked_for(forms.waiting(), 5) && looked_for(forms.waiting(), 500));
        assert!(!looked_for(forms.plain(), 500), "the plain form never looks for it");
        let mut sightings = vec![Sighting::default(); 1];
        assert_eq!(forms.every_run().next_start(input, 0, input.len(), 0, &mut sightings), Some(0));
        assert!(sightings[0].seen && sightings[0].place == input.len() - 3, "looked for at once, the run is found at the line's end");
        let spans = |form: Form<'_>, input: &[u8]| form.find_iter(input).map(|m| (m.start, m.end)).collect::<Vec<_>>();
        let with_a_digit = format!("foo x foo7{} bar\nfoo8 baz", " y".repeat(500));
        for (name, form) in forms.with_runs() {
            assert!(spans(form, input).is_empty(), "{name}");
            assert_eq!(spans(form, with_a_digit.as_bytes()), [(6, 1014)], "{name}");
        }
        assert_eq!(spans(forms.alone(), with_a_digit.as_bytes()), [(6, 1014)]);
    }

    /// Each form reads apart from the plain form only where it looks for a
    /// run the plain form does not, or for none the plain form does: so a
    /// route of each is timed only for a search it reads otherwise.
    #[test]
    fn a_form_reads_apart_from_the_plain_form_where_its_runs_differ() {
        let apart = |source: &str| {
            let re = RawRegex::new(source.as_bytes()).expect(source);
            [Jump::Plain, Jump::EveryRun, Jump::Waiting, Jump::Opening].map(|jump| re.reads_apart(jump))
        };
        assert_eq!(apart("foo"), [false, false, false, false], "a search with no run has one form");
        assert_eq!(apart(r"\bfoo\s+bar\b"), [false, false, false, true], "every run is looked for at once");
        assert_eq!(apart(r"foo\d[^\n]*bar"), [false, true, true, false], "a run behind a wide part, after a count");
        assert_eq!(apart(r"\bfoo\s+\S+\s+bar\b"), [false, true, false, false], "a run behind a wide part no count bounds");
        assert_eq!(apart(r"foo\s+bar[^\n]*baz"), [false, true, false, true]);
    }

    /// A scan through an input by the route of each form of a raw search
    /// finds the spans the fixed rule's route finds, where the form reads
    /// apart from the plain one for the search; a form's route gives no spans
    /// for a search it reads as the plain form does, nor for a token pattern.
    #[test]
    fn each_route_of_a_raw_search_finds_what_the_fixed_rule_finds() {
        use crate::route_table::ScanRoute;
        let input = b"foo1 bar foo x bar\nfoo2\nbar foo3 x bar baz xfoo4 bar foo bar";
        let routes = [(ScanRoute::EveryRun, Jump::EveryRun), (ScanRoute::Waiting, Jump::Waiting), (ScanRoute::Opening, Jump::Opening)];
        let scanned = |route, pattern: &crate::ast::Pattern| crate::engine::scan_by_route(route, pattern, &crate::lattice::Input::new(input));
        for source in [r"\bfoo\s+bar\b", r"foo\d[^\n]*bar", "foo.*bar", r"\bfoo\s+\S+\s+bar\b", "foo"] {
            let pattern = crate::parse_bytes(source).expect(source);
            let crate::ast::Pattern::Raw(raw) = &pattern else { panic!("{source} reads as a raw search") };
            let fixed = scanned(ScanRoute::Lattice, &pattern);
            assert!(fixed.as_ref().is_some_and(|spans| !spans.is_empty()), "{source} finds a span");
            for (route, jump) in routes {
                let expected = if raw.regex().reads_apart(jump) { fixed.clone() } else { None };
                assert_eq!(scanned(route, &pattern), expected, "{source} by {route:?}");
            }
        }
        let tokens = crate::parse("\"foo\"").expect("a token pattern");
        for (route, _jump) in routes {
            assert_eq!(scanned(route, &tokens), None, "a token pattern by {route:?}");
        }
    }

    /// A scan of a raw search the split reads, by the column over the
    /// input's tokens and by the walk of every token, finds the spans the
    /// raw search finds, and keeps the tokens on the first ask; the column
    /// gives none for a run of words, and neither way gives any for a search
    /// the split does not read or for a token pattern. Through an input that
    /// keeps nothing, the fixed order's route reads a word under `(?i)` and
    /// one of several words by the column, which keeps the tokens, and the
    /// others by the raw search, which keeps nothing.
    #[test]
    fn the_split_ways_find_what_the_fixed_rule_finds() {
        use crate::route_table::ScanRoute;
        let input = b"The cat sat. the CAT, a catalog; cat\ncat dog cat  dog";
        for (source, by_column, column_first) in
            [(r"\bcat\b", true, false), (r"(?i)\bcat\b", true, true), (r"\b(?:cat|dog)\b", true, true), (r"\bcat\s+dog\b", false, false)]
        {
            let pattern = crate::parse_bytes(source).expect(source);
            let raw = crate::engine::raw_spans(&pattern, input, 0);
            assert!(raw.as_ref().is_some_and(|spans| !spans.is_empty()), "{source} finds a span");
            let held = crate::lattice::Input::new(input);
            assert_eq!(crate::engine::scan_by_route(ScanRoute::Lattice, &pattern, &held), raw, "{source} by the fixed order");
            assert_eq!(held.lattice().keeps().tokens, column_first, "{source}: the fixed order took the column");
            assert_eq!(crate::engine::scan_by_route(ScanRoute::Walk, &pattern, &held), raw, "{source} by the walk");
            assert!(held.lattice().keeps().tokens, "{source}: the walk keeps the tokens");
            let expected = if by_column { raw.clone() } else { None };
            assert_eq!(crate::engine::scan_by_route(ScanRoute::Column, &pattern, &held), expected, "{source} by the column");
        }
        for source in ["cat", r"cat\d+", r"\bcat"] {
            let pattern = crate::parse_bytes(source).expect(source);
            for route in [ScanRoute::Column, ScanRoute::Walk] {
                assert_eq!(crate::engine::scan_by_route(route, &pattern, &crate::lattice::Input::new(input)), None, "{source} by {route:?}");
            }
        }
        let tokens = crate::parse("\"cat\"").expect("a token pattern");
        for route in [ScanRoute::Column, ScanRoute::Walk] {
            assert_eq!(crate::engine::scan_by_route(route, &tokens, &crate::lattice::Input::new(input)), None, "a token pattern by {route:?}");
        }
    }

    /// A search through an input, of a word under `(?i)` of any script or of
    /// one of three words of ASCII, each common, rare and absent, goes by the
    /// split's column and finds the spans the raw search finds, whether the
    /// input keeps nothing, keeps readings and no lex, or keeps the lex: over
    /// made text cut to 1 KiB, 64 KiB, 1 MiB and 16 MiB, words in each case,
    /// café, straße and λόγος among them in their capitals, beside
    /// punctuation, digits, an underscore, a stray byte that is no
    /// character's, tabs and both line ends. A word as written goes by the
    /// column where its first read finds it dense, as `\bthe\b` is over 1 MiB
    /// and 16 MiB, and by the raw search otherwise, and several words as
    /// written past ASCII go by the raw search; no column is made for what the
    /// raw search reads.
    #[test]
    fn a_search_by_the_column_finds_what_the_raw_search_finds_at_every_size_and_state() {
        let pieces: [&[u8]; 24] = [
            b"the ",
            b"The ",
            b"THE, ",
            b"and ",
            b"that ",
            b"of the sea. ",
            b"whale_the ",
            b"the1 ",
            b"(the) ",
            b"\"and\" ",
            b"that's ",
            "th\u{e9} ".as_bytes(),
            b"the\tand\n",
            b"x\xffthe ",
            b"AND-that ",
            b"\r\n",
            "caf\u{e9} ".as_bytes(),
            "CAF\u{c9}, ".as_bytes(),
            "caf\u{e9}s ".as_bytes(),
            "stra\u{df}e ".as_bytes(),
            "STRA\u{1e9e}E ".as_bytes(),
            "\u{3bb}\u{3cc}\u{3b3}\u{3bf}\u{3c2} ".as_bytes(),
            "\u{39b}\u{38c}\u{393}\u{39f}\u{3a3}. ".as_bytes(),
            b"cafe ",
        ];
        let rare = b"there Bulkington was at the helm; stubbsian, FLASKWARD.\n";
        let mut text = Vec::with_capacity((1 << 24) + 64);
        let mut state = 0x5EED_0403_u64;
        while text.len() < 1 << 24 {
            if text.len() % (1 << 20) < 64 {
                text.extend_from_slice(rare);
            }
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            text.extend_from_slice(pieces[(state >> 33) as usize % pieces.len()]);
        }
        let column_first = [
            r"(?i)\bthe\b",
            r"(?i)\bBULKINGTON\b",
            r"(?i)\bzqxjkvwyzq\b",
            r"\b(?:the|and|that)\b",
            r"\b(?:bulkington|stubbsian|flaskward)\b",
            r"\b(?:zqxjkvwyzq|zqxjkvwyzr|zqxjkvwyzs)\b",
            "(?i)\\bcaf\u{e9}\\b",
            "(?i)\\bstra\u{df}e\\b",
            "(?i)\\b\u{3bb}\u{3cc}\u{3b3}\u{3bf}\u{3c2}\\b",
            "(?i)\\b(?:caf\u{e9}|stra\u{df}e|\u{3bb}\u{3cc}\u{3b3}\u{3bf}\u{3c2})\\b",
        ];
        let by_the_raw_search = [r"\bthe\b", "\\bcaf\u{e9}\\b", "\\b(?:caf\u{e9}|stra\u{df}e)\\b"];
        /// What an input keeps before the search.
        #[derive(Clone, Copy, Debug)]
        enum Kept {
            Nothing,
            Readings,
            Lex,
        }
        for size in [1usize << 10, 1 << 16, 1 << 20, 1 << 24] {
            let cut = &text[..size];
            for source in column_first.iter().chain(&by_the_raw_search) {
                let pattern = crate::parse_bytes(source).expect(source);
                let raw = crate::engine::raw_spans(&pattern, cut, 0);
                if size == 1 << 24 && !source.contains("zqx") {
                    assert!(raw.as_ref().is_some_and(|spans| !spans.is_empty()), "{source} finds a span over {size} bytes");
                }
                for kept in [Kept::Nothing, Kept::Readings, Kept::Lex] {
                    let input = crate::lattice::Input::new(cut);
                    let held = input.read();
                    match kept {
                        Kept::Nothing => {}
                        Kept::Readings => {
                            std::hint::black_box((held.present(), held.restarts(), held.scan_tokens()));
                        }
                        Kept::Lex => {
                            std::hint::black_box(held.tokens());
                        }
                    }
                    drop(held);
                    assert_eq!(Some(crate::scan_in(&pattern, &input)), raw, "{source} over {size} bytes, {kept:?} kept");
                    let by_column = column_first.contains(source) || matches!(crate::engine::first_read(&pattern, cut), Some(crate::engine::FirstRead::ByColumn));
                    if *source == r"\bthe\b" && size > crate::engine::WORD_PREFIX {
                        assert!(by_column, "{source} over {size} bytes is dense in its first read");
                    }
                    assert_eq!(input.lattice().kept().column().is_some(), by_column, "{source} over {size} bytes, {kept:?} kept: the column took it");
                }
            }
        }
    }

    /// The earliest start a run gives is the same however the bytes between
    /// are read: a block at a time for a set that leaves one byte out, and a
    /// byte at a time for the same set as bits. Here over lines of every
    /// length up to 140 with the byte left out at each place and at none,
    /// from each of three places, for a run any distance off and for runs at
    /// most 0, 5 and 70 bytes off; each beside the place after the last such
    /// byte ahead of the run, counted here.
    #[test]
    fn an_earliest_start_is_the_same_however_the_bytes_between_are_read() {
        let bits = all_but(b'\n');
        let mut asked = 0;
        for length in 0..=140usize {
            for feed in (0..length).map(Some).chain([None]) {
                let mut input = vec![b'.'; length];
                if let Some(feed) = feed {
                    input[feed] = b'\n';
                }
                for at in [0, length / 3, length.saturating_sub(1)] {
                    for most in [None, Some(0), Some(5), Some(70)] {
                        let held = |before: Before| Held { finder: crate::byte_simd::Finder::new(b"x"), least: 0, most, before, when: When::AtOnce };
                        let low = most.map_or(at, |most| at.max(length.saturating_sub(most)));
                        let counted = feed.filter(|&feed| feed >= low).map_or(low, |feed| feed + 1);
                        assert_eq!(held(Before::AllBut(b'\n')).floor(&input, length, at), counted, "a block at a time: {length} bytes, the feed at {feed:?}, from {at}, at most {most:?} off");
                        assert_eq!(held(Before::Among(bits)).floor(&input, length, at), counted, "a byte at a time: {length} bytes, the feed at {feed:?}, from {at}, at most {most:?} off");
                        assert_eq!(held(Before::Any).floor(&input, length, at), low);
                        asked += 1;
                    }
                }
            }
        }
        assert!(asked > 100_000, "{asked} starts asked");
    }

    /// A match is found with its run at every offset: after `pad` dots come
    /// a word, `gap` blanks, a second word and two dots, for every pad from
    /// 0 to 140 and each of sixteen gaps, so the second word starts at each
    /// offset around the 16, 32, 64 and 128 byte marks a finder reads by,
    /// and spans them. Each of four searches finds its one match in
    /// every input, with its runs and by its opening bytes alone: the two
    /// words in each order, the second after a class, and the two a bounded
    /// stretch apart. Each is read region by region too, a region a search
    /// with a last start, so a match is found whose run is in a later
    /// region, and for the bounded stretch one whose run ends where the
    /// reading of a region ends. No match is found where the first word or
    /// the second is missing. The counts and the sums of the starts and of
    /// the ends are Python's:
    /// `python -c "import re;g=[1,13,29,30,31,32,33,61,62,63,64,65,66,127,128,129];s=[(m.start(),m.end()) for p in range(141) for k in g for m in re.finditer(PATTERN,'.'*p+'foo'+' '*k+'bar..')];print(len(s),sum(a for a,b in s),sum(b for a,b in s))"`
    /// prints `2256 157920 303150` for each of the four, `foo` and `bar`
    /// changed over in the input for the second, and `0 0 0` for the first
    /// with `foo` left out of the input or `bar` written `baz`.
    #[test]
    fn a_match_is_found_with_its_run_at_every_offset() {
        const GAPS: [usize; 16] = [1, 13, 29, 30, 31, 32, 33, 61, 62, 63, 64, 65, 66, 127, 128, 129];
        let text = |pad: usize, first: &str, gap: usize, second: &str| format!("{}{first}{}{second}..", ".".repeat(pad), " ".repeat(gap));
        let spans = |re: &RawRegex, input: &str| re.find_iter(input.as_bytes()).map(|m| (m.start, m.end)).collect::<Vec<_>>();
        // The matches read region by region, each region of `size` bytes a
        // search with a last start, from where the match before ended.
        let by_regions = |re: &RawRegex, input: &str, size: usize| {
            let bytes = input.as_bytes();
            let mut found = Vec::new();
            let (mut at, mut from) = (0, 0);
            while from < bytes.len() {
                let to = (from + size).min(bytes.len());
                at = at.max(from);
                while at < to {
                    let Some(hit) = re.find_starting(bytes, at, to - 1) else { break };
                    found.push((hit.start, hit.end));
                    at = hit.end;
                }
                from = to;
            }
            found
        };
        let searches = [(r"\bfoo\s+bar\b", "foo", "bar"), (r"\bbar\s+foo\b", "bar", "foo"), (r"\w+\s+bar", "foo", "bar"), (r"\bfoo {1,129}bar\b", "foo", "bar")];
        for (src, first, second) in searches {
            let re = RawRegex::new(src.as_bytes()).expect(src);
            let plain = keeping(&re, 0);
            let (mut count, mut starts, mut ends) = (0, 0, 0);
            for pad in 0..=140 {
                for gap in GAPS {
                    let input = text(pad, first, gap, second);
                    let found = spans(&re, &input);
                    assert_eq!(found, [(pad, pad + gap + 6)], "{src} after {pad} dots with {gap} blanks");
                    assert_eq!(spans(&plain, &input), found, "{src} after {pad} dots with {gap} blanks, by its opening bytes alone");
                    for size in [16, 64] {
                        assert_eq!(by_regions(&re, &input, size), found, "{src} after {pad} dots with {gap} blanks, by regions of {size} bytes");
                    }
                    count += found.len();
                    starts += found.iter().map(|span| span.0).sum::<usize>();
                    ends += found.iter().map(|span| span.1).sum::<usize>();
                }
            }
            assert_eq!((count, starts, ends), (2256, 157_920, 303_150), "{src}");
        }
        let two_words = RawRegex::new(br"\bfoo\s+bar\b").expect("compiles");
        for pad in 0..=140 {
            for gap in GAPS {
                for input in [text(pad, "", gap, "bar"), text(pad, "foo", gap, "baz")] {
                    assert!(spans(&two_words, &input).is_empty() && spans(&keeping(&two_words, 0), &input).is_empty(), "{input:?}");
                }
            }
        }
    }

    /// With its runs a search finds what it finds by its opening bytes alone,
    /// in each form its runs are kept and looked for in: the same match from
    /// every offset and by every last start, on both engines, where a run is
    /// near, far, missing, before the opening bytes or overlapping them,
    /// behind a wide part threads come into or reject ahead of, and over
    /// each case of the raw oracle.
    #[test]
    fn the_runs_lose_no_match() {
        let patterns = [
            r"\bfoo\s+bar\b",
            r"foo\s+bar\s+baz",
            "foo.{0,3}bar",
            "foo.*bar",
            r"foo[^\n]*bar",
            r"foo\d[^\n]*bar",
            r"foo\d.*bar\s+baz",
            r"foo[^\n\r]*bar",
            r"(?<=x)foo\d[^\n]*bar",
            r"\w+@example",
            r"[a-z]+ing\b",
            "ab(cd)+ef",
            "x(?:foo|bar)yz",
            "a(?:bc)?def",
            "(?i)foo bar",
            r"(?<=x)foo\s+bar",
            r"(a)\1\s+bar",
            r"foo\s+(?=bar)bar",
            "aa+ab",
            r"(?>fo+)\s+bar",
            "\u{e9}+ bar",
            r"a\s+bb\s+cccc\s+ddd",
            r"a\s+bb\s+cccc\s+ddd\s+ee\s+f",
        ];
        let inputs: [&[u8]; 17] = [
            b"foo1 bar foo x bar\nfoo2\nbar foo3 x bar baz xfoo4 bar",
            b"foo x foo7y\nfoo bar foo8 bar\r\nfoo9 z bar baz",
            b"a bb cccc ddd a  bb\ncccc ddd x a bb cccc dd",
            b"a bb cccc ddd ee f x a bb cccc ddd ee a  bb\tcccc\nddd ee f",
            "foo\u{1F600}\u{1F600}\u{1F600}bar foo\u{1F600}\u{1F600}\u{1F600}\u{1F600}bar".as_bytes(),
            b"",
            b"foo bar",
            b"foo  bar foo baz bar",
            b"foo bar baz foo\nbar baz",
            b"xfoo bar foo\tbar",
            b"foobar foo.bar foo...bar foo....bar",
            b"me@example you@exampl us@example",
            b"sing singing king ing",
            b"abcdef abef abcdcdef",
            b"xfooyz xbaryz xbazyz adef abcdef",
            b"FOO BAR foo  bar aa bar aaab",
            "\u{e9} bar \u{e9}\u{e9} bar e bar foo\u{a0}bar".as_bytes(),
        ];
        let mut asked = 0;
        for src in patterns {
            let forms = Forms::of(src);
            for input in inputs {
                let alone: Vec<RawMatch> = forms.alone().find_iter(input).collect();
                for most in 1..forms.re.runs.len() {
                    let fewer = keeping(&forms.re, most);
                    let every_run = Form { regex: &fewer, jump: Jump::EveryRun };
                    assert_eq!(every_run.find_iter(input).collect::<Vec<_>>(), alone, "{src} keeping {most} of its runs over {input:?}");
                }
                for from in 0..=input.len() {
                    let lasts = [from, from + 1, from + 4];
                    let alone = forms.alone().find_at(input, from);
                    let alone_by = lasts.map(|last| forms.alone().find_starting(input, from, last));
                    for (name, form) in forms.with_runs() {
                        assert_eq!(form.find_at(input, from), alone, "{src} {name} from {from} over {input:?}");
                        for (last, alone) in lasts.into_iter().zip(&alone_by) {
                            assert_eq!(&form.find_starting(input, from, last), alone, "{src} {name} from {from} to {last} over {input:?}");
                        }
                    }
                    asked += 1;
                }
            }
        }
        for (src, input, reading) in crate::oracle::raw_search_cases() {
            let pattern = bytepat::parse_raw(src.as_bytes()).expect(&src);
            let forms = Forms::around(RawRegex::compile_reading(&pattern, reading));
            let alone: Vec<RawMatch> = forms.alone().find_iter(&input).collect();
            for (name, form) in forms.with_runs() {
                assert_eq!(form.find_iter(&input).collect::<Vec<_>>(), alone, "{src} {name} over {input:?}");
            }
            asked += 1;
        }
        assert!(asked > 2_000, "{asked} searches");
    }

    /// The raw searches the sweep runs over a file with the words `words`, of
    /// which the first is among its commonest and the last is seen once:
    /// each two of them as a run, with a bounded stretch, with a line's
    /// worth and with a blank and a line's worth between, and behind an
    /// assertion the set engine reads; the first with any bytes between it
    /// and each other; each after a class; all of them as one run; and six
    /// of them as one run, which keeps five runs.
    fn searches_by_words(words: &[String]) -> Vec<String> {
        let mut searches = Vec::new();
        for (at, first) in words.iter().enumerate() {
            for (other, second) in words.iter().enumerate() {
                if at == other {
                    continue;
                }
                searches.push(format!(r"\b{first}\s+{second}\b"));
                searches.push(format!("{first}.{{0,20}}{second}"));
                searches.push(format!(r"{first}[^\n]*{second}"));
                searches.push(format!(r"{first}\s[^\n]*{second}"));
                searches.push(format!(r"(?<![a-z]){first}\s+{second}"));
                if at == 0 {
                    searches.push(format!("{first}.*{second}"));
                }
            }
            searches.push(format!(r"\w+\s+{first}\b"));
        }
        if let [first, second, third] = words {
            searches.push(format!(r"\b{}\b", words.join(r"\s+")));
            searches.push(format!(r"\b{first}\s+{second}\s+{first}\s+{third}\s+{second}\s+{first}\b"));
        }
        searches
    }

    /// With its runs a search finds what it finds by its opening bytes alone,
    /// in each form its runs are kept and looked for in, over every text
    /// file of the corpus and each file `TREX_RAW_FIXTURES` names, separated
    /// by `;`: the searches `searches_by_words` makes from each file's own
    /// words, the files shared across the cores.
    #[test]
    #[ignore = "reads every text file of the corpus and the files TREX_RAW_FIXTURES names; run by name"]
    fn the_runs_lose_no_match_over_the_corpora() {
        let fixtures = match std::env::var("TREX_RAW_FIXTURES") {
            Ok(fixtures) => fixtures,
            Err(why) => panic!("TREX_RAW_FIXTURES names the campaign files: {why}"),
        };
        let mut files = crate::split::tests::corpus_text_files();
        assert!(files.len() > 2_000, "{} text files in the corpus manifest", files.len());
        files.extend(fixtures.split(';').filter(|path| !path.is_empty()).map(std::path::PathBuf::from));
        let threads = match std::thread::available_parallelism() {
            Ok(count) => count.get(),
            Err(why) => panic!("the cores this host has: {why}"),
        };
        let (searches, matches, parted) = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..threads)
                .map(|first| {
                    let files = &files;
                    scope.spawn(move || {
                        let (mut searches, mut matches, mut parted) = (0usize, 0usize, Vec::new());
                        for path in files.iter().skip(first).step_by(threads) {
                            let bytes = match std::fs::read(path) {
                                Ok(bytes) => bytes,
                                Err(why) => panic!("{}: {why}", path.display()),
                            };
                            let tokens = crate::lexer::lex(&bytes);
                            for src in searches_by_words(&crate::split::tests::words_by_class(&bytes, &tokens)) {
                                let forms = Forms::of(&src);
                                let alone: Vec<RawMatch> = forms.alone().find_iter(&bytes).collect();
                                for (name, form) in forms.with_runs() {
                                    if form.find_iter(&bytes).collect::<Vec<_>>() != alone {
                                        parted.push(format!("{src} {name} over {}", path.display()));
                                    }
                                }
                                searches += 1;
                                matches += alone.len();
                            }
                        }
                        (searches, matches, parted)
                    })
                })
                .collect();
            let mut total = (0usize, 0usize, Vec::new());
            for worker in workers {
                match worker.join() {
                    Ok((searches, matches, parted)) => {
                        total.0 += searches;
                        total.1 += matches;
                        total.2.extend(parted);
                    }
                    Err(why) => std::panic::resume_unwind(why),
                }
            }
            total
        });
        println!("{} files, {searches} searches, {matches} matches, {} parted", files.len(), parted.len());
        assert!(parted.is_empty(), "{} parted:\n{}", parted.len(), parted.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
    }

    /// The words of three ASCII letters or more among the tokens of `bytes`,
    /// each with its count, the most common first.
    pub(crate) fn words_by_count(bytes: &[u8]) -> Vec<(String, usize)> {
        let mut counts: std::collections::HashMap<&[u8], usize> = std::collections::HashMap::new();
        for token in crate::lexer::lex(bytes).iter().filter(|token| token.kind == crate::token::TokenKind::Word) {
            let text = &bytes[token.start()..token.end()];
            if text.len() >= 3 && text.iter().all(u8::is_ascii_alphabetic) {
                *counts.entry(text).or_insert(0) += 1;
            }
        }
        let mut by_count: Vec<(&[u8], usize)> = counts.into_iter().collect();
        by_count.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        by_count.into_iter().map(|(text, count)| (String::from_utf8_lossy(text).into_owned(), count)).collect()
    }

    /// The arms a search is timed in: by its opening bytes alone, in its
    /// plain form, and alone again, the copy, which shows what two readings
    /// of one search differ by. Where a match holds a run the plain form does
    /// not look for, three more: with that run waited for, with every run
    /// looked for at once, and where a set leaves one byte out, with it read
    /// back a byte at a time.
    fn arms_of(forms: &Forms) -> Vec<(&'static str, Form<'_>)> {
        let mut arms = vec![("alone", forms.alone()), ("with its runs", forms.plain()), ("alone again", forms.alone())];
        if forms.re.reads_apart(Jump::EveryRun) {
            arms.push(("with its runs, waiting", forms.waiting()));
            arms.push(("with its runs, at once", forms.every_run()));
            if forms.walked.runs != forms.re.runs {
                arms.push(("with its runs, at once, a byte at a time", forms.walked()));
            }
        }
        arms
    }

    /// One reading of a timing round: `read` over each of `arms`, a name and
    /// what is read, in an order `round` rotates. An arm is read once where
    /// that takes 20 ms or more and three times where it takes less, and the
    /// median of its readings is printed in milliseconds. Every arm's count
    /// is held to the first's, and a line says what the reading found.
    fn time_reading<A: Copy>(row: &str, source: &str, name: &str, round: usize, arms: &[(&str, A)], read: &dyn Fn(A) -> usize) {
        let mut counts = Vec::with_capacity(arms.len());
        for k in 0..arms.len() {
            let (label, search) = arms[(round + k) % arms.len()];
            let mut times = Vec::with_capacity(3);
            let mut found = 0;
            for call in 0..3 {
                let clock = std::time::Instant::now();
                found = std::hint::black_box(read(search));
                times.push(clock.elapsed().as_secs_f64() * 1e3);
                if call == 0 && times[0] >= 20.0 {
                    break;
                }
            }
            times.sort_by(f64::total_cmp);
            println!("arm\t{label}: {row}, {name}\t{:.6}", times[times.len() / 2]);
            counts.push(found);
        }
        assert!(counts.windows(2).all(|pair| pair[0] == pair[1]), "{row} {source} over {name}: the arms differ, {counts:?}");
        println!("found\t{row} {source}, {name}\t{} found", counts[0]);
    }

    /// The milliseconds one call of `make` takes: the median of five batches
    /// of 2,000 calls each.
    fn making_ms(make: &dyn Fn() -> usize) -> f64 {
        let mut batches: Vec<f64> = (0..5)
            .map(|_batch| {
                let clock = std::time::Instant::now();
                for _call in 0..2000 {
                    std::hint::black_box(make());
                }
                clock.elapsed().as_secs_f64() * 1e3 / 2000.0
            })
            .collect();
        batches.sort_by(f64::total_cmp);
        batches[2]
    }

    /// Where a raw search's jump spends its time over real files, for rounds
    /// of timing: the files `TREX_RAW_FIXTURES` names, separated by `;`. The
    /// searches are made from each file's own words, the commonest, the
    /// second commonest and one seen once, or the rarest where none is seen
    /// once: two words as a run in each order and with a word the file does
    /// not hold; three as a run; two with a bounded stretch, with anything,
    /// with the rest of a line and with a digit and the rest of a line
    /// between; a word after a class; one word, which has no run beside its
    /// opening bytes; and searches with no literal byte to open with. Each
    /// is read over the whole file, and the runs of two words, the bounded
    /// stretches and the rest of a line also line by line, each line a
    /// search of its own, over the file's first 1 KiB a thousand times and
    /// its first 64 KiB twenty times, and region by region, each region of
    /// 4 KiB a search with a last start.
    ///
    /// Three inputs are made from each file against a run any distance off:
    /// the file as one line between a made word and a second, which a digit
    /// and then anything, the rest of a line, the rest of a line but a
    /// return, or letters and blanks join, so the opening word's search
    /// rejects at once and the run is at the end; the same behind a short
    /// line the first search reads into; and the made word, the letter it
    /// ends with as many times as the file has bytes, a blank and the second
    /// word, searched with letters and blanks and as two words.
    ///
    /// The arms are those `arms_of` gives: the search by its opening bytes
    /// alone, in its plain form, alone again, the copy, which shows what two
    /// readings of one search differ by, and for a search with a run the
    /// plain form does not look for, the forms that look for it. Four
    /// searches of five and six of the file's commonest words are read over
    /// the whole file keeping none of their runs, one, two, three, four and
    /// all of them, with none again as the copy, and for each the making of
    /// the whole search and of its runs alone is timed. The arms come in an
    /// order the round `TREX_ROUND` names rotates, each prints its
    /// milliseconds, and each reading says what it found, which every arm of
    /// it is held to.
    #[test]
    #[ignore = "a timing round, run by name with TREX_RAW_FIXTURES naming the files and TREX_ROUND the round"]
    fn where_a_jump_spends_its_time() {
        const ABSENT: &str = "zqxjkvwyzq";
        const FIRST: &str = "zqxjkvwyzq";
        const LAST: &str = "zqxjkvwyzx";
        const REGION: usize = 4096;
        let fixtures = match std::env::var("TREX_RAW_FIXTURES") {
            Ok(fixtures) => fixtures,
            Err(why) => panic!("TREX_RAW_FIXTURES names the files to time: {why}"),
        };
        let round: usize = match std::env::var("TREX_ROUND") {
            Ok(round) => match round.parse() {
                Ok(round) => round,
                Err(why) => panic!("TREX_ROUND is a count, not {round:?}: {why}"),
            },
            Err(why) => panic!("TREX_ROUND names the round: {why}"),
        };
        for path in fixtures.split(';').filter(|path| !path.is_empty()) {
            let bytes = match std::fs::read(path) {
                Ok(bytes) => bytes,
                Err(why) => panic!("{path}: {why}"),
            };
            let bytes = bytes.as_slice();
            let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
            let by_count = words_by_count(bytes);
            let once = by_count.iter().find(|(_word, count)| *count == 1).or(by_count.last());
            let (Some((common, most)), Some((second, next)), Some((rare, least))) = (by_count.first(), by_count.get(1), once) else {
                panic!("{path} holds three words of three ASCII letters or more");
            };
            println!("found\twords, {name}\tcommon {common} ({most}), second {second} ({next}), rare {rare} ({least})");
            let (upper, second_upper) = (common.to_ascii_uppercase(), second.to_ascii_uppercase());
            // The searches read every way, then those read over the whole
            // file alone.
            let every_way = [
                ("common then rare", format!(r"\b{common}\s+{rare}\b")),
                ("rare then common", format!(r"\b{rare}\s+{common}\b")),
                ("common then second common", format!(r"\b{common}\s+{second}\b")),
                ("second common then common", format!(r"\b{second}\s+{common}\b")),
                ("common, up to 20 characters, rare", format!("{common}.{{0,20}}{rare}")),
                ("common, 1 to 3 blanks, rare", format!(r"{common}[ \t]{{1,3}}{rare}")),
                ("common, the rest of a line, rare", format!(r"{common}[^\n]*{rare}")),
                ("common, a digit, the rest of a line, rare", format!(r"{common}\d[^\n]*{rare}")),
            ];
            let whole_alone = [
                ("common then absent", format!(r"\b{common}\s+{ABSENT}\b")),
                ("common, rare, second common", format!(r"\b{common}\s+{rare}\s+{second}\b")),
                ("common, second common, rare", format!(r"\b{common}\s+{second}\s+{rare}\b")),
                ("common, anything, rare", format!("{common}.*{rare}")),
                ("common, the rest of a line but a return, rare", format!(r"{common}[^\n\r]*{rare}")),
                ("rare, the rest of a line, common", format!(r"{rare}[^\n]*{common}")),
                ("word characters, then rare", format!(r"\w+\s+{rare}")),
                ("letters, then ing", r"[A-Za-z]+ing\b".to_string()),
                ("common alone, as bytes", common.clone()),
                ("common alone, a whole word", format!(r"\b{common}\b")),
                ("rare alone", rare.clone()),
                ("absent alone", ABSENT.to_string()),
                ("(?ia) common in capitals", format!(r"(?ia)\b{upper}\b")),
                ("(?ia) common, a space, second common", format!("(?ia){upper} {second_upper}")),
            ];
            for (at, (row, source)) in every_way.iter().chain(&whole_alone).enumerate() {
                let forms = Forms::of(source);
                let arms = arms_of(&forms);
                time_reading(&format!("the whole file | {row}"), source, &name, round, &arms, &|form: Form<'_>| form.find_iter(bytes).count());
                if at >= every_way.len() {
                    continue;
                }
                let lines = |form: Form<'_>| bytes.split(|&byte| byte == b'\n').filter(|line| form.find_at(line, 0).is_some()).count();
                time_reading(&format!("line by line | {row}"), source, &name, round, &arms, &lines);
                for (size, times) in [(1 << 10, 1000), (1 << 16, 20)] {
                    let head = &bytes[..bytes.len().min(size)];
                    let repeated = |form: Form<'_>| (0..times).map(|_time| form.find_iter(std::hint::black_box(head)).count()).sum::<usize>();
                    time_reading(&format!("the first {size} bytes, {times} times | {row}"), source, &name, round, &arms, &repeated);
                }
                let regions = |form: Form<'_>| {
                    let mut found = 0;
                    let (mut place, mut from) = (0, 0);
                    while from < bytes.len() {
                        let to = (from + REGION).min(bytes.len());
                        place = place.max(from);
                        while place < to {
                            let Some(hit) = form.find_starting(bytes, place, to - 1) else { break };
                            found += 1;
                            place = hit.end.max(place + 1);
                        }
                        from = to;
                    }
                    found
                };
                time_reading(&format!("regions of {REGION} bytes | {row}"), source, &name, round, &arms, &regions);
            }
            let line: Vec<u8> = bytes.iter().map(|&byte| if byte == b'\n' || byte == b'\r' { b' ' } else { byte }).collect();
            let one_line = [FIRST.as_bytes(), b" ", &line, b" ", LAST.as_bytes()].concat();
            let behind_a_line = [FIRST.as_bytes(), b"7 \n", &one_line].concat();
            let one_letter = [FIRST.as_bytes(), &vec![b'q'; line.len()], b" ", LAST.as_bytes()].concat();
            let wide = [
                ("a digit, anything", format!(r"{FIRST}\d.*{LAST}")),
                ("a digit, the rest of a line", format!(r"{FIRST}\d[^\n]*{LAST}")),
                ("a digit, the rest of a line but a return", format!(r"{FIRST}\d[^\n\r]*{LAST}")),
                ("a digit, letters and blanks", format!(r"{FIRST}\d[a-z ]*{LAST}")),
            ];
            let narrow = [("a digit, letters and blanks", format!(r"{FIRST}\d[a-z ]*{LAST}")), ("two words", format!(r"\b{FIRST}\s+{LAST}\b"))];
            let made = [("made: one line", &one_line, &wide[..]), ("made: one line behind a short one", &behind_a_line, &wide[..]), ("made: one letter", &one_letter, &narrow[..])];
            for (input, made_bytes, searches) in made {
                for (row, source) in searches {
                    let forms = Forms::of(source);
                    time_reading(&format!("{input} | {row}"), source, &name, round, &arms_of(&forms), &|form: Form<'_>| form.find_iter(made_bytes).count());
                }
            }
            let Some([a, b, c, d, e, f]) = by_count.get(..6).map(|six| [&six[0].0, &six[1].0, &six[2].0, &six[3].0, &six[4].0, &six[5].0]) else {
                continue;
            };
            let several = [
                ("five words, the rare one last", format!(r"\b{a}\s+{b}\s+{c}\s+{d}\s+{rare}\b")),
                ("five words, the rare one second", format!(r"\b{a}\s+{rare}\s+{b}\s+{c}\s+{d}\b")),
                ("five words, the rare one third", format!(r"\b{a}\s+{b}\s+{rare}\s+{c}\s+{d}\b")),
                ("six common words", format!(r"\b{a}\s+{b}\s+{c}\s+{d}\s+{e}\s+{f}\b")),
            ];
            for (row, source) in &several {
                let pattern = bytepat::parse_raw(source.as_bytes()).expect(source);
                let re = RawRegex::compile(&pattern);
                let runs: Vec<String> = re.runs.iter().map(|run| String::from_utf8_lossy(run.finder.needle()).into_owned()).collect();
                println!("found\tkept | {row} {source}, {name}\t{} runs: {}", runs.len(), runs.join(" "));
                // The search works its lengths out once and makes its runs
                // with them, so what the runs add is the second of these
                // less the third.
                let whole = making_ms(&|| RawRegex::compile(std::hint::black_box(&pattern)).runs.len());
                let with_lengths = making_ms(&|| {
                    let mut lengths = bytepat::Lengths::of_pattern(std::hint::black_box(&pattern), re.groups);
                    held(&pattern, &mut lengths, &pattern.literal_prefix()).len()
                });
                let lengths_alone = making_ms(&|| {
                    let mut lengths = bytepat::Lengths::of_pattern(std::hint::black_box(&pattern), re.groups);
                    lengths.of(&pattern).0
                });
                println!("arm\tmaking the whole search: the making | {row}, {name}\t{whole:.6}");
                println!("arm\tmaking its lengths and its runs: the making | {row}, {name}\t{with_lengths:.6}");
                println!("arm\tmaking its lengths alone: the making | {row}, {name}\t{lengths_alone:.6}");
                let kept: Vec<RawRegex> = (0..=4).filter(|&most| most < runs.len()).map(|most| keeping(&re, most)).collect();
                let labels = ["keeping 0 of its runs", "keeping 1 of its runs", "keeping 2 of its runs", "keeping 3 of its runs", "keeping 4 of its runs"];
                let plain = |regex| Form { regex, jump: Jump::Plain };
                let mut arms: Vec<(&str, Form<'_>)> = labels.into_iter().zip(kept.iter().map(plain)).collect();
                arms.push(("keeping all of its runs", plain(&re)));
                arms.push(("keeping 0 of its runs again", plain(&kept[0])));
                time_reading(&format!("the whole file, by the runs kept | {row}"), source, &name, round, &arms, &|form: Form<'_>| form.find_iter(bytes).count());
            }
        }
    }

    /// Where a scan of a raw search through an input spends its time by the
    /// route of each form of the search, for rounds of timing: the files
    /// `TREX_RAW_FIXTURES` names, separated by `;`, and inputs made from each
    /// against a run. The searches are made from each file's own words, the
    /// commonest, the second commonest and one seen once, or the rarest where
    /// none is seen once: the commonest and the rare word whole, the
    /// commonest in capitals under `(?i)`, one of the three, and two words as
    /// a run, with up to 20 characters, with the rest of a line, with a digit
    /// and the rest of a line, and with anything between. The made inputs are
    /// the file as one line between two made words, a digit and the rest of
    /// a line joining them; the same behind a short line the first search
    /// reads into; and the first made word, the letter it ends with as many
    /// times as the file has bytes, a blank and the second word, searched as
    /// two words. Each search is scanned through one input of the bytes by
    /// `scan_by_route`, each arm run once off the clock first, so every arm
    /// reads with what the routes keep, the tokens and their column, kept:
    /// the lattice route, where a raw search reads in its plain form; the
    /// every-run, waiting and opening routes where each reads apart from the
    /// plain form for the search; the column and the walk where the split
    /// reads the search; and the lattice route again, the copy. The arms come
    /// in an order the round `TREX_ROUND` names rotates, each prints its
    /// milliseconds, and each reading says what it found, which every arm of
    /// it is held to.
    #[test]
    #[ignore = "a timing round, run by name with TREX_RAW_FIXTURES naming the files and TREX_ROUND the round"]
    fn where_a_raw_scan_spends_its_time_by_each_route() {
        use crate::route_table::ScanRoute;
        const FIRST: &str = "zqxjkvwyzq";
        const LAST: &str = "zqxjkvwyzx";
        let fixtures = match std::env::var("TREX_RAW_FIXTURES") {
            Ok(fixtures) => fixtures,
            Err(why) => panic!("TREX_RAW_FIXTURES names the files to time: {why}"),
        };
        let round: usize = match std::env::var("TREX_ROUND") {
            Ok(round) => match round.parse() {
                Ok(round) => round,
                Err(why) => panic!("TREX_ROUND is a count, not {round:?}: {why}"),
            },
            Err(why) => panic!("TREX_ROUND names the round: {why}"),
        };
        for path in fixtures.split(';').filter(|path| !path.is_empty()) {
            let bytes = match std::fs::read(path) {
                Ok(bytes) => bytes,
                Err(why) => panic!("{path}: {why}"),
            };
            let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
            let by_count = words_by_count(&bytes);
            let once = by_count.iter().find(|(_word, count)| *count == 1).or(by_count.last());
            let (Some((common, _most)), Some((second, _next)), Some((rare, _least))) = (by_count.first(), by_count.get(1), once) else {
                panic!("{path} holds three words of three ASCII letters or more");
            };
            let upper = common.to_ascii_uppercase();
            let line: Vec<u8> = bytes.iter().map(|&byte| if byte == b'\n' || byte == b'\r' { b' ' } else { byte }).collect();
            let one_line = [FIRST.as_bytes(), b" ", &line, b" ", LAST.as_bytes()].concat();
            let behind_a_line = [FIRST.as_bytes(), b"7 \n", &one_line].concat();
            let one_letter = [FIRST.as_bytes(), &vec![b'q'; line.len()], b" ", LAST.as_bytes()].concat();
            let rest_of_a_line = format!(r"{FIRST}\d[^\n]*{LAST}");
            let searches = [
                ("the whole file", bytes.as_slice(), "common alone, a whole word", format!(r"\b{common}\b")),
                ("the whole file", bytes.as_slice(), "rare alone, a whole word", format!(r"\b{rare}\b")),
                ("the whole file", bytes.as_slice(), "(?i) common in capitals", format!(r"(?i)\b{upper}\b")),
                ("the whole file", bytes.as_slice(), "one of common, second common and rare", format!(r"\b(?:{common}|{second}|{rare})\b")),
                ("the whole file", bytes.as_slice(), "common then rare", format!(r"\b{common}\s+{rare}\b")),
                ("the whole file", bytes.as_slice(), "common, up to 20 characters, rare", format!("{common}.{{0,20}}{rare}")),
                ("the whole file", bytes.as_slice(), "common, the rest of a line, rare", format!(r"{common}[^\n]*{rare}")),
                ("the whole file", bytes.as_slice(), "common, a digit, the rest of a line, rare", format!(r"{common}\d[^\n]*{rare}")),
                ("the whole file", bytes.as_slice(), "common, anything, rare", format!("{common}.*{rare}")),
                ("made: one line", one_line.as_slice(), "a digit, the rest of a line", rest_of_a_line.clone()),
                ("made: one line behind a short one", behind_a_line.as_slice(), "a digit, the rest of a line", rest_of_a_line),
                ("made: one letter", one_letter.as_slice(), "two words", format!(r"\b{FIRST}\s+{LAST}\b")),
            ];
            for (reading, input, row, source) in &searches {
                let pattern = crate::parse_bytes(source).expect(source);
                let crate::ast::Pattern::Raw(raw) = &pattern else { panic!("{source} reads as a raw search") };
                let forms = [("every-run", ScanRoute::EveryRun, Jump::EveryRun), ("waiting", ScanRoute::Waiting, Jump::Waiting), ("opening", ScanRoute::Opening, Jump::Opening)];
                let mut arms = vec![("lattice", ScanRoute::Lattice)];
                arms.extend(forms.iter().filter(|&&(_label, _route, jump)| raw.regex().reads_apart(jump)).map(|&(label, route, _jump)| (label, route)));
                if let Some(split) = raw.split() {
                    if split.one_word() {
                        arms.push(("column", ScanRoute::Column));
                    }
                    arms.push(("walk", ScanRoute::Walk));
                }
                arms.push(("lattice again", ScanRoute::Lattice));
                // One input a search, each arm run once off the clock first,
                // so every arm reads with what the routes keep kept already.
                let held = crate::lattice::Input::new(input);
                let scan = |route: ScanRoute| match crate::engine::scan_by_route(route, &pattern, &held) {
                    Some(spans) => spans.len(),
                    None => panic!("{source}: the route {route:?} reads the search"),
                };
                for &(_label, route) in &arms {
                    std::hint::black_box(scan(route));
                }
                time_reading(&format!("{reading} | {row}"), source, &name, round, &arms, &scan);
            }
        }
    }

    /// Where a first search by the split spends its time, for rounds of
    /// timing: the files `TREX_RAW_FIXTURES` names, separated by `;`, each
    /// cut at a line's end to its first 1 KiB, 64 KiB and 1 MiB where it is
    /// longer, and whole. The searches are made from each cut's own words:
    /// its commonest, one seen once, or the rarest where none is seen once,
    /// and a word in none of the files, each whole under `(?i)`; and its
    /// three commonest, three seen once or its three rarest, and three words
    /// in none of the files, each as one of three whole words; and three
    /// words past ASCII, café, straße and λόγος, each whole under `(?i)` and
    /// the three as one of three under `(?i)`. Each is scanned through an
    /// input in three states. With nothing kept, the input is made for that
    /// call, inside its time. With readings kept, the input is made for that
    /// call off the clock and given the byte values, the restart points and
    /// the scan's token reading, and no lex. With the lex kept, the input is
    /// made for that call off the clock and given the whole lex, and no
    /// column. In each, each way makes the rest of what it reads inside its
    /// time: the raw search; the walk, which lexes the cut where the lex is
    /// not kept; the column, which lexes it so and marks each token; and the
    /// raw search again, the copy. A reading of the first 1 KiB scans it a
    /// thousand times and of the first 64 KiB twenty times. The arms come in
    /// an order the round `TREX_ROUND` names rotates, each prints its
    /// milliseconds, and each reading says what it found, which every arm of
    /// it is held to.
    #[test]
    #[ignore = "a timing round, run by name with TREX_RAW_FIXTURES naming the files and TREX_ROUND the round"]
    fn where_a_first_search_by_the_split_spends_its_time() {
        use crate::route_table::ScanRoute;
        /// How a search is read.
        #[derive(Clone, Copy)]
        enum Way {
            Raw,
            Walk,
            Column,
        }
        let way_spans = |way: Way, pattern: &crate::ast::Pattern, input: &crate::lattice::Input<'_>| match way {
            Way::Raw => crate::engine::raw_spans(pattern, input.bytes(), 0),
            Way::Walk => crate::engine::scan_by_route(ScanRoute::Walk, pattern, input),
            Way::Column => crate::engine::scan_by_route(ScanRoute::Column, pattern, input),
        };
        let fixtures = match std::env::var("TREX_RAW_FIXTURES") {
            Ok(fixtures) => fixtures,
            Err(why) => panic!("TREX_RAW_FIXTURES names the files to time: {why}"),
        };
        let round: usize = match std::env::var("TREX_ROUND") {
            Ok(round) => match round.parse() {
                Ok(round) => round,
                Err(why) => panic!("TREX_ROUND is a count, not {round:?}: {why}"),
            },
            Err(why) => panic!("TREX_ROUND names the round: {why}"),
        };
        let absent = ["zqxjkvwyzq", "zqxjkvwyzr", "zqxjkvwyzs"];
        for path in fixtures.split(';').filter(|path| !path.is_empty()) {
            let bytes = match std::fs::read(path) {
                Ok(bytes) => bytes,
                Err(why) => panic!("{path}: {why}"),
            };
            let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
            let mut cuts: Vec<(String, &[u8], usize)> = Vec::new();
            for (size, first, calls) in [(1usize << 10, "the first 1 KiB", 1000usize), (1 << 16, "the first 64 KiB", 20), (1 << 20, "the first 1 MiB", 1)] {
                if bytes.len() > size {
                    let end = bytes[..size].iter().rposition(|&byte| byte == b'\n').map_or(size, |at| at + 1);
                    cuts.push((format!("{first}, {calls} times"), &bytes[..end], calls));
                }
            }
            cuts.push(("the whole file".to_string(), bytes.as_slice(), 1));
            for (reading, cut, calls) in &cuts {
                let by_count = words_by_count(cut);
                let common: Vec<&str> = by_count.iter().take(3).map(|(word, _count)| word.as_str()).collect();
                let once: Vec<&str> = by_count.iter().filter(|(_word, count)| *count == 1).take(3).map(|(word, _count)| word.as_str()).collect();
                let rare: Vec<&str> = if once.len() == 3 { once } else { by_count.iter().rev().take(3).map(|(word, _count)| word.as_str()).collect() };
                assert!(common.len() == 3 && rare.len() == 3, "{name}: {reading} holds three words of three ASCII letters or more");
                let searches = [
                    ("common under (?i)", format!(r"(?i)\b{}\b", common[0])),
                    ("rare under (?i)", format!(r"(?i)\b{}\b", rare[0])),
                    ("absent under (?i)", format!(r"(?i)\b{}\b", absent[0])),
                    ("one of three common", format!(r"\b(?:{})\b", common.join("|"))),
                    ("one of three rare", format!(r"\b(?:{})\b", rare.join("|"))),
                    ("one of three absent", format!(r"\b(?:{})\b", absent.join("|"))),
                    ("past ASCII under (?i), café", "(?i)\\bcaf\u{e9}\\b".to_string()),
                    ("past ASCII under (?i), straße", "(?i)\\bstra\u{df}e\\b".to_string()),
                    ("past ASCII under (?i), λόγος", "(?i)\\b\u{3bb}\u{3cc}\u{3b3}\u{3bf}\u{3c2}\\b".to_string()),
                    ("past ASCII under (?i), one of the three", "(?i)\\b(?:caf\u{e9}|stra\u{df}e|\u{3bb}\u{3cc}\u{3b3}\u{3bf}\u{3c2})\\b".to_string()),
                ];
                for (row, source) in &searches {
                    let pattern = crate::parse_bytes(source).expect(source);
                    let crate::ast::Pattern::Raw(raw) = &pattern else { panic!("{source} reads as a raw search") };
                    if raw.split().is_none() {
                        println!("left out\t{row}, {name}\tthe split does not read {source}");
                        continue;
                    }
                    let arms = [("raw search", Way::Raw), ("walk", Way::Walk), ("column", Way::Column), ("raw search again", Way::Raw)];
                    let read = |way: Way, input: &crate::lattice::Input<'_>| match way_spans(way, &pattern, input) {
                        Some(spans) => spans.len(),
                        None => panic!("{source}: the way reads the search"),
                    };
                    let nothing_kept = |way: Way| -> usize { (0..*calls).map(|_call| read(way, &crate::lattice::Input::new(cut))).sum() };
                    time_reading(&format!("{reading}, nothing kept | {row}"), source, &name, round, &arms, &nothing_kept);
                    let with_readings = || {
                        (0..*calls)
                            .map(|_call| {
                                let input = crate::lattice::Input::new(cut);
                                let held = input.read();
                                std::hint::black_box((held.present(), held.restarts(), held.scan_tokens()));
                                drop(held);
                                let kept = crate::lattice::chunks::scan_held(&pattern, &input.read());
                                assert_eq!(kept, Some(crate::route_table::ScanHeld::Readings), "{source}: the input keeps readings and no lex");
                                input
                            })
                            .collect::<Vec<_>>()
                    };
                    let read_made = |way: Way, inputs: Vec<crate::lattice::Input<'_>>| -> usize { inputs.iter().map(|input| read(way, input)).sum() };
                    time_reading_made(&format!("{reading}, readings kept | {row}"), source, &name, round, &arms, &with_readings, &read_made);
                    let with_the_lex = || {
                        (0..*calls)
                            .map(|_call| {
                                let input = crate::lattice::Input::new(cut);
                                std::hint::black_box(input.read().tokens());
                                let kept = crate::lattice::chunks::scan_held(&pattern, &input.read());
                                assert_eq!(kept, Some(crate::route_table::ScanHeld::Lex), "{source}: the input keeps the lex");
                                input
                            })
                            .collect::<Vec<_>>()
                    };
                    time_reading_made(&format!("{reading}, the lex kept | {row}"), source, &name, round, &arms, &with_the_lex, &read_made);
                }
            }
        }
    }

    /// [`time_reading`] for arms that each read what `make` gives, made off
    /// the clock before each reading: only `read` of it is timed.
    fn time_reading_made<A: Copy, T>(row: &str, source: &str, name: &str, round: usize, arms: &[(&str, A)], make: &dyn Fn() -> T, read: &dyn Fn(A, T) -> usize) {
        let mut counts = Vec::with_capacity(arms.len());
        for k in 0..arms.len() {
            let (label, arm) = arms[(round + k) % arms.len()];
            let mut times = Vec::with_capacity(3);
            let mut found = 0;
            for call in 0..3 {
                let made = make();
                let clock = std::time::Instant::now();
                found = std::hint::black_box(read(arm, made));
                times.push(clock.elapsed().as_secs_f64() * 1e3);
                if call == 0 && times[0] >= 20.0 {
                    break;
                }
            }
            times.sort_by(f64::total_cmp);
            println!("arm\t{label}: {row}, {name}\t{:.6}", times[times.len() / 2]);
            counts.push(found);
        }
        assert!(counts.windows(2).all(|pair| pair[0] == pair[1]), "{row} {source} over {name}: the arms differ, {counts:?}");
        println!("found\t{row} {source}, {name}\t{} found", counts[0]);
    }

    /// Where a scan of a balanced group spends its time over an input that
    /// keeps its lex, for rounds of timing: the files `TREX_RAW_FIXTURES`
    /// names, separated by `;`. The arms are the scan of the bytes, which
    /// lexes them paired, as the route did through an input before it read a
    /// kept lex; the scan through one input of the bytes that keeps every
    /// token of the whole lex, made before the round; and the scan of the
    /// bytes again, the copy. The arms come in an order the round
    /// `TREX_ROUND` names rotates, each prints its milliseconds, and each
    /// reading says what it found, which every arm of it is held to.
    #[test]
    #[ignore = "a timing round, run by name with TREX_RAW_FIXTURES naming the files and TREX_ROUND the round"]
    fn where_a_balanced_group_spends_its_time_over_a_kept_lex() {
        /// How a scan reads the input.
        #[derive(Clone, Copy)]
        enum Way {
            Bytes,
            Kept,
        }
        let fixtures = match std::env::var("TREX_RAW_FIXTURES") {
            Ok(fixtures) => fixtures,
            Err(why) => panic!("TREX_RAW_FIXTURES names the files to time: {why}"),
        };
        let round: usize = match std::env::var("TREX_ROUND") {
            Ok(round) => match round.parse() {
                Ok(round) => round,
                Err(why) => panic!("TREX_ROUND is a count, not {round:?}: {why}"),
            },
            Err(why) => panic!("TREX_ROUND names the round: {why}"),
        };
        let pattern = crate::parse(r"\B").expect("a balanced group");
        for path in fixtures.split(';').filter(|path| !path.is_empty()) {
            let bytes = match std::fs::read(path) {
                Ok(bytes) => bytes,
                Err(why) => panic!("{path}: {why}"),
            };
            let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
            let held = crate::lattice::Input::new(&bytes);
            std::hint::black_box(held.read().tokens());
            assert!(held.lattice().keeps().tokens, "{name}: the tokens are kept");
            let arms = [("the bytes, lexed paired", Way::Bytes), ("the kept lex", Way::Kept), ("the bytes, lexed paired again", Way::Bytes)];
            let scan = |way: Way| match way {
                Way::Bytes => crate::scan(&pattern, &bytes).len(),
                Way::Kept => crate::scan_in(&pattern, &held).len(),
            };
            time_reading("the whole file | any balanced group", r"\B", &name, round, &arms, &scan);
        }
    }

    /// The raw searches every entry point is asked: groups named, numbered
    /// and not taken, empty matches, anchors, word edges, folded case,
    /// characters and stray bytes; whole words the split reads, one, one
    /// folded, one of two and a run of two; and on the set engine lookaround
    /// both ways, with groups kept and not, references by number and by
    /// name, an atomic group, a possessive quantifier.
    const SURFACE_PATTERNS: [&str; 25] = [
        "a+", "(a)(b)?", "(?<user>\\w+)@(\\w+)", "x*", "\\b\\w+\\b", "^\\w", "\\w$", ".", "\\xFF+", "(?i)caf\u{e9}", "a|ab", "",
        "\\bab\\b", "(?i)\\bCAF\u{e9}\\b", "\\b(?:aab|you)\\b", "\\bline\\s+two\\b",
        "a(?=b)", "(?<=a)b", "(?<!\\w)\\w", "(\\w)\\1", "(?<c>\\w)\\k<c>", "(?>a|ab)b?", "a++b", "(?=(\\w+)@)\\1", "(?!(a))\\w+",
    ];

    /// The inputs they are asked over, with and without stray bytes.
    const SURFACE_INPUTS: [&[u8]; 6] =
        [b"", b"aab ab a", b"me@host you@there", "caf\u{e9} CAF\u{c9}".as_bytes(), b"a\xffb\n\xff\xffc", b"line one\nline two\n"];

    /// Every entry point that takes a pattern answers a raw search as the
    /// search itself does: the scans, the cursors and their forms from an
    /// offset, the captures in each form, the splits, the backends and the
    /// engines, a stream at every chunk size, a rewrite, and each route of
    /// a scan through an input that takes the search, first with nothing
    /// kept and then with what the route kept.
    #[test]
    fn every_entry_point_answers_a_raw_search_as_the_search_does() {
        for src in SURFACE_PATTERNS {
            let p = crate::parse_bytes(src).expect(src);
            assert_eq!(crate::PatternBuilder::new(src).bytes(true).build().expect(src), p, "the builder reads {src} as parse_bytes does");
            let crate::ast::Pattern::Raw(r) = &p else { panic!("{src} reads as a raw search") };
            let re = r.regex();
            let names = crate::capture_names(&p);
            assert_eq!(names, re.capture_names(), "{src}");
            let groups = |m: &RawMatch| -> Vec<Option<crate::WideSpan>> {
                m.groups.iter().map(|g| g.map(|(s, e)| crate::WideSpan { start: s, end: e })).collect()
            };
            let slotted = |slots: &crate::CaptureSlots| -> Vec<Option<crate::WideSpan>> { (0..slots.len()).map(|k| slots.get(k)).collect() };
            for input in SURFACE_INPUTS {
                let what = format!("{src} over {input:?}");
                let found: Vec<RawMatch> = re.find_iter(input).collect();
                let spans: Vec<Span> = found.iter().map(|m| span(m.start, m.end)).collect();
                let matches: Vec<crate::Match> = found.iter().map(|m| r.to_match(m)).collect();
                assert_eq!(crate::scan(&p, input), spans, "scan, {what}");
                assert_eq!(crate::is_match(&p, input), !spans.is_empty(), "is_match, {what}");
                assert_eq!(crate::find(&p, input), spans.first().copied(), "find, {what}");
                assert_eq!(crate::find_iter(&p, input).collect::<Vec<_>>(), spans, "find_iter, {what}");
                assert_eq!(crate::shortest_match(&p, input), re.shortest_end(input, 0), "shortest_match, {what}");
                assert_eq!(crate::scan_with_shapes(&p, input, &crate::ShapeSet::new()), spans, "scan_with_shapes, {what}");
                assert_eq!(crate::scan_with_empty_loop(&p, input, crate::EmptyLoop::Perl), spans, "scan_with_empty_loop, {what}");
                for backend in [crate::Backend::Auto, crate::Backend::Cpu, crate::Backend::Gpu] {
                    assert_eq!(crate::scan_with_backend(&p, input, backend).0, spans, "{backend:?}, {what}");
                }
                let engines = [
                    crate::Engine::PLAIN,
                    crate::Engine { dual_grain: true, ..crate::Engine::PLAIN },
                    crate::Engine { chunk_size: Some(3), ..crate::Engine::PLAIN },
                    crate::Engine { backend: crate::Backend::Gpu, ..crate::Engine::PLAIN },
                ];
                for engine in engines {
                    assert_eq!(crate::scan_engine(&p, input, &engine).0, spans, "{engine:?}, {what}");
                }
                assert_eq!(crate::scan_dual_grain(&p, input).0, spans, "dual grain, {what}");
                for route in crate::route_table::ScanRoute::ALL {
                    let held = crate::lattice::Input::new(input);
                    for state in ["nothing kept", "what the route kept"] {
                        if let Some(found) = crate::engine::scan_by_route(route, &p, &held) {
                            assert_eq!(found, spans, "the route {route:?} with {state}, {what}");
                        }
                    }
                }
                for size in 1..=7 {
                    assert_eq!(crate::scan_chunked(&p, input.chunks(size)), spans, "chunks of {size}, {what}");
                }
                assert_eq!(crate::captures(&p, input, &spans), matches, "captures, {what}");
                assert_eq!(crate::captures_with_lists(&p, input, &spans), matches, "captures_with_lists, {what}");
                assert_eq!(crate::captures_iter(&p, input).collect::<Vec<_>>(), matches, "captures_iter, {what}");
                let mut refs = crate::captures_iter(&p, input);
                for m in &matches {
                    let got = refs.next_ref().expect("a view for each match");
                    assert_eq!((got.start, got.end, got.captures(), got.names()), (m.start, m.end, m.captures(), m.names()), "next_ref, {what}");
                }
                assert!(refs.next_ref().is_none(), "next_ref's end, {what}");
                assert_eq!(crate::captures_first(&p, input), matches.first().cloned(), "captures_first, {what}");
                let longest: Vec<usize> = found.iter().map(|m| m.longest_end).collect();
                assert_eq!(crate::longest_ends(&p, input, &matches), longest, "longest_ends, {what}");
                assert_eq!(crate::longest_ends_with_shapes(&p, input, &crate::ShapeSet::new(), &matches), longest, "longest_ends_with_shapes, {what}");
                assert_eq!(crate::longest_ends_with_empty_loop(&p, input, crate::EmptyLoop::Perl, &matches), longest, "longest_ends_with_empty_loop, {what}");
                for (m, &end) in matches.iter().zip(&longest) {
                    assert_eq!(crate::longest_end(&p, input, m), end, "longest_end, {what}");
                }
                let mut slots = crate::CaptureSlots::of(&p);
                assert_eq!(slots.names(), names.as_slice(), "the slots, {what}");
                let mut cursor = crate::captures_read_iter(&p, input).expect("a raw search has a slot cursor");
                for m in &found {
                    assert_eq!(cursor.next_into(&mut slots), Some(crate::WideSpan { start: m.start, end: m.end }), "captures_read_iter, {what}");
                    assert_eq!(slotted(&slots), groups(m), "captures_read_iter's groups, {what}");
                }
                assert_eq!(cursor.next_into(&mut slots), None, "captures_read_iter's end, {what}");
                let mut pieces: Vec<&[u8]> = Vec::new();
                let mut last = 0;
                for s in &spans {
                    pieces.push(&input[last..s.start()]);
                    last = s.end();
                }
                pieces.push(&input[last..]);
                assert_eq!(crate::split(&p, input).collect::<Vec<_>>(), pieces, "split, {what}");
                for limit in 0..=spans.len() + 2 {
                    let expected: Vec<&[u8]> = match limit {
                        0 => Vec::new(),
                        n if n > spans.len() => pieces.clone(),
                        n => {
                            let mut kept = pieces[..n - 1].to_vec();
                            kept.push(&input[if n == 1 { 0 } else { spans[n - 2].end() }..]);
                            kept
                        }
                    };
                    assert_eq!(crate::splitn(&p, input, limit).collect::<Vec<_>>(), expected, "splitn {limit}, {what}");
                }
                for at in 0..=input.len() {
                    let first = re.find_at(input, at);
                    let first_span = first.as_ref().map(|m| span(m.start, m.end));
                    assert_eq!(crate::find_at(&p, input, at), first_span, "find_at {at}, {what}");
                    assert_eq!(crate::is_match_at(&p, input, at), first.is_some(), "is_match_at {at}, {what}");
                    assert_eq!(crate::captures_at(&p, input, at), first.as_ref().map(|m| r.to_match(m)), "captures_at {at}, {what}");
                    assert_eq!(crate::shortest_match_at(&p, input, at), re.shortest_end(input, at), "shortest_match_at {at}, {what}");
                    assert_eq!(crate::captures_read_at(&p, input, at, &mut slots), first_span.map(crate::WideSpan::from), "captures_read_at {at}, {what}");
                    if let Some(m) = &first {
                        assert_eq!(slotted(&slots), groups(m), "captures_read_at's groups {at}, {what}");
                    }
                }
                let src_template: String = std::iter::once("<${0}".to_string())
                    .chain((1..=names.len()).map(|k| format!("|${{{k}}}")))
                    .chain(std::iter::once(">".to_string()))
                    .collect();
                let template = crate::Template::parse(&src_template, &names).expect(&src_template);
                let mut rewritten = Vec::new();
                let mut last = 0;
                for m in &found {
                    rewritten.extend_from_slice(&input[last..m.start]);
                    rewritten.push(b'<');
                    rewritten.extend_from_slice(&input[m.start..m.end]);
                    for g in &m.groups {
                        rewritten.push(b'|');
                        if let Some((s, e)) = g {
                            rewritten.extend_from_slice(&input[*s..*e]);
                        }
                    }
                    rewritten.push(b'>');
                    last = m.end;
                }
                rewritten.extend_from_slice(&input[last..]);
                assert_eq!(crate::rewrite(&p, &template, input), rewritten, "rewrite, {what}");
            }
        }
    }

    /// The regex crate's spelling of a raw search: the escapes TREX reads
    /// ASCII, `\a`, `\l`, `\u` and `\h`, and the `\s` without a vertical tab,
    /// as explicit ranges, and `m` and `s` on as TREX has them by default.
    fn oracle_form(pat: &str) -> String {
        let mut out = String::from("(?ms)");
        let mut in_class = false;
        let mut chars = pat.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\\' {
                let Some(e) = chars.next() else { break };
                let members = match e {
                    'd' => Some("0-9"),
                    'w' => Some("0-9A-Za-z_"),
                    's' => Some("\\t\\n\\x0C\\r "),
                    'a' => Some("A-Za-z"),
                    'l' => Some("a-z"),
                    'u' => Some("A-Z"),
                    'h' => Some("0-9A-Fa-f"),
                    _ => None,
                };
                let negated = match e {
                    'D' => Some("0-9"),
                    'W' => Some("0-9A-Za-z_"),
                    'S' => Some("\\t\\n\\x0C\\r "),
                    _ => None,
                };
                match (members, negated, in_class) {
                    (Some(m), _, true) => out.push_str(m),
                    (Some(m), _, false) => out.push_str(&format!("[{m}]")),
                    (None, Some(n), false) => out.push_str(&format!("[^{n}]")),
                    _ => {
                        out.push('\\');
                        out.push(e);
                    }
                }
                continue;
            }
            match c {
                '[' if !in_class => in_class = true,
                ']' if in_class => in_class = false,
                _ => {}
            }
            out.push(c);
        }
        out
    }

    /// Over valid UTF-8 the matches agree with the regex crate's: the spans
    /// and the groups with `regex::Regex`, whose empty matches keep to
    /// character edges and skip one where the previous match ended, and each
    /// longest end with regex-automata's PikeVM reporting the longest reading
    /// from the same start.
    #[test]
    fn the_matches_agree_with_the_regex_crate() {
        let patterns = [
            "a", "ab|a", "a|ab", "a*", "a+?", "a??b", "(a|ab)(c|bcd)(d*)", "[a-c]+", "[^a-c]+", "\\d+", "\\w+@\\w+\\.com",
            "(?i)hello", "(?i:h)ello", "^\\w+", "\\w+$", "(?-m)^\\w+", "(?-m)\\w+$", "\\bfoo\\b", "\\Bo+", ".", ".*", "(?-s).+",
            "(?U)\\w+", "x*", "(\\d+)-(\\d+)?", "(?<year>\\d{4})-(?P<month>\\d\\d)", "[\\x{3b1}-\\x{3c9}]+", "\\p{L}+", "\\P{L}+",
            "a{2,3}", "a{2,}?", "(a{0,2}){2}", "()", "(|a)+", "\\Aab", "ab\\z", "[a-z]+?\\d", "\u{e9}+", "(?i)\u{e9}", "\\W+",
            "\\S+\\s", "[\\d\\s]+", "\\h+", "(a+|b+)*c", "(?:ab)+?b", "\\n", "\\t+", "[^\\n]+", "(?x) \\d + \\. \\d+ # number",
        ];
        let inputs = [
            "", "a", "ab", "abc", "abcd", "aaa", "baaa", "hello HELLO Hello", "foo foobar barfoo foo", "x1-2 y34- 5-", "on 2026-11-03",
            "\u{3b1}\u{3b2}\u{3b3} abc", "caf\u{e9} \u{c9}\u{e9}", "a\nb\nc", "\n\n", "line one\nline two\n", "ab@cd.com x@y.com", "aabbbc",
            "3.14 and 2.71", "tab\t\tsep", "deadBEEF 0x1f", "aaab abab",
        ];
        for pat in patterns {
            let ours = RawRegex::new(pat.as_bytes()).expect(pat);
            let spelled = oracle_form(pat);
            let theirs = regex::Regex::new(&spelled).expect(&spelled);
            let longest = PikeVM::builder().configure(PikeVM::config().match_kind(MatchKind::All)).build(&spelled).expect(&spelled);
            let mut cache = longest.create_cache();
            for input in inputs {
                let found: Vec<RawMatch> = ours.find_iter(input.as_bytes()).collect();
                let expected: Vec<(usize, usize)> = theirs.find_iter(input).map(|m| (m.start(), m.end())).collect();
                assert_eq!(found.iter().map(|m| (m.start, m.end)).collect::<Vec<_>>(), expected, "{pat} over {input:?}");
                for m in &found {
                    let caps = theirs.captures_at(input, m.start).expect("the regex crate finds the match");
                    let groups: Vec<Option<(usize, usize)>> = (1..caps.len()).map(|k| caps.get(k).map(|g| (g.start(), g.end()))).collect();
                    assert_eq!(m.groups, groups, "the groups of {pat} at {} over {input:?}", m.start);
                    let end = longest.find(&mut cache, Input::new(input).range(m.start..).anchored(Anchored::Yes)).map(|l| l.end());
                    assert_eq!(Some(m.longest_end), end, "the longest end of {pat} at {} over {input:?}", m.start);
                }
                for at in 0..=input.len() {
                    let soonest = (at..=input.len())
                        .filter_map(|s| longest.find(&mut cache, Input::new(input).range(s..).anchored(Anchored::Yes).earliest(true)).map(|l| l.end()))
                        .min();
                    assert_eq!(ours.shortest_end(input.as_bytes(), at), soonest, "the soonest end of {pat} from {at} over {input:?}");
                }
            }
        }
    }

    /// Over inputs whose bytes past ASCII can be no part of a character,
    /// lone continuation bytes and the bytes no form opens with, so that
    /// each is a stray byte, the matches agree with the regex crate's bytes
    /// API with Unicode off, `(?-u)`, where `.` and a negated class take one
    /// byte and `\b` reads ASCII words: the spans and the groups with
    /// `regex::bytes::Regex`, and each longest end with regex-automata's
    /// PikeVM reading the same bytes.
    #[test]
    fn over_stray_bytes_the_matches_agree_with_the_regex_crates_bytes_api() {
        let patterns = [
            ".", ".+", "(?-s).+", "[^a]+", "a|\\xFF", "\\xFF+", "[\\x80-\\xFF]+", "[^\\x80-\\xFF]+", "[a\\xFF]+", "[^a\\xFF]", "\\W+",
            "\\w+", "\\S+", "\\s", "\\D+", "\\bab\\b", "\\B", "x*", "a*?", "(a|\\xFF)+", "^.", ".$", "(?-m)^.", "(?-m).$",
            "\\xC0\\xC1|\\xC1", "(?i)hello", "(?U).+", "(\\xFF)(.)?", "\\Aab", "ab\\z", "\\h+", "(?x) \\xFF + # bytes",
        ];
        let inputs: [&[u8]; 13] = [
            b"", b"\xbf", b"a\xffb", b"\x80\x81 abc", b"foo\xc0bar", b"\xff\xfe\xfd", b"x1\xf5-2\xbf y", b"hello\xa0HELLO",
            b"\xc1\n\xc1", b"ab\xffab", b"aaa\x80aaa", b"line\xf8one\nline two\n", b"tab\t\xfa\tsep",
        ];
        for input in inputs {
            assert!(input.iter().all(|&b| b < 0x80 || matches!(b, 0x80..=0xC1 | 0xF5..=0xFF)), "{input:?} holds a byte that opens a character");
        }
        for pat in patterns {
            let ours = RawRegex::new(pat.as_bytes()).expect(pat);
            let spelled = format!("(?-u){}", oracle_form(pat));
            let theirs = regex::bytes::Regex::new(&spelled).expect(&spelled);
            let longest = PikeVM::builder()
                .syntax(regex_automata::util::syntax::Config::new().utf8(false))
                .thompson(regex_automata::nfa::thompson::Config::new().utf8(false))
                .configure(PikeVM::config().match_kind(MatchKind::All))
                .build(&spelled)
                .expect(&spelled);
            let mut cache = longest.create_cache();
            for input in inputs {
                let found: Vec<RawMatch> = ours.find_iter(input).collect();
                let expected: Vec<(usize, usize)> = theirs.find_iter(input).map(|m| (m.start(), m.end())).collect();
                assert_eq!(found.iter().map(|m| (m.start, m.end)).collect::<Vec<_>>(), expected, "{pat} over {input:?}");
                for m in &found {
                    let caps = theirs.captures_at(input, m.start).expect("the regex crate finds the match");
                    let groups: Vec<Option<(usize, usize)>> = (1..caps.len()).map(|k| caps.get(k).map(|g| (g.start(), g.end()))).collect();
                    assert_eq!(m.groups, groups, "the groups of {pat} at {} over {input:?}", m.start);
                    let end = longest.find(&mut cache, Input::new(input).range(m.start..).anchored(Anchored::Yes)).map(|l| l.end());
                    assert_eq!(Some(m.longest_end), end, "the longest end of {pat} at {} over {input:?}", m.start);
                }
                for at in 0..=input.len() {
                    let soonest = (at..=input.len())
                        .filter_map(|s| longest.find(&mut cache, Input::new(input).range(s..).anchored(Anchored::Yes).earliest(true)).map(|l| l.end()))
                        .min();
                    assert_eq!(ours.shortest_end(input, at), soonest, "the soonest end of {pat} from {at} over {input:?}");
                }
            }
        }
    }

    /// A match's span and each group's, `None` for a group it did not take.
    type Spans = ((usize, usize), Vec<Option<(usize, usize)>>);

    /// The matches and their groups agree with Python's re, as
    /// tools/raw_regex_oracle.py writes what it finds, one search at a time
    /// from where the match before ended, as a raw search iterates.
    #[test]
    fn the_matches_agree_with_pythons_re() {
        let path = crate::oracle::corpus_dir().join("oracle").join("raw_regex").join("python_re.tsv");
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", path.display()));
        let hex = |h: &str| -> Vec<u8> { (0..h.len()).step_by(2).map(|k| u8::from_str_radix(&h[k..k + 2], 16).expect("two hex digits")).collect() };
        let span = |s: &str| -> (usize, usize) {
            let (a, b) = s.split_once('-').expect("START-END");
            (a.parse().expect("a start"), b.parse().expect("an end"))
        };
        let mut cases = 0;
        for line in text.lines() {
            let mut fields = line.split('\t');
            let (pattern, input) = (hex(fields.next().expect("a pattern")), hex(fields.next().expect("an input")));
            let theirs: Vec<Spans> = fields
                .map(|field| {
                    let mut parts = field.split('/');
                    let whole = span(parts.next().expect("a match"));
                    (whole, parts.map(|g| (g != ".").then(|| span(g))).collect())
                })
                .collect();
            let shown = String::from_utf8_lossy(&pattern).into_owned();
            let ours: Vec<Spans> = RawRegex::new(&pattern).expect(&shown).find_iter(&input).map(|m| ((m.start, m.end), m.groups)).collect();
            assert_eq!(ours, theirs, "{shown} over {:?}", String::from_utf8_lossy(&input));
            cases += 1;
        }
        assert_eq!(cases, 1200, "the cases tools/raw_regex_oracle.py writes");
    }

    /// The two numbers `s` holds around `by`.
    fn pair(s: &str, by: char) -> (usize, usize) {
        let (a, b) = s.split_once(by).expect("two numbers");
        (a.parse().expect("a number"), b.parse().expect("a number"))
    }

    /// A raw search built with its empty loops read as `empty`.
    fn built(src: &str, empty: EmptyLoop) -> RawSearch {
        match crate::PatternBuilder::new(src).bytes(true).empty_loop(empty).build().expect(src) {
            crate::ast::Pattern::Raw(r) => r,
            other => panic!("{src} builds as {other:?}"),
        }
    }

    /// The set engine agrees with Python's re, as tools/raw_regex_oracle.py
    /// writes what it finds: every match and its groups, one search at a time
    /// from where the match before ended; each longest end, the furthest end
    /// re reaches from the same start with a match forced to end there, so an
    /// atomic group and a possessive quantifier count their preferred reading
    /// alone; and the soonest end from every position. A loop that can run
    /// empty is built with the backtracking reading, which is re's.
    #[test]
    fn the_set_engine_agrees_with_pythons_re() {
        let from_hex = crate::oracle::from_hex;
        let (mut cases, mut on_the_set_engine) = (0, 0);
        for line in crate::oracle::raw_search_dump().lines() {
            let mut fields = line.split('\t');
            let (pattern, input) = (from_hex(fields.next().expect("a pattern")), from_hex(fields.next().expect("an input")));
            let reading = match fields.next().expect("a reading") {
                "perl" => EmptyLoop::Perl,
                _ => EmptyLoop::Thompson,
            };
            let soonest: Vec<(usize, usize)> = match fields.next().expect("the soonest ends") {
                "-" => Vec::new(),
                ends => ends.split(',').map(|e| pair(e, ':')).collect(),
            };
            let theirs: Vec<(Spans, usize)> = fields
                .map(|field| {
                    let mut parts = field.split('/');
                    let (whole, longest) = parts.next().expect("a match").split_once('~').expect("a longest end");
                    let groups = parts.map(|g| (g != ".").then(|| pair(g, '-'))).collect();
                    ((pair(whole, '-'), groups), longest.parse().expect("a longest end"))
                })
                .collect();
            let shown = String::from_utf8(pattern).expect("a pattern in UTF-8");
            let search = built(&shown, reading);
            let re = search.regex();
            on_the_set_engine += usize::from(re.set.is_some());
            let ours: Vec<(Spans, usize)> = re.find_iter(&input).map(|m| (((m.start, m.end), m.groups), m.longest_end)).collect();
            let over = String::from_utf8_lossy(&input);
            assert_eq!(ours, theirs, "{shown} over {over:?}");
            for at in 0..=input.len() {
                let end = soonest.iter().filter(|&&(start, _)| start >= at).map(|&(_, end)| end).min();
                assert_eq!(re.shortest_end(&input, at), end, "the soonest end of {shown} from {at} over {over:?}");
            }
            cases += 1;
        }
        assert_eq!(cases, 22415, "the cases tools/raw_regex_oracle.py writes");
        assert!(on_the_set_engine > 15_000, "{on_the_set_engine} cases ran on the set engine");
    }

    /// A match in a stream's first bytes is settled once no reading ranked
    /// above it can go on and none of the bytes deciding it is still to come:
    /// a lazy span's match at once, on both engines; a greedy span's not while
    /// the span can go on; one an assertion follows once the byte it reads
    /// has arrived; and an alternative ranked above the match holds it back
    /// while it can still end, where a reading begun after the match's start,
    /// whose first assertion looks past the bytes so far, does not. An empty
    /// match where the match before ended is passed over.
    #[test]
    fn a_match_is_settled_once_no_reading_above_it_can_go_on() {
        let settled = |pat: &str, input: &[u8]| {
            let re = RawRegex::new(pat.as_bytes()).expect(pat);
            let (mut at, mut last_end) = (0, None);
            re.next_settled_match(input, &mut at, &mut last_end).map(|m| (m.start, m.end))
        };
        for pat in ["a.*?b", "(?>a).*?b"] {
            assert_eq!(settled(pat, b"xa1b"), Some((1, 4)), "{pat}");
            assert_eq!(settled(pat, b"xa1"), None, "{pat}: the span has not ended");
        }
        assert_eq!(settled("\\ba.*?b", b" a1b"), Some((1, 4)), "a reading begun at the last byte reads past it");
        assert_eq!(settled("a.*b", b"xa1b yy"), None, "a greedy span can go on");
        assert_eq!(settled("ab\\b", b"xab"), None, "\\b reads the byte after the match");
        assert_eq!(settled("ab\\b", b"xab "), Some((1, 3)));
        assert_eq!(settled("ab|abc", b"ab"), Some((0, 2)), "the alternative below the match only lengthens its longest end");
        assert_eq!(settled("abc|ab", b"ab"), None, "the alternative above the match can still end");
        assert_eq!(settled("abc|ab", b"abd"), Some((0, 2)));
        let re = RawRegex::new(b"x*").expect("compiles");
        let (mut at, mut last_end) = (1, Some(1));
        assert_eq!(re.next_settled_match(b"ab c", &mut at, &mut last_end).map(|m| (m.start, m.end)), Some((2, 2)));
        assert_eq!((at, last_end), (2, Some(2)));
    }

    /// A search that reads no longest end finds the matches, ends and groups
    /// the search reading it finds, each with its end for its longest end, on
    /// both engines; and a lazy span's own reading ends with its match, so
    /// twenty thousand lazy matches in 80,000 bytes are each read to their own
    /// end, where each read on to the input's end.
    #[test]
    fn a_search_reading_no_longest_end_finds_what_the_longest_search_finds() {
        type Groups = Vec<Option<(usize, usize)>>;
        let parts = |found: &[RawMatch]| -> Vec<(usize, usize, Groups)> {
            found.iter().map(|m| (m.start, m.end, m.groups.clone())).collect()
        };
        for src in ["a.*?b", "(?>a).*?b", "(a)(.*?)b", "a.*b", "a|ab", "x*", "(?=a)a.+?b"] {
            let re = RawRegex::new(src.as_bytes()).expect(src);
            for input in [&b"xa1b a2b ab"[..], b"aab ab b a", b""] {
                let longest: Vec<RawMatch> = re.find_iter(input).collect();
                let plain: Vec<RawMatch> = re.matches_from(input, 0, None).collect();
                assert_eq!(parts(&plain), parts(&longest), "{src} over {input:?}");
                assert!(plain.iter().all(|m| m.longest_end == m.end), "{src} over {input:?}");
            }
        }
        let input = "a1b ".repeat(20_000);
        for src in ["a.*?b", "(?>a).*?b"] {
            let re = RawRegex::new(src.as_bytes()).expect(src);
            let spans: Vec<(usize, usize)> = re.matches_from(input.as_bytes(), 0, None).map(|m| (m.start, m.end)).collect();
            assert_eq!(spans, (0..20_000).map(|k| (4 * k, 4 * k + 3)).collect::<Vec<_>>(), "{src}");
        }
    }

    /// Every pattern the Pike VM takes, loops that can run empty among them,
    /// answers alike on the set engine, which an empty lookahead sends it to:
    /// the same matches, groups and longest ends, the same soonest ends, and
    /// over the regex crate's reading of an empty loop.
    #[test]
    fn the_set_engine_answers_as_the_pike_vm_does() {
        let patterns = [
            "a", "ab|a", "a|ab", "a*", "a+?", "a??b", "(a|ab)(c|bcd)(d*)", "[a-c]+", "[^a-c]+", "\\d+", "\\w+@\\w+\\.com", "(?i)hello",
            "(?i:h)ello", "^\\w+", "\\w+$", "(?-m)^\\w+", "(?-m)\\w+$", "\\bfoo\\b", "\\Bo+", ".", ".*", "(?-s).+", "(?U)\\w+", "x*",
            "(\\d+)-(\\d+)?", "(?<year>\\d{4})-(?P<month>\\d\\d)", "\\p{L}+", "\\P{L}+", "a{2,3}", "a{2,}?", "(a{0,2}){2}", "()", "(|a)+",
            "\\Aab", "ab\\z", "[a-z]+?\\d", "\u{e9}+", "(?i)\u{e9}", "\\W+", "\\S+\\s", "(a+|b+)*c", "(?:ab)+?b", "[^\\n]+",
            "(a?|b)+", "(a?)*", "(a|)+", "(?:a?|b)*c", "(a?){2,}b", "(a??)+b", "(a*)*", "(a*)+", "(?:(a)|b?)+", "(?:()|a)*", "(?:()|a)+",
            "(?:(a)|())*b", "(?:a|())*?b", "(|a){0,2}b", "(a?){0,3}", "(?:|a|b)*c", "(a*?)*b", "((a?)*)*b", "(|a)*", "(a|\\b)*",
            "\\xFF+", "[\\x80-\\xFF]+", "[^\\x80-\\xFF]+", "[a\\xFF]+", "(a|\\xFF)+", "\\xC3\\xA9|\\xA9", "[\\xC3\\x{e9}]+",
        ];
        let inputs: [&[u8]; 24] = [
            b"", b"a", b"ab", b"abc", b"abcd", b"aaa", b"baaa", b"hello HELLO Hello", b"foo foobar barfoo foo", b"x1-2 y34- 5-",
            "\u{3b1}\u{3b2}\u{3b3} abc".as_bytes(), "caf\u{e9} \u{c9}\u{e9}".as_bytes(), b"a\nb\nc", b"\n\n", b"line one\nline two\n",
            b"aabbbc", b"aaab abab", b"a\xffb", b"\xff\xfe abc", b"foo\xc0bar", b"\xe2\x82 a", b"\xe0\x80\x80", b"\xc3\xa9\xe9z", b"on 2026-11-03",
        ];
        for pat in patterns {
            let pike = RawRegex::new(pat.as_bytes()).expect(pat);
            let set = RawRegex::new(format!("(?=){pat}").as_bytes()).expect(pat);
            assert!(pike.set.is_none() && set.set.is_some(), "{pat}");
            for input in inputs {
                let found: Vec<RawMatch> = pike.find_iter(input).collect();
                assert_eq!(set.find_iter(input).collect::<Vec<_>>(), found, "{pat} over {input:?}");
                for at in 0..=input.len() {
                    assert_eq!(set.find_at(input, at), pike.find_at(input, at), "{pat} from {at} over {input:?}");
                    assert_eq!(set.shortest_end(input, at), pike.shortest_end(input, at), "the soonest end of {pat} from {at} over {input:?}");
                }
            }
        }
    }

    /// So does every pattern of the oracle's file the Pike VM takes under the
    /// default reading, which holds drawn patterns' loops that can run empty:
    /// there Python's re reads otherwise, and the Pike VM is the reference.
    #[test]
    fn the_set_engine_answers_as_the_pike_vm_does_over_the_oracles_cases() {
        let mut compared = 0;
        for (src, input, _) in crate::oracle::raw_search_cases() {
            let parsed = bytepat::parse_raw(src.as_bytes()).expect(&src);
            if bytepat::needs_set_engine(&parsed) {
                continue;
            }
            let (pike, set) = (RawRegex::compile(&parsed), RawRegex::new(format!("(?=){src}").as_bytes()).expect(&src));
            let shown = String::from_utf8_lossy(&input);
            assert_eq!(set.find_iter(&input).collect::<Vec<_>>(), pike.find_iter(&input).collect::<Vec<_>>(), "{src} over {shown:?}");
            for at in 0..=input.len() {
                assert_eq!(set.shortest_end(&input, at), pike.shortest_end(&input, at), "the soonest end of {src} from {at} over {shown:?}");
            }
            compared += 1;
        }
        assert!(compared > 1000, "{compared} cases compared");
    }

    /// `empty_loop(Perl)` under `bytes(true)` reads a loop that can run empty
    /// the backtracking way at every entry point, which the search holds;
    /// `scan_with_empty_loop`'s own argument changes nothing for one. A
    /// pattern with no such loop compiles the same either way.
    #[test]
    fn a_raw_search_holds_its_empty_loop_reading() {
        let input = b"ab";
        let scanned = |p: &crate::ast::Pattern, empty| -> Vec<(usize, usize)> { crate::scan_with_empty_loop(p, input, empty).iter().map(|s| (s.start(), s.end())).collect() };
        let regex = crate::PatternBuilder::new("(a?|b)+").bytes(true);
        assert_eq!(regex.reading().expect("reads"), EmptyLoop::Thompson);
        let regex = regex.build().expect("builds");
        let builder = crate::PatternBuilder::new("(a?|b)+").bytes(true).empty_loop(EmptyLoop::Perl);
        assert_eq!(builder.reading().expect("reads"), EmptyLoop::Perl);
        let backtracking = builder.build().expect("builds");
        assert_ne!(regex, backtracking, "the reading is part of the search");
        for empty in [EmptyLoop::Thompson, EmptyLoop::Perl] {
            assert_eq!(scanned(&regex, empty), [(0, 2)], "the regex crate's reading");
            assert_eq!(scanned(&backtracking, empty), [(0, 1), (2, 2)], "the backtracking reading");
        }
        assert_eq!(crate::find(&backtracking, input).map(|s| s.end()), Some(1));
        assert_eq!(crate::captures_first(&backtracking, input).map(|m| m.end), Some(1));
        assert_eq!(crate::scan_chunked(&backtracking, input.chunks(1)).first().map(|s| s.end()), Some(1));
        let plain = built("a+b", EmptyLoop::Perl);
        assert_eq!(plain, built("a+b", EmptyLoop::Thompson));
        assert!(plain.regex().set.is_none(), "no loop of a+b can run empty, so it stays on the Pike VM");
    }

    /// Lookaround keeps a positive assertion's groups and no negative one's,
    /// reads past the match and before it, and past the offset a search
    /// starts from. Python's re, the oracle, agrees case by case in the file
    /// read above; these say what each construct is for.
    #[test]
    fn lookaround_reads_around_a_match_and_takes_no_byte() {
        assert_eq!(spans("foo(?=bar)", b"foo foobar"), [(4, 7)]);
        assert_eq!(spans("foo(?!bar)", b"foobar foo"), [(7, 10)]);
        assert_eq!(spans("(?<=x)foo", b"foo xfoo"), [(5, 8)]);
        assert_eq!(spans("(?<!x)foo", b"xfoo foo"), [(5, 8)]);
        assert_eq!(first("(?=(a+))a", b"aaa").groups, [Some((0, 3))], "a positive lookahead keeps its group");
        assert_eq!(first("(?<=(a))b", b"ab").groups, [Some((0, 1))], "and a positive lookbehind");
        assert_eq!(first("(?!(a))b", b"b").groups, [None], "a negative one keeps none");
        let re = RawRegex::new(b"(?<=a)b").expect("compiles");
        assert_eq!(re.find_at(b"ab", 1).map(|m| m.start), Some(1), "a lookbehind reads before the offset");
    }

    /// A lookbehind that can start at several places captures the reading
    /// from the start nearest the position. Python's re refuses a lookbehind
    /// that varies in length, so these are worked by hand: the alternatives
    /// are tried outward from the shortest.
    #[test]
    fn a_lookbehind_captures_the_reading_from_the_nearest_start() {
        assert_eq!(first("(?<=(a|ba))c", b"bac").groups, [Some((1, 2))]);
        assert_eq!(first("(?<=(ba|a))c", b"bac").groups, [Some((1, 2))], "whichever alternative is written first");
        assert_eq!(first("(?<=(a{1,3}))b", b"aaab").groups, [Some((2, 3))]);
        assert_eq!(first("(?<=(.))b", "\u{e9}b".as_bytes()).groups, [Some((0, 2))], "a character, not its last byte");
        assert_eq!(first("(?<=(\\xA9|\u{e9}))b", "\u{e9}b".as_bytes()).groups, [Some((1, 2))], "a byte is nearer than the character holding it");
        assert_eq!(spans("(?<!a|bc)x", b"ax bcx dx"), [(8, 9)]);
    }

    /// A reference to a group opened later or still open fails while that
    /// group is unset, so a loop can set it for a later run, reading what the
    /// group took last. Python's re refuses each of these patterns, so they
    /// are worked by hand. Perl 5.42 gives each answer but the last, whose
    /// lookbehind it refuses.
    #[test]
    fn a_reference_reads_what_its_group_took_last_wherever_it_is_written() {
        assert_eq!(spans("\\1(a)", b"aa"), [], "the first run finds the group unset");
        let m = first("(?:\\1b|(a))+", b"aab");
        assert_eq!(((m.start, m.end), m.groups), ((0, 3), vec![Some((0, 1))]), "a, then the a it set and b");
        let m = first("(a|b\\1)+", b"aba");
        assert_eq!(((m.start, m.end), m.groups), ((0, 3), vec![Some((1, 3))]), "the second run reads the first run's a while it is open");
        let m = first("(a\\1?)+", b"aaa");
        assert_eq!(((m.start, m.end), m.groups), ((0, 3), vec![Some((1, 3))]));
        assert_eq!(spans("\\k<x>b|(?<x>a)", b"ab"), [(0, 1)], "a search starts with no group set");
        let m = first("(?<=(a)\\1)x", b"aax");
        assert_eq!(((m.start, m.end), m.groups), ((2, 3), vec![Some((0, 1))]), "inside a lookbehind, its own group");
    }

    /// Every spelling of a reference finds what `\1` finds, and these are
    /// Perl 5.42's answers, Python's re holding `\g` in no form and `\k` in
    /// none of these.
    #[test]
    fn each_spelling_of_a_reference_reads_as_perl_reads_it() {
        let found = |pat: &str, input: &str| RawRegex::new(pat.as_bytes()).expect(pat).find_at(input.as_bytes(), 0).map(|m| (m.start, m.end));
        for (pat, input, perl) in [
            ("(a)\\g1", "aa", Some((0, 2))),
            ("(?<x>a)\\g{x}", "aa", Some((0, 2))),
            ("(a)\\g{-1}", "aa", Some((0, 2))),
            ("(?<x>a)\\k'x'", "aa", Some((0, 2))),
            ("(a)(b)\\g{-1}", "abb", Some((0, 3))),
            ("(a)(b)\\g{-2}", "aba", Some((0, 3))),
            ("(a)(b)\\g{-1}", "aba", None),
            ("(a(b))\\g{-1}", "abb", Some((0, 3))),
            ("(a(b))\\g{-2}", "abab", Some((0, 4))),
            ("(a\\g{-1})", "aa", None),
            ("(a)(?:b)\\g{-1}", "aba", Some((0, 3))),
            ("(?<x>a)\\g{x}\\g{-1}", "aaa", Some((0, 3))),
            ("(a)\\g1 2", "aa 2", Some((0, 4))),
            ("(a)\\g{1}2", "aa2", Some((0, 3))),
            ("(?i)(a)\\g1", "aA", Some((0, 2))),
            ("(?i)(a)\\g{-1}", "aA", Some((0, 2))),
            ("(?<x>a)(?i)\\k'x'", "aA", Some((0, 2))),
            ("\\g{x}(?<x>a)", "aa", None),
            ("\\k'x'(?<x>a)", "aa", None),
        ] {
            assert_eq!(found(pat, input), perl, "{pat} over {input:?}");
        }
    }

    /// Under `(?i)` a reference matches by the fold sets, as a literal does,
    /// so a character can fold with one of another length, and a stray byte
    /// matches itself. On the pairs here Python's back-reference differs, so
    /// they are worked by hand, and Perl 5.42 gives the same answers for
    /// them; the flag at the reference decides.
    #[test]
    fn a_reference_folds_by_the_fold_sets_where_i_is_on() {
        assert_eq!(spans("(?i)(s)\\1", "s\u{17f}".as_bytes()), [(0, 3)], "s and the long s");
        assert_eq!(spans("(?i)(\u{3c3})\\1", "\u{3c3}\u{3c2}".as_bytes()), [(0, 4)], "the sigmas");
        assert_eq!(spans("(?i)(\u{b5})\\1", "\u{b5}\u{3bc}".as_bytes()), [(0, 4)], "micro and mu");
        assert_eq!(spans("(?i)(k)\\1", "k\u{212a}".as_bytes()), [(0, 4)], "k and the Kelvin sign, of another length");
        assert_eq!(spans("(?i)(I)\\1", "I\u{131}".as_bytes()), [], "the dotless i keeps to itself");
        assert_eq!(spans("(?i)(i)\\1", "i\u{130}".as_bytes()), [], "and the dotted capital");
        assert_eq!(spans("(?i)(\\xFF)\\1", b"\xff\xff"), [(0, 2)], "a stray byte matches itself");
        assert_eq!(spans("(?i)(\\xC3)\\1", b"\xc3\xc3\xa9"), [(0, 2)], "a byte taken alone compares as that byte");
        assert_eq!(spans("(?i)(a)(?-i)\\1", b"aA"), [], "the flag at the reference decides");
        assert_eq!(spans("(a)(?i:\\1)", b"aA"), [(0, 2)]);
    }

    /// A reference under the default empty-loop reading has no outside
    /// oracle, the regex crate holding no references and Python's re reading
    /// loops the backtracking way, so this is worked by hand. An empty run
    /// that sets a group a reference reads differs from the one before it, so
    /// it is taken; the run after takes the a, where the backtracking reading
    /// ends the loop at the first empty run, as Perl 5.42 does.
    #[test]
    fn a_reference_under_each_empty_loop_reading() {
        let m = RawRegex::new(b"(?:()|a\\1)+").expect("compiles").find_at(b"aa", 0).expect("a match");
        assert_eq!(((m.start, m.end), m.groups), ((0, 2), vec![Some((2, 2))]));
        let m = built("(?:()|a\\1)+", EmptyLoop::Perl).regex().find_at(b"aa", 0).expect("a match");
        assert_eq!(((m.start, m.end), m.groups), ((0, 0), vec![Some((0, 0))]));
    }

    /// Through an atomic group or a possessive quantifier the longest end
    /// counts the reading it prefers alone, what follows it still free.
    #[test]
    fn the_longest_end_keeps_to_what_an_atomic_group_prefers() {
        let m = first("(?>a|ab)b?", b"abb");
        assert_eq!((m.end, m.longest_end), (2, 2));
        let m = first("(?:a|ab)b?", b"abb");
        assert_eq!((m.end, m.longest_end), (2, 3), "the same group plain reaches further");
        let m = first("a*+b?", b"aaabb");
        assert_eq!((m.end, m.longest_end), (4, 4));
    }

    /// `x{m,n}+` is `(?>x{m,n})`, as Perl and PCRE2 read it and Python's docs
    /// say. Python's code holds each required run apart instead, so it is no
    /// oracle for a count requiring two runs or more: these are Perl 5.42's
    /// answers.
    #[test]
    fn a_possessive_count_is_an_atomic_group_around_the_count() {
        let found = |pat: &str, input: &str| RawRegex::new(pat.as_bytes()).expect(pat).find_at(input.as_bytes(), 0).map(|m| (m.start, m.end));
        for (pat, input, perl) in [
            ("(?:a|ab){2}+", "abab", Some((0, 3))),
            ("(?:ab|a|b){2}+$", "ab", Some((0, 2))),
            ("(?:a|(?<!a)){2}+", "a", Some((0, 1))),
            ("(?:ab|a){2}+c", "aabc", Some((0, 4))),
            ("(?:a|ab){2}+c", "aabc", None),
            ("(?:ab|a){2,3}+", "ab", None),
            ("a{2}+a", "aaa", Some((0, 3))),
            ("a{2,}+a", "aaa", None),
        ] {
            assert_eq!(found(pat, input), perl, "{pat} over {input:?}");
        }
        let m = first("(a|ab){2}+", b"abab");
        assert_eq!(((m.start, m.end), m.groups), ((0, 3), vec![Some((2, 3))]));
    }

    /// An assertion or an atomic group nested to the parser's limit compiles
    /// and matches on the stack a test thread has.
    #[test]
    fn nesting_to_the_limit_runs_on_the_set_engine() {
        let limit = crate::parser::NEST_LIMIT as usize;
        for open in ["(?=", "(?!", "(?<=", "(?>"] {
            let nested = format!("{}a{}", open.repeat(limit - 1), ")".repeat(limit - 1));
            let re = RawRegex::new(nested.as_bytes()).expect(open);
            assert!(re.find_at(b"a", 0).is_some(), "{open}");
        }
        let mixed = format!("{}a{}", "(?>(?=".repeat(limit / 2 - 1), "))".repeat(limit / 2 - 1));
        assert!(RawRegex::new(mixed.as_bytes()).expect("compiles").find_at(b"a", 0).is_some());
    }
}
