//! Axis profiles: the per-axis monoid that lifts a token reading to any unit
//! above it.
//!
//! Every property axis already reads one token, and several already pool a
//! span - `SpectralField::signature` averages frames, `MagnitudeField::energy_of`
//! sums squares, `StressField::depth_at` is a point query a span wants the
//! maximum of. Three different aggregations, written three times, each private
//! to its axis, and none reusable one grain up.
//!
//! This names the operation. An axis reading is a monoid: it has an identity,
//! and a way to combine two readings that is associative. Once an axis says
//! which monoid it is, the tower costs nothing per level:
//!
//! ```text
//! profile(supertoken) = fold over its tokens
//! profile(block)      = fold over its supertokens
//! profile(document)   = fold over its blocks
//! ```
//!
//! No level-specific code, arbitrary height, and because the operator is
//! associative the same fold splits across cores or runs incrementally over a
//! stream without changing the answer.
//!
//! One axis carries several monoids at once, which is why a single "combine"
//! per axis would be wrong. Magnitude is the clear case: energy is extensive
//! and sums, peak scale is a maximum, and the mean needs a sum with a count.
//! [`MagnitudeProfile`] holds all three because they are different questions
//! about the same field.

use crate::echo::EchoField;
use crate::exact::{ExactSum, FixedSum};
use crate::spectral::SpectralField;
use crate::stress::StressField;
use crate::token::Token;

/// The binary places a sum of readings that run from 0 to 1 is held at: a
/// spectral frame's entropy and novelty, a vantage's entropy and its
/// disagreement. 31 bits of whole number hold the sum of two billion of them,
/// and every `f32` from 2^-73 to 1 is held exactly; over 16 MB of five kinds of
/// text every frame's entropy and novelty was.
pub const UNIT_PLACES: u32 = 96;

/// A sum of readings that run from 0 to 1, in fixed point at [`UNIT_PLACES`].
pub type UnitSum = FixedSum<UNIT_PLACES>;

/// The binary places seam's sums are held at. Its forward and backward
/// entropies are bits over a byte alphabet, at most 8 each, and a seam's
/// strength is their sum, at most 16, with 1.5 more for each spectral change
/// point beside it where that prior is on. 39 bits of whole number hold the sum
/// of eight billion tokens' strengths, and every `f32` from 2^-65 up is held
/// exactly.
pub const SEAM_PLACES: u32 = 88;

/// A sum of seam readings, in fixed point at [`SEAM_PLACES`].
pub type SeamSum = FixedSum<SEAM_PLACES>;

/// `sum` over `count` values, the mean as an `f32`, or `0.0` for none.
fn mean_of(sum: f64, count: u32) -> f32 {
    if count == 0 || sum == 0.0 { 0.0 } else { (sum / f64::from(count)) as f32 }
}

/// What a per-token axis reading needs besides the token.
///
/// Each field is optional and built only when the caller wants that axis, the
/// same discipline `engine::Fields` uses: a profile over axes nobody asked for
/// costs nothing.
#[derive(Clone, Copy)]
pub struct AxisCtx<'a> {
    /// The whole input, for readings that look at a token's bytes.
    pub bytes: &'a [u8],
    /// The pooled spectral field, keyed by byte offset.
    pub spectral: Option<&'a SpectralField>,
    /// The structural-load field and the tokens it was read from, which key
    /// it by byte offset.
    pub stress: Option<(&'a StressField, &'a [Token])>,
    /// The recurrence field, index-aligned with the token stream.
    pub echo: Option<&'a EchoField>,
    /// The vantage field, keyed by byte offset.
    pub observation: Option<&'a crate::observation::ObservationField>,
    /// The segmentation field, keyed by byte offset.
    pub seam: Option<&'a crate::seam::SeamField>,
    /// The dynamics field and the tokens it was read from, which key it by
    /// byte offset.
    pub flow: Option<(&'a crate::flow::FlowField, &'a [Token])>,
    /// The axes over every pixel of an image reading, index-aligned with the
    /// token stream, which a pixel's magnitude is read from.
    pub pixel: Option<&'a crate::pixels::PixelAxes>,
    /// The layout of a code reading, which an instruction's magnitude is
    /// decoded under.
    pub code: Option<crate::instructions::CodeLayout>,
    /// The claims of the input's runs of digits, keyed by byte offset.
    pub selfref: Option<&'a crate::selfref::SelfRefField>,
    /// Each byte's longest earlier copy and the parse over them, keyed by
    /// byte offset.
    pub copies: Option<&'a crate::redundancy::CopyField>,
    /// Each byte's cost under the model built from the input's own counts,
    /// keyed by byte offset.
    pub surprisal: Option<&'a crate::surprisal::SurprisalField>,
    /// Each stamped line's instant, keyed by the byte the line starts at.
    pub clock: Option<&'a crate::event_time::EventTimes>,
    /// What a set of inputs has at each position, keyed by the bytes where
    /// the significant tokens of the input read start.
    pub siblings: Option<&'a crate::siblings::SiblingField>,
    /// The input's lines read as records, each keyed by where the token
    /// holding its first byte other than a space starts.
    pub records: Option<&'a crate::record_orbit::RecordField>,
    /// The memory reading's units and values of the input's significant
    /// tokens, keyed by where each starts, and the distance their pairs are
    /// counted at.
    pub memory: Option<crate::dependence::MemoryCtx<'a>>,
}

impl<'a> AxisCtx<'a> {
    /// A context over `bytes` with no axis fields built.
    #[must_use]
    pub fn new(bytes: &'a [u8]) -> Self {
        AxisCtx {
            bytes,
            spectral: None,
            stress: None,
            echo: None,
            observation: None,
            seam: None,
            flow: None,
            pixel: None,
            code: None,
            selfref: None,
            copies: None,
            surprisal: None,
            clock: None,
            siblings: None,
            records: None,
            memory: None,
        }
    }
}

/// One axis's reading of a unit, as a monoid.
///
/// The laws the implementations are tested against:
/// `identity().combine(x) == x`, `x.combine(&identity()) == x`, and
/// `(a.combine(&b)).combine(&c) == a.combine(&b.combine(&c))`.
///
/// Associativity is not decoration. It is what lets the fold be re-bracketed,
/// which is what makes the tower level-agnostic and the same fold safe to
/// split across cores or run incrementally.
pub trait AxisProfile: Clone + PartialEq + std::fmt::Debug {
    /// The reading of an empty unit.
    fn identity() -> Self;
    /// Combine two readings. Must be associative, with [`Self::identity`] as
    /// the unit on both sides.
    fn combine(&self, other: &Self) -> Self;
    /// The reading of a single token at stream index `idx`.
    fn of_token(idx: usize, tok: &Token, ctx: &AxisCtx<'_>) -> Self;
    /// Combine `other` onto this reading, in place: the reading
    /// [`Self::combine`] makes of the two. A reading that grows with its span, as
    /// a sequence or a table does, grows here, so a fold of many readings costs
    /// each one once.
    fn absorb(&mut self, other: &Self) {
        *self = self.combine(other);
    }
    /// The reading of `toks`, the first at stream index `base`: the fold of
    /// [`Self::of_token`] over them, which an axis may read with no reading of
    /// its own made for each token.
    fn of_run(base: usize, toks: &[Token], ctx: &AxisCtx<'_>) -> Self {
        let mut read = Self::identity();
        for (i, t) in toks.iter().enumerate() {
            read.absorb(&Self::of_token(base + i, t, ctx));
        }
        read
    }
}

/// Fold an axis over a token slice starting at stream index `base`.
///
/// `base` is the index of `toks[0]` in the whole stream, which the recurrence
/// axis needs because its frames are index-aligned with it.
pub fn fold_tokens<P: AxisProfile>(base: usize, toks: &[Token], ctx: &AxisCtx<'_>) -> P {
    P::of_run(base, toks, ctx)
}

/// Fold already-computed profiles one grain up. This is the whole of what a
/// higher level costs.
pub fn fold_profiles<P: AxisProfile>(parts: &[P]) -> P {
    let mut read = P::identity();
    for part in parts {
        read.absorb(part);
    }
    read
}

/// How many tokens each run of [`runs_across_cores`] has.
pub(crate) const RUN_TOKENS: usize = 1 << 12;

/// About how many nanoseconds a token of a run takes to read, which only says how
/// the runs are shared.
const RUN_TOKEN_NS: usize = 40;

/// What `read` gives of each run of [`RUN_TOKENS`] tokens of `toks`, the last run
/// shorter, in order: given the index of the run's first token and the run. The
/// runs are read across the cores, and one run alone is read here.
pub(crate) fn runs_across_cores<R: Send>(toks: &[Token], read: impl Fn(usize, &[Token]) -> R + Sync) -> Vec<R> {
    if toks.len() <= RUN_TOKENS {
        return vec![read(0, toks)];
    }
    let runs = toks.len().div_ceil(RUN_TOKENS);
    let plan = crate::filled::plan_taking(runs, RUN_TOKENS * RUN_TOKEN_NS);
    flynnel::sched::par_iter::collect_indexed(&plan, runs, 1, |r| {
        let from = r * RUN_TOKENS;
        read(from, &toks[from..(from + RUN_TOKENS).min(toks.len())])
    })
}

/// [`fold_tokens`] over a whole stream, in runs across the cores whose readings
/// are joined in order: the fold of every token in order, since a reading's join
/// is associative.
pub(crate) fn fold_across_cores<P: AxisProfile + Send>(toks: &[Token], ctx: &AxisCtx<'_>) -> P {
    fold_profiles(&runs_across_cores(toks, |from, run| fold_tokens::<P>(from, run, ctx)))
}

/// Fold an axis over each unit of `units`: the tokens of `toks` inside the
/// unit's span, in stream order, each read under its own index in `toks`.
///
/// `units` are in stream order by their starts and may nest, as a cut's layers
/// do, where a unit inside another is wholly within it. One walk over the tokens
/// keeps the units open at each token: a token's reading joins the innermost
/// unit open there, and a unit's reading joins the unit around it as it
/// closes, so each token is read once, each unit is joined once, and every
/// unit's reading is the fold of its own tokens in order. A unit with no token
/// inside it reads the identity, and a token in no unit is read by none.
#[must_use]
pub fn fold_units<P: AxisProfile>(units: &[crate::supertoken::SuperToken], toks: &[Token], ctx: &AxisCtx<'_>) -> Vec<P> {
    fold_units_with(units, toks, |i, tok| P::of_token(i, tok, ctx))
}

/// [`fold_units`] with each token read by `of`, given the token's index in
/// `toks` and the token, as a pyramid over a stream reads its tokens.
#[must_use]
pub fn fold_units_with<P: AxisProfile>(units: &[crate::supertoken::SuperToken], toks: &[Token], of: impl Fn(usize, &Token) -> P) -> Vec<P> {
    fold_units_adding(units, toks, |reading: &mut P, i, tok| reading.absorb(&of(i, tok)))
}

/// [`fold_units_with`] with each token joined by `add` onto the reading of the
/// unit it is in, given that reading, the token's index in `toks` and the token.
fn fold_units_adding<P: AxisProfile>(units: &[crate::supertoken::SuperToken], toks: &[Token], add: impl Fn(&mut P, usize, &Token)) -> Vec<P> {
    let mut readings: Vec<P> = vec![P::identity(); units.len()];
    let mut open: Vec<usize> = Vec::new();
    let mut next = 0usize;
    for (i, tok) in toks.iter().enumerate() {
        let start = tok.start();
        while next < units.len() && units[next].start <= start {
            close_through(&mut open, &mut readings, units, units[next].start);
            open.push(next);
            next += 1;
        }
        close_through(&mut open, &mut readings, units, start);
        if let Some(&inner) = open.last()
            && tok.end() <= units[inner].end
        {
            add(&mut readings[inner], i, tok);
        }
    }
    close_through(&mut open, &mut readings, units, usize::MAX);
    readings
}

/// Fold an axis over each of `units`' tiles, supertokens in stream order over
/// an input of `len` bytes lexed as `toks`: each tile, as
/// [`crate::supertoken::tile_spans`] gives it, reads the fold of its
/// significant tokens, each read as the axis reads a token against `ctx`.
/// The tiles cover the input, so their readings split the fold of every
/// significant token of the input. This is the reading an input's lattice
/// keeps at the supertoken grain.
#[must_use]
pub fn fold_tiles<P: AxisProfile>(units: &[crate::supertoken::SuperToken], toks: &[Token], len: usize, ctx: &AxisCtx<'_>) -> Vec<P> {
    fold_tiles_with(units, toks, len, |i, tok| P::of_token(i, tok, ctx))
}

/// [`fold_tiles`] with each significant token read by `of`, given the
/// token's index in `toks` and the token.
#[must_use]
pub fn fold_tiles_with<P: AxisProfile>(units: &[crate::supertoken::SuperToken], toks: &[Token], len: usize, of: impl Fn(usize, &Token) -> P) -> Vec<P> {
    fold_tiles_adding(units, toks, len, |reading: &mut P, i, tok| reading.absorb(&of(i, tok)))
}

/// [`fold_tiles_with`] with each significant token joined by `add` onto the
/// reading of the tile it is in, given that reading, the token's index in
/// `toks` and the token.
pub(crate) fn fold_tiles_adding<P: AxisProfile>(units: &[crate::supertoken::SuperToken], toks: &[Token], len: usize, add: impl Fn(&mut P, usize, &Token)) -> Vec<P> {
    let tiles: Vec<crate::supertoken::SuperToken> = units
        .iter()
        .zip(crate::supertoken::tile_spans(units, len))
        .map(|(u, (start, end))| crate::supertoken::SuperToken { start, end, ..u.clone() })
        .collect();
    fold_units_adding(&tiles, toks, |reading: &mut P, i, tok: &Token| {
        if tok.is_significant() {
            add(reading, i, tok);
        }
    })
}

/// From this many tokens the tiles are folded across the cores: fewer are folded
/// in less time than a process takes to start the pool.
const TILES_ACROSS_FROM: usize = 1 << 17;

/// [`fold_tiles`], the tiles read across the cores: the same readings.
#[must_use]
pub fn fold_tiles_across_cores<P: AxisProfile + Send>(units: &[crate::supertoken::SuperToken], toks: &[Token], len: usize, ctx: &AxisCtx<'_>) -> Vec<P> {
    fold_tiles_across_cores_with(units, toks, len, |i, tok| P::of_token(i, tok, ctx))
}

/// [`fold_tiles_with`], the tiles read across the cores: the same readings.
#[must_use]
pub fn fold_tiles_across_cores_with<P: AxisProfile + Send>(
    units: &[crate::supertoken::SuperToken],
    toks: &[Token],
    len: usize,
    of: impl Fn(usize, &Token) -> P + Sync,
) -> Vec<P> {
    fold_tiles_across_cores_adding(units, toks, len, |reading: &mut P, i, tok| reading.absorb(&of(i, tok)))
}

/// [`fold_tiles_adding`], the tiles read across the cores: the same readings.
pub(crate) fn fold_tiles_across_cores_adding<P: AxisProfile + Send>(
    units: &[crate::supertoken::SuperToken],
    toks: &[Token],
    len: usize,
    add: impl Fn(&mut P, usize, &Token) + Sync,
) -> Vec<P> {
    if toks.len() < TILES_ACROSS_FROM {
        return fold_tiles_adding(units, toks, len, add);
    }
    tiles_in_runs(units, toks, len, add)
}

/// [`fold_tiles_adding`] in runs of tiles across the cores, whatever the size.
///
/// A tile starts where the one before it ends, so no tile is open where a run
/// of them starts: the run's tokens are the ones that start inside it, and each
/// tile's are the ones that also end inside it.
fn tiles_in_runs<P: AxisProfile + Send>(
    units: &[crate::supertoken::SuperToken],
    toks: &[Token],
    len: usize,
    add: impl Fn(&mut P, usize, &Token) + Sync,
) -> Vec<P> {
    let spans: Vec<(usize, usize)> = crate::supertoken::tile_spans(units, len).collect();
    let mut readings: Vec<P> = vec![P::identity(); units.len()];
    // A plan counts its items in a u32, and past that the count only sizes how
    // the work is shared, so it stops there.
    let batch = units.len().min(u32::MAX as usize) as u32;
    let plan = flynnel::JobPlan::set_profile(0, batch, flynnel::DispatchProfile::Streaming);
    flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut readings, 1, |first, part| {
        let run = &spans[first..first + part.len()];
        let mut i = run.first().map_or(0, |&(start, _)| toks.partition_point(|t| t.start() < start));
        for (reading, &(_, end)) in part.iter_mut().zip(run) {
            while let Some(tok) = toks.get(i)
                && tok.start() < end
            {
                if tok.is_significant() && tok.end() <= end {
                    add(reading, i, tok);
                }
                i += 1;
            }
        }
    });
    readings
}

