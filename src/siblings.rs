//! A set of inputs of one kind compared position by position: where the
//! inputs match and where they differ.
//!
//! At each position, [`Seen`] folds the inputs' values: no value yet, one
//! value with how many inputs have it, or values that differ with how many
//! inputs have one. It is a monoid in the inputs: reading a set in two parts
//! and joining them gives the same result as reading the set whole. Over a run
//! of positions, [`Agreement`] counts the positions in two inputs or more, the
//! ones where every input with the position has the same value and the ones
//! where the values differ, the positions from the run's start where every
//! input of the set matches, and the longest run of matching positions. It
//! keeps the matching runs at its two ends, so two runs of positions join as
//! the run they make together.
//!
//! A position is a byte's offset, a line's number or a significant token's
//! number. An input's value there is the byte ([`byte_values`]), a 64-bit hash
//! of the line without its line end ([`line_values`]), a 64-bit hash of the
//! token's bytes ([`token_values`]), or the token's kind ([`kind_values`]).
//!
//! [`Agreement`] is an [`AxisProfile`]: a token of the input the tower reads
//! reads what the set has at its position, through a [`SiblingField`] handed
//! in on [`AxisCtx`], so a run of that input's tokens, and a supertoken's tile,
//! read the set compared at the positions inside them. [`read`] at the
//! supertoken grain reads each supertoken of the first input over its tile, by
//! each token's bytes and by its kind; the last tile also reads every position
//! past the first input's last significant token, so the tiles add up to the
//! tokens and token kinds rows.
//!
//! [`read_paired`] pairs the units of each other input, its lines, significant
//! tokens or supertokens, with the first input's by content, where [`read`]
//! pairs them by number: in order and as many as possible ([`crate::pairing`]),
//! two units pairing where their text is the same with each run of digits read
//! as one digit. A line inserted in one input then does not shift the lines
//! after it. Each unit of the first input is a position, and so is each
//! unpaired unit of another input, which only that input has; [`Seen`] folds
//! the inputs at each position and [`Agreement`] folds the positions, as they
//! do by number.

use std::hash::{Hash, Hasher};
use std::ops::Range;

use crate::ast::Grain;
use crate::lattice::Monoid;
use crate::profile::{AxisCtx, AxisProfile};
use crate::supertoken::SuperToken;
use crate::token::Token;

/// What the inputs of a set have at one position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    /// No input has the position.
    None,
    /// Every input with the position has `value`; `count` inputs have it.
    One { value: u64, count: u32 },
    /// The inputs with the position have different values; `count` inputs
    /// have it.
    Many { count: u32 },
}

impl Seen {
    /// One input with `value`.
    #[must_use]
    pub fn of(value: u64) -> Seen {
        Seen::One { value, count: 1 }
    }

    /// How many inputs have the position.
    #[must_use]
    pub fn count(self) -> u32 {
        match self {
            Seen::None => 0,
            Seen::One { count, .. } | Seen::Many { count } => count,
        }
    }

    /// Whether two inputs or more have the position and all have one value.
    #[must_use]
    pub fn matches(self) -> bool {
        matches!(self, Seen::One { count, .. } if count >= 2)
    }
}

impl Monoid for Seen {
    fn identity() -> Self {
        Seen::None
    }

    /// The inputs of `self` followed by those of `later`.
    fn join(&self, later: &Self) -> Self {
        match (*self, *later) {
            (Seen::None, other) | (other, Seen::None) => other,
            (Seen::One { value: a, count: n }, Seen::One { value: b, count: m }) if a == b => Seen::One { value: a, count: n + m },
            (first, second) => Seen::Many { count: first.count() + second.count() },
        }
    }
}

/// How a run of positions compares across a set of inputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Agreement {
    /// The positions in the run.
    pub positions: u64,
    /// The positions in two inputs or more.
    pub in_two_or_more: u64,
    /// Of those, the positions where every input with the position has the
    /// same value.
    pub matching: u64,
    /// Of those, the positions where the values differ.
    pub differing: u64,
    /// The positions from the run's start where every input of the set has
    /// the same value.
    pub matching_from_start: u64,
    /// The longest run of matching positions.
    pub longest_run: u64,
    /// The matching positions at the run's start.
    leading: u64,
    /// The matching positions at the run's end.
    trailing: u64,
}

impl Agreement {
    /// The count of one position, where `seen` is what the inputs have there
    /// and the set has `inputs` inputs.
    #[must_use]
    pub fn of(seen: Seen, inputs: u32) -> Agreement {
        let matching = u64::from(seen.matches());
        Agreement {
            positions: 1,
            in_two_or_more: u64::from(seen.count() >= 2),
            matching,
            differing: u64::from(matches!(seen, Seen::Many { .. })),
            matching_from_start: u64::from(seen.matches() && seen.count() == inputs),
            longest_run: matching,
            leading: matching,
            trailing: matching,
        }
    }

    /// The count of `positions` positions that one input alone has.
    #[must_use]
    pub fn alone(positions: u64) -> Agreement {
        Agreement { positions, ..<Agreement as AxisProfile>::identity() }
    }

    /// The share of the positions in two inputs or more that match; none
    /// where no position is in two.
    #[must_use]
    pub fn matching_share(&self) -> Option<f64> {
        (self.in_two_or_more > 0).then(|| self.matching as f64 / self.in_two_or_more as f64)
    }
}

impl AxisProfile for Agreement {
    fn identity() -> Self {
        Agreement { positions: 0, in_two_or_more: 0, matching: 0, differing: 0, matching_from_start: 0, longest_run: 0, leading: 0, trailing: 0 }
    }

    /// The positions of the units of the input the tower reads that start in
    /// the token `tok` of it, as the context's sibling field has the set there;
    /// no position where the context has no field or no unit starts in it.
    fn of_token(_idx: usize, tok: &Token, ctx: &AxisCtx<'_>) -> Self {
        match ctx.siblings {
            Some(field) => field.within(tok.start(), tok.end()),
            None => <Agreement as AxisProfile>::identity(),
        }
    }

    /// The positions of `self` followed by those of `later`.
    #[inline]
    fn combine(&self, later: &Self) -> Self {
        Agreement {
            positions: self.positions + later.positions,
            in_two_or_more: self.in_two_or_more + later.in_two_or_more,
            matching: self.matching + later.matching,
            differing: self.differing + later.differing,
            matching_from_start: if self.matching_from_start == self.positions {
                self.matching_from_start + later.matching_from_start
            } else {
                self.matching_from_start
            },
            longest_run: self.longest_run.max(later.longest_run).max(self.trailing + later.leading),
            leading: if self.leading == self.positions { self.leading + later.leading } else { self.leading },
            trailing: if later.trailing == later.positions { later.trailing + self.trailing } else { later.trailing },
        }
    }
}

/// What the inputs have at `position`, each input its values at its positions
/// in order, `None` where it has the position but no value to compare.
#[must_use]
pub fn seen_at(inputs: &[Vec<Option<u64>>], position: usize) -> Seen {
    inputs.iter().filter_map(|values| values.get(position).copied().flatten()).fold(Seen::None, |seen, value| seen.join(&Seen::of(value)))
}

/// How every position compares across `inputs`, each input its values at its
/// positions in order: the positions run to the longest input's.
#[must_use]
pub fn agreement(inputs: &[Vec<Option<u64>>]) -> Agreement {
    let positions = inputs.iter().map(Vec::len).fold(0, usize::max);
    let count = u32::try_from(inputs.len()).expect("fewer inputs than 2^32");
    (0..positions).map(|p| Agreement::of(seen_at(inputs, p), count)).fold(<Agreement as AxisProfile>::identity(), |run, one| run.combine(&one))
}

/// What a set has at each position, keyed by the bytes where the units of the
/// input the tower reads start: the field [`Agreement`] reads a token against.
/// The units are the input's significant tokens ([`SiblingField::new`]), or any
/// units paired by content ([`SiblingField::paired`]).
#[derive(Clone, Debug)]
pub struct SiblingField {
    /// The inputs in the set.
    pub inputs: u32,
    /// The byte each unit of the input read starts at, in order: the unit
    /// starting at `starts[k]` is position `k`.
    starts: Vec<usize>,
    /// What the set has at each position: by position, as many as the longest
    /// input has; paired by content, one a unit of the input read.
    seen: Vec<Seen>,
    /// By content, how many unpaired units of the other inputs come before each
    /// unit of the input read, each counted before the unit that its input's
    /// next paired unit pairs with, and last the ones after every pair. By
    /// position, empty.
    alone: Vec<u64>,
}

impl SiblingField {
    /// The field of `values`, every input's values at its positions, over
    /// `toks`, the lex of the input the tower reads.
    #[must_use]
    pub fn new(values: &[Vec<Option<u64>>], toks: &[Token]) -> SiblingField {
        let positions = values.iter().map(Vec::len).fold(0, usize::max);
        SiblingField {
            inputs: u32::try_from(values.len()).expect("fewer inputs than 2^32"),
            starts: toks.iter().filter(|t| t.is_significant()).map(Token::start).collect(),
            seen: (0..positions).map(|p| seen_at(values, p)).collect(),
            alone: Vec::new(),
        }
    }

    /// The field of `units`, every input's units of one kind, the first input
    /// the one the tower reads. The units of each other input are paired with
    /// the first's in order and as many as possible ([`crate::pairing`]), two
    /// units pairing where their keys are equal. Each unit of the first input is
    /// a position, in the first input and in every input with a unit paired
    /// with it, and so is each unpaired unit of another input, in that input
    /// alone.
    #[must_use]
    pub fn paired(units: &[Units]) -> SiblingField {
        match units.split_first() {
            Some((first, others)) => SiblingField::of_runs(units, &pairings(first, others)),
            None => SiblingField::of_runs(units, &[]),
        }
    }

    /// The field of `units`, the first input the one the tower reads, where the
    /// units of each other input are paired with the first's by `runs`, a list
    /// of runs for each other input, in order.
    fn of_runs(units: &[Units], runs: &[Vec<crate::pairing::Run>]) -> SiblingField {
        let inputs = u32::try_from(units.len()).expect("fewer inputs than 2^32");
        let Some((first, others)) = units.split_first() else {
            return SiblingField { inputs, starts: Vec::new(), seen: Vec::new(), alone: Vec::new() };
        };
        let mut seen: Vec<Seen> = first.values.iter().map(|&value| Seen::of(value)).collect();
        let mut alone = vec![0u64; first.values.len() + 1];
        for (other, runs) in others.iter().zip(runs) {
            let mut next = 0;
            for &run in runs {
                alone[run.first] += (run.other - next) as u64;
                for (seen, &value) in seen[run.first..run.first + run.len].iter_mut().zip(&other.values[run.other..run.other + run.len]) {
                    *seen = seen.join(&Seen::of(value));
                }
                next = run.other + run.len;
            }
            alone[first.values.len()] += (other.values.len() - next) as u64;
        }
        SiblingField { inputs, starts: first.starts.clone(), seen, alone }
    }

    /// What the set has at the position of the unit of the input read that
    /// starts at byte `at`; none where no unit starts there.
    #[must_use]
    pub fn at(&self, at: usize) -> Option<Seen> {
        let k = self.starts.partition_point(|&start| start < at);
        if self.starts.get(k) == Some(&at) { self.seen.get(k).copied() } else { None }
    }

    /// How the set compares at the positions of the units of the input read
    /// that start in the bytes `start..end`, as one run.
    #[must_use]
    pub fn within(&self, start: usize, end: usize) -> Agreement {
        let from = self.starts.partition_point(|&unit| unit < start);
        let units = self.starts[from..].iter().take_while(|&&unit| unit < end).count();
        (from..from + units).fold(<Agreement as AxisProfile>::identity(), |run, k| run.combine(&self.position(k)))
    }

    /// How the set compares at unit `k` of the input read and at the unpaired
    /// units of the other inputs before it.
    fn position(&self, k: usize) -> Agreement {
        let one = Agreement::of(self.seen[k], self.inputs);
        match self.alone.get(k) {
            Some(&units) if units > 0 => Agreement::alone(units).combine(&one),
            Some(_) | None => one,
        }
    }

    /// The positions past the last unit of the input read, as one run.
    #[must_use]
    pub fn past_the_input(&self) -> Agreement {
        let past = self.seen.iter().skip(self.starts.len()).fold(<Agreement as AxisProfile>::identity(), |run, &seen| run.combine(&Agreement::of(seen, self.inputs)));
        match self.alone.last() {
            Some(&units) => past.combine(&Agreement::alone(units)),
            None => past,
        }
    }