/// Closes the open units that end at or before byte `at`, innermost first,
/// each unit's reading joined into the reading of the unit around it.
fn close_through<P: AxisProfile>(open: &mut Vec<usize>, readings: &mut [P], units: &[crate::supertoken::SuperToken], at: usize) {
    while let Some(&inner) = open.last()
        && units[inner].end <= at
    {
        open.pop();
        if let Some(&outer) = open.last() {
            // A unit opens after the one around it, so it is past it here.
            let (before, from) = readings.split_at_mut(inner);
            before[outer].absorb(&from[0]);
        }
    }
}

/// The scale axis. Three monoids at once: `sumsq` is the extensive energy,
/// `max` the peak order of magnitude, and `sum` with `count` the mean.
///
/// A magnitude grows with a number's exponent without a bound, so its sums are
/// held exactly at any size, the squares among them, and a span's reading is the
/// same in any grouping of its tokens. Its spread is zero exactly where its tokens'
/// magnitudes are all equal.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct MagnitudeProfile {
    /// Sum of per-token magnitudes.
    pub sum: ExactSum,
    /// Sum of squared magnitudes: the energy of the span.
    pub sumsq: ExactSum,
    /// Largest magnitude in the span.
    pub max: f32,
    /// Tokens folded.
    pub count: u32,
}

impl MagnitudeProfile {
    /// Mean magnitude, or `0.0` for an empty span.
    #[must_use]
    pub fn mean(&self) -> f32 {
        mean_of(self.sum.value(), self.count)
    }

    /// Standard deviation of the magnitudes, or `0.0` for an empty span.
    #[must_use]
    pub fn std_dev(&self) -> f32 {
        ExactSum::variance_of(&self.sum, &self.sumsq, self.count).sqrt() as f32
    }

    /// The energy of the span, the sum of its squared magnitudes.
    #[must_use]
    pub fn energy(&self) -> f32 {
        self.sumsq.value() as f32
    }
}

impl AxisProfile for MagnitudeProfile {
    fn identity() -> Self {
        // `max` starts at negative infinity so it is the identity for maximum;
        // `mean` reports 0.0 for an empty span via the count.
        MagnitudeProfile { sum: ExactSum::default(), sumsq: ExactSum::default(), max: f32::NEG_INFINITY, count: 0 }
    }

    fn combine(&self, other: &Self) -> Self {
        MagnitudeProfile {
            sum: self.sum.join(&other.sum),
            sumsq: self.sumsq.join(&other.sumsq),
            max: self.max.max(other.max),
            count: self.count + other.count,
        }
    }

    fn of_token(idx: usize, tok: &Token, ctx: &AxisCtx<'_>) -> Self {
        // A pixel's magnitude is the change around it, which the pixel axes
        // hold; an instruction's is its largest number, decoded under the
        // code layout; any other token's is read from its own bytes.
        let m = match (tok.kind, ctx.pixel, ctx.code) {
            (crate::token::TokenKind::Pixel(_), Some(axes), _) => axes.magnitude.get(idx).map_or(0.0, |&v| f32::from(v)),
            (crate::token::TokenKind::Instruction(_), _, Some(layout)) => {
                layout.decode_token(&ctx.bytes[tok.span()], tok.start()).magnitude() as f32
            }
            _ => crate::magnitude::token_magnitude(tok.kind, &ctx.bytes[tok.span()]),
        };
        MagnitudeProfile { sum: ExactSum::of(m), sumsq: ExactSum::of_square(m), max: m, count: 1 }
    }
}

/// The structural-load axis. A span's load is its deepest point, plus the mean
/// depth over it.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct StressProfile {
    /// Deepest bracket nesting in the span.
    pub max_depth: u16,
    /// Summed depth, for the mean.
    pub sum_depth: u32,
    /// Tokens folded.
    pub count: u32,
}

impl StressProfile {
    /// Mean nesting depth, or `0.0` for an empty span.
    #[must_use]
    pub fn mean_depth(&self) -> f32 {
        if self.count == 0 { 0.0 } else { self.sum_depth as f32 / self.count as f32 }
    }
}

impl AxisProfile for StressProfile {
    fn identity() -> Self {
        StressProfile::default()
    }

    fn combine(&self, other: &Self) -> Self {
        StressProfile {
            max_depth: self.max_depth.max(other.max_depth),
            sum_depth: self.sum_depth + other.sum_depth,
            count: self.count + other.count,
        }
    }

    fn of_token(_idx: usize, tok: &Token, ctx: &AxisCtx<'_>) -> Self {
        let d = ctx.stress.map_or(0, |(f, tokens)| f.depth_at(tokens, tok.start()));
        StressProfile { max_depth: d, sum_depth: u32::from(d), count: 1 }
    }
}

/// The structural-form axis. The silhouette of a span is the concatenation of
/// its tokens' silhouettes, so this axis's monoid is the free monoid over
/// class codes: `combine` appends, and the identity is the empty sequence.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ShapeProfile {
    /// Per-token silhouette class codes, in stream order.
    pub silhouette: Vec<u32>,
}

impl AxisProfile for ShapeProfile {
    fn identity() -> Self {
        ShapeProfile::default()
    }

    fn combine(&self, other: &Self) -> Self {
        let mut s = Vec::with_capacity(self.silhouette.len() + other.silhouette.len());
        s.extend_from_slice(&self.silhouette);
        s.extend_from_slice(&other.silhouette);
        ShapeProfile { silhouette: s }
    }

    fn absorb(&mut self, other: &Self) {
        self.silhouette.extend_from_slice(&other.silhouette);
    }

    fn of_token(_idx: usize, tok: &Token, ctx: &AxisCtx<'_>) -> Self {
        ShapeProfile {
            silhouette: vec![crate::shape::shape_class(tok.kind, &ctx.bytes[tok.span()])],
        }
    }
}

/// The temporal-texture axis. Entropy averages over a span; the period is
/// taken from the strongest-periodicity token in it, which is the same
/// argmax `SpectralField::signature` already applies within one span.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SpectralProfile {
    /// Summed pooled entropy, for the mean. A token's entropy runs from 0 to
    /// 1, so the sum is held at [`UNIT_PLACES`].
    pub entropy_sum: UnitSum,
    /// Tokens folded.
    pub count: u32,
    /// Dominant byte-period of the strongest-periodicity token.
    pub period: u16,
    /// That token's periodicity strength.
    pub period_strength: f32,
}

impl SpectralProfile {
    /// Mean pooled entropy, or `0.0` for an empty span.
    #[must_use]
    pub fn mean_entropy(&self) -> f32 {
        mean_of(self.entropy_sum.value(), self.count)
    }
}

impl AxisProfile for SpectralProfile {
    fn identity() -> Self {
        SpectralProfile::default()
    }

    fn combine(&self, other: &Self) -> Self {
        let (period, period_strength) = if other.period_strength > self.period_strength {
            (other.period, other.period_strength)
        } else {
            (self.period, self.period_strength)
        };
        SpectralProfile {
            entropy_sum: self.entropy_sum.join(&other.entropy_sum),
            count: self.count + other.count,
            period,
            period_strength,
        }
    }

    fn of_token(_idx: usize, tok: &Token, ctx: &AxisCtx<'_>) -> Self {
        let Some(f) = ctx.spectral else {
            return SpectralProfile { count: 1, ..SpectralProfile::default() };
        };
        // This axis carries the entropy and the period up the tower, so a
        // field built without either would fold a zero into every span above
        // it and nothing downstream could tell that from a real zero.
        let mut want = crate::spectral::Needs::none();
        want.entropy = true;
        want.period = true;
        f.assert_carries(want, "the spectral profile");
        let (entropy, period, period_strength) = f.entropy_and_period(tok.start(), tok.end());
        SpectralProfile { entropy_sum: UnitSum::of(entropy), count: 1, period, period_strength }
    }
}