    /// How the set compares at every position.
    #[must_use]
    pub fn whole(&self) -> Agreement {
        (0..self.starts.len()).fold(<Agreement as AxisProfile>::identity(), |run, k| run.combine(&self.position(k))).combine(&self.past_the_input())
    }
}

/// The runs that pair `first`'s units with those of each of `others`, read
/// across the cores, one other input a core.
fn pairings(first: &Units, others: &[Units]) -> Vec<Vec<crate::pairing::Run>> {
    each_other(others.len(), |k| crate::pairing::runs(&first.keys, &others[k].keys))
}

/// The runs that pair `first`'s units with those of each of `others` within
/// that input's `pieces` ([`crate::pairing::runs_within`]).
fn pairings_within(first: &Units, others: &[Units], pieces: &[Vec<(Range<usize>, Range<usize>)>]) -> Vec<Vec<crate::pairing::Run>> {
    each_other(others.len(), |k| crate::pairing::runs_within(&first.keys, &others[k].keys, &pieces[k]))
}

/// `pair` of each of `count` other inputs, one other input a core where there
/// are more than one.
fn each_other(count: usize, pair: impl Fn(usize) -> Vec<crate::pairing::Run> + Sync) -> Vec<Vec<crate::pairing::Run>> {
    let mut found = vec![Vec::new(); count];
    if count == 1 {
        found[0] = pair(0);
    } else if count > 1 {
        let plan = flynnel::JobPlan::set_profile(0, u32::try_from(count).expect("fewer inputs than 2^32"), flynnel::DispatchProfile::Streaming);
        flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut found, 1, |base, slots| {
            for (k, slot) in slots.iter_mut().enumerate() {
                *slot = pair(base + k);
            }
        });
    }
    found
}

/// The fields of `supers` and of `words`, every input's supertokens and its
/// significant tokens, each input `ends` bytes long, the first input the one
/// the tower reads. The supertokens are paired first ([`SiblingField::paired`]),
/// and the tokens then within them: those of each run of paired supertokens
/// among themselves, and those of each stretch between two runs among
/// themselves, so a token never pairs across a run's edge.
#[must_use]
pub fn paired_within_supertokens(supers: &[Units], words: &[Units], ends: &[usize]) -> (SiblingField, SiblingField) {
    match (supers.split_first(), words.split_first(), ends.split_first()) {
        (Some((super0, super_rest)), Some((word0, word_rest)), Some((&end0, end_rest))) => {
            let super_runs = pairings(super0, super_rest);
            let pieces: Vec<Vec<(Range<usize>, Range<usize>)>> = super_runs
                .iter()
                .zip(super_rest.iter().zip(word_rest).zip(end_rest))
                .map(|(runs, ((supers, words), &end))| pieces_under(runs, (super0, supers), (word0, words), (end0, end)))
                .collect();
            (SiblingField::of_runs(supers, &super_runs), SiblingField::of_runs(words, &pairings_within(word0, word_rest, &pieces)))
        }
        _ => (SiblingField::paired(supers), SiblingField::paired(words)),
    }
}

/// The stretches of two inputs' finer units, `fine`, that pair among
/// themselves where their coarser units, `coarse`, pair by `runs`: the fine
/// units inside each run's coarse units, and those in each gap between two
/// runs, before the first and after the last, in order. A coarse unit reaches
/// from its start to the next one's, the last to its input's end, `ends`.
fn pieces_under(runs: &[crate::pairing::Run], coarse: (&Units, &Units), fine: (&Units, &Units), ends: (usize, usize)) -> Vec<(Range<usize>, Range<usize>)> {
    let at = |units: &Units, byte: usize| units.starts.partition_point(|&start| start < byte);
    let start_of = |units: &Units, k: usize, end: usize| match units.starts.get(k) {
        Some(&start) => start,
        None => end,
    };
    let mut pieces = Vec::with_capacity(2 * runs.len() + 1);
    let (mut x, mut y) = (0, 0);
    for run in runs {
        let from = (at(fine.0, start_of(coarse.0, run.first, ends.0)), at(fine.1, start_of(coarse.1, run.other, ends.1)));
        let to = (at(fine.0, start_of(coarse.0, run.first + run.len, ends.0)), at(fine.1, start_of(coarse.1, run.other + run.len, ends.1)));
        if x < from.0 || y < from.1 {
            pieces.push((x..from.0, y..from.1));
        }
        pieces.push((from.0..to.0, from.1..to.1));
        (x, y) = to;
    }
    if x < fine.0.starts.len() || y < fine.1.starts.len() {
        pieces.push((x..fine.0.starts.len(), y..fine.1.starts.len()));
    }
    pieces
}

/// An input's units of one kind, in order, for pairing by content.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Units {
    /// The byte each unit starts at.
    pub starts: Vec<usize>,
    /// The key each unit pairs by: a 64-bit hash of its text with each run of
    /// ASCII digits read as one digit.
    pub keys: Vec<u64>,
    /// The value paired units compare by: a 64-bit hash of the unit's text.
    pub values: Vec<u64>,
}

impl Units {
    /// The lines of `bytes`, each without its line end, as [`line_values`]
    /// reads them.
    #[must_use]
    pub fn lines(bytes: &[u8]) -> Units {
        let mut units = Units::default();
        let mut at = 0;
        while at < bytes.len() {
            let end = match crate::byte_simd::find(&bytes[at..], b"\n") {
                Some(n) => at + n,
                None => bytes.len(),
            };
            let line = &bytes[at..end];
            units.push(at, if line.ends_with(b"\r") { &line[..line.len() - 1] } else { line });
            at = end + 1;
        }
        units
    }

    /// The significant tokens of `toks`, the lex of `bytes`.
    #[must_use]
    pub fn tokens(toks: &[Token], bytes: &[u8]) -> Units {
        let mut units = Units::default();
        for tok in toks.iter().filter(|t| t.is_significant()) {
            units.push(tok.start(), &bytes[tok.start()..tok.end()]);
        }
        units
    }

    /// The supertokens `units` of `bytes`.
    #[must_use]
    pub fn supertokens(units: &[SuperToken], bytes: &[u8]) -> Units {
        let mut read = Units::default();
        for unit in units {
            read.push(unit.start, &bytes[unit.start..unit.end]);
        }
        read
    }

    /// Adds the unit of `text` that starts at byte `start`.
    fn push(&mut self, start: usize, text: &[u8]) {
        self.starts.push(start);
        self.keys.push(digits_as_one(text));
        self.values.push(hash(text));
    }
}