/// The vantage axis. A span's reading is what its tokens looked like from each
/// of the three vantages, and how far the past and the future disagreed.
///
/// The axis reads one signal from a past-only, a future-only and a centered
/// window, so this is the profile that carries a forward reading up the tower:
/// a span at any rung can be asked what the future said about it, not only
/// what the past did. The disagreement is kept as a peak beside its sum,
/// because a span holding one strongly contested point and a span uniformly
/// mildly contested are different structures with the same mean.
///
/// Each vantage's reading and the disagreement run from 0 to 1, so their sums
/// are held at [`UNIT_PLACES`].
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ObservationProfile {
    /// Summed past-only reading, for the mean.
    pub causal_sum: UnitSum,
    /// Summed future-only reading, for the mean.
    pub anticausal_sum: UnitSum,
    /// Summed centered reading, for the mean.
    pub centered_sum: UnitSum,
    /// Summed observer-dependence, for the mean.
    pub disagreement_sum: UnitSum,
    /// The largest observer-dependence over the span.
    pub disagreement_max: f32,
    /// Tokens spanning a contested point.
    pub contested: u32,
    /// Tokens folded.
    pub count: u32,
}

impl ObservationProfile {
    /// Mean past-only reading, or `0.0` for an empty span.
    #[must_use]
    pub fn mean_causal(&self) -> f32 {
        mean_of(self.causal_sum.value(), self.count)
    }

    /// Mean future-only reading, or `0.0` for an empty span.
    #[must_use]
    pub fn mean_anticausal(&self) -> f32 {
        mean_of(self.anticausal_sum.value(), self.count)
    }

    /// Mean centered reading, or `0.0` for an empty span.
    #[must_use]
    pub fn mean_centered(&self) -> f32 {
        mean_of(self.centered_sum.value(), self.count)
    }

    /// Mean observer-dependence, or `0.0` for an empty span.
    #[must_use]
    pub fn mean_disagreement(&self) -> f32 {
        mean_of(self.disagreement_sum.value(), self.count)
    }

    /// How far the future revises the past over this span: the mean
    /// future-only reading less the mean past-only one. Positive where the
    /// future reads more than the past did.
    #[must_use]
    pub fn revision(&self) -> f32 {
        self.mean_anticausal() - self.mean_causal()
    }
}

impl AxisProfile for ObservationProfile {
    fn identity() -> Self {
        ObservationProfile::default()
    }

    fn combine(&self, other: &Self) -> Self {
        ObservationProfile {
            causal_sum: self.causal_sum.join(&other.causal_sum),
            anticausal_sum: self.anticausal_sum.join(&other.anticausal_sum),
            centered_sum: self.centered_sum.join(&other.centered_sum),
            disagreement_sum: self.disagreement_sum.join(&other.disagreement_sum),
            disagreement_max: self.disagreement_max.max(other.disagreement_max),
            contested: self.contested + other.contested,
            count: self.count + other.count,
        }
    }

    fn of_token(_idx: usize, tok: &Token, ctx: &AxisCtx<'_>) -> Self {
        let Some(f) = ctx.observation else {
            return ObservationProfile { count: 1, ..ObservationProfile::default() };
        };
        let at = tok.start();
        ObservationProfile {
            causal_sum: UnitSum::of(f.causal_at(at)),
            anticausal_sum: UnitSum::of(f.anticausal_at(at)),
            centered_sum: UnitSum::of(f.centered_at(at)),
            disagreement_sum: UnitSum::of(f.disagreement_at(at)),
            disagreement_max: f.disagreement_at(at),
            contested: u32::from(f.any_contested_in(tok.start(), tok.end())),
            count: 1,
        }
    }
}

/// The segmentation axis. A span's reading is how strongly its tokens align
/// with segment boundaries, and how much of that strength came from what follows
/// rather than what precedes.
///
/// The axis reads branching entropy in both directions, so this is the second
/// profile carrying a reading from ahead: `fwd_sum` is the boundary-after
/// signal and `bwd_sum` the boundary-before one. Their difference says which
/// side of a position the evidence for a cut is on, which the cut count alone
/// cannot.
///
/// The entropies are bits over a byte alphabet and the strength their sum, so
/// the sums are held at [`SEAM_PLACES`].
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SeamProfile {
    /// Summed forward branching entropy, for the mean.
    pub fwd_sum: SeamSum,
    /// Summed backward branching entropy, for the mean.
    pub bwd_sum: SeamSum,
    /// Summed seam strength, for the mean.
    pub strength_sum: SeamSum,
    /// The strongest seam over the span.
    pub strength_max: f32,
    /// Tokens starting a segment.
    pub cuts: u32,
    /// Tokens folded.
    pub count: u32,
}

impl SeamProfile {
    /// Mean forward branching entropy, or `0.0` for an empty span.
    #[must_use]
    pub fn mean_fwd(&self) -> f32 {
        mean_of(self.fwd_sum.value(), self.count)
    }

    /// Mean backward branching entropy, or `0.0` for an empty span.
    #[must_use]
    pub fn mean_bwd(&self) -> f32 {
        mean_of(self.bwd_sum.value(), self.count)
    }

    /// Mean seam strength, or `0.0` for an empty span.
    #[must_use]
    pub fn mean_strength(&self) -> f32 {
        mean_of(self.strength_sum.value(), self.count)
    }

    /// Segment starts per token over the span: how finely it is cut.
    #[must_use]
    pub fn cut_density(&self) -> f32 {
        if self.count == 0 { 0.0 } else { self.cuts as f32 / self.count as f32 }
    }

    /// Which side the evidence for a cut is on: the mean forward reading
    /// less the mean backward one. Positive where what follows carries it.
    #[must_use]
    pub fn asymmetry(&self) -> f32 {
        self.mean_fwd() - self.mean_bwd()
    }
}

impl AxisProfile for SeamProfile {
    fn identity() -> Self {
        SeamProfile::default()
    }

    fn combine(&self, other: &Self) -> Self {
        SeamProfile {
            fwd_sum: self.fwd_sum.join(&other.fwd_sum),
            bwd_sum: self.bwd_sum.join(&other.bwd_sum),
            strength_sum: self.strength_sum.join(&other.strength_sum),
            strength_max: self.strength_max.max(other.strength_max),
            cuts: self.cuts + other.cuts,
            count: self.count + other.count,
        }
    }

    fn of_token(_idx: usize, tok: &Token, ctx: &AxisCtx<'_>) -> Self {
        let Some(f) = ctx.seam else {
            return SeamProfile { count: 1, ..SeamProfile::default() };
        };
        let at = tok.start();
        SeamProfile {
            fwd_sum: SeamSum::of(f.fwd_at(at)),
            bwd_sum: SeamSum::of(f.bwd_at(at)),
            strength_sum: SeamSum::of(f.strength_at(at)),
            strength_max: f.strength_at(at),
            cuts: u32::from(f.starts_segment(at)),
            count: 1,
        }
    }
}

/// The side of a unit the seam reads as the harder to predict, from the forward
/// and backward branching entropy at it: `1` ahead, where what follows is the
/// less predictable, `-1` behind, where what precedes is, and `0` even, where
/// the two are equal. The strict sign, with no margin: over five kinds of text
/// it reads logs turning at 0.63 to 0.65 of chance and data and wiki above it,
/// where a margin of a quarter bit or more moves most of a log's tokens to even.
#[must_use]
pub fn lean_of(forward: f32, backward: f32) -> i8 {
    if forward > backward {
        1
    } else if forward < backward {
        -1
    } else {
        0
    }
}

/// The lean of a span: how many of its units lean ahead, behind or neither
/// way ([`lean_of`]), and how often the lean turns from one unit to the next.
///
/// A turn is a property of a pair of adjacent units, so a span holds its own
/// turns and one more wherever its last lean meets the next span's first: the
/// two end leans are carried, as [`FlowProfile`] carries its directions, and
/// every other member is a count, so the same units give the same profile in
/// any grouping.
///
/// The lean reads at every rung of the ladder: at the byte rung each byte's
/// own entropies ([`LeanProfile::of_field`] over a byte field), at the token
/// rung each token's at its first byte ([`AxisProfile::of_token`]), and over
/// the units of any cut each unit's at its place in seam's field over their
/// symbols ([`crate::seam::analyze_symbols`]). Its counts are 64 bits wide, so
/// the byte rung of any input holds them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct LeanProfile {
    /// Units leaning ahead.
    pub ahead: u64,
    /// Units leaning behind.
    pub behind: u64,
    /// Units leaning neither way.
    pub even: u64,
    /// Adjacent units within the span whose leans differ.
    pub turns: u64,
    /// The lean of the first unit, for joining a span on the left.
    pub first: i8,
    /// The lean of the last unit, for joining a span on the right.
    pub last: i8,
}

impl LeanProfile {
    /// The profile of one unit leaning `lean`, as [`lean_of`] reads it.
    #[must_use]
    pub fn of_lean(lean: i8) -> LeanProfile {
        LeanProfile {
            ahead: u64::from(lean > 0),
            behind: u64::from(lean < 0),
            even: u64::from(lean == 0),
            turns: 0,
            first: lean,
            last: lean,
        }
    }

    /// The profile of the units at `from..to` of `field`: bytes where it is a
    /// byte field, the units of a cut where it is seam's field over their
    /// symbols. A place past the field reads both entropies as 0, so it leans
    /// neither way.
    #[must_use]
    pub fn of_field(field: &crate::seam::SeamField, from: usize, to: usize) -> LeanProfile {
        LeanProfile::of_entropies((from..to).map(|at| (true, field.fwd_at(at), field.bwd_at(at))))
    }

    /// The profile at the token rung of the significant tokens of `toks`, a
    /// lex of `bytes`, each read at its first byte of `field`, the seam field
    /// of `bytes`, as [`AxisProfile::of_token`] reads it.
    #[must_use]
    pub fn of_tokens(_bytes: &[u8], toks: &[Token], field: &crate::seam::SeamField) -> LeanProfile {
        LeanProfile::of_entropies(toks.iter().map(|t| (t.is_significant(), field.fwd_at(t.start()), field.bwd_at(t.start()))))
    }

    /// The profile of `units`, in order, each a unit's forward and backward
    /// entropy after whether it counts: one that does not is passed over, as
    /// though it were not there. Each unit's lean is read as [`lean_of`] reads
    /// it, and the counts and the end leans taken with no branch on a lean, so
    /// a stream whose leans turn often costs no more than one whose leans hold.
    fn of_entropies(units: impl Iterator<Item = (bool, f32, f32)>) -> LeanProfile {
        let mut count = LeanCount::default();
        for (counts, forward, backward) in units {
            count.add(counts, forward, backward);
        }
        count.finish()
    }

    /// [`LeanProfile::of_field`] over every unit of `field`, read across the
    /// cores: the units in four runs a core, each run's profile read on its
    /// own and the runs joined in order, which gives the same profile exactly.
    #[must_use]
    pub fn of_field_across_cores(field: &crate::seam::SeamField) -> LeanProfile {
        lean_across_cores(field.len, |lo, hi| LeanProfile::of_field(field, lo, hi))
    }

    /// [`LeanProfile::of_tokens`] read across the cores: the tokens in four
    /// runs a core, each run's profile read on its own and the runs joined in
    /// order, which gives the same profile exactly.
    #[must_use]
    pub fn of_tokens_across_cores(bytes: &[u8], toks: &[Token], field: &crate::seam::SeamField) -> LeanProfile {
        lean_across_cores(toks.len(), |lo, hi| LeanProfile::of_tokens(bytes, &toks[lo..hi], field))
    }

    /// The lean of `bytes` over `field`, their seam field, over the bytes and
    /// over the significant tokens of `toks`, the lex of `bytes`, as `trex seam`
    /// reads both: from [`LEAN_ACROSS_FROM`] bytes both are read across the cores,
    /// and below that in one walk, the same profiles either way. The lex is the one
    /// `field` was read over ([`crate::seam::analyze_lexed`]), so the lean lexes
    /// nothing.
    #[must_use]
    pub fn of_seam(bytes: &[u8], toks: &[Token], field: &crate::seam::SeamField) -> (LeanProfile, LeanProfile) {
        if bytes.len() < LEAN_ACROSS_FROM {
            return (LeanProfile::of_field(field, 0, field.len), LeanProfile::of_tokens(bytes, toks, field));
        }
        (LeanProfile::of_field_across_cores(field), LeanProfile::of_tokens_across_cores(bytes, toks, field))
    }

    /// How many units the span holds.
    #[must_use]
    pub fn units(&self) -> u64 {
        self.ahead + self.behind + self.even
    }

    /// How often the lean turns against how often it would if each unit
    /// leaned on its own with the span's shares: the turns over the steps
    /// times `1 - (ahead² + behind² + even²) / units²`, from the counts held
    /// whole and divided once. Under 1 the lean holds for runs; over 1 it
    /// alternates. `None` with fewer than two units, where the span leans one
    /// way only, so leans drawn on their own could not turn, and where a
    /// product passes 128 bits, which no span under 2^40 units reaches.
    #[must_use]
    pub fn persistence(&self) -> Option<f64> {
        let units = u128::from(self.units());
        if units < 2 {
            return None;
        }
        let squares = [self.ahead, self.behind, self.even].iter().map(|&c| u128::from(c) * u128::from(c)).sum::<u128>();
        let spread = units.checked_mul(units)?.checked_sub(squares)?;
        if spread == 0 {
            return None;
        }
        let over = u128::from(self.turns).checked_mul(units)?.checked_mul(units)?;
        let under = (units - 1).checked_mul(spread)?;
        Some(over as f64 / under as f64)
    }
}

/// A lean being counted unit by unit, in order, as [`LeanProfile::of_field`]
/// counts it: a walk that reads each unit's entropies for a purpose of its own,
/// as the seam field's boundary pass does, counts the lean in the same walk.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LeanCount {
    /// The counts so far.
    span: LeanProfile,
    /// Whether a unit that counts has been added.
    seen: bool,
}

impl LeanCount {
    /// Adds the unit whose forward and backward entropies are `forward` and
    /// `backward`, where it `counts`; one that does not is passed over, as
    /// though it were not there. The lean is read as [`lean_of`] reads it, and
    /// the counts and the end leans taken with no branch on it.
    #[inline]
    pub(crate) fn add(&mut self, counts: bool, forward: f32, backward: f32) {
        let span = &mut self.span;
        let lean = i8::from(forward > backward) - i8::from(forward < backward);
        let one = u64::from(counts);
        span.ahead += one & u64::from(lean > 0);
        span.behind += one & u64::from(lean < 0);
        span.even += one & u64::from(lean == 0);
        span.turns += one & u64::from(self.seen) & u64::from(lean != span.last);
        span.first = if counts && !self.seen { lean } else { span.first };
        span.last = if counts { lean } else { span.last };
        self.seen |= counts;
    }

    /// The profile of the units added.
    pub(crate) fn finish(self) -> LeanProfile {
        self.span
    }
}

/// The bytes from which [`LeanProfile::of_seam`] reads across the cores: the
/// size from which `trex seam` builds its seam field across them, so the lean
/// starts no pool the field has not started.
pub const LEAN_ACROSS_FROM: usize = 1 << 18;

/// `read(lo, hi)` over the units `0..n` in four runs a core, the runs read
/// across the cores and joined in order. Always split: a caller that reads a
/// short input in one walk calls `read` itself.
fn lean_across_cores(n: usize, read: impl Fn(usize, usize) -> LeanProfile + Sync) -> LeanProfile {
    if n == 0 {
        return LeanProfile::default();
    }
    let cores = crate::cores::count();
    let width = n.div_ceil(cores * 4).max(1);
    // A unit takes a nanosecond at the least.
    let parts = crate::filled::made_taking(n.div_ceil(width), width, |k| read(k * width, ((k + 1) * width).min(n)));
    parts.iter().fold(LeanProfile::default(), |whole, part| whole.combine(part))
}

impl AxisProfile for LeanProfile {
    fn identity() -> Self {
        LeanProfile::default()
    }

    fn combine(&self, other: &Self) -> Self {
        // An empty span has no end leans to join against, so it returns the
        // other side untouched. That is what makes `identity` a unit rather
        // than a span whose lean happens to be even.
        if self.units() == 0 {
            return *other;
        }
        if other.units() == 0 {
            return *self;
        }
        LeanProfile {
            ahead: self.ahead + other.ahead,
            behind: self.behind + other.behind,
            even: self.even + other.even,
            turns: self.turns + other.turns + u64::from(self.last != other.first),
            first: self.first,
            last: other.last,
        }
    }

    fn of_token(_idx: usize, tok: &Token, ctx: &AxisCtx<'_>) -> Self {
        let at = tok.start();
        match ctx.seam {
            Some(f) => LeanProfile::of_lean(lean_of(f.fwd_at(at), f.bwd_at(at))),
            None => LeanProfile::of_lean(0),
        }
    }
}

/// The dynamics axis. A span's reading is which way its signal was going, how
/// steadily, and how often it changed its mind.
///
/// The first profile here whose combine is not a plain sum. A reversal is a
/// property of a PAIR of adjacent tokens, so a span holds its own reversals
/// plus one more wherever its last direction meets the next span's first: the
/// standard count-adjacent-unequal-pairs monoid, which needs the two end
/// directions carried and nothing else. Splitting a span and folding the halves
/// would otherwise lose exactly the reversal at the join.
///
/// `momentum` needs no such carry. The field already counts persistence per
/// token, so a peak over the span is a maximum, and it reads back past the
/// span's start on purpose: persistence is a property of the position, not of
/// the window someone drew around it.
///
/// A slope has no bound, so its sum is held exactly.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct FlowProfile {
    /// Summed windowed slope, for the mean.
    pub slope_sum: ExactSum,
    /// Tokens whose trend is rising.
    pub rising: u32,
    /// Tokens whose trend is falling.
    pub falling: u32,
    /// Tokens whose trend is steady.
    pub steady: u32,
    /// The longest persistence any token in the span carries.
    pub momentum_max: u16,
    /// Direction changes between adjacent tokens within the span.
    pub reversals: u32,
    /// Direction of the first token, for joining a span on the left.
    pub first: i8,
    /// Direction of the last token, for joining a span on the right.
    pub last: i8,
    /// Tokens folded.
    pub count: u32,
}

impl FlowProfile {
    /// Mean slope, or `0.0` for an empty span.
    #[must_use]
    pub fn mean_slope(&self) -> f32 {
        mean_of(self.slope_sum.value(), self.count)
    }

    /// Net direction over the span: rising tokens less falling ones, over the
    /// tokens folded. `+1.0` all rising, `-1.0` all falling, `0.0` balanced.
    #[must_use]
    pub fn drift(&self) -> f32 {
        if self.count == 0 {
            return 0.0;
        }
        (self.rising as f32 - self.falling as f32) / self.count as f32
    }

    /// Reversals per token: how often the span changes its mind. A steady
    /// trend reads `0.0` however long it runs.
    #[must_use]
    pub fn volatility(&self) -> f32 {
        if self.count < 2 { 0.0 } else { self.reversals as f32 / (self.count - 1) as f32 }
    }
}

impl AxisProfile for FlowProfile {
    fn identity() -> Self {
        FlowProfile::default()
    }

    fn combine(&self, other: &Self) -> Self {
        // An empty span has no end directions to join against, so it returns
        // the other side untouched. That is what makes `identity` a unit here
        // rather than a span whose direction happens to be steady.
        if self.count == 0 {
            return other.clone();
        }
        if other.count == 0 {
            return self.clone();
        }
        FlowProfile {
            slope_sum: self.slope_sum.join(&other.slope_sum),
            rising: self.rising + other.rising,
            falling: self.falling + other.falling,
            steady: self.steady + other.steady,
            momentum_max: self.momentum_max.max(other.momentum_max),
            reversals: self.reversals + other.reversals + u32::from(self.last != other.first),
            first: self.first,
            last: other.last,
            count: self.count + other.count,
        }
    }

    fn of_token(_idx: usize, tok: &Token, ctx: &AxisCtx<'_>) -> Self {
        let Some((f, tokens)) = ctx.flow else {
            return FlowProfile { count: 1, ..FlowProfile::default() };
        };
        let at = tok.start();
        let dir = f.direction_at(tokens, at);
        FlowProfile {
            slope_sum: ExactSum::of(f.slope_at(tokens, at)),
            rising: u32::from(dir > 0),
            falling: u32::from(dir < 0),
            steady: u32::from(dir == 0),
            momentum_max: f.momentum_at(tokens, at),
            reversals: 0,
            first: dir,
            last: dir,
            count: 1,
        }
    }
}

/// The recurrence axis. A span's recurrence is how many of its tokens are
/// first sightings and how many return.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct EchoProfile {
    /// Tokens appearing for the first time in the document.
    pub novel: u32,
    /// Tokens whose content recurs elsewhere.
    pub echoed: u32,
    /// Tokens folded.
    pub count: u32,
}

impl AxisProfile for EchoProfile {
    fn identity() -> Self {
        EchoProfile::default()
    }

    fn combine(&self, other: &Self) -> Self {
        EchoProfile {
            novel: self.novel + other.novel,
            echoed: self.echoed + other.echoed,
            count: self.count + other.count,
        }
    }

    fn of_token(idx: usize, _tok: &Token, ctx: &AxisCtx<'_>) -> Self {
        let frame = ctx.echo.and_then(|f| f.frames.get(idx));
        EchoProfile {
            novel: u32::from(frame.is_some_and(crate::echo::EchoFrame::novel)),
            echoed: u32::from(frame.is_some_and(crate::echo::EchoFrame::echoed)),
            count: 1,
        }
    }
}

/// A [`MagnitudeProfile`] finished: its readings as `f32`, each from its exact
/// sums rounded once, with nothing left to join. A field that keeps a fold for
/// every token keeps this, 20 bytes where the profile takes 104.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MagnitudeReading {
    mean: f32,
    std_dev: f32,
    energy: f32,
    /// Largest magnitude in the span.
    pub max: f32,
    /// Tokens folded.
    pub count: u32,
}

impl MagnitudeProfile {
    /// This span's readings, finished. Each reads what the profile's method of
    /// that name reads.
    #[must_use]
    pub fn finish(&self) -> MagnitudeReading {
        MagnitudeReading { mean: self.mean(), std_dev: self.std_dev(), energy: self.energy(), max: self.max, count: self.count }
    }
}

impl MagnitudeReading {
    /// Mean magnitude, or `0.0` for an empty span.
    #[must_use]
    pub fn mean(&self) -> f32 {
        self.mean
    }

    /// Standard deviation of the magnitudes, or `0.0` for an empty span.
    #[must_use]
    pub fn std_dev(&self) -> f32 {
        self.std_dev
    }

    /// The energy of the span, the sum of its squared magnitudes.
    #[must_use]
    pub fn energy(&self) -> f32 {
        self.energy
    }

}

impl MagnitudeProfile {
    /// Take in one token's reading, as combining with that token's profile on
    /// the right would: its mean is the token's one value.
    pub(crate) fn take_in(&mut self, token: &MagnitudeReading) {
        self.sum.add(token.mean);
        self.sumsq.add_square(token.mean);
        self.max = self.max.max(token.max);
        self.count += token.count;
    }
}

/// A [`SpectralProfile`] finished: 16 bytes where the profile takes 48.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpectralReading {
    mean_entropy: f32,
    /// Tokens folded.
    pub count: u32,
    /// Dominant byte-period of the strongest-periodicity token.
    pub period: u16,
    /// That token's periodicity strength.
    pub period_strength: f32,
}

impl SpectralProfile {
    /// This span's readings, finished. Each reads what the profile's method of
    /// that name reads.
    #[must_use]
    pub fn finish(&self) -> SpectralReading {
        SpectralReading {
            mean_entropy: self.mean_entropy(),
            count: self.count,
            period: self.period,
            period_strength: self.period_strength,
        }
    }
}

impl SpectralReading {
    /// Mean pooled entropy, or `0.0` for an empty span.
    #[must_use]
    pub fn mean_entropy(&self) -> f32 {
        self.mean_entropy
    }

}

impl SpectralProfile {
    /// Take in one token's reading, as combining with that token's profile on
    /// the right would.
    pub(crate) fn take_in(&mut self, token: &SpectralReading) {
        self.entropy_sum.add(token.mean_entropy);
        self.count += token.count;
        if token.period_strength > self.period_strength {
            self.period = token.period;
            self.period_strength = token.period_strength;
        }
    }
}