/// A 64-bit hash of `text` with each run of ASCII digits read as one digit, the
/// same on every run.
fn digits_as_one(text: &[u8]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let mut rest = text;
    while let Some(digit) = crate::byte_simd::digit_find(rest) {
        hasher.write(&rest[..digit]);
        hasher.write(b"0");
        rest = &rest[digit + crate::byte_simd::digit_run(&rest[digit..])..];
    }
    hasher.write(rest);
    hasher.finish()
}

/// A 64-bit hash of `value`, the same on every run.
fn hash(value: &[u8]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// Each byte of `bytes`, the value at its offset.
#[must_use]
pub fn byte_values(bytes: &[u8]) -> Vec<Option<u64>> {
    bytes.iter().map(|&b| Some(u64::from(b))).collect()
}

/// A 64-bit hash of each line of `bytes` without its line end, the value at
/// its number: a carriage return before the line feed is not part of the
/// line, and a last line with no line feed is a line.
#[must_use]
pub fn line_values(bytes: &[u8]) -> Vec<Option<u64>> {
    let mut lines: Vec<&[u8]> = bytes.split(|&b| b == b'\n').collect();
    if bytes.ends_with(b"\n") {
        lines.pop();
    }
    lines.iter().map(|line| Some(hash(if line.ends_with(b"\r") { &line[..line.len() - 1] } else { line }))).collect()
}

/// A 64-bit hash of the bytes of each significant token of `toks` over
/// `bytes`, the value at its number.
#[must_use]
pub fn token_values(toks: &[Token], bytes: &[u8]) -> Vec<Option<u64>> {
    toks.iter().filter(|t| t.is_significant()).map(|t| Some(hash(&bytes[t.start()..t.end()]))).collect()
}

/// The kind of each significant token of `toks`, the value at its number.
#[must_use]
pub fn kind_values(toks: &[Token]) -> Vec<Option<u64>> {
    toks.iter().filter(|t| t.is_significant()).map(|t| Some(u64::from(t.kind.code()))).collect()
}

/// One supertoken of the first input of a set, read over its tile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SupertokenReading {
    /// The supertoken.
    pub unit: SuperToken,
    /// The set compared at the significant token positions in the tile, by
    /// each token's bytes.
    pub tokens: Agreement,
    /// The same positions compared by each token's kind.
    pub kinds: Agreement,
}

/// How a set of inputs compares at each kind of position.
#[derive(Clone, Debug, PartialEq)]
pub struct SiblingReading {
    /// The inputs read.
    pub siblings: usize,
    /// The grain the reading was asked at.
    pub grain: Grain,
    /// By byte offset.
    pub bytes: Agreement,
    /// By line number.
    pub lines: Agreement,
    /// By significant token number, each token's bytes its value.
    pub tokens: Agreement,
    /// By significant token number, each token's kind its value.
    pub kinds: Agreement,
    /// At the supertoken grain, each supertoken of the first input over its
    /// tile, in order; none at the other grains.
    pub supertokens: Vec<SupertokenReading>,
}

/// How the inputs `inputs`, each lexed by the default lex, compare at each
/// kind of position, and at the supertoken grain each supertoken of the first
/// input over its tile, the role cut's units.
#[must_use]
pub fn read(inputs: &[&[u8]], grain: Grain) -> SiblingReading {
    read_layered(inputs, grain, &crate::supertoken::UnitLayer::Role)
}

/// [`read`], each supertoken of the first input a unit of `layer`.
#[must_use]
pub fn read_layered(inputs: &[&[u8]], grain: Grain, layer: &crate::supertoken::UnitLayer) -> SiblingReading {
    let lexes: Vec<Vec<Token>> = inputs.iter().map(|bytes| crate::lexer::lex(bytes)).collect();
    let by_token: Vec<Vec<Option<u64>>> = lexes.iter().zip(inputs).map(|(toks, bytes)| token_values(toks, bytes)).collect();
    let by_kind: Vec<Vec<Option<u64>>> = lexes.iter().map(|toks| kind_values(toks)).collect();
    let across = |values: &dyn Fn(usize) -> Vec<Option<u64>>| agreement(&(0..inputs.len()).map(values).collect::<Vec<_>>());
    let supertokens = if grain == Grain::Super
        && let (Some(first), Some(toks)) = (inputs.first(), lexes.first())
    {
        supertoken_readings(first, toks, &layer.units(toks, first), &by_token, &by_kind)
    } else {
        Vec::new()
    };
    SiblingReading {
        siblings: inputs.len(),
        grain,
        bytes: across(&|k| byte_values(inputs[k])),
        lines: across(&|k| line_values(inputs[k])),
        tokens: agreement(&by_token),
        kinds: agreement(&by_kind),
        supertokens,
    }
}

/// Each of `units`, supertokens of `first`, whose lex is `toks`, read over
/// its tile: the set compared at the positions inside the tile by
/// `by_token`'s values and by `by_kind`'s, every input's values at its
/// positions. The last tile also reads the positions past `first`'s last
/// significant token, so the tiles add up to the whole set's reading of each.
fn supertoken_readings(
    first: &[u8],
    toks: &[Token],
    units: &[crate::supertoken::SuperToken],
    by_token: &[Vec<Option<u64>>],
    by_kind: &[Vec<Option<u64>>],
) -> Vec<SupertokenReading> {
    let tiles = |field: &SiblingField| {
        let ctx = AxisCtx { siblings: Some(field), ..AxisCtx::new(first) };
        let mut read: Vec<Agreement> = crate::profile::fold_tiles_across_cores(units, toks, first.len(), &ctx);
        if let Some(last) = read.last_mut() {
            *last = last.combine(&field.past_the_input());
        }
        read
    };
    let tokens = tiles(&SiblingField::new(by_token, toks));
    let kinds = tiles(&SiblingField::new(by_kind, toks));
    units.iter().cloned().zip(tokens).zip(kinds).map(|((unit, tokens), kinds)| SupertokenReading { unit, tokens, kinds }).collect()
}

/// How `field`'s set compares over the tile of each of `units`, the
/// supertokens of an input of `len` bytes: the positions of the units that
/// start in the tile. The last tile also reads the positions past the input's
/// last unit, so the tiles add up to the whole.
fn paired_tiles(units: &[SuperToken], len: usize, field: &SiblingField) -> Vec<Agreement> {
    let mut read: Vec<Agreement> = crate::supertoken::tile_spans(units, len).map(|(start, end)| field.within(start, end)).collect();
    if let Some(last) = read.last_mut() {
        *last = last.combine(&field.past_the_input());
    }
    read
}