/// An [`ObservationProfile`] finished: 28 bytes where the profile takes 144.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObservationReading {
    mean_causal: f32,
    mean_anticausal: f32,
    mean_centered: f32,
    mean_disagreement: f32,
    /// The largest observer-dependence over the span.
    pub disagreement_max: f32,
    /// Tokens spanning a contested point.
    pub contested: u32,
    /// Tokens folded.
    pub count: u32,
}

impl ObservationProfile {
    /// This span's readings, finished. Each reads what the profile's method of
    /// that name reads.
    #[must_use]
    pub fn finish(&self) -> ObservationReading {
        ObservationReading {
            mean_causal: self.mean_causal(),
            mean_anticausal: self.mean_anticausal(),
            mean_centered: self.mean_centered(),
            mean_disagreement: self.mean_disagreement(),
            disagreement_max: self.disagreement_max,
            contested: self.contested,
            count: self.count,
        }
    }
}

impl ObservationReading {
    /// Mean past-only reading, or `0.0` for an empty span.
    #[must_use]
    pub fn mean_causal(&self) -> f32 {
        self.mean_causal
    }

    /// Mean future-only reading, or `0.0` for an empty span.
    #[must_use]
    pub fn mean_anticausal(&self) -> f32 {
        self.mean_anticausal
    }

    /// Mean centered reading, or `0.0` for an empty span.
    #[must_use]
    pub fn mean_centered(&self) -> f32 {
        self.mean_centered
    }

    /// Mean observer-dependence, or `0.0` for an empty span.
    #[must_use]
    pub fn mean_disagreement(&self) -> f32 {
        self.mean_disagreement
    }

    /// How far the future revises the past over this span: the mean
    /// future-only reading less the mean past-only one.
    #[must_use]
    pub fn revision(&self) -> f32 {
        self.mean_anticausal - self.mean_causal
    }

}

impl ObservationProfile {
    /// Take in one token's reading, as combining with that token's profile on
    /// the right would.
    pub(crate) fn take_in(&mut self, token: &ObservationReading) {
        self.causal_sum.add(token.mean_causal);
        self.anticausal_sum.add(token.mean_anticausal);
        self.centered_sum.add(token.mean_centered);
        self.disagreement_sum.add(token.mean_disagreement);
        self.disagreement_max = self.disagreement_max.max(token.disagreement_max);
        self.contested += token.contested;
        self.count += token.count;
    }
}

/// A [`SeamProfile`] finished: 24 bytes where the profile takes 112.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeamReading {
    mean_fwd: f32,
    mean_bwd: f32,
    mean_strength: f32,
    /// The strongest seam over the span.
    pub strength_max: f32,
    /// Tokens starting a segment.
    pub cuts: u32,
    /// Tokens folded.
    pub count: u32,
}

impl SeamProfile {
    /// This span's readings, finished. Each reads what the profile's method of
    /// that name reads.
    #[must_use]
    pub fn finish(&self) -> SeamReading {
        SeamReading {
            mean_fwd: self.mean_fwd(),
            mean_bwd: self.mean_bwd(),
            mean_strength: self.mean_strength(),
            strength_max: self.strength_max,
            cuts: self.cuts,
            count: self.count,
        }
    }
}

impl SeamReading {
    /// Mean forward branching entropy, or `0.0` for an empty span.
    #[must_use]
    pub fn mean_fwd(&self) -> f32 {
        self.mean_fwd
    }

    /// Mean backward branching entropy, or `0.0` for an empty span.
    #[must_use]
    pub fn mean_bwd(&self) -> f32 {
        self.mean_bwd
    }

    /// Mean seam strength, or `0.0` for an empty span.
    #[must_use]
    pub fn mean_strength(&self) -> f32 {
        self.mean_strength
    }

    /// Segment starts per token over the span: how finely it is cut.
    #[must_use]
    pub fn cut_density(&self) -> f32 {
        if self.count == 0 { 0.0 } else { self.cuts as f32 / self.count as f32 }
    }

    /// Which side the evidence for a cut is on: the mean forward reading
    /// less the mean backward one.
    #[must_use]
    pub fn asymmetry(&self) -> f32 {
        self.mean_fwd - self.mean_bwd
    }

}

impl SeamProfile {
    /// Take in one token's reading, as combining with that token's profile on
    /// the right would.
    pub(crate) fn take_in(&mut self, token: &SeamReading) {
        self.fwd_sum.add(token.mean_fwd);
        self.bwd_sum.add(token.mean_bwd);
        self.strength_sum.add(token.mean_strength);
        self.strength_max = self.strength_max.max(token.strength_max);
        self.cuts += token.cuts;
        self.count += token.count;
    }
}

/// A [`FlowProfile`] finished: 28 bytes where the profile takes 72.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlowReading {
    mean_slope: f32,
    /// Tokens whose trend is rising.
    pub rising: u32,
    /// Tokens whose trend is falling.
    pub falling: u32,
    /// Tokens whose trend is steady.
    pub steady: u32,
    /// The longest persistence any token in the span carries.
    pub momentum_max: u16,
    /// Direction changes between adjacent tokens within the span.
    pub reversals: u32,
    /// Direction of the first token.
    pub first: i8,
    /// Direction of the last token.
    pub last: i8,
    /// Tokens folded.
    pub count: u32,
}

impl FlowProfile {
    /// This span's readings, finished. Each reads what the profile's method of
    /// that name reads.
    #[must_use]
    pub fn finish(&self) -> FlowReading {
        FlowReading {
            mean_slope: self.mean_slope(),
            rising: self.rising,
            falling: self.falling,
            steady: self.steady,
            momentum_max: self.momentum_max,
            reversals: self.reversals,
            first: self.first,
            last: self.last,
            count: self.count,
        }
    }
}

impl FlowReading {
    /// Mean slope, or `0.0` for an empty span.
    #[must_use]
    pub fn mean_slope(&self) -> f32 {
        self.mean_slope
    }

    /// Net direction over the span: rising tokens less falling ones, over the
    /// tokens folded.
    #[must_use]
    pub fn drift(&self) -> f32 {
        if self.count == 0 {
            return 0.0;
        }
        (self.rising as f32 - self.falling as f32) / self.count as f32
    }

    /// Reversals per token: how often the span changes its mind.
    #[must_use]
    pub fn volatility(&self) -> f32 {
        if self.count < 2 { 0.0 } else { self.reversals as f32 / (self.count - 1) as f32 }
    }

}

impl FlowProfile {
    /// Take in one token's reading, as combining with that token's profile on
    /// the right would: an empty span has no last direction to join against.
    pub(crate) fn take_in(&mut self, token: &FlowReading) {
        self.reversals += token.reversals + u32::from(self.count > 0 && self.last != token.first);
        if self.count == 0 {
            self.first = token.first;
        }
        self.slope_sum.add(token.mean_slope);
        self.rising += token.rising;
        self.falling += token.falling;
        self.steady += token.steady;
        self.momentum_max = self.momentum_max.max(token.momentum_max);
        self.last = token.last;
        self.count += token.count;
    }
}

/// Every axis at once, itself a monoid: combining two bundles combines each
/// axis independently, so a bundle folds up the tower exactly as one axis does.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    /// Scale.
    pub magnitude: MagnitudeProfile,
    /// Structural load.
    pub stress: StressProfile,
    /// Structural form.
    pub shape: ShapeProfile,
    /// Temporal texture.
    pub spectral: SpectralProfile,
    /// Recurrence.
    pub echo: EchoProfile,
    /// Vantage.
    pub observation: ObservationProfile,
    /// Segmentation. With `observation`, one of the two members whose reading
    /// carries what is ahead as well as what came before.
    pub seam: SeamProfile,
    /// Dynamics.
    pub flow: FlowProfile,
}

impl Profile {
    /// Kinetic energy: `sum(m^2)` over the span, the intensity of the values
    /// passing through it. This is [`MagnitudeProfile::energy`] under the name
    /// [`crate::action`] gives it.
    #[must_use]
    pub fn kinetic(&self) -> f32 {
        self.magnitude.energy()
    }

    /// Potential energy: the summed bracket depth over the span, the work owed
    /// to close what is open. This is [`StressProfile::sum_depth`] under the
    /// name [`crate::action`] gives it.
    #[must_use]
    pub fn potential(&self) -> f32 {
        self.stress.sum_depth as f32
    }

    /// The Lagrangian, `T - V`.
    ///
    /// The action axis needs no profile of its own: both of its conjugate
    /// energies are already members here, so a span's action is a reading of
    /// this bundle rather than a sixth monoid to fold. It is exposed at every
    /// rung the bundle reaches for the same reason - the tower carries the two
    /// halves, so it carries their difference.
    #[must_use]
    pub fn lagrangian(&self) -> f32 {
        self.kinetic() - self.potential()
    }

    /// Total energy, `T + V`. Grows with nesting rather than staying
    /// invariant, so it reads how deeply a span is nested as much as what it
    /// holds.
    #[must_use]
    pub fn total_energy(&self) -> f32 {
        self.kinetic() + self.potential()
    }
}

impl AxisProfile for Profile {
    fn identity() -> Self {
        Profile {
            magnitude: MagnitudeProfile::identity(),
            stress: StressProfile::identity(),
            shape: ShapeProfile::identity(),
            spectral: SpectralProfile::identity(),
            echo: EchoProfile::identity(),
            observation: ObservationProfile::identity(),
            seam: SeamProfile::identity(),
            flow: FlowProfile::identity(),
        }
    }

    fn combine(&self, other: &Self) -> Self {
        Profile {
            magnitude: self.magnitude.combine(&other.magnitude),
            stress: self.stress.combine(&other.stress),
            shape: self.shape.combine(&other.shape),
            spectral: self.spectral.combine(&other.spectral),
            echo: self.echo.combine(&other.echo),
            observation: self.observation.combine(&other.observation),
            seam: self.seam.combine(&other.seam),
            flow: self.flow.combine(&other.flow),
        }
    }

    fn absorb(&mut self, other: &Self) {
        self.magnitude.absorb(&other.magnitude);
        self.stress.absorb(&other.stress);
        self.shape.absorb(&other.shape);
        self.spectral.absorb(&other.spectral);
        self.echo.absorb(&other.echo);
        self.observation.absorb(&other.observation);
        self.seam.absorb(&other.seam);
        self.flow.absorb(&other.flow);
    }