/// One supertoken of the first input of a set paired by content, read over its
/// tile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairedSupertoken {
    /// The supertoken.
    pub unit: SuperToken,
    /// The set compared at the lines that start in the tile.
    pub lines: Agreement,
    /// The set compared at the significant tokens in the tile.
    pub tokens: Agreement,
}

/// How a set read by content pairs its significant tokens with the first
/// input's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TokenPairing {
    /// The supertokens first, and the tokens then within each paired piece
    /// ([`paired_within_supertokens`]), so a token never pairs across the edge
    /// of a run of paired supertokens.
    #[default]
    TopDown,
    /// The whole token streams at once ([`SiblingField::paired`]): as many
    /// tokens paired as any pairing in order gives.
    Exact,
}

impl TokenPairing {
    /// The pairing's name, as the surfaces give it: `top-down` or `exact`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            TokenPairing::TopDown => "top-down",
            TokenPairing::Exact => "exact",
        }
    }
}

/// How a set of inputs compares with the units of each paired by content with
/// the first's, each kind of unit separately.
#[derive(Clone, Debug, PartialEq)]
pub struct PairedReading {
    /// The inputs read.
    pub siblings: usize,
    /// The grain the reading was asked at.
    pub grain: Grain,
    /// How the significant tokens were paired.
    pub pairing: TokenPairing,
    /// By line.
    pub lines: Agreement,
    /// By significant token.
    pub tokens: Agreement,
    /// By supertoken.
    pub supertokens: Agreement,
    /// At the supertoken grain, each supertoken of the first input over its
    /// tile, in order; none at the other grains.
    pub tiles: Vec<PairedSupertoken>,
}

/// How the inputs `inputs`, each lexed by the default lex, compare with the
/// lines, the significant tokens and the supertokens of each paired by content
/// with the first's ([`SiblingField::paired`]), and at the supertoken grain
/// each supertoken of the first input over its tile. The tokens are paired as
/// `pairing` says: top down, the supertokens first and the tokens then within
/// them, those of each run of paired supertokens among themselves and those of
/// each stretch between two runs among themselves; or exactly, over the whole
/// token streams.
#[must_use]
pub fn read_paired(inputs: &[&[u8]], grain: Grain, pairing: TokenPairing) -> PairedReading {
    read_paired_layered(inputs, grain, pairing, None)
}