    fn of_token(idx: usize, tok: &Token, ctx: &AxisCtx<'_>) -> Self {
        Profile {
            magnitude: MagnitudeProfile::of_token(idx, tok, ctx),
            stress: StressProfile::of_token(idx, tok, ctx),
            shape: ShapeProfile::of_token(idx, tok, ctx),
            spectral: SpectralProfile::of_token(idx, tok, ctx),
            echo: EchoProfile::of_token(idx, tok, ctx),
            observation: ObservationProfile::of_token(idx, tok, ctx),
            seam: SeamProfile::of_token(idx, tok, ctx),
            flow: FlowProfile::of_token(idx, tok, ctx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::token::TokenKind;

    fn toks(s: &str) -> Vec<Token> {
        crate::lexer::lex(s.as_bytes())
    }

    /// The monoid laws, checked against three real readings per axis so an
    /// implementation cannot pass by being constant.
    fn assert_monoid<P: AxisProfile>(a: &P, b: &P, c: &P) {
        assert_eq!(P::identity().combine(a), *a, "left identity");
        assert_eq!(a.combine(&P::identity()), *a, "right identity");
        assert_eq!(
            a.combine(b).combine(c),
            a.combine(&b.combine(c)),
            "associativity"
        );
        let mut grown = a.clone();
        grown.absorb(b);
        grown.absorb(c);
        assert_eq!(grown, a.combine(b).combine(c), "combined in place");
        grown.absorb(&P::identity());
        assert_eq!(grown, a.combine(b).combine(c), "the identity combined in place");
    }

    #[test]
    fn every_axis_is_a_monoid() {
        let bytes = b"alpha 12 (beta 3456) gamma alpha";
        let tk = crate::lexer::lex(bytes);
        let stress = crate::stress::analyze(&tk, bytes);
        let spectral = crate::spectral::analyze(bytes);
        let echo = crate::echo::analyze(&tk, bytes);
        let observation = crate::observation::analyze(bytes);
        let seam = crate::seam::analyze(bytes);
        let flow = crate::flow::analyze(&tk, bytes, crate::flow::Signal::Magnitude);
        let ctx = AxisCtx {
            bytes,
            spectral: Some(&spectral),
            stress: Some((&stress, &tk)),
            echo: Some(&echo),
            observation: Some(&observation),
            seam: Some(&seam),
            flow: Some((&flow, &tk)),
            pixel: None,
            code: None,
            selfref: None,
            copies: None,
            surprisal: None,
            clock: None,
            siblings: None,
            records: None,
            memory: None,
        };
        let sig: Vec<(usize, &Token)> =
            tk.iter().enumerate().filter(|(_, t)| t.is_significant()).collect();
        assert!(sig.len() >= 3, "need three readings to test associativity");
        let (i0, t0) = sig[0];
        let (i1, t1) = sig[1];
        let (i2, t2) = sig[2];

        assert_monoid(
            &MagnitudeProfile::of_token(i0, t0, &ctx),
            &MagnitudeProfile::of_token(i1, t1, &ctx),
            &MagnitudeProfile::of_token(i2, t2, &ctx),
        );
        assert_monoid(
            &StressProfile::of_token(i0, t0, &ctx),
            &StressProfile::of_token(i1, t1, &ctx),
            &StressProfile::of_token(i2, t2, &ctx),
        );
        assert_monoid(
            &ShapeProfile::of_token(i0, t0, &ctx),
            &ShapeProfile::of_token(i1, t1, &ctx),
            &ShapeProfile::of_token(i2, t2, &ctx),
        );
        assert_monoid(
            &SpectralProfile::of_token(i0, t0, &ctx),
            &SpectralProfile::of_token(i1, t1, &ctx),
            &SpectralProfile::of_token(i2, t2, &ctx),
        );
        assert_monoid(
            &EchoProfile::of_token(i0, t0, &ctx),
            &EchoProfile::of_token(i1, t1, &ctx),
            &EchoProfile::of_token(i2, t2, &ctx),
        );
        assert_monoid(
            &ObservationProfile::of_token(i0, t0, &ctx),
            &ObservationProfile::of_token(i1, t1, &ctx),
            &ObservationProfile::of_token(i2, t2, &ctx),
        );
        assert_monoid(
            &SeamProfile::of_token(i0, t0, &ctx),
            &SeamProfile::of_token(i1, t1, &ctx),
            &SeamProfile::of_token(i2, t2, &ctx),
        );
        assert_monoid(
            &FlowProfile::of_token(i0, t0, &ctx),
            &FlowProfile::of_token(i1, t1, &ctx),
            &FlowProfile::of_token(i2, t2, &ctx),
        );
        assert_monoid(
            &Profile::of_token(i0, t0, &ctx),
            &Profile::of_token(i1, t1, &ctx),
            &Profile::of_token(i2, t2, &ctx),
        );
    }

    /// The vantage axis is the one that reads ahead, so what it must carry up
    /// the tower is that a span's future-only reading survives the fold. A
    /// document whose second half is a different regime has the two vantages
    /// disagreeing across the join, and the folded reading has to show it.
    #[test]
    fn the_forward_reading_survives_the_fold() {
        let mut src = String::new();
        for i in 0..40 {
            src.push_str(&format!("let value_{i} = {} ;\n", i * 37));
        }
        for i in 0..40 {
            src.push_str(&format!("the quiet meadow held its breath for the {i}th time\n"));
        }
        let bytes = src.as_bytes();
        let tk = crate::lexer::lex(bytes);
        let observation = crate::observation::analyze(bytes);
        let seam = crate::seam::analyze(bytes);
        let ctx =
            AxisCtx { observation: Some(&observation), seam: Some(&seam), ..AxisCtx::new(bytes) };

        let whole: ObservationProfile = fold_tokens(0, &tk, &ctx);
        assert!(whole.count > 0, "the document has tokens");
        assert!(
            whole.anticausal_sum.value() > 0.0,
            "the future-only vantage reached the fold, not just the past-only one"
        );
        // The segmentation axis reads both ways too, so its forward half has to
        // arrive as well rather than folding to a column of zeros.
        let seams: SeamProfile = fold_tokens(0, &tk, &ctx);
        assert!(seams.fwd_sum.value() > 0.0, "the boundary-after signal reached the fold");
        assert!(seams.cuts > 0, "the document is cut somewhere");

        // Folding halves separately must give the whole, which is the law that
        // lets the reading be asked for a grain up. Every member is a count, a
        // peak or a sum held in integers, so the halves join to the whole
        // exactly.
        let mid = tk.len() / 2;
        let left: ObservationProfile = fold_tokens(0, &tk[..mid], &ctx);
        let right: ObservationProfile = fold_tokens(mid, &tk[mid..], &ctx);
        assert_eq!(left.combine(&right), whole, "the halves join to the whole");
        let left: SeamProfile = fold_tokens(0, &tk[..mid], &ctx);
        let right: SeamProfile = fold_tokens(mid, &tk[mid..], &ctx);
        assert_eq!(left.combine(&right), seams, "the halves join to the whole");
    }

    /// Every member of every profile is a count, a peak, a sequence or a sum
    /// held in integers, so a span's profile is the same however its tokens
    /// are grouped: folded in order, joined from halves cut at any token, or
    /// joined in pairs up a tree.
    #[test]
    fn every_profile_is_the_same_in_any_grouping_of_its_tokens() {
        let mut src = String::new();
        for i in 0..30 {
            src.push_str(&format!("let value_{i} = {} ; f({}, [{}]) // the {i}th line\n", i * 37, 10u64.pow(i % 12), i * i));
        }
        for i in 0..30 {
            src.push_str(&format!("the quiet meadow held its breath for the {i}th time, 3.{i}e{}\n", i * 3));
        }
        let bytes = src.as_bytes();
        let tk = crate::lexer::lex(bytes);
        let stress = crate::stress::analyze(&tk, bytes);
        let spectral = crate::spectral::analyze(bytes);
        let echo = crate::echo::analyze(&tk, bytes);
        let observation = crate::observation::analyze(bytes);
        let seam = crate::seam::analyze(bytes);
        let flow = crate::flow::analyze(&tk, bytes, crate::flow::Signal::Magnitude);
        let ctx = AxisCtx {
            bytes,
            spectral: Some(&spectral),
            stress: Some((&stress, &tk)),
            echo: Some(&echo),
            observation: Some(&observation),
            seam: Some(&seam),
            flow: Some((&flow, &tk)),
            pixel: None,
            code: None,
            selfref: None,
            copies: None,
            surprisal: None,
            clock: None,
            siblings: None,
            records: None,
            memory: None,
        };
        let whole: Profile = fold_tokens(0, &tk, &ctx);
        assert!(whole.magnitude.energy() > 0.0 && whole.spectral.mean_entropy() > 0.0, "the readings are not empty");
        assert!(whole.observation.mean_disagreement() > 0.0 && whole.flow.mean_slope() != 0.0, "the readings are not empty");
        for mid in (1..tk.len()).step_by(7) {
            let left: Profile = fold_tokens(0, &tk[..mid], &ctx);
            let right: Profile = fold_tokens(mid, &tk[mid..], &ctx);
            assert_eq!(left.combine(&right), whole, "halves cut at token {mid}");
        }
        let mut level: Vec<Profile> = tk.iter().enumerate().map(|(i, t)| Profile::of_token(i, t, &ctx)).collect();
        while level.len() > 1 {
            level = level.chunks(2).map(|pair| pair[1..].iter().fold(pair[0].clone(), |sum, next| sum.combine(next))).collect();
        }
        assert_eq!(level[0], whole, "joined in pairs up a tree");
    }

    /// Each unit's reading, made in one walk over the tokens with the units
    /// inside it joined in as they close, is the fold of the unit's own tokens
    /// read on their own: over the units of a lexed text, and over units
    /// nested three deep. The readings of units that do not nest, kept in a
    /// pyramid, give any run of them as the join of the run's readings.
    #[test]
    fn a_units_reading_is_the_fold_of_its_own_tokens() {
        use crate::supertoken::{Role, SuperToken};
        let mut src = String::new();
        for i in 0..30 {
            src.push_str(&format!("let value_{i} = {} ; f(g({}), [{}]) // the {i}th line\n", i * 37, 10u64.pow(i % 12), i * i));
        }
        let bytes = src.as_bytes();
        let tk = crate::lexer::lex(bytes);
        let stress = crate::stress::analyze(&tk, bytes);
        let spectral = crate::spectral::analyze(bytes);
        let echo = crate::echo::analyze(&tk, bytes);
        let observation = crate::observation::analyze(bytes);
        let seam = crate::seam::analyze(bytes);
        let flow = crate::flow::analyze(&tk, bytes, crate::flow::Signal::Magnitude);
        let ctx = AxisCtx {
            spectral: Some(&spectral),
            stress: Some((&stress, &tk)),
            echo: Some(&echo),
            observation: Some(&observation),
            seam: Some(&seam),
            flow: Some((&flow, &tk)),
            ..AxisCtx::new(bytes)
        };
        // Each unit read in the one walk against its tokens read on their own:
        // those starting at or past its start and ending at or before its end,
        // each under its own index.
        fn each_unit_reads_its_own_tokens<P: AxisProfile>(units: &[SuperToken], tk: &[Token], ctx: &AxisCtx<'_>, name: &str) {
            let read: Vec<P> = fold_units(units, tk, ctx);
            for (k, u) in units.iter().enumerate() {
                let lo = tk.partition_point(|t| t.start() < u.start);
                let hi = lo + tk[lo..].partition_point(|t| t.end() <= u.end);
                assert_eq!(read[k], fold_tokens::<P>(lo, &tk[lo..hi], ctx), "{name}: unit {k} at {}..{}, depth {}", u.start, u.end, u.depth);
            }
        }
        let references = crate::selfref::analyze(&tk, bytes);
        let copies = crate::redundancy::copies(bytes).expect("fewer than 4 GiB");
        let surprisal = crate::surprisal::surprisal(bytes).expect("fewer than 4 GiB");
        let bare = AxisCtx::new(bytes);
        let with_references = AxisCtx { selfref: Some(&references), ..bare };
        let with_copies = AxisCtx { copies: Some(&copies), ..bare };
        let with_surprisal = AxisCtx { surprisal: Some(&surprisal), ..bare };
        let every_reading = |units: &[SuperToken]| {
            each_unit_reads_its_own_tokens::<Profile>(units, &tk, &ctx, "profile");
            each_unit_reads_its_own_tokens::<ShapeProfile>(units, &tk, &bare, "shape");
            each_unit_reads_its_own_tokens::<crate::selfref::SelfRefProfile>(units, &tk, &with_references, "references");
            each_unit_reads_its_own_tokens::<crate::numbers::NumberProfile>(units, &tk, &bare, "numbers");
            each_unit_reads_its_own_tokens::<crate::nesting::IndentProfile>(units, &tk, &bare, "indentation");
            each_unit_reads_its_own_tokens::<crate::nesting::BracketProfile>(units, &tk, &bare, "brackets");
            each_unit_reads_its_own_tokens::<crate::redundancy::CopyProfile>(units, &tk, &with_copies, "copies");
            each_unit_reads_its_own_tokens::<crate::surprisal::SurprisalProfile>(units, &tk, &with_surprisal, "surprisal");
        };
        let units = crate::supertoken::supertokens_from(&tk, bytes);
        assert!(units.len() > 60, "the text has units: {}", units.len());
        every_reading(&units);
        // The whole text, each line inside it, and each line's first token
        // inside the line.
        let unit = |start: usize, end: usize, depth: u64| SuperToken { start, end, depth, role: Role::Plain };
        let mut nested = vec![unit(0, bytes.len(), 0)];
        let mut lines = Vec::new();
        let mut at = 0usize;
        for line in src.lines() {
            let first = tk.partition_point(|t| t.start() < at);
            nested.push(unit(at, at + line.len(), 1));
            nested.push(unit(tk[first].start(), tk[first].end(), 2));
            lines.push(unit(at, at + line.len(), 1));
            at += line.len() + 1;
        }
        every_reading(&nested);
        let magnitudes: Vec<MagnitudeProfile> = fold_units(&lines, &tk, &ctx);
        let pyramid = crate::lattice::Pyramid::over(magnitudes.clone());
        for lo in 0..lines.len() {
            for hi in lo + 1..=lines.len() {
                assert_eq!(pyramid.run(lo, hi), fold_profiles(&magnitudes[lo..hi]), "lines {lo}..{hi}");
            }
        }
    }

    /// The tiles' readings made across the cores are the ones one walk makes,
    /// over texts of no token, of one, of a long bracket, and of thousands of
    /// lines, for a reading of a fixed size, of a sequence and of a table.
    #[test]
    fn tiles_read_across_the_cores_are_the_ones_one_walk_reads() {
        let lines: String = (0..7_000usize).map(|i| format!("let value_{i} = {} ; f(g({}), [{}]) // line {i}\n", i * 37, i % 12, i * i)).collect();
        let bracket = format!("[{}]", "1, ".repeat(9_000));
        for text in ["", "x", " \n\t", "a = 1;", bracket.as_str(), lines.as_str()] {
            let bytes = text.as_bytes();
            let toks = crate::lexer::lex(bytes);
            let units = crate::supertoken::supertokens_from(&toks, bytes);
            let records = crate::record_orbit::RecordField::new(bytes, &toks, crate::orbit::OrbitGroup::Identity, &crate::ShapeSet::new());
            let ctx = AxisCtx { records: Some(&records), ..AxisCtx::new(bytes) };
            fn same<P: AxisProfile + Send>(units: &[crate::supertoken::SuperToken], toks: &[Token], len: usize, ctx: &AxisCtx<'_>) {
                let one: Vec<P> = fold_tiles(units, toks, len, ctx);
                assert_eq!(tiles_in_runs(units, toks, len, |reading: &mut P, i, t| reading.absorb(&P::of_token(i, t, ctx))), one, "{len} bytes");
                assert_eq!(fold_tiles_across_cores::<P>(units, toks, len, ctx), one, "{len} bytes");
            }
            same::<MagnitudeProfile>(&units, &toks, bytes.len(), &ctx);
            same::<ShapeProfile>(&units, &toks, bytes.len(), &ctx);
            same::<crate::nesting::BracketProfile>(&units, &toks, bytes.len(), &ctx);
            same::<crate::record_orbit::RecordOrbits>(&units, &toks, bytes.len(), &ctx);
        }
        assert!(crate::lexer::lex(lines.as_bytes()).len() > TILES_ACROSS_FROM, "the lines are read across the cores");
    }

    /// A finished reading reads what its profile's methods read, and taking in
    /// a token's reading is combining with that token's profile, bit for bit.
    #[test]
    fn a_finished_reading_reads_what_its_profile_reads() {
        let mut src = String::new();
        for i in 0..40 {
            src.push_str(&format!("let value_{i} = {} ; f({}, [{}]) // the {i}th line\n", i * 37, 10u64.pow(i % 12), i * i));
        }
        let bytes = src.as_bytes();
        let tk = crate::lexer::lex(bytes);
        let stress = crate::stress::analyze(&tk, bytes);
        let spectral = crate::spectral::analyze(bytes);
        let echo = crate::echo::analyze(&tk, bytes);
        let observation = crate::observation::analyze(bytes);
        let seam = crate::seam::analyze(bytes);
        let flow = crate::flow::analyze(&tk, bytes, crate::flow::Signal::Magnitude);
        let ctx = AxisCtx {
            bytes,
            spectral: Some(&spectral),
            stress: Some((&stress, &tk)),
            echo: Some(&echo),
            observation: Some(&observation),
            seam: Some(&seam),
            flow: Some((&flow, &tk)),
            pixel: None,
            code: None,
            selfref: None,
            copies: None,
            surprisal: None,
            clock: None,
            siblings: None,
            records: None,
            memory: None,
        };
        let mut checked = 0usize;
        let mut rolled: (MagnitudeProfile, SpectralProfile, ObservationProfile, SeamProfile, FlowProfile) = (
            MagnitudeProfile::identity(),
            SpectralProfile::identity(),
            ObservationProfile::identity(),
            SeamProfile::identity(),
            FlowProfile::identity(),
        );
        for (i, t) in tk.iter().enumerate() {
            let m = MagnitudeProfile::of_token(i, t, &ctx);
            let joined = rolled.0.combine(&m);
            rolled.0.take_in(&m.finish());
            assert_eq!(rolled.0, joined, "token {i}");
            let s = SpectralProfile::of_token(i, t, &ctx);
            let joined = rolled.1.combine(&s);
            rolled.1.take_in(&s.finish());
            assert_eq!(rolled.1, joined, "token {i}");
            let o = ObservationProfile::of_token(i, t, &ctx);
            let joined = rolled.2.combine(&o);
            rolled.2.take_in(&o.finish());
            assert_eq!(rolled.2, joined, "token {i}");
            let e = SeamProfile::of_token(i, t, &ctx);
            let joined = rolled.3.combine(&e);
            rolled.3.take_in(&e.finish());
            assert_eq!(rolled.3, joined, "token {i}");
            let f = FlowProfile::of_token(i, t, &ctx);
            let joined = rolled.4.combine(&f);
            rolled.4.take_in(&f.finish());
            assert_eq!(rolled.4, joined, "token {i}");
            checked += 1;
        }
        assert!(checked > 100, "enough tokens to read");
        let whole: Profile = fold_tokens(0, &tk, &ctx);
        let m = whole.magnitude.finish();
        assert_eq!((m.mean(), m.std_dev(), m.energy()), (whole.magnitude.mean(), whole.magnitude.std_dev(), whole.magnitude.energy()));
        assert_eq!(whole.spectral.finish().mean_entropy(), whole.spectral.mean_entropy());
        let o = whole.observation.finish();
        assert_eq!(
            (o.mean_causal(), o.mean_anticausal(), o.mean_centered(), o.mean_disagreement(), o.revision()),
            (
                whole.observation.mean_causal(),
                whole.observation.mean_anticausal(),
                whole.observation.mean_centered(),
                whole.observation.mean_disagreement(),
                whole.observation.revision()
            )
        );
        let e = whole.seam.finish();
        assert_eq!(
            (e.mean_fwd(), e.mean_bwd(), e.mean_strength(), e.cut_density(), e.asymmetry()),
            (
                whole.seam.mean_fwd(),
                whole.seam.mean_bwd(),
                whole.seam.mean_strength(),
                whole.seam.cut_density(),
                whole.seam.asymmetry()
            )
        );
        let f = whole.flow.finish();
        assert_eq!(
            (f.mean_slope(), f.drift(), f.volatility()),
            (whole.flow.mean_slope(), whole.flow.drift(), whole.flow.volatility())
        );
        let empty = <MagnitudeProfile as AxisProfile>::identity().finish();
        assert_eq!((empty.mean(), empty.std_dev(), empty.count), (0.0, 0.0, 0));
    }

    /// A reversal belongs to a PAIR of adjacent tokens, so it is the one
    /// reading here that a split can destroy: cut a span at the turn and each
    /// half sees a trend that never changes. The fold has to find it again at
    /// the join, at every place the span could have been cut.
    #[test]
    fn a_reversal_at_a_split_survives_the_fold() {
        // Magnitudes that climb and then fall, so the trend turns in the middle.
        let mut src = String::new();
        for i in 1..12 {
            src.push_str(&format!("{} ", 10i64.pow(i.min(9))));
        }
        for i in (1..12).rev() {
            src.push_str(&format!("{} ", 10i64.pow(i.min(9))));
        }
        let bytes = src.as_bytes();
        let tk = crate::lexer::lex(bytes);
        let flow = crate::flow::analyze(&tk, bytes, crate::flow::Signal::Magnitude);
        let ctx = AxisCtx { flow: Some((&flow, &tk)), ..AxisCtx::new(bytes) };

        let whole: FlowProfile = fold_tokens(0, &tk, &ctx);
        assert!(whole.count > 2, "the corpus has tokens to turn between");
        assert!(whole.reversals > 0, "the signal turns, so the whole span sees a reversal");

        // Every cut point, not one: a combine that joined only sometimes would
        // pass a single split and fail here.
        for mid in 1..tk.len() {
            let left: FlowProfile = fold_tokens(0, &tk[..mid], &ctx);
            let right: FlowProfile = fold_tokens(mid, &tk[mid..], &ctx);
            let joined = left.combine(&right);
            assert_eq!(
                joined.reversals, whole.reversals,
                "a split at token {mid} lost or invented a reversal"
            );
            assert_eq!(joined.count, whole.count, "split at {mid}");
            assert_eq!(joined.first, whole.first, "split at {mid}");
            assert_eq!(joined.last, whole.last, "split at {mid}");
        }
    }

    /// The claim that the action axis needs no monoid is only worth making if
    /// the bundle's derivation equals what that axis computes on its own. Both
    /// read the same two energies, so a disagreement would mean one of them is
    /// reading something else.
    #[test]
    fn the_bundle_derives_the_action_axis_rather_than_folding_it() {
        let bytes = b"let a = 100 ; f(b, 2000) ; { deep(30000) }";
        let tk = crate::lexer::lex(bytes);
        let stress = crate::stress::analyze(&tk, bytes);
        let ctx = AxisCtx { stress: Some((&stress, &tk)), ..AxisCtx::new(bytes) };

        let folded: Profile = fold_tokens(0, &tk, &ctx);
        let field = crate::action::analyze(&tk, bytes);
        let direct = field.action(0, tk.len());

        assert!(folded.kinetic() > 0.0, "the span carries kinetic energy");
        let slack = direct.abs().max(1.0) * 1e-4;
        assert!(
            (folded.lagrangian() - direct).abs() <= slack,
            "bundle {} against the action field {direct}",
            folded.lagrangian()
        );
    }

    #[test]
    fn a_three_level_fold_uses_no_level_specific_code() {
        // token -> supertoken -> document, all through the same two functions.
        let bytes = b"let x = 1;\nfoo(2, 3)\nname: bob\n";
        let tk = crate::lexer::lex(bytes);
        let units = crate::supertoken::supertokens_from(&tk, bytes);
        let ctx = AxisCtx::new(bytes);

        let per_unit: Vec<Profile> = units
            .iter()
            .map(|u| {
                let lo = tk.iter().position(|t| t.start() >= u.start).unwrap_or(0);
                let hi = tk.iter().rposition(|t| t.end() <= u.end).map_or(lo, |i| i + 1);
                fold_tokens::<Profile>(lo, &tk[lo..hi.max(lo)], &ctx)
            })
            .collect();
        let document: Profile = fold_profiles(&per_unit);

        // Folding the tokens directly must equal folding the units, which is
        // the associativity law read at document scale.
        let flat: Profile = fold_tokens(0, &tk, &ctx);
        assert_eq!(document.magnitude.count, flat.magnitude.count.min(document.magnitude.count));
        assert!(document.magnitude.count > 0, "the document has tokens");
        assert!(!per_unit.is_empty(), "the input has supertokens");
    }

    #[test]
    fn magnitude_carries_three_readings_not_one() {
        // A big number next to a small one: the mean hides what the max shows,
        // and the energy is neither.
        let bytes = b"5 5000000000";
        let tk = toks("5 5000000000");
        let ctx = AxisCtx::new(bytes);
        let p: MagnitudeProfile = fold_tokens(0, &tk, &ctx);
        assert_eq!(p.count, 3, "two numbers and the whitespace between them");
        assert!(p.max > 9.0, "the large value sets the peak: {}", p.max);
        assert!(p.mean() < p.max, "the mean is pulled down by the small value");
        assert!(p.energy() > p.max, "energy accumulates rather than peaking");
    }

    #[test]
    fn shape_is_the_free_monoid_over_silhouettes() {
        let bytes = b"foo(a, b)";
        let tk = toks("foo(a, b)");
        let ctx = AxisCtx::new(bytes);
        let whole: ShapeProfile = fold_tokens(0, &tk, &ctx);
        let (l, r) = tk.split_at(3);
        let left: ShapeProfile = fold_tokens(0, l, &ctx);
        let right: ShapeProfile = fold_tokens(3, r, &ctx);
        assert_eq!(whole, left.combine(&right), "splitting anywhere gives the same silhouette");
        assert_eq!(whole.silhouette.len(), tk.len());
    }

    #[test]
    fn an_axis_nobody_asked_for_costs_nothing() {
        // With no fields built, the field-backed axes read their identity
        // rather than panicking or fabricating a value.
        let bytes = b"a (b)";
        let tk = toks("a (b)");
        let ctx = AxisCtx::new(bytes);
        let s: StressProfile = fold_tokens(0, &tk, &ctx);
        assert_eq!(s.max_depth, 0);
        let e: EchoProfile = fold_tokens(0, &tk, &ctx);
        assert_eq!(e.novel, 0);
        assert_eq!(e.echoed, 0);
        assert_eq!(e.count as usize, tk.len());
    }

    #[test]
    fn kind_codes_keep_silhouettes_distinct() {
        let bytes = b"12 ab";
        let tk = toks("12 ab");
        let ctx = AxisCtx::new(bytes);
        let p: ShapeProfile = fold_tokens(0, &tk, &ctx);
        let num = crate::shape::shape_class(TokenKind::Number, b"12");
        assert_eq!(p.silhouette[0], num);
        assert_ne!(p.silhouette[0], p.silhouette[2], "a number and a word differ");
    }

    /// The lean of a byte field, of a token stream, and of a cut's units over
    /// seam's field of their symbols: at each rung a span split at every unit
    /// joins to the whole, the turn across the split counted once.
    #[test]
    fn a_lean_split_at_every_point_joins_to_the_whole_at_each_rung() {
        let mut src = String::new();
        for i in 0..40 {
            src.push_str(&format!("[{i:02}] GET /items/{} 200 {}ms; ", i * 7 % 13, 10 + i * 3 % 17));
        }
        let bytes = src.as_bytes();
        let field = crate::seam::analyze(bytes);
        let whole = LeanProfile::of_field(&field, 0, bytes.len());
        assert_eq!(whole.units(), bytes.len() as u64);
        assert!(whole.ahead > 0 && whole.behind > 0 && whole.turns > 0, "the bytes lean both ways and turn");
        for k in 0..=bytes.len() {
            let joined = LeanProfile::of_field(&field, 0, k).combine(&LeanProfile::of_field(&field, k, bytes.len()));
            assert_eq!(joined, whole, "split at byte {k}");
        }

        let tk: Vec<Token> = toks(&src).into_iter().filter(Token::is_significant).collect();
        let ctx = AxisCtx { seam: Some(&field), ..AxisCtx::new(bytes) };
        let tokens: LeanProfile = fold_tokens(0, &tk, &ctx);
        assert_eq!(tokens.units(), tk.len() as u64);
        for k in 0..=tk.len() {
            let left: LeanProfile = fold_tokens(0, &tk[..k], &ctx);
            let right: LeanProfile = fold_tokens(k, &tk[k..], &ctx);
            assert_eq!(left.combine(&right), tokens, "split at token {k}");
        }

        let symbols: Vec<u32> = tk.iter().map(|t| u32::from(bytes[t.start()])).collect();
        let units = crate::seam::analyze_symbols(&symbols, &crate::seam::SeamConfig::default());
        let cut = LeanProfile::of_field(&units, 0, symbols.len());
        assert_eq!(cut.units(), symbols.len() as u64);
        for k in 0..=symbols.len() {
            let joined = LeanProfile::of_field(&units, 0, k).combine(&LeanProfile::of_field(&units, k, symbols.len()));
            assert_eq!(joined, cut, "split at unit {k}");
        }
        assert_eq!(LeanProfile::identity().combine(&whole), whole);
        assert_eq!(whole.combine(&LeanProfile::identity()), whole);
    }

    /// Persistence is the turns over what leans drawn on their own with the
    /// span's shares would give: three ahead then three behind turn once where
    /// chance turns 2.5 times in five steps, and a strict alternation turns at
    /// every step, twice what chance gives.
    #[test]
    fn a_lean_reads_its_persistence() {
        let fold = |leans: &[i8]| leans.iter().fold(LeanProfile::identity(), |span, &l| span.combine(&LeanProfile::of_lean(l)));
        let runs = fold(&[1, 1, 1, -1, -1, -1]);
        assert_eq!((runs.ahead, runs.behind, runs.even, runs.turns), (3, 3, 0, 1));
        assert_eq!(runs.persistence(), Some(0.4));
        let alternating = fold(&[1, -1, 1, -1]);
        assert_eq!(alternating.turns, 3);
        assert_eq!(alternating.persistence(), Some(2.0));
        assert_eq!(fold(&[1, 1, 1]).persistence(), None, "a span leaning one way only");
        assert_eq!(fold(&[1]).persistence(), None, "a span of one unit");
        assert_eq!((lean_of(2.0, 1.0), lean_of(1.0, 2.0), lean_of(1.5, 1.5)), (1, -1, 0));
    }

    /// The lean read across the cores is the lean read in one walk, at the
    /// byte rung and at the token rung, over an input long enough that every
    /// core reads runs of its own.
    #[test]
    fn a_lean_read_across_the_cores_is_the_lean_read_in_one_walk() {
        let mut src = String::new();
        for i in 0..4000 {
            let status = if i % 9 == 0 { 404 } else { 200 };
            src.push_str(&format!("[{i:04}] GET /items/{} {status} {}ms\n", i * 7 % 13, 10 + i * 3 % 17));
        }
        let bytes = src.as_bytes();
        let field = crate::seam::analyze(bytes);
        let walked = LeanProfile::of_field(&field, 0, field.len);
        assert!(walked.turns > 0, "the bytes turn");
        assert_eq!(LeanProfile::of_field_across_cores(&field), walked);
        let all = toks(&src);
        let walked = LeanProfile::of_tokens(bytes, &all, &field);
        assert!(walked.units() > 0, "the tokens are read");
        assert_eq!(LeanProfile::of_tokens_across_cores(bytes, &all, &field), walked);
        assert_eq!(LeanProfile::of_tokens_across_cores(bytes, &[], &field), LeanProfile::default());
    }

    /// The lean of a field's units and of the significant tokens, counted in one
    /// pass with no branch on a lean, reads as the fold of each unit's own lean:
    /// over spans inside the field, reaching past it and empty, over entropies
    /// equal and not a number, and over a lex with its whitespace in it.
    #[test]
    fn the_lean_counted_in_one_pass_is_the_fold_of_each_units_lean() {
        let fold = |field: &crate::seam::SeamField, from: usize, to: usize| {
            (from..to).fold(LeanProfile::identity(), |span, at| span.combine(&LeanProfile::of_lean(lean_of(field.fwd_at(at), field.bwd_at(at)))))
        };
        let src = log_lines(20_000);
        let bytes = src.as_bytes();
        let field = crate::seam::analyze(bytes);
        let n = bytes.len();
        for (from, to) in [(0, n), (0, 1), (5, 6), (17, 4000), (n - 3, n + 9), (n, n + 4), (9, 9), (n + 2, n + 5)] {
            assert_eq!(LeanProfile::of_field(&field, from, to), fold(&field, from, to), "{from}..{to}");
        }
        let odd = crate::seam::SeamField {
            len: 6,
            fwd_entropy: vec![1.0, 2.0, 2.0, 0.5, f32::NAN, 3.0],
            bwd_entropy: vec![1.0, 1.0, 3.0, 0.5, 1.0, f32::NAN],
            boundary: vec![0.0; 6],
            cuts: vec![0],
        };
        for (from, to) in [(0, 6), (1, 5), (3, 8)] {
            assert_eq!(LeanProfile::of_field(&odd, from, to), fold(&odd, from, to), "the odd field's {from}..{to}");
        }
        let all = toks(&src);
        let significant: Vec<Token> = all.iter().filter(|t| t.is_significant()).cloned().collect();
        assert!(significant.len() < all.len(), "the lex holds whitespace");
        let ctx = AxisCtx { seam: Some(&field), ..AxisCtx::new(bytes) };
        let folded: LeanProfile = fold_tokens(0, &significant, &ctx);
        assert_eq!(LeanProfile::of_tokens(bytes, &all, &field), folded);
        assert_eq!(LeanProfile::of_tokens(bytes, &[], &field), LeanProfile::default());
    }

    /// Log lines, at least `len` bytes of them.
    fn log_lines(len: usize) -> String {
        let mut src = String::new();
        let mut i = 0usize;
        while src.len() < len {
            let status = if i.is_multiple_of(9) { 404 } else { 200 };
            src.push_str(&format!("[{i:05}] GET /items/{} {status} {}ms\n", i * 7 % 13, 10 + i * 3 % 17));
            i += 1;
        }
        src
    }

    /// The lean `trex seam` reads through [`LeanProfile::of_seam`] is the lean
    /// read in one walk over the bytes and over the significant tokens, past
    /// the size it reads across the cores from and short of it.
    #[test]
    fn the_seam_lean_is_the_lean_read_in_one_walk_at_every_size() {
        let src = log_lines(LEAN_ACROSS_FROM + 1);
        for bytes in [src.as_bytes(), &src.as_bytes()[..1000]] {
            let field = crate::seam::analyze(bytes);
            let toks = crate::lexer::lex(bytes);
            let walked = (LeanProfile::of_field(&field, 0, field.len), LeanProfile::of_tokens(bytes, &toks, &field));
            assert!(walked.1.units() > 0, "the tokens are read");
            assert_eq!(LeanProfile::of_seam(bytes, &toks, &field), walked, "{} bytes", bytes.len());
        }
    }

    /// The field read with its lex handed back, and the lean of that lex, are the
    /// field and the lean read from the bytes alone in one walk: at sizes on both
    /// sides of where the field is read across the cores and where the lean is,
    /// over bytes and through an input, its readings kept and not, with the
    /// lexer's boundaries fused in and without.
    #[test]
    fn the_lean_of_a_fields_own_lex_is_the_lean_of_a_lex_made_again() {
        use crate::lattice::Input;
        use crate::lattice::input::Lattice;
        use crate::lattice::memory::{Accountant, Memory};
        use crate::seam::{SeamConfig, SeamField};
        static KEPT: Accountant = Accountant::new(false);
        static NONE: Accountant = Accountant::new(false);
        KEPT.set(Memory::Bytes(1 << 30));
        NONE.set(Memory::Bytes(0));
        let bits = |field: &SeamField| {
            let values: Vec<u32> = field.fwd_entropy.iter().chain(&field.bwd_entropy).chain(&field.boundary).map(|v| v.to_bits()).collect();
            (field.len, values, field.cuts.clone())
        };
        let src = log_lines(LEAN_ACROSS_FROM + 70_000);
        let default = SeamConfig::default();
        let settings = [
            SeamConfig { lexer_fusion: false, ..default },
            SeamConfig { order: 4, ..default },
            SeamConfig { vigilance: Some(0.9), ..default },
            SeamConfig { cut_threshold: 1.0, ..default },
            default,
        ];
        let field_from = 1usize << 16;
        let sizes = [0, 1, 2, 40, 1000, field_from - 1, field_from, field_from + 1, LEAN_ACROSS_FROM - 1, LEAN_ACROSS_FROM, LEAN_ACROSS_FROM + 1, src.len()];
        for len in sizes {
            let bytes = &src.as_bytes()[..len];
            let toks = crate::lexer::lex(bytes);
            for cfg in settings {
                // A context of four bytes and the clusters read in one walk, where
                // the sizes on the two sides of the field's threshold read as any.
                if (cfg.order > 3 || cfg.vigilance.is_some()) && len > field_from {
                    continue;
                }
                let field = crate::seam::analyze_with(bytes, &cfg);
                let walked = (LeanProfile::of_field(&field, 0, field.len), LeanProfile::of_tokens(bytes, &toks, &field));
                let (lexed, held) = crate::seam::analyze_lexed(bytes, &cfg);
                assert_eq!(bits(&lexed), bits(&field), "{len} bytes under {cfg:?}");
                assert_eq!(held, toks, "the lex of {len} bytes");
                assert_eq!(LeanProfile::of_seam(bytes, &held, &lexed), walked, "the lean of {len} bytes under {cfg:?}");
                assert_eq!(bits(&crate::seam::analyze_over(bytes, &toks, &cfg)), bits(&field), "{len} bytes over their lex, under {cfg:?}");
                for accountant in [&KEPT, &NONE] {
                    let input = Input::with(bytes, std::sync::Arc::new(Lattice::new_in(accountant)));
                    let read = input.read();
                    let held = crate::seam::analyze_read(&read, &cfg);
                    assert_eq!(bits(&held), bits(&field), "{len} bytes through an input, under {cfg:?}");
                    assert_eq!(read.tokens(), toks.as_slice(), "the lex of {len} bytes of an input");
                    assert_eq!(LeanProfile::of_seam(bytes, read.tokens(), &held), walked, "the lean of {len} bytes of an input, under {cfg:?}");
                }
            }
        }
    }
}