/// [`read_paired`], each input's supertokens the units of `layer` cut from
/// that input's own bytes, or the role cut's units where `layer` is `None`.
/// Each input is cut alone, so a layer here is a text layer: a partition or a
/// lens's records are units of one input.
#[must_use]
pub fn read_paired_layered(inputs: &[&[u8]], grain: Grain, pairing: TokenPairing, layer: Option<crate::supertoken::TextLayer>) -> PairedReading {
    let lexes: Vec<Vec<Token>> = inputs.iter().map(|bytes| crate::lexer::lex(bytes)).collect();
    let units: Vec<Vec<SuperToken>> = lexes
        .iter()
        .zip(inputs)
        .map(|(toks, bytes)| match layer {
            Some(layer) => crate::supertoken::text_units(toks, bytes, layer),
            None => crate::supertoken::supertokens_from(toks, bytes),
        })
        .collect();
    let lines = SiblingField::paired(&(0..inputs.len()).map(|k| Units::lines(inputs[k])).collect::<Vec<_>>());
    let supers: Vec<Units> = (0..inputs.len()).map(|k| Units::supertokens(&units[k], inputs[k])).collect();
    let words: Vec<Units> = (0..inputs.len()).map(|k| Units::tokens(&lexes[k], inputs[k])).collect();
    let ends: Vec<usize> = inputs.iter().map(|bytes| bytes.len()).collect();
    let (supertokens, tokens) = match pairing {
        TokenPairing::TopDown => paired_within_supertokens(&supers, &words, &ends),
        TokenPairing::Exact => (SiblingField::paired(&supers), SiblingField::paired(&words)),
    };
    let tiles = if grain == Grain::Super
        && let (Some(first), Some(units)) = (inputs.first(), units.first())
    {
        let by_line = paired_tiles(units, first.len(), &lines);
        let by_token = paired_tiles(units, first.len(), &tokens);
        units.iter().zip(by_line).zip(by_token).map(|((unit, lines), tokens)| PairedSupertoken { unit: unit.clone(), lines, tokens }).collect()
    } else {
        Vec::new()
    };
    PairedReading { siblings: inputs.len(), grain, pairing, lines: lines.whole(), tokens: tokens.whole(), supertokens: supertokens.whole(), tiles }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(texts: &[&str]) -> Vec<Vec<u8>> {
        texts.iter().map(|t| t.as_bytes().to_vec()).collect()
    }

    #[test]
    fn content_pairing_reads_a_text_layer_cut_from_each_file() {
        use crate::supertoken::{LineEnd, SentenceEnd, SentenceRule, TextLayer};
        let files = set(&["One fish. Two fish. Red fish.\n", "One fish. Blue fish. Red fish.\n"]);
        let views: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
        let spans = |units: &[SuperToken]| units.iter().map(|u| (u.start, u.end)).collect::<Vec<_>>();
        let tiles = |read: &PairedReading| read.tiles.iter().map(|t| (t.unit.start, t.unit.end)).collect::<Vec<_>>();
        let role = read_paired(&views, Grain::Super, TokenPairing::TopDown);
        let unlayered = read_paired_layered(&views, Grain::Super, TokenPairing::TopDown, None);
        assert_eq!(tiles(&role), tiles(&unlayered), "no layer is the role cut");
        let sentences = TextLayer::Sentences(SentenceRule { marks: SentenceEnd::MarksThenNoLowercase, line_ends: LineEnd::BeforeNoLowercase });
        let read = read_paired_layered(&views, Grain::Super, TokenPairing::TopDown, Some(sentences));
        let cut = crate::supertoken::text_units(&crate::lexer::lex(views[0]), views[0], sentences);
        assert_eq!(cut.len(), 3, "three sentences");
        assert_eq!(tiles(&read), spans(&cut), "the first file's tiles are its sentences");
        assert_eq!((read.supertokens.in_two_or_more, read.supertokens.matching), (2, 2), "two sentences are in both files");
    }

    #[test]
    fn three_inputs_compare_position_by_position() {
        let files = set(&["abc\nxyz\n", "abc\nxyq\n", "abd\nxyz\n"]);
        let bytes: Vec<Vec<Option<u64>>> = files.iter().map(|f| byte_values(f)).collect();
        let read = agreement(&bytes);
        assert_eq!((read.positions, read.in_two_or_more, read.matching, read.differing), (8, 8, 6, 2));
        assert_eq!((read.matching_from_start, read.longest_run), (2, 3), "a and b, then the line end, x and y");
        assert_eq!(read.matching_share(), Some(0.75));
        let lines: Vec<Vec<Option<u64>>> = files.iter().map(|f| line_values(f)).collect();
        let by_line = agreement(&lines);
        assert_eq!((by_line.positions, by_line.matching, by_line.differing, by_line.matching_from_start), (2, 0, 2, 0));
        let one = agreement(&bytes[..1]);
        assert_eq!((one.in_two_or_more, one.matching, one.matching_share()), (0, 0, None), "one input has nothing to compare with");
    }

    #[test]
    fn a_position_in_only_some_inputs_counts_only_those() {
        let files = set(&["abcdef", "abc", "abcdeg"]);
        let read = agreement(&files.iter().map(|f| byte_values(f)).collect::<Vec<_>>());
        assert_eq!((read.positions, read.in_two_or_more, read.matching, read.differing), (6, 6, 5, 1));
        assert_eq!(read.matching_from_start, 3, "the second input has no d or e");
        assert_eq!(read.longest_run, 5);
    }

    #[test]
    fn a_set_read_in_two_parts_joins_as_the_set_read_whole() {
        let files = set(&["line 1\nline two\n", "line 1\nline 2\n", "line 9\nline two\nmore\n", "x\n"]);
        let bytes: Vec<Vec<Option<u64>>> = files.iter().map(|f| byte_values(f)).collect();
        let positions = bytes.iter().map(Vec::len).fold(0, usize::max);
        for cut in 0..=bytes.len() {
            for p in 0..positions {
                assert_eq!(seen_at(&bytes[..cut], p).join(&seen_at(&bytes[cut..], p)), seen_at(&bytes, p), "inputs cut at {cut}, position {p}");
            }
        }
    }

    #[test]
    fn a_run_of_positions_cut_anywhere_joins_as_the_whole() {
        let files = set(&["abcabcabXabc\nsame line\n", "abcabcabYabc\nsame line\n", "abcabcabXabc\nsame lime\n"]);
        let bytes: Vec<Vec<Option<u64>>> = files.iter().map(|f| byte_values(f)).collect();
        let positions = bytes.iter().map(Vec::len).fold(0, usize::max);
        let one: Vec<Agreement> = (0..positions).map(|p| Agreement::of(seen_at(&bytes, p), 3)).collect();
        let fold = |run: &[Agreement]| run.iter().fold(<Agreement as AxisProfile>::identity(), |acc, a| acc.combine(a));
        let whole = fold(&one);
        assert_eq!(whole, agreement(&bytes));
        for cut in 0..=one.len() {
            assert_eq!(fold(&one[..cut]).combine(&fold(&one[cut..])), whole, "positions cut at {cut}");
        }
        for (a, b) in [(1, 5), (8, 9), (0, 20)] {
            let (x, y, z) = (fold(&one[..a]), fold(&one[a..b]), fold(&one[b..]));
            assert_eq!(x.combine(&y).combine(&z), x.combine(&y.combine(&z)), "cuts at {a} and {b}");
        }
    }

    #[test]
    fn the_first_inputs_tiles_add_up_to_the_tokens_and_kinds_rows() {
        let files = set(&["id=1 ok\nid=2 ok\n", "id=1 ok\nid=3 ok\n"]);
        let views: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
        let reading = read(&views, Grain::Super);
        let texts: Vec<&str> = reading.supertokens.iter().map(|s| std::str::from_utf8(&files[0][s.unit.start..s.unit.end]).expect("the input is ASCII")).collect();
        assert_eq!(texts, ["id=1 ok", "id=2 ok"], "a supertoken runs to the line's end");
        let counts: Vec<(u64, u64, u64)> = reading.supertokens.iter().map(|s| (s.tokens.positions, s.tokens.matching, s.tokens.differing)).collect();
        assert_eq!(counts, [(4, 4, 0), (4, 3, 1)], "id=2 against id=3 differs in its number");
        let fold = |pick: fn(&SupertokenReading) -> Agreement| reading.supertokens.iter().fold(<Agreement as AxisProfile>::identity(), |run, s| run.combine(&pick(s)));
        assert_eq!(fold(|s| s.tokens), reading.tokens);
        assert_eq!(fold(|s| s.kinds), reading.kinds);
        assert_eq!((reading.tokens.positions, reading.tokens.matching, reading.tokens.matching_from_start), (8, 7, 6));
        assert_eq!((reading.kinds.positions, reading.kinds.matching), (8, 8), "every position has the same kind in both");
        assert!(read(&views, Grain::Token).supertokens.is_empty(), "nothing is listed below the supertoken grain");
    }

    #[test]
    fn positions_past_the_first_input_are_read_by_its_last_tile() {
        let files = set(&["x\ny", "x\ny\nz w"]);
        let views: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
        let reading = read(&views, Grain::Super);
        let positions: Vec<u64> = reading.supertokens.iter().map(|s| s.tokens.positions).collect();
        assert_eq!(positions, [1, 3], "y's tile also reads z and w, which only the second input has");
        let last = reading.supertokens[1].tokens;
        assert_eq!((last.in_two_or_more, last.matching), (1, 1), "z and w are in one input only");
        assert_eq!(reading.supertokens.iter().fold(<Agreement as AxisProfile>::identity(), |run, s| run.combine(&s.tokens)), reading.tokens);
    }

    #[test]
    fn a_fold_split_at_every_token_and_every_supertoken_is_the_whole() {
        let files = set(&["port = 8080\nhost = web1\n", "port = 9090\nhost = web1\nmore\n"]);
        let views: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
        let lexes: Vec<Vec<Token>> = files.iter().map(|f| crate::lexer::lex(f)).collect();
        let values: Vec<Vec<Option<u64>>> = lexes.iter().zip(&files).map(|(t, f)| token_values(t, f)).collect();
        let toks = &lexes[0];
        let field = SiblingField::new(&values, toks);
        let ctx = AxisCtx { siblings: Some(&field), ..AxisCtx::new(&files[0]) };
        let past = field.past_the_input();
        let whole = crate::profile::fold_tokens::<Agreement>(0, toks, &ctx).combine(&past);
        assert_eq!(whole, agreement(&values));
        for cut in 0..=toks.len() {
            let left = crate::profile::fold_tokens::<Agreement>(0, &toks[..cut], &ctx);
            let right = crate::profile::fold_tokens::<Agreement>(cut, &toks[cut..], &ctx);
            assert_eq!(left.combine(&right).combine(&past), whole, "tokens cut at {cut}");
        }
        let tiles = read(&views, Grain::Super).supertokens;
        let fold = |run: &[SupertokenReading]| run.iter().fold(<Agreement as AxisProfile>::identity(), |acc, s| acc.combine(&s.tokens));
        for cut in 0..=tiles.len() {
            assert_eq!(fold(&tiles[..cut]).combine(&fold(&tiles[cut..])), whole, "supertokens cut at {cut}");
        }
    }

    /// A line inserted in one file does not shift the lines after it: every line
    /// of the first pairs, the one whose number differs compares as different,
    /// and the inserted line is a position of its own, in one file alone.
    #[test]
    fn lines_pair_by_content_past_an_inserted_line() {
        let files = set(&["start\nport = 8080\nhost = web1\nend\n", "start\n# a note\nport = 8080\nhost = web2\nend\n"]);
        let views: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
        let paired = read_paired(&views, Grain::Byte, TokenPairing::default());
        assert_eq!(paired.pairing, TokenPairing::TopDown, "the tokens pair top down unless asked");
        assert_eq!((paired.lines.positions, paired.lines.in_two_or_more, paired.lines.matching, paired.lines.differing), (5, 4, 3, 1));
        assert_eq!((paired.lines.matching_from_start, paired.lines.longest_run), (1, 1), "start, then the note alone, the port, the hosts and end");
        assert!(paired.tiles.is_empty(), "nothing is listed below the supertoken grain");
        let by_number = read(&views, Grain::Byte).lines;
        assert_eq!((by_number.positions, by_number.in_two_or_more, by_number.matching), (5, 4, 1), "by number only the first line matches");
        // Every token of the first pairs, the note's are in the second alone,
        // and one of the hosts' differs.
        let significant = |k: usize| crate::lexer::lex(&files[k]).iter().filter(|t| t.is_significant()).count() as u64;
        assert_eq!((paired.tokens.positions, paired.tokens.in_two_or_more), (significant(1), significant(0)));
        assert_eq!((paired.tokens.matching, paired.tokens.differing), (significant(0) - 1, 1));
        // No input and one input.
        assert_eq!(read_paired(&[], Grain::Byte, TokenPairing::TopDown).lines, <Agreement as AxisProfile>::identity());
        let one = read_paired(&views[..1], Grain::Byte, TokenPairing::TopDown).lines;
        assert_eq!((one.positions, one.in_two_or_more), (4, 0), "one input has nothing to pair with");
    }

    /// The tokens are paired within the supertokens paired: the pieces cover
    /// every token of both inputs in order, and where every supertoken pairs or
    /// is in a stretch alone, each file pairs as many tokens with the first as a
    /// pairing of the whole streams does. Which of several equally long
    /// pairings each finds may differ, and with a third file that changes which
    /// positions are in two files or more, so the field's counts may differ.
    #[test]
    fn tokens_pair_within_the_supertokens_paired() {
        let sets = [
            set(&["start\nport = 8080\nhost = web1\nend\n", "start\n# a note\nport = 8080\nhost = web2\nend\n"]),
            set(&["fn a() { one(); }\nfn b() { two(); }\n", "fn a() { one(); }\nfn c() { three(); }\nfn b() { two(); }\n"]),
            set(&["x = 1\ny = 2\nz = 3\n", "z = 3\nx = 1\ny = 2\n", "y = 2\n"]),
        ];
        for files in &sets {
            let views: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
            let lexes: Vec<Vec<Token>> = files.iter().map(|f| crate::lexer::lex(f)).collect();
            let supers: Vec<Units> = lexes.iter().zip(&files[..]).map(|(t, f)| Units::supertokens(&crate::supertoken::supertokens_from(t, f), f)).collect();
            let words: Vec<Units> = lexes.iter().zip(&files[..]).map(|(t, f)| Units::tokens(t, f)).collect();
            for (k, runs) in pairings(&supers[0], &supers[1..]).iter().enumerate() {
                let pieces = pieces_under(runs, (&supers[0], &supers[k + 1]), (&words[0], &words[k + 1]), (files[0].len(), files[k + 1].len()));
                let (mut x, mut y) = (0, 0);
                for (from, to) in &pieces {
                    assert_eq!((from.start, to.start), (x, y), "{views:?}: the pieces follow one another");
                    (x, y) = (from.end, to.end);
                }
                assert_eq!((x, y), (words[0].starts.len(), words[k + 1].starts.len()), "{views:?}: the pieces reach the ends");
                let pairs = |runs: Vec<crate::pairing::Run>| -> usize { runs.iter().map(|run| run.len).sum() };
                let within = pairs(crate::pairing::runs_within(&words[0].keys, &words[k + 1].keys, &pieces));
                let whole = pairs(crate::pairing::runs(&words[0].keys, &words[k + 1].keys));
                assert_eq!(within, whole, "{views:?}: file {} pairs as many tokens with the first within the supertokens as over the whole streams", k + 1);
            }
        }
    }

    /// Three files: a unit in two of them counts as in two, and a unit missing
    /// from the first is a position of each file that has it.
    #[test]
    fn a_set_paired_with_its_first_input_counts_each_pairing() {
        let files = set(&["a\nb\nc\n", "a\nc\nd\n", "x\na\nb\nc\nd\n"]);
        let units: Vec<Units> = files.iter().map(|f| Units::lines(f)).collect();
        let field = SiblingField::paired(&units);
        assert_eq!(field.seen, [Seen::One { value: units[0].values[0], count: 3 }, Seen::One { value: units[0].values[1], count: 2 }, Seen::One { value: units[0].values[2], count: 3 }]);
        assert_eq!(field.alone, [1, 0, 0, 2], "x before a, and d past the end of the second and of the third");
        let whole = field.whole();
        assert_eq!((whole.positions, whole.in_two_or_more, whole.matching, whole.matching_from_start), (6, 3, 3, 0), "x is first");
        // The other files in two parts, each paired with the first: the two
        // parts' values at a unit join as the whole set's, the first counted
        // once.
        let part = |k: usize| SiblingField::paired(&[units[0].clone(), units[k].clone()]);
        for (k, &first) in units[0].values.iter().enumerate() {
            let others = |seen: Seen| match seen {
                Seen::One { value, count: 2 } => Seen::of(value),
                Seen::One { .. } | Seen::None => Seen::None,
                Seen::Many { .. } => panic!("every paired line here is the same text"),
            };
            let joined = Seen::of(first).join(&others(part(1).seen[k])).join(&others(part(2).seen[k]));
            assert_eq!(joined, field.seen[k], "unit {k}");
        }
        let alone: Vec<u64> = part(1).alone.iter().zip(&part(2).alone).map(|(a, b)| a + b).collect();
        assert_eq!(alone, field.alone);
    }

    /// A unit pairs by its text with each run of digits read as one digit,
    /// whatever the digits are and however many.
    #[test]
    fn units_pair_by_their_text_with_its_digits_as_one() {
        assert_eq!(digits_as_one(b"took 12 ms"), digits_as_one(b"took 3456 ms"));
        assert_eq!(digits_as_one(b"2015-10-18 18:01:47,978"), digits_as_one(b"1-1-1 1:1:1,1"));
        assert_ne!(digits_as_one(b"took 12 ms"), digits_as_one(b"took ms"));
        assert_ne!(digits_as_one(b"a1b2"), digits_as_one(b"a1b"));
        assert_eq!(digits_as_one(b""), digits_as_one(b""));
        assert_ne!(digits_as_one(b"7"), digits_as_one(b""));
        let units = Units::lines(b"one\r\n\ntwo 22\nlast 3");
        assert_eq!(units.starts, [0, 5, 6, 13]);
        assert_eq!(units.values.iter().map(|&v| Some(v)).collect::<Vec<_>>(), line_values(b"one\r\n\ntwo 22\nlast 3"), "the values by number are the same");
        assert_eq!(units.keys[2], digits_as_one(b"two 9"));
    }

    /// A field paired by content folds like the one by position: the positions
    /// cut at any unit, any token and any supertoken join as the whole, whose
    /// tokens tile the input, and the first input's tiles add up to it. The
    /// exact pairing reads the tokens as [`SiblingField::paired`] pairs the
    /// whole streams, and both pairings read the lines and the supertokens
    /// alike.
    #[test]
    fn a_paired_fold_split_at_every_token_and_every_supertoken_is_the_whole() {
        let files = set(&["# head\nport = 8080\nhost = web1\n\n  list:\n  - a 1\n", "port = 9090\n# put in\nhost = web1\n\n\n  - a 2\nmore\n", "host = web3\n  list:\n"]);
        let views: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
        let lexes: Vec<Vec<Token>> = files.iter().map(|f| crate::lexer::lex(f)).collect();
        let supers: Vec<Vec<SuperToken>> = lexes.iter().zip(&files).map(|(t, f)| crate::supertoken::supertokens_from(t, f)).collect();
        let kinds: [Vec<Units>; 3] = [
            files.iter().map(|f| Units::lines(f)).collect(),
            lexes.iter().zip(&files).map(|(t, f)| Units::tokens(t, f)).collect(),
            supers.iter().zip(&files).map(|(u, f)| Units::supertokens(u, f)).collect(),
        ];
        let reading = read_paired(&views, Grain::Super, TokenPairing::Exact);
        assert_eq!(reading.pairing, TokenPairing::Exact);
        let top_down = read_paired(&views, Grain::Super, TokenPairing::TopDown);
        assert_eq!((top_down.lines, top_down.supertokens), (reading.lines, reading.supertokens), "the tokens alone are paired another way");
        let toks = &lexes[0];
        for (units, read) in kinds.iter().zip([reading.lines, reading.tokens, reading.supertokens]) {
            let field = SiblingField::paired(units);
            let whole = field.whole();
            assert_eq!(whole, read);
            let shared: u64 = field.seen.iter().map(|seen| u64::from(seen.count()) - 1).sum();
            assert_eq!(whole.positions, units.iter().map(|u| u.values.len() as u64).sum::<u64>() - shared, "each unit is at one position");
            let fold = |run: std::ops::Range<usize>| run.fold(<Agreement as AxisProfile>::identity(), |acc, k| acc.combine(&field.position(k)));
            let n = field.starts.len();
            for cut in 0..=n {
                assert_eq!(fold(0..cut).combine(&fold(cut..n)).combine(&field.past_the_input()), whole, "units cut at {cut}");
            }
            let ctx = AxisCtx { siblings: Some(&field), ..AxisCtx::new(&files[0]) };
            for cut in 0..=toks.len() {
                let left = crate::profile::fold_tokens::<Agreement>(0, &toks[..cut], &ctx);
                let right = crate::profile::fold_tokens::<Agreement>(cut, &toks[cut..], &ctx);
                assert_eq!(left.combine(&right).combine(&field.past_the_input()), whole, "tokens cut at {cut}");
            }
        }
        let add = |pick: fn(&PairedSupertoken) -> Agreement| reading.tiles.iter().fold(<Agreement as AxisProfile>::identity(), |run, tile| run.combine(&pick(tile)));
        assert_eq!(add(|tile| tile.lines), reading.lines);
        assert_eq!(add(|tile| tile.tokens), reading.tokens);
    }

    #[test]
    fn a_token_compares_by_its_text_and_by_its_kind() {
        let files = set(&["port = 8080", "port = 9090", "host = web1"]);
        let toks: Vec<Vec<Token>> = files.iter().map(|f| crate::lexer::lex(f)).collect();
        let by_token: Vec<Vec<Option<u64>>> = toks.iter().zip(&files).map(|(t, f)| token_values(t, f)).collect();
        let by_kind: Vec<Vec<Option<u64>>> = toks.iter().map(|t| kind_values(t)).collect();
        let (tokens, kinds) = (agreement(&by_token), agreement(&by_kind));
        assert_eq!((tokens.positions, tokens.matching), (3, 1), "only the `=` matches by text");
        assert_eq!((kinds.positions, kinds.matching, kinds.matching_from_start), (3, 2, 2), "a word, then `=`, then a number twice and a word");
    }
}
